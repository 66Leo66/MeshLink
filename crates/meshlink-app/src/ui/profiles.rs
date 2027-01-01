use crate::controller::UiCommand;
use crate::state::AppState;
use cpui::{IconName, Tone, Ui};
use meshlink_core::{EngineKind, HostedSyncStatus, InviteLink, ProfileSource};

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    ui.row().w_fill().items_center().children(|ui| {
        ui.column().gap(2).children(|ui| {
            ui.title(s.nav_profiles);
            ui.text(s.profiles_subtitle).muted();
        });
    });

    // Import invite link or hosted URL
    ui.card().w_fill().p(20).gap(12).children(|ui| {
        ui.heading(s.import_card_title);
        ui.row().w_fill().gap(10).children(|ui| {
            ui.text_input(&mut state.profile_form.invite_input)
                .placeholder(s.import_placeholder);
            let empty = state.profile_form.invite_input.trim().is_empty();
            if ui
                .button(s.btn_import)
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
            ui.heading(s.saved_networks_title);
            ui.spacer();
            if state
                .config
                .active_profile()
                .and_then(|p| p.hosted_url())
                .is_some()
                && ui
                    .button(s.btn_check_updates)
                    .outline()
                    .small()
                    .icon(IconName::Refresh)
                    .loading(state.sync_in_flight)
                    .clicked()
            {
                cmds.push(UiCommand::CheckHostedUpdate);
            }
        });

        if let HostedSyncStatus::UpdateAvailable { revision } = &state.hosted_status {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                ui.badge(s.update_available_badge(*revision))
                    .tone(Tone::Warning);
                if ui.button(s.btn_apply_update).primary().small().clicked() {
                    cmds.push(UiCommand::ApplyPendingUpdate);
                }
            });
        }

        if state.config.profiles.is_empty() {
            ui.empty(s.empty_networks_title)
                .description(s.empty_networks_desc)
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
                    ProfileSource::Manual => {
                        InviteLink::inline(profile.remote.clone()).encode().ok()
                    }
                };

                ui.key(&profile.id, |ui| {
                    ui.card().w_fill().p(14).gap(8).children(|ui| {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.column().gap(2).children(|ui| {
                                ui.row().gap(8).items_center().children(|ui| {
                                    ui.heading(&profile.remote.name);
                                    if is_active {
                                        ui.badge(s.badge_active).success();
                                    }
                                    ui.badge(engine.display_name()).primary();
                                    if profile.hosted_url().is_some() {
                                        ui.badge(s.hosted_rev_badge(profile.remote.revision));
                                    }
                                });
                                if let Some(url) = profile.hosted_url() {
                                    ui.text(url).text_sm().muted().truncate();
                                }
                                if !profile.overrides.disallowed_relays.is_empty() {
                                    ui.text(s.relay_overrides_label(
                                        profile.overrides.disallowed_relays.len(),
                                    ))
                                    .text_sm()
                                    .muted();
                                }
                            });
                            ui.spacer();
                            if let Some(code) = &invite_encoded {
                                ui.copy_button(code).small();
                            }
                            if !is_active && ui.button(s.btn_use).outline().small().clicked() {
                                cmds.push(UiCommand::SelectProfile(profile.id.clone()));
                            }
                            if ui
                                .button(s.btn_remove)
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
        ui.heading(s.manual_card_title);
        ui.row().w_fill().gap(12).children(|ui| {
            ui.field(s.field_display_name).children(|ui| {
                ui.text_input(&mut state.profile_form.manual_name)
                    .placeholder(s.placeholder_display_name)
                    .response()
            });
            ui.field(s.field_engine).children(|ui| {
                let engines = [
                    (EngineKind::EasyTier, "EasyTier v2.7.2"),
                    (EngineKind::Vnt, "VNT v2.0.13"),
                ];
                ui.select(&mut state.profile_form.manual_engine, &engines)
                    .response()
            });
        });
        ui.row().w_fill().gap(12).children(|ui| {
            ui.field(s.field_network_code).children(|ui| {
                ui.text_input(&mut state.profile_form.manual_network)
                    .placeholder(s.placeholder_network_code)
                    .response()
            });
            ui.field(s.field_secret).children(|ui| {
                ui.text_input(&mut state.profile_form.manual_secret)
                    .placeholder(s.placeholder_secret)
                    .response()
            });
        });
        ui.field(s.field_server_addrs).children(|ui| {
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
                .button(s.btn_create_profile)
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
