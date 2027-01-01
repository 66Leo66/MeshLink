use crate::controller::UiCommand;
use crate::i18n::Strings;
use crate::state::{AppState, NodesTab, Page, format_bytes, format_latency, format_loss};
use crate::theme::{latency_color, route_color};
use crate::ui::{charts, rgb};
use cpui::{IconName, Sizing, TableColumn, Ui};
use meshlink_core::{NodeInfo, RoutePath};

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    ui.row().w_fill().items_center().children(|ui| {
        ui.column().gap(2).children(|ui| {
            ui.title(s.nav_nodes);
            ui.text(s.nodes_subtitle).muted();
        });
        ui.spacer();
        ui.segmented(&mut state.nodes_tab).children(|seg| {
            seg.item(NodesTab::Peers, s.tab_peers)
                .badge(state.snapshot.nodes.len());
            seg.item(NodesTab::Servers, s.tab_servers)
                .badge(state.snapshot.servers.len());
        });
    });

    match state.nodes_tab {
        NodesTab::Peers => render_peers(ui, state, s, cmds),
        NodesTab::Servers => render_servers(ui, state, s),
    }
}

fn render_peers(ui: &mut Ui<'_>, state: &mut AppState, s: &Strings, cmds: &mut Vec<UiCommand>) {
    ui.row().w_fill().gap(10).children(|ui| {
        ui.text_input(&mut state.node_filter)
            .placeholder(s.filter_peers_placeholder);
    });

    let rows: Vec<NodeInfo> = state.filtered_nodes().into_iter().cloned().collect();
    let mut selected_idx = state
        .selected_node_id
        .as_deref()
        .and_then(|id| rows.iter().position(|n| n.id == id));

    let columns = [
        TableColumn::new(s.col_node).w(Sizing::Fixed(160.0)),
        TableColumn::new(s.col_virtual_ip).w(Sizing::Fixed(125.0)),
        TableColumn::new(s.col_route).w_fill(),
        TableColumn::new(s.col_latency).w(Sizing::Fixed(82.0)),
        TableColumn::new(s.col_loss).w(Sizing::Fixed(68.0)),
        TableColumn::new(s.col_tx_rx).w(Sizing::Fixed(145.0)),
    ];

    ui.card().w_fill().p(0).children(|ui| {
        ui.table(&columns, rows.len())
            .striped()
            .h(260)
            .empty(s.empty_peers)
            .selected(&mut selected_idx)
            .show(|row, i| {
                let node = &rows[i];
                row.cell(|ui| {
                    ui.row().gap(6).items_center().children(|ui| {
                        ui.text(node.display_name())
                            .font_weight(cpui::FontWeight::BOLD)
                            .truncate();
                        if node.is_self {
                            ui.badge(s.badge_you).primary();
                        }
                        if node.disallowed_as_relay {
                            ui.badge(s.badge_no_relay).warning();
                        }
                    });
                });
                row.text(
                    node.virtual_ip
                        .map(|ip| ip.to_string())
                        .unwrap_or_else(|| "—".to_string()),
                )
                .mono();
                row.cell(|ui| {
                    let color = route_color(&node.route);
                    ui.text(s.route_short_label(&node.route))
                        .text_sm()
                        .text_color(rgb(color))
                        .truncate();
                });
                row.cell(|ui| {
                    ui.text(format_latency(node.latency_ms))
                        .text_color(rgb(latency_color(node.latency_ms)));
                });
                row.text(format_loss(node.packet_loss_pct));
                row.text(format!(
                    "{} / {}",
                    format_bytes(node.traffic.tx_bytes),
                    format_bytes(node.traffic.rx_bytes)
                ))
                .text_sm()
                .muted();
            });
    });

    state.selected_node_id = selected_idx.and_then(|i| rows.get(i).map(|n| n.id.clone()));

    if let Some(node) = state.selected_node().cloned() {
        render_node_detail(ui, state, &node, s, cmds);
    }
}

fn render_node_detail(
    ui: &mut Ui<'_>,
    state: &mut AppState,
    node: &NodeInfo,
    s: &Strings,
    cmds: &mut Vec<UiCommand>,
) {
    ui.card().w_fill().p(20).gap(16).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.column().gap(2).children(|ui| {
                ui.row().gap(8).items_center().children(|ui| {
                    ui.heading(node.display_name());
                    if node.is_self {
                        ui.badge(s.badge_this_device).primary();
                    }
                    if let Some(ver) = &node.meshlink_version {
                        ui.badge(format!("MeshLink v{ver}")).success();
                    }
                });
                ui.text(s.node_meta_line(&node.id, &node.nat_type, &node.engine_version))
                    .text_sm()
                    .muted();
            });
            ui.spacer();
            if let Some(ip) = node.virtual_ip {
                ui.copy_button(ip).small();
            }
        });

        // Compact per-peer live graphs for non-self peers.
        if !node.is_self
            && let Some(hist) = state.peer_history.get(&node.id)
            && !hist.is_empty()
        {
            ui.row().w_fill().gap(12).children(|ui| {
                charts::render_traffic_card(ui, s.chart_traffic, hist, true, s);
                charts::render_quality_card(ui, s.chart_ping_loss, hist, true, s);
            });
        }

        ui.separator();

        // Forward route hop-by-hop visualization
        ui.column().gap(8).children(|ui| {
            ui.text(s.detail_forward_route)
                .text_sm()
                .font_weight(cpui::FontWeight::BOLD);
            render_hop_chain(ui, s.detail_you_node, node.display_name(), &node.route, s);
        });

        // Reverse route synced via MeshLink RPC
        ui.column().gap(8).children(|ui| {
            ui.text(s.detail_reverse_route)
                .text_sm()
                .font_weight(cpui::FontWeight::BOLD);
            if let Some(rev) = &node.reverse_route {
                render_hop_chain(ui, node.display_name(), s.detail_you_node, rev, s);
            } else {
                ui.text(s.detail_no_reverse_route).text_sm().muted();
            }
        });

        if !node.is_self {
            ui.separator();

            let mut disallowed = node.disallowed_as_relay;
            if ui
                .switch(&mut disallowed, s.detail_disallow_relay)
                .label_left()
                .w_fill()
                .changed()
            {
                cmds.push(UiCommand::SetPeerRelayDisallowed {
                    peer_key: node.id.clone(),
                    disallowed,
                });
            }
            ui.text(s.detail_disallow_relay_desc).text_sm().muted();

            ui.row().gap(10).children(|ui| {
                if let Some(ip) = node.virtual_ip {
                    let pinging = state.ping_in_flight.as_deref() == Some(node.id.as_str());
                    if ui
                        .button(s.btn_ping_probe)
                        .outline()
                        .icon(IconName::Wifi)
                        .loading(pinging)
                        .disabled(pinging)
                        .clicked()
                    {
                        cmds.push(UiCommand::PingPeer {
                            peer_ip: ip,
                            peer_id: node.id.clone(),
                        });
                    }
                    if ui
                        .button(s.btn_run_speedtest)
                        .primary()
                        .icon(IconName::Zap)
                        .clicked()
                    {
                        state.speedtest.use_manual = false;
                        state.speedtest.target_peer_ip = ip.to_string();
                        state.page = Page::SpeedTest;
                    }
                }
            });
        }
    });
}

fn render_hop_chain(ui: &mut Ui<'_>, from: &str, to: &str, route: &RoutePath, s: &Strings) {
    ui.flow().gap(8).items_center().children(|ui| {
        ui.badge(from).primary();
        match route {
            RoutePath::Direct => {
                ui.icon(IconName::ArrowRight).size(14);
                ui.badge(s.route_direct).success();
                ui.icon(IconName::ArrowRight).size(14);
            }
            RoutePath::Relayed { hops } => {
                for hop in hops {
                    ui.icon(IconName::ArrowRight).size(14);
                    ui.badge(format!("{} {}", s.route_relay_prefix, hop.label))
                        .warning();
                }
                ui.icon(IconName::ArrowRight).size(14);
            }
            RoutePath::ServerRelayed { server } => {
                ui.icon(IconName::ArrowRight).size(14);
                ui.badge(format!("{} {server}", s.route_server_prefix))
                    .tone(cpui::Tone::Accent);
                ui.icon(IconName::ArrowRight).size(14);
            }
            RoutePath::Unknown => {
                ui.icon(IconName::ArrowRight).size(14);
                ui.badge(s.route_unknown);
                ui.icon(IconName::ArrowRight).size(14);
            }
        }
        ui.badge(to).primary();
    });
}

fn render_servers(ui: &mut Ui<'_>, state: &AppState, s: &Strings) {
    let columns = [
        TableColumn::new(s.col_server_relay).w_fill(),
        TableColumn::new(s.col_status).w(Sizing::Fixed(110.0)),
        TableColumn::new(s.col_latency).w(Sizing::Fixed(90.0)),
        TableColumn::new(s.col_version).w(Sizing::Fixed(95.0)),
    ];

    ui.card().w_fill().p(0).children(|ui| {
        ui.table(&columns, state.snapshot.servers.len())
            .striped()
            .h(320)
            .empty(s.empty_servers)
            .show(|row, i| {
                let srv = &state.snapshot.servers[i];
                row.text(&srv.address).mono();
                row.cell(|ui| {
                    if srv.connected {
                        ui.badge(s.status_connected).success();
                    } else {
                        ui.badge(s.badge_idle);
                    }
                });
                row.cell(|ui| {
                    ui.text(format_latency(srv.latency_ms))
                        .text_color(rgb(latency_color(srv.latency_ms)));
                });
                row.text(&srv.version).muted();
            });
    });
}
