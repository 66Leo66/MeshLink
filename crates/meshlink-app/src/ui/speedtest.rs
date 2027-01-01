use crate::controller::UiCommand;
use crate::state::{AppState, format_latency, format_loss};
use crate::theme::ACCENT_CYAN;
use crate::ui::rgb;
use cpui::{IconName, Sizing, TableColumn, Ui};
use meshlink_core::{SpeedtestDirection, SpeedtestProtocol, SpeedtestSample};

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.column().gap(2).children(|ui| {
            ui.title("Speed Test");
            ui.text("End-to-end iperf3 quality test (pure Rust riperf3, requires peer approval).")
                .muted();
        });
        ui.spacer();
        ui.badge(&state.speedtest.status_text);
    });

    // Test configuration card
    ui.card().w_fill().p(20).gap(14).children(|ui| {
        ui.switch(&mut state.speedtest.use_manual, "Test standalone iperf3 -s address")
            .label_left()
            .w_fill();

        if state.speedtest.use_manual {
            ui.field("Server (host:port)")
                .children(|ui| {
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

            ui.field("Target Peer").children(|ui| {
                ui.select(&mut state.speedtest.target_peer_ip, &peer_options)
                    .placeholder("No online peers available")
                    .response()
            });
        }

        ui.row().w_fill().gap(16).items_end().children(|ui| {
            ui.field("Protocol").children(|ui| {
                let mut proto = state.speedtest.protocol;
                let resp = ui.segmented(&mut proto).children(|seg| {
                    seg.item(SpeedtestProtocol::Tcp, "TCP");
                    seg.item(SpeedtestProtocol::Udp, "UDP");
                });
                state.speedtest.protocol = proto;
                let _ = resp;
                ui.text("").text_sm().response()
            });
            ui.field("Direction").children(|ui| {
                let opts = [
                    (SpeedtestDirection::Upload, "Upload"),
                    (SpeedtestDirection::Download, "Download"),
                    (SpeedtestDirection::Bidir, "Bidirectional"),
                ];
                ui.select(&mut state.speedtest.direction, &opts).response()
            });
            ui.field("Duration (s)").children(|ui| {
                ui.number_input(&mut state.speedtest.duration_secs, 1..=60)
                    .w(110)
                    .response()
            });
            ui.field("Streams").children(|ui| {
                ui.number_input(&mut state.speedtest.parallel_streams, 1..=8)
                    .w(100)
                    .response()
            });
            if state.speedtest.protocol == SpeedtestProtocol::Udp {
                ui.field("Target Mbps").children(|ui| {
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
                    "Running…"
                } else {
                    "Start Speed Test"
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

    // Live / latest throughput sparkline & summary
    if let Some(res) = &state.speedtest.latest_result {
        ui.row().w_fill().gap(14).children(|ui| {
            ui.card().w_fill().p(16).children(|ui| {
                ui.statistic("Send", format!("{:.1}", res.send_mbps))
                    .unit("Mbps");
            });
            ui.card().w_fill().p(16).children(|ui| {
                ui.statistic("Receive", format!("{:.1}", res.recv_mbps))
                    .unit("Mbps");
            });
            ui.card().w_fill().p(16).children(|ui| {
                ui.statistic("Jitter", format_latency(res.jitter_ms));
            });
            ui.card().w_fill().p(16).children(|ui| {
                ui.statistic("Loss", format_loss(res.packet_loss_pct));
            });
        });
    }

    if !state.speedtest.samples.is_empty() {
        let samples = state.speedtest.samples.clone();
        ui.card().w_fill().p(16).gap(8).children(|ui| {
            ui.text("Throughput Over Time (Mbps)").text_sm().font_weight(cpui::FontWeight::BOLD);
            render_sparkline(ui, &samples);
        });
    }

    // History table
    let columns = [
        TableColumn::new("Target").w_fill(),
        TableColumn::new("Mode").w(Sizing::Fixed(125.0)),
        TableColumn::new("Send").w(Sizing::Fixed(105.0)),
        TableColumn::new("Recv").w(Sizing::Fixed(105.0)),
        TableColumn::new("Jitter / Loss").w(Sizing::Fixed(130.0)),
    ];
    ui.card().w_fill().p(0).children(|ui| {
        ui.table(&columns, state.config.speedtest_history.len())
            .striped()
            .h(220)
            .empty("No speed tests recorded yet.")
            .show(|row, i| {
                let h = &state.config.speedtest_history[i];
                row.text(&h.target_label).truncate();
                row.text(format!("{} {}", h.protocol.label(), h.direction.label()))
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

fn render_sparkline(ui: &mut Ui<'_>, samples: &[SpeedtestSample]) {
    let max_val = samples
        .iter()
        .map(|s| s.mbps)
        .fold(1.0_f64, f64::max)
        .max(1.0);
    let values: Vec<f32> = samples.iter().map(|s| (s.mbps / max_val) as f32).collect();
    ui.canvas(Sizing::FILL, Sizing::Fixed(120.0)).paint(move |p| {
        let (w, h) = p.size();
        let grid_color = p.theme().border;
        for frac in [0.25_f32, 0.5, 0.75] {
            let y = h * frac;
            p.line((0.0, y), (w, y), 1.0, grid_color);
        }
        let accent = rgb(ACCENT_CYAN);
        let denom = values.len().saturating_sub(1).max(1) as f32;
        for (i, pair) in values.windows(2).enumerate() {
            let x1 = (i as f32 / denom) * w;
            let y1 = h - (pair[0].clamp(0.0, 1.0) * (h - 12.0) + 6.0);
            let x2 = ((i + 1) as f32 / denom) * w;
            let y2 = h - (pair[1].clamp(0.0, 1.0) * (h - 12.0) + 6.0);
            p.line((x1, y1), (x2, y2), 2.5, accent);
            p.circle((x2, y2), 2.5, 2.5, accent);
        }
    });
}
