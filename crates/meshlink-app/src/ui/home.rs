use crate::controller::UiCommand;
use crate::state::{AppState, Page, format_latency};
use crate::theme::{STATUS_CONNECTED, STATUS_CONNECTING, STATUS_DISCONNECTED, STATUS_ERROR};
use crate::ui::{charts, rgb};
use cpui::{IconName, Sizing, Tone, Ui};
use meshlink_core::ConnectionState;

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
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
            ui.title(s.nav_home);
            ui.text(s.home_subtitle).muted();
        });
        ui.spacer();
        let engine = state.active_engine();
        ui.badge(format!("{} {}", engine.display_name(), engine.version()))
            .primary();
    });

    // Hero connect card
    ui.card().w_fill().p(28).gap(18).children(|ui| {
        ui.row().w_fill().items_center().gap(24).children(|ui| {
            let ring_color = status_color;
            ui.canvas(Sizing::Fixed(92.0), Sizing::Fixed(92.0)).paint(move |p| {
                p.circle((46.0, 46.0), 40.0, 6.0, rgb(ring_color).alpha(0.18));
                p.circle((46.0, 46.0), 34.0, 3.5, rgb(ring_color));
                p.circle((46.0, 46.0), 10.0, 10.0, rgb(ring_color));
            });

            ui.column().gap(6).children(|ui| {
                ui.title(s.connection_label(&state.connection));
                ui.heading(state.active_profile_name()).muted();
                if let ConnectionState::Error { message } = &state.connection {
                    ui.text(message).text_sm().text_color(rgb(STATUS_ERROR));
                } else if let Some(ip) = state.local_virtual_ip {
                    ui.row().gap(8).items_center().children(|ui| {
                        ui.text(format!("{}: {ip}", s.home_virtual_ip_prefix))
                            .mono()
                            .font_weight(cpui::FontWeight::BOLD);
                        ui.copy_button(ip).small();
                    });
                } else {
                    ui.text(s.home_ready_hint).text_sm().muted();
                }
            });

            ui.spacer();

            if state.connection.is_connected() {
                if ui
                    .button(s.btn_disconnect)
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
                    .button(if busy { s.btn_connecting } else { s.btn_connect })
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
            ui.statistic(s.stat_peers_online, state.online_peer_count())
                .change(s.stat_in_mesh, Tone::Accent);
        });
        ui.card().w_fill().p(16).children(|ui| {
            ui.statistic(s.stat_avg_latency, format_latency(state.avg_latency_ms()));
        });
        ui.card().w_fill().p(16).children(|ui| {
            ui.statistic(
                s.stat_hosted_config,
                s.hosted_status_label(&state.hosted_status),
            );
        });
    });

    // Live traffic + ping/loss graphs when connected (keeps Home clean when idle).
    if state.connection.is_connected() {
        ui.row().w_fill().gap(14).children(|ui| {
            charts::render_traffic_card(ui, s.chart_traffic, &state.mesh_history, false, s);
            charts::render_quality_card(ui, s.chart_ping_loss, &state.mesh_history, false, s);
        });
    }

    // Quick join invite bar
    ui.card().w_fill().p(20).gap(12).children(|ui| {
        ui.row().items_center().gap(8).children(|ui| {
            ui.icon(IconName::Link).size(16);
            ui.heading(s.quick_join_title);
            ui.spacer();
            if ui.button(s.quick_join_manage).ghost().small().clicked() {
                state.page = Page::Profiles;
            }
        });
        ui.text(s.quick_join_desc).text_sm().muted();
        ui.row().w_fill().gap(10).children(|ui| {
            ui.text_input(&mut state.quick_invite_input)
                .placeholder(s.quick_join_placeholder);
            let empty = state.quick_invite_input.trim().is_empty();
            if ui
                .button(s.btn_import)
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
