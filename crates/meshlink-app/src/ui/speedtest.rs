use crate::controller::UiCommand;
use crate::state::{AppState, format_latency, format_loss};
use crate::ui::charts;
use cpui::{IconName, Sizing, TableColumn, Ui};
use meshlink_core::{SpeedtestDirection, SpeedtestProtocol};

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    ui.row().w_fill().items_center().children(|ui| {
        ui.column().gap(2).children(|ui| {
            ui.title(s.nav_speedtest);
            ui.text(s.speedtest_subtitle).muted();
        });
        ui.spacer();
        ui.badge(&state.speedtest.status_text);
    });

    // Test configuration card
    ui.card().w_fill().p(20).gap(14).children(|ui| {
        ui.switch(&mut state.speedtest.use_manual, s.speedtest_manual_switch)
            .label_left()
            .w_fill();

        if state.speedtest.use_manual {
            ui.field(s.speedtest_server_label).children(|ui| {
                ui.text_input(&mut state.speedtest.manual_addr)
                    .placeholder("127.0.0.1:5201")
                    .mono()
                    .response()
            });
        } else {
            let peer_options: Vec<(String, String)> = state
                .snapshot
                .nodes
                .iter()
                .filter(|n| !n.is_self && n.is_online)
                .filter_map(|n| {
                    let ip = n.virtual_ip?.to_string();
                    Some((ip.clone(), format!("{} ({ip})", n.display_name())))
                })
                .collect();

            if state.speedtest.target_peer_ip.is_empty()
                && let Some((first_ip, _)) = peer_options.first()
            {
                state.speedtest.target_peer_ip = first_ip.clone();
            }

            ui.field(s.speedtest_target_peer).children(|ui| {
                ui.select(&mut state.speedtest.target_peer_ip, &peer_options)
                    .placeholder(s.speedtest_no_peers)
                    .response()
            });
        }

        ui.row().w_fill().gap(16).items_end().children(|ui| {
            ui.field(s.speedtest_protocol).children(|ui| {
                let mut proto = state.speedtest.protocol;
                let resp = ui.segmented(&mut proto).children(|seg| {
                    seg.item(SpeedtestProtocol::Tcp, "TCP");
                    seg.item(SpeedtestProtocol::Udp, "UDP");
                });
                state.speedtest.protocol = proto;
                let _ = resp;
                ui.text("").text_sm().response()
            });
            ui.field(s.speedtest_direction).children(|ui| {
                let opts = [
                    (SpeedtestDirection::Upload, s.dir_upload),
                    (SpeedtestDirection::Download, s.dir_download),
                    (SpeedtestDirection::Bidir, s.dir_bidir),
                ];
                ui.select(&mut state.speedtest.direction, &opts).response()
            });
            ui.field(s.speedtest_duration).children(|ui| {
                ui.number_input(&mut state.speedtest.duration_secs, 1..=60)
                    .w(110)
                    .response()
            });
            ui.field(s.speedtest_streams).children(|ui| {
                ui.number_input(&mut state.speedtest.parallel_streams, 1..=8)
                    .w(100)
                    .response()
            });
            if state.speedtest.protocol == SpeedtestProtocol::Udp {
                ui.field(s.speedtest_target_mbps).children(|ui| {
                    ui.number_input(&mut state.speedtest.udp_mbps, 1..=1000)
                        .w(120)
                        .response()
                });
            }
        });

        ui.row().w_fill().children(|ui| {
            ui.spacer();
            let can_run = !state.speedtest.running
                && if state.speedtest.use_manual {
                    !state.speedtest.manual_addr.trim().is_empty()
                } else {
                    !state.speedtest.target_peer_ip.trim().is_empty()
                };
            if ui
                .button(if state.speedtest.running {
                    s.btn_running
                } else {
                    s.btn_start_speedtest
                })
                .primary()
                .icon(IconName::Play)
                .loading(state.speedtest.running)
                .disabled(!can_run)
                .clicked()
            {
                let (target_label, target_ip, manual_addr) = if state.speedtest.use_manual {
                    (
                        state.speedtest.manual_addr.clone(),
                        None,
                        Some(state.speedtest.manual_addr.clone()),
                    )
                } else {
                    let ip = state.speedtest.target_peer_ip.parse().ok();
                    let label = state
                        .snapshot
                        .nodes
                        .iter()
                        .find(|n| n.virtual_ip == ip)
                        .map(|n| n.display_name().to_string())
                        .unwrap_or_else(|| state.speedtest.target_peer_ip.clone());
                    (label, ip, None)
                };
                cmds.push(UiCommand::StartSpeedtest {
                    target_label,
                    target_ip,
                    manual_addr,
                    protocol: state.speedtest.protocol,
                    direction: state.speedtest.direction,
                    duration_secs: u64::from(state.speedtest.duration_secs),
                    parallel_streams: state.speedtest.parallel_streams,
                    udp_bitrate_bps: (state.speedtest.protocol == SpeedtestProtocol::Udp)
                        .then_some(u64::from(state.speedtest.udp_mbps) * 1_000_000),
                });
            }
        });
    });

    // Latest summary cards
    if let Some(res) = &state.speedtest.latest_result {
        ui.row().w_fill().gap(14).children(|ui| {
            ui.card().w_fill().p(16).children(|ui| {
                ui.statistic(s.stat_send, format!("{:.1}", res.send_mbps))
                    .unit("Mbps");
            });
            ui.card().w_fill().p(16).children(|ui| {
                ui.statistic(s.stat_receive, format!("{:.1}", res.recv_mbps))
                    .unit("Mbps");
            });
            ui.card().w_fill().p(16).children(|ui| {
                ui.statistic(s.stat_jitter, format_latency(res.jitter_ms));
            });
            ui.card().w_fill().p(16).children(|ui| {
                ui.statistic(s.stat_loss, format_loss(res.packet_loss_pct));
            });
        });
    }

    if !state.speedtest.samples.is_empty() {
        let samples = state.speedtest.samples.clone();
        ui.card().w_fill().p(16).gap(8).children(|ui| {
            ui.text(s.chart_throughput_title)
                .text_sm()
                .font_weight(cpui::FontWeight::BOLD);
            charts::render_throughput_area(ui, &samples);
        });
    }

    // History table
    let columns = [
        TableColumn::new(s.col_target).w_fill(),
        TableColumn::new(s.col_mode).w(Sizing::Fixed(125.0)),
        TableColumn::new(s.stat_send).w(Sizing::Fixed(105.0)),
        TableColumn::new(s.stat_receive).w(Sizing::Fixed(105.0)),
        TableColumn::new(s.col_jitter_loss).w(Sizing::Fixed(130.0)),
    ];
    ui.card().w_fill().p(0).children(|ui| {
        ui.table(&columns, state.config.speedtest_history.len())
            .striped()
            .h(220)
            .empty(s.empty_speedtest_history)
            .show(|row, i| {
                let h = &state.config.speedtest_history[i];
                row.text(&h.target_label).truncate();
                row.text(s.speedtest_mode_label(h.protocol, h.direction))
                    .text_sm()
                    .muted();
                row.text(format!("{:.1} Mbps", h.send_mbps)).mono();
                row.text(format!("{:.1} Mbps", h.recv_mbps)).mono();
                row.text(format!(
                    "{} / {}",
                    format_latency(h.jitter_ms),
                    format_loss(h.packet_loss_pct)
                ))
                .text_sm()
                .muted();
            });
    });
}
