use crate::controller::UiCommand;
use crate::state::AppState;
use cpui::{IconName, Tone, Ui};
use meshlink_core::{EngineKind, HostedSyncStatus, InviteLink, ProfileSource};

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.column().gap(2).children(|ui| {
            ui.title("Networks");
            ui.text("Switch meshes, import hosted configs, or generate invite links for friends.")
                .muted();
        });
    });

    // Import invite link or hosted URL
    ui.card().w_fill().p(20).gap(12).children(|ui| {
        ui.heading("Import Invite Link or Hosted Config URL");
        ui.row().w_fill().gap(10).children(|ui| {
            ui.text_input(&mut state.profile_form.invite_input)
                .placeholder("meshlink://v1/... or https://gist.githubusercontent.com/.../meshlink.toml");
            let empty = state.profile_form.invite_input.trim().is_empty();
            if ui
                .button("Import")
                .primary()
                .icon(IconName::Plus)
                .loading(state.sync_in_flight)
                .disabled(empty || state.sync_in_flight)
                .clicked()
            {
                let raw = state.profile_form.invite_input.clone();
                cmds.push(UiCommand::ImportInvite(raw));
            }
        });
    });

    // Saved profiles
    ui.card().w_fill().p(20).gap(12).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.heading("Saved Networks");
            ui.spacer();
            if state
                .config
                .active_profile()
                .and_then(|p| p.hosted_url())
                .is_some()
            {
                if ui
                    .button("Check Hosted Updates")
                    .outline()
                    .small()
                    .icon(IconName::Refresh)
                    .loading(state.sync_in_flight)
                    .clicked()
                {
                    cmds.push(UiCommand::CheckHostedUpdate);
                }
            }
        });

        if let HostedSyncStatus::UpdateAvailable { revision } = &state.hosted_status {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                ui.badge(format!("Update available (rev {revision})"))
                    .tone(Tone::Warning);
                if ui.button("Apply Update").primary().small().clicked() {
                    cmds.push(UiCommand::ApplyPendingUpdate);
                }
            });
        }

        if state.config.profiles.is_empty() {
            ui.empty("No networks yet")
                .description("Paste an invite link above or create a manual profile below.")
                .icon(IconName::Globe);
        } else {
            let active_id = state.config.active_profile_id.clone();
            let profiles = state.config.profiles.clone();
            for profile in profiles {
                let is_active = active_id.as_deref() == Some(profile.id.as_str());
                let engine = profile.effective_engine();
                let invite_encoded = match &profile.source {
                    ProfileSource::Hosted {
                        url, last_sha256, ..
                    } => InviteLink::hosted(
                        url.clone(),
                        Some(profile.remote.name.clone()),
                        last_sha256.clone(),
                    )
                    .encode()
                    .ok(),
                    ProfileSource::Manual => InviteLink::inline(profile.remote.clone()).encode().ok(),
                };

                ui.key(&profile.id, |ui| {
                    ui.card().w_fill().p(14).gap(8).children(|ui| {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.column().gap(2).children(|ui| {
                                ui.row().gap(8).items_center().children(|ui| {
                                    ui.heading(&profile.remote.name);
                                    if is_active {
                                        ui.badge("Active").success();
                                    }
                                    ui.badge(engine.display_name()).primary();
                                    if profile.hosted_url().is_some() {
                                        ui.badge(format!("Hosted rev {}", profile.remote.revision));
                                    }
                                });
                                if let Some(url) = profile.hosted_url() {
                                    ui.text(url).text_sm().muted().truncate();
                                }
                                if !profile.overrides.disallowed_relays.is_empty() {
                                    ui.text(format!(
                                        "{} local relay override(s) preserved",
                                        profile.overrides.disallowed_relays.len()
                                    ))
                                    .text_sm()
                                    .muted();
                                }
                            });
                            ui.spacer();
                            if let Some(code) = &invite_encoded {
                                ui.copy_button(code).small();
                            }
                            if !is_active && ui.button("Use").outline().small().clicked() {
                                cmds.push(UiCommand::SelectProfile(profile.id.clone()));
                            }
                            if ui
                                .button("Remove")
                                .ghost()
                                .small()
                                .icon(IconName::Trash)
                                .clicked()
                            {
                                cmds.push(UiCommand::RemoveProfile(profile.id.clone()));
                            }
                        });
                    });
                });
            }
        }
    });

    // Manual profile creator
    ui.card().w_fill().p(20).gap(12).children(|ui| {
        ui.heading("Create Manual Profile");
        ui.row().w_fill().gap(12).children(|ui| {
            ui.field("Display Name").children(|ui| {
                ui.text_input(&mut state.profile_form.manual_name)
                    .placeholder("Friday Squad LAN")
                    .response()
            });
            ui.field("Engine").children(|ui| {
                let engines = [
                    (EngineKind::EasyTier, "EasyTier v2.7.2"),
                    (EngineKind::Vnt, "VNT v2.0.13"),
                ];
                ui.select(&mut state.profile_form.manual_engine, &engines)
                    .response()
            });
        });
        ui.row().w_fill().gap(12).children(|ui| {
            ui.field("Network Name / Code").children(|ui| {
                ui.text_input(&mut state.profile_form.manual_network)
                    .placeholder("my-gaming-mesh")
                    .response()
            });
            ui.field("Shared Secret / Password").children(|ui| {
                ui.text_input(&mut state.profile_form.manual_secret)
                    .placeholder("optional-secret")
                    .response()
            });
        });
        ui.field("Relay / Server Address(es) (comma separated)")
            .children(|ui| {
                let ph = match state.profile_form.manual_engine {
                    EngineKind::EasyTier => "tcp://relay.example.com:11010",
                    EngineKind::Vnt => "vnt2.rustvnt.com:29872",
                };
                ui.text_input(&mut state.profile_form.manual_server)
                    .placeholder(ph)
                    .mono()
                    .response()
            });
        ui.row().w_fill().children(|ui| {
            ui.spacer();
            if ui
                .button("Create Profile")
                .primary()
                .icon(IconName::Plus)
                .disabled(state.profile_form.manual_network.trim().is_empty())
                .clicked()
            {
                cmds.push(UiCommand::CreateManualProfile {
                    name: state.profile_form.manual_name.clone(),
                    engine: state.profile_form.manual_engine,
                    network: state.profile_form.manual_network.clone(),
                    secret: state.profile_form.manual_secret.clone(),
                    server: state.profile_form.manual_server.clone(),
                });
            }
        });
    });
}
