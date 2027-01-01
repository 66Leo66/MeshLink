use crate::controller::UiCommand;
use crate::i18n::Strings;
use crate::state::{AppState, format_latency, format_loss, parse_test_address};
use crate::ui::charts;
use cpui::{IconName, Sizing, TableColumn, Ui};
use meshlink_core::{SpeedtestDirection, SpeedtestProtocol, SpeedtestSample, SpeedtestSummary};
use std::net::Ipv4Addr;

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();

    if state.speedtest.history_open {
        render_history(ui, state, s);
        return;
    }

    if state.speedtest.chart_open && !state.speedtest.samples.is_empty() {
        ui.row().w_fill().gap(10).items_center().children(|ui| {
            if ui
                .button(s.tr("返回", "Back"))
                .ghost()
                .small()
                .icon(IconName::ArrowLeft)
                .clicked()
                || super::dialogs::back_pressed(ui)
            {
                state.speedtest.chart_open = false;
            }
            ui.title(s.chart_throughput_title);
        });
        charts::render_throughput_area(ui, &state.speedtest.samples);
        return;
    }
    let locked = state.speedtest.running;

    let peers: Vec<(String, String, Ipv4Addr)> = state
        .snapshot
        .nodes
        .iter()
        .filter_map(|n| {
            if !state.rpc_peer(n) {
                return None;
            }
            let ip = n.virtual_ip?;
            Some((ip.to_string(), n.display_name().to_string(), ip))
        })
        .collect();
    let has_rpc_peers = !peers.is_empty();
    let peer_mode_running = locked && !state.speedtest.use_manual;
    if !locked && !has_rpc_peers {
        state.speedtest.use_manual = true;
    }

    ui.row().w_fill().items_center().gap(12).children(|ui| {
        ui.title(s.nav_speedtest);
        ui.spacer();
        if ui
            .button(s.tr("历史记录", "History"))
            .ghost()
            .small()
            .icon(IconName::History)
            .clicked()
        {
            state.speedtest.history_open = true;
        }
        if has_rpc_peers || peer_mode_running {
            ui.row().disabled(locked).children(|ui| {
                let _ = ui
                    .segmented(&mut state.speedtest.use_manual)
                    .children(|seg| {
                        seg.item(false, s.tr("完整测速", "Full test"));
                        seg.item(true, s.tr("手动地址", "Manual address"));
                    });
            });
        }
    });

    let use_manual = state.speedtest.use_manual;
    let ready = state.ready();
    let peer_options: Vec<(String, String)> = peers
        .iter()
        .map(|(ip, label, _)| (ip.clone(), format!("{label} ({ip})")))
        .collect();

    if !use_manual
        && !locked
        && state.speedtest.target_peer_ip.is_empty()
        && let Some((first_ip, _, _)) = peers.first()
    {
        state.speedtest.target_peer_ip = first_ip.clone();
    }

    let selected_peer = peers
        .iter()
        .find(|(ip, _, _)| ip == &state.speedtest.target_peer_ip)
        .map(|(_, label, ip)| (label.clone(), *ip));
    let stale_peer = !state.speedtest.target_peer_ip.is_empty() && selected_peer.is_none();

    let manual_input = state.speedtest.manual_addr.trim().to_string();
    let manual_addr = if use_manual && !manual_input.is_empty() {
        parse_test_address(&manual_input)
    } else {
        None
    };
    let manual_invalid = use_manual && !manual_input.is_empty() && manual_addr.is_none();

    ui.column().w_fill().gap(12).children(|ui| {
        ui.column()
            .w_fill()
            .gap(12)
            .disabled(locked)
            .children(|ui| {
                if use_manual {
                    let field = ui.field(s.speedtest_server_label);
                    let field = if manual_invalid {
                        field.error(s.tr(
                            "地址格式无效，请输入 host:port，例如 127.0.0.1:5201",
                            "Invalid address. Enter host:port, e.g. 127.0.0.1:5201",
                        ))
                    } else {
                        field
                    };
                    field.children(|ui| {
                        ui.text_input(&mut state.speedtest.manual_addr)
                            .placeholder("127.0.0.1:5201")
                            .mono()
                            .response()
                    });
                } else {
                    let placeholder = if peers.is_empty() {
                        s.speedtest_no_peers
                    } else {
                        s.tr("选择在线好友", "Select an online peer")
                    };
                    ui.field(s.speedtest_target_peer).children(|ui| {
                        ui.select(&mut state.speedtest.target_peer_ip, &peer_options)
                            .placeholder(placeholder)
                            .response()
                    });
                }

                ui.row().w_fill().gap(20).items_start().children(|ui| {
                    ui.column().gap(6).children(|ui| {
                        ui.text(s.speedtest_direction).font_medium();
                        let _ = ui
                            .segmented(&mut state.speedtest.direction)
                            .aria_label(s.speedtest_direction)
                            .children(|seg| {
                                seg.item(SpeedtestDirection::Upload, s.dir_upload);
                                seg.item(SpeedtestDirection::Download, s.dir_download);
                                seg.item(SpeedtestDirection::Bidir, s.dir_bidir);
                            });
                    });
                    ui.column().gap(6).children(|ui| {
                        ui.text(s.speedtest_protocol).font_medium();
                        let _ = ui
                            .segmented(&mut state.speedtest.protocol)
                            .aria_label(s.speedtest_protocol)
                            .children(|seg| {
                                seg.item(SpeedtestProtocol::Tcp, "TCP");
                                seg.item(SpeedtestProtocol::Udp, "UDP");
                            });
                    });
                    if state.speedtest.protocol == SpeedtestProtocol::Udp {
                        ui.field(s.speedtest_target_mbps).children(|ui| {
                            ui.number_input(&mut state.speedtest.udp_mbps, 1..=1000)
                                .w(110)
                                .response()
                        });
                    }
                });

                let summary = if s.is_zh {
                    format!(
                        "{} 秒，{} 并发流",
                        state.speedtest.duration_secs, state.speedtest.parallel_streams
                    )
                } else {
                    format!(
                        "{} s, {} stream{}",
                        state.speedtest.duration_secs,
                        state.speedtest.parallel_streams,
                        if state.speedtest.parallel_streams == 1 {
                            ""
                        } else {
                            "s"
                        }
                    )
                };
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    let chevron = if state.speedtest.advanced {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    };
                    if ui
                        .button(s.tr("高级选项", "Advanced"))
                        .ghost()
                        .small()
                        .icon(chevron)
                        .clicked()
                    {
                        state.speedtest.advanced = !state.speedtest.advanced;
                    }
                    if !state.speedtest.advanced {
                        ui.text(summary).text_sm().muted();
                    }
                });

                if state.speedtest.advanced {
                    ui.row().w_fill().gap(16).items_start().children(|ui| {
                        ui.field(s.speedtest_duration).children(|ui| {
                            ui.number_input(&mut state.speedtest.duration_secs, 1..=60)
                                .w(120)
                                .response()
                        });
                        ui.field(s.speedtest_streams).children(|ui| {
                            ui.number_input(&mut state.speedtest.parallel_streams, 1..=8)
                                .w(120)
                                .response()
                        });
                    });
                }
            });

        let hint = if use_manual {
            String::new()
        } else if let Some((name, _)) = &selected_peer {
            if s.is_zh {
                format!("{name} 同意后才会开始测速。")
            } else {
                format!("{name} must accept before the test starts.")
            }
        } else if stale_peer && !peers.is_empty() {
            s.tr(
                "所选好友已离线，请重新选择。",
                "Selected peer is offline. Choose another.",
            )
            .to_string()
        } else {
            String::new()
        };

        let can_run = !locked
            && state.quick_in_flight.is_none()
            && if use_manual {
                manual_addr.is_some()
            } else {
                ready && selected_peer.is_some()
            };

        ui.row().w_fill().items_center().gap(12).children(|ui| {
            if hint.is_empty() {
                ui.spacer();
            } else {
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(hint).text_sm().muted().w_fill().truncate();
                    if selected_peer.is_some() {
                        ui.text(s.tr(
                            "压缩可能使结果偏高。测带宽前，建议双方关闭发送压缩并重连。",
                            "Compression can inflate results. Turn it off on both PCs and reconnect.",
                        ))
                        .text_sm()
                        .muted();
                    }
                });
            }
            let label = if use_manual {
                s.btn_start_speedtest
            } else {
                s.tr("请求完整测速", "Request full test")
            };
            if ui
                .button(label)
                .primary()
                .icon(IconName::Zap)
                .loading(locked)
                .disabled(!can_run)
                .clicked()
            {
                let udp_bitrate_bps = (state.speedtest.protocol == SpeedtestProtocol::Udp)
                    .then_some(u64::from(state.speedtest.udp_mbps) * 1_000_000);
                let protocol = state.speedtest.protocol;
                let direction = state.speedtest.direction;
                let duration_secs = u64::from(state.speedtest.duration_secs);
                let parallel_streams = state.speedtest.parallel_streams;
                if use_manual {
                    if manual_addr.is_some() {
                        cmds.push(UiCommand::StartSpeedtest {
                            target_label: manual_input.clone(),
                            target_ip: None,
                            manual_addr: Some(manual_input.clone()),
                            protocol,
                            direction,
                            duration_secs,
                            parallel_streams,
                            udp_bitrate_bps,
                        });
                    }
                } else if let Some((peer_label, peer_ip)) = &selected_peer {
                    cmds.push(UiCommand::StartSpeedtest {
                        target_label: peer_label.clone(),
                        target_ip: Some(*peer_ip),
                        manual_addr: None,
                        protocol,
                        direction,
                        duration_secs,
                        parallel_streams,
                        udp_bitrate_bps,
                    });
                }
            }
        });
    });

    if locked {
        render_progress(
            ui,
            s,
            &state.speedtest.status_text,
            &state.speedtest.samples,
        );
    } else if let Some(err) = &state.speedtest.error {
        ui.alert(err).danger();
    } else if let Some(res) = &state.speedtest.latest_result {
        render_result(
            ui,
            s,
            res,
            &state.speedtest.samples,
            &mut state.speedtest.chart_open,
        );
    }
}

fn render_progress(ui: &mut Ui<'_>, s: &Strings, status_text: &str, samples: &[SpeedtestSample]) {
    let s_status = status_text.trim();
    ui.column().w_fill().gap(12).children(|ui| {
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.spinner();
            let text = if s_status.is_empty() { "…" } else { s_status };
            ui.text(text).font_medium().truncate();
        });
        render_chart(ui, s, samples);
    });
}

fn render_result(
    ui: &mut Ui<'_>,
    s: &Strings,
    res: &SpeedtestSummary,
    samples: &[SpeedtestSample],
    chart_open: &mut bool,
) {
    let target = if res.target_label.trim().is_empty() {
        res.target_addr.as_str()
    } else {
        res.target_label.as_str()
    };
    let detail = if s.is_zh {
        format!(
            "{} {}，{} 秒，{} 并发流",
            res.protocol.label(),
            s.direction_label(res.direction),
            res.duration_secs,
            res.parallel_streams
        )
    } else {
        format!(
            "{} {}, {} s, {} stream{}",
            res.protocol.label(),
            s.direction_label(res.direction),
            res.duration_secs,
            res.parallel_streams,
            if res.parallel_streams == 1 { "" } else { "s" }
        )
    };

    ui.column().w_fill().gap(12).children(|ui| {
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(s.tr("最近结果", "Last result")).font_semibold();
            ui.text(target).font_medium().truncate().tooltip(target);
            ui.spacer();
            ui.text(detail).text_sm().muted().truncate();
        });
        ui.row().w_fill().gap(12).children(|ui| {
            stat(ui, s.stat_send, format!("{:.1} Mbps", res.send_mbps));
            stat(ui, s.stat_receive, format!("{:.1} Mbps", res.recv_mbps));
            stat(
                ui,
                s.stat_jitter,
                res.jitter_ms
                    .map(|v| format!("{v:.1} ms"))
                    .unwrap_or_else(|| "—".to_string()),
            );
            stat(ui, s.stat_loss, format_loss(res.packet_loss_pct));
        });
        if !samples.is_empty() {
            if ui.window_size().1 < 680.0 || ui.available_width() <= 680.0 {
                if ui
                    .button(s.tr("查看吞吐曲线", "View throughput chart"))
                    .ghost()
                    .small()
                    .clicked()
                {
                    *chart_open = true;
                }
            } else {
                render_chart(ui, s, samples);
            }
        }
    });
}

fn stat(ui: &mut Ui<'_>, label: &str, value: String) {
    ui.column().w_fill().gap(2).children(|ui| {
        ui.text(label).text_sm().muted();
        ui.text(value)
            .text_size(18)
            .font_semibold()
            .tabular_nums(true);
    });
}

fn render_chart(ui: &mut Ui<'_>, s: &Strings, samples: &[SpeedtestSample]) {
    if samples.is_empty() || ui.window_size().1 < 680.0 || ui.available_width() <= 680.0 {
        return;
    }
    ui.card().w_fill().p(12).gap(8).children(|ui| {
        ui.text(s.chart_throughput_title)
            .text_sm()
            .font_weight(cpui::FontWeight::BOLD);
        charts::render_throughput_area(ui, samples);
    });
}

fn render_history(ui: &mut Ui<'_>, state: &mut AppState, s: &Strings) {
    ui.row().w_fill().items_center().gap(10).children(|ui| {
        if ui
            .button(s.tr("返回", "Back"))
            .ghost()
            .icon(IconName::ChevronLeft)
            .clicked()
            || super::dialogs::back_pressed(ui)
        {
            state.speedtest.history_open = false;
        }
        ui.title(s.tr("测速历史", "Speed test history"));
    });

    let columns = [
        TableColumn::new(s.col_target).w_fill(),
        TableColumn::new(s.col_mode).w(Sizing::Fixed(125.0)),
        TableColumn::new(s.stat_send).w(Sizing::Fixed(105.0)),
        TableColumn::new(s.stat_receive).w(Sizing::Fixed(105.0)),
        TableColumn::new(s.col_jitter_loss).w(Sizing::Fixed(130.0)),
    ];
    ui.card().w_fill().h_fill().p(0).children(|ui| {
        ui.table(&columns, state.config.speedtest_history.len())
            .striped()
            .h_fill()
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
