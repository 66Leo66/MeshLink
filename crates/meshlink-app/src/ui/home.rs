use crate::controller::UiCommand;
use crate::state::{AppState, Page, format_latency};
use crate::theme::{STATUS_CONNECTED, STATUS_CONNECTING, STATUS_DISCONNECTED, STATUS_ERROR};
use crate::ui::rgb;
use cpui::{IconName, Sizing, Tone, Ui};
use meshlink_core::{ConnectionState, HostedSyncStatus};

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let status_color = match &state.connection {
        ConnectionState::Connected { .. } => STATUS_CONNECTED,
        ConnectionState::Connecting { .. } | ConnectionState::Disconnecting { .. } => {
            STATUS_CONNECTING
        }
        ConnectionState::Error { .. } => STATUS_ERROR,
        ConnectionState::Disconnected => STATUS_DISCONNECTED,
    };

    // Page header
    ui.row().w_fill().items_center().children(|ui| {
        ui.column().gap(2).children(|ui| {
            ui.title("Home");
            ui.text("One-click private LAN mesh for playing with friends.")
                .muted();
        });
        ui.spacer();
        let engine = state.active_engine();
        ui.badge(format!("{} {}", engine.display_name(), engine.version()))
            .primary();
    });

    // Hero connect card
    ui.card().w_fill().p(28).gap(18).children(|ui| {
        ui.row().w_fill().items_center().gap(24).children(|ui| {
            // Visual glowing status ring
            let ring_color = status_color;
            ui.canvas(Sizing::Fixed(92.0), Sizing::Fixed(92.0)).paint(move |p| {
                p.circle((46.0, 46.0), 40.0, 6.0, rgb(ring_color).alpha(0.18));
                p.circle((46.0, 46.0), 34.0, 3.5, rgb(ring_color));
                p.circle((46.0, 46.0), 10.0, 10.0, rgb(ring_color));
            });

            ui.column().gap(6).children(|ui| {
                ui.title(state.connection.label());
                ui.heading(state.active_profile_name()).muted();
                if let ConnectionState::Error { message } = &state.connection {
                    ui.text(message).text_sm().text_color(rgb(STATUS_ERROR));
                } else if let Some(ip) = state.local_virtual_ip {
                    ui.row().gap(8).items_center().children(|ui| {
                        ui.text(format!("Virtual IP: {ip}")).mono().font_weight(cpui::FontWeight::BOLD);
                        ui.copy_button(ip).small();
                    });
                } else {
                    ui.text("Ready to join your friends' mesh network.").text_sm().muted();
                }
            });

            ui.spacer();

            // Primary one-click CTA
            if state.connection.is_connected() {
                if ui
                    .button("Disconnect")
                    .danger()
                    .large()
                    .icon(IconName::Power)
                    .clicked()
                {
                    cmds.push(UiCommand::Disconnect);
                }
            } else {
                let busy = state.connection.is_busy();
                let has_profile = state.config.active_profile().is_some();
                if ui
                    .button(if busy { "Connecting…" } else { "Connect" })
                    .primary()
                    .large()
                    .icon(IconName::Power)
                    .loading(busy)
                    .disabled(busy || !has_profile)
                    .clicked()
                {
                    cmds.push(UiCommand::Connect);
                }
            }
        });
    });

    // Summary stats row
    ui.row().w_fill().gap(14).children(|ui| {
        ui.card().w_fill().p(16).children(|ui| {
            ui.statistic("Peers Online", state.online_peer_count())
                .change("in mesh", Tone::Accent);
        });
        ui.card().w_fill().p(16).children(|ui| {
            ui.statistic("Avg Latency", format_latency(state.avg_latency_ms()));
        });
        ui.card().w_fill().p(16).children(|ui| {
            let sync_label = match &state.hosted_status {
                HostedSyncStatus::NotHosted => "Local Profile",
                HostedSyncStatus::Synced { .. } => "Synced",
                HostedSyncStatus::UpToDate { .. } => "Up to Date",
                HostedSyncStatus::UpdateAvailable { .. } => "Update Ready",
                HostedSyncStatus::Failed { .. } => "Sync Error",
            };
            ui.statistic("Hosted Config", sync_label);
        });
    });

    // Quick join invite bar
    ui.card().w_fill().p(20).gap(12).children(|ui| {
        ui.row().items_center().gap(8).children(|ui| {
            ui.icon(IconName::Link).size(16);
            ui.heading("Quick Join");
            ui.spacer();
            if ui.button("Manage Networks").ghost().small().clicked() {
                state.page = Page::Profiles;
            }
        });
        ui.text("Paste a friend's meshlink:// invite link or hosted config URL to join instantly.")
            .text_sm()
            .muted();
        ui.row().w_fill().gap(10).children(|ui| {
            ui.text_input(&mut state.quick_invite_input)
                .placeholder("meshlink://v1/... or https://example.com/meshlink.toml");
            let empty = state.quick_invite_input.trim().is_empty();
            if ui
                .button("Import")
                .primary()
                .icon(IconName::Plus)
                .loading(state.sync_in_flight)
                .disabled(empty || state.sync_in_flight)
                .clicked()
            {
                let raw = state.quick_invite_input.clone();
                cmds.push(UiCommand::ImportInvite(raw));
            }
        });
    });
}
