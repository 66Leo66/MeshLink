use crate::controller::UiCommand;
use crate::state::{AppState, NodesTab, Page, format_bytes, format_latency, format_loss};
use crate::theme::{latency_color, route_color};
use crate::ui::rgb;
use cpui::{IconName, Sizing, TableColumn, Ui};
use meshlink_core::{NodeInfo, RoutePath};

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.column().gap(2).children(|ui| {
            ui.title("Nodes");
            ui.text("Inspect peers, servers, hop-by-hop routes, and relay controls.")
                .muted();
        });
        ui.spacer();
        ui.segmented(&mut state.nodes_tab).children(|seg| {
            seg.item(NodesTab::Peers, "Peers")
                .badge(state.snapshot.nodes.len());
            seg.item(NodesTab::Servers, "Servers")
                .badge(state.snapshot.servers.len());
        });
    });

    match state.nodes_tab {
        NodesTab::Peers => render_peers(ui, state, cmds),
        NodesTab::Servers => render_servers(ui, state),
    }
}

fn render_peers(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    ui.row().w_fill().gap(10).children(|ui| {
        ui.text_input(&mut state.node_filter)
            .placeholder("Filter peers by name, IP, or ID…");
    });

    let rows: Vec<NodeInfo> = state.filtered_nodes().into_iter().cloned().collect();
    let mut selected_idx = state
        .selected_node_id
        .as_deref()
        .and_then(|id| rows.iter().position(|n| n.id == id));

    let columns = [
        TableColumn::new("Node").w(Sizing::Fixed(160.0)),
        TableColumn::new("Virtual IP").w(Sizing::Fixed(125.0)),
        TableColumn::new("Route").w_fill(),
        TableColumn::new("Latency").w(Sizing::Fixed(82.0)),
        TableColumn::new("Loss").w(Sizing::Fixed(68.0)),
        TableColumn::new("TX / RX").w(Sizing::Fixed(145.0)),
    ];

    ui.card().w_fill().p(0).children(|ui| {
        ui.table(&columns, rows.len())
            .striped()
            .h(280)
            .empty("Connect to a network to see peers here.")
            .selected(&mut selected_idx)
            .show(|row, i| {
                let node = &rows[i];
                row.cell(|ui| {
                    ui.row().gap(6).items_center().children(|ui| {
                        ui.text(node.display_name()).font_weight(cpui::FontWeight::BOLD).truncate();
                        if node.is_self {
                            ui.badge("You").primary();
                        }
                        if node.disallowed_as_relay {
                            ui.badge("No Relay").warning();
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
                    ui.text(node.route.short_label())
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
        render_node_detail(ui, state, &node, cmds);
    }
}

fn render_node_detail(
    ui: &mut Ui<'_>,
    state: &mut AppState,
    node: &NodeInfo,
    cmds: &mut Vec<UiCommand>,
) {
    ui.card().w_fill().p(20).gap(16).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.column().gap(2).children(|ui| {
                ui.row().gap(8).items_center().children(|ui| {
                    ui.heading(node.display_name());
                    if node.is_self {
                        ui.badge("This Device").primary();
                    }
                    if let Some(ver) = &node.meshlink_version {
                        ui.badge(format!("MeshLink v{ver}")).success();
                    }
                });
                ui.text(format!(
                    "ID: {}  ·  NAT: {}  ·  Engine: {}",
                    node.id, node.nat_type, node.engine_version
                ))
                .text_sm()
                .muted();
            });
            ui.spacer();
            if let Some(ip) = node.virtual_ip {
                ui.copy_button(ip).small();
            }
        });

        ui.separator();

        // Forward route hop-by-hop visualization
        ui.column().gap(8).children(|ui| {
            ui.text("Forward Route (You → Peer)").text_sm().font_weight(cpui::FontWeight::BOLD);
            render_hop_chain(ui, "You", node.display_name(), &node.route);
        });

        // Reverse route synced via MeshLink RPC
        ui.column().gap(8).children(|ui| {
            ui.text("Reverse Route (Peer → You, via RPC)")
                .text_sm()
                .font_weight(cpui::FontWeight::BOLD);
            if let Some(rev) = &node.reverse_route {
                render_hop_chain(ui, node.display_name(), "You", rev);
            } else {
                ui.text("Not yet reported by peer RPC.")
                    .text_sm()
                    .muted();
            }
        });

        if !node.is_self {
            ui.separator();

            let mut disallowed = node.disallowed_as_relay;
            if ui
                .switch(&mut disallowed, "Disallow this peer as relay")
                .label_left()
                .w_fill()
                .changed()
            {
                cmds.push(UiCommand::SetPeerRelayDisallowed {
                    peer_key: node.id.clone(),
                    disallowed,
                });
            }
            ui.text(
                "Blocks transit traffic from routing through this peer while keeping direct P2P communication open.",
            )
            .text_sm()
            .muted();

            ui.row().gap(10).children(|ui| {
                if let Some(ip) = node.virtual_ip {
                    let pinging = state.ping_in_flight.as_deref() == Some(node.id.as_str());
                    if ui
                        .button("Ping / Jitter Probe")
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
                        .button("Run Speed Test (iperf3)")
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

fn render_hop_chain(ui: &mut Ui<'_>, from: &str, to: &str, route: &RoutePath) {
    ui.flow().gap(8).items_center().children(|ui| {
        ui.badge(from).primary();
        match route {
            RoutePath::Direct => {
                ui.icon(IconName::ArrowRight).size(14);
                ui.badge("Direct P2P").success();
                ui.icon(IconName::ArrowRight).size(14);
            }
            RoutePath::Relayed { hops } => {
                for hop in hops {
                    ui.icon(IconName::ArrowRight).size(14);
                    ui.badge(format!("Relay: {}", hop.label)).warning();
                }
                ui.icon(IconName::ArrowRight).size(14);
            }
            RoutePath::ServerRelayed { server } => {
                ui.icon(IconName::ArrowRight).size(14);
                ui.badge(format!("Server: {server}")).tone(cpui::Tone::Accent);
                ui.icon(IconName::ArrowRight).size(14);
            }
            RoutePath::Unknown => {
                ui.icon(IconName::ArrowRight).size(14);
                ui.badge("Unknown");
                ui.icon(IconName::ArrowRight).size(14);
            }
        }
        ui.badge(to).primary();
    });
}

fn render_servers(ui: &mut Ui<'_>, state: &AppState) {
    let columns = [
        TableColumn::new("Server / Relay").w_fill(),
        TableColumn::new("Status").w(Sizing::Fixed(110.0)),
        TableColumn::new("Latency").w(Sizing::Fixed(90.0)),
        TableColumn::new("Version").w(Sizing::Fixed(95.0)),
    ];

    ui.card().w_fill().p(0).children(|ui| {
        ui.table(&columns, state.snapshot.servers.len())
            .striped()
            .h(320)
            .empty("No servers configured for this profile.")
            .show(|row, i| {
                let s = &state.snapshot.servers[i];
                row.text(&s.address).mono();
                row.cell(|ui| {
                    if s.connected {
                        ui.badge("Connected").success();
                    } else {
                        ui.badge("Idle");
                    }
                });
                row.cell(|ui| {
                    ui.text(format_latency(s.latency_ms))
                        .text_color(rgb(latency_color(s.latency_ms)));
                });
                row.text(&s.version).muted();
            });
    });
}
