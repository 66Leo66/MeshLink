use crate::controller::UiCommand;
use crate::i18n::Strings;
use crate::state::{AppState, NodesTab, Page, format_bytes, format_latency, format_loss};
use crate::ui::{charts, profiles};
use cpui::{Align, Color, CursorIcon, IconName, Key, Response, Shortcut, Theme, Ui};
use meshlink_core::{NodeInfo, RoutePath};

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    if state.ready()
        && state.nodes_tab == NodesTab::Peers
        && let Some(node) = state.selected_node().cloned()
    {
        detail(ui, state, &node, s, cmds);
        return;
    }
    state.selected_node_id = None;
    ui.row().w_fill().items_center().children(|ui| {
        ui.title(s.nav_nodes);
        if state.ready() {
            ui.spacer();
            ui.segmented(&mut state.nodes_tab).children(|seg| {
                seg.item(NodesTab::Peers, s.tab_peers);
                seg.item(NodesTab::Servers, s.tab_servers);
            });
        }
    });
    if !state.ready() {
        ui.column()
            .fill()
            .items_center()
            .justify_center()
            .gap(12)
            .children(|ui| {
                if state.connection.is_busy() || state.connection.is_connected() {
                    ui.spinner();
                    ui.text(state.connection_label());
                } else {
                    ui.text(s.empty_peers).muted();
                    if ui
                        .button(s.tr("前往首页", "Go to Home"))
                        .outline()
                        .clicked()
                    {
                        state.navigate(Page::Home);
                    }
                }
            });
        return;
    }
    match state.nodes_tab {
        NodesTab::Servers => servers(ui, state, s),
        NodesTab::Peers => peers(ui, state, s),
    }
}

fn peers(ui: &mut Ui<'_>, state: &mut AppState, s: &Strings) {
    if !state.snapshot.nodes.iter().any(|n| !n.is_self) {
        ui.column()
            .fill()
            .items_center()
            .justify_center()
            .gap(12)
            .children(|ui| {
                if state.last_metrics_at.is_none() {
                    ui.text(s.tr("正在查找好友…", "Looking for peers…")).muted();
                } else {
                    ui.text(s.tr("暂时没有其他好友在线", "No other peers online yet"))
                        .muted();
                    if let Some(profile) = state.current_profile() {
                        profiles::copy_invite(ui, profile, s);
                    }
                }
            });
        return;
    }
    let search = ui
        .text_input(&mut state.node_filter)
        .icon(IconName::Search)
        .placeholder(s.filter_peers_placeholder)
        .aria_label(s.filter_peers_placeholder)
        .clearable()
        .suffix("Ctrl+F")
        .response();
    if ui.shortcut_pressed(Shortcut::command('f')) {
        ui.focus(&search);
    }
    if ui.key_pressed_on(&search, Key::Escape) {
        state.node_filter.clear();
    }
    let rows = state.filtered_nodes();
    if rows.is_empty() {
        ui.empty(s.tr("没有匹配的好友", "No matching peers"))
            .children(|ui| {
                if ui
                    .button(s.tr("清除搜索", "Clear search"))
                    .outline()
                    .clicked()
                {
                    state.node_filter.clear();
                }
            });
        return;
    }
    let mut selected = None;
    let mut focus = ui.key_pressed_on(&search, Key::Down).then_some(0);
    if search.submitted() {
        selected = Some(rows[0].id.clone());
    }
    ui.scroll().fill().gap(4).children(|ui| {
        let mut controls = Vec::with_capacity(rows.len());
        for (i, node) in rows.iter().enumerate() {
            let (open, control) = peer_row(ui, node, s);
            if open {
                selected = Some(node.id.clone());
            }
            if ui.key_pressed_on(&control, Key::Down) {
                focus = Some((i + 1).min(rows.len() - 1));
            }
            if ui.key_pressed_on(&control, Key::Up) {
                if i == 0 {
                    ui.focus(&search);
                } else {
                    focus = Some(i - 1);
                }
            }
            controls.push(control);
        }
        if let Some(i) = focus {
            ui.focus(&controls[i]);
            ui.scroll_into_view(&controls[i]);
        }
    });
    state.selected_node_id = selected;
}

fn servers(ui: &mut Ui<'_>, state: &AppState, s: &Strings) {
    if state.snapshot.servers.is_empty() {
        ui.empty(s.tr("暂无服务器数据", "No server information available"))
            .icon(IconName::Server);
        return;
    }
    let t = ui.theme();
    ui.scroll().fill().gap(0).children(|ui| {
        for server in &state.snapshot.servers {
            ui.row()
                .w_fill()
                .h(62)
                .gap(12)
                .border_b(1, t.border)
                .items_center()
                .children(|ui| {
                    ui.column().w_fill().gap(3).children(|ui| {
                        if server.name != server.address && !server.name.is_empty() {
                            ui.text(&server.name).w_fill().font_medium().truncate();
                        }
                        ui.text(&server.address)
                            .mono()
                            .text_sm()
                            .muted()
                            .w_fill()
                            .truncate_middle()
                            .tooltip(&server.address);
                    });
                    if server.connected {
                        ui.text(s.status_connected).text_sm().text_color(t.success);
                        metrics(ui, server.latency_ms, server.packet_loss_pct, s);
                    } else {
                        ui.text(s.status_disconnected).muted();
                    }
                    if !server.version.is_empty() {
                        ui.text(&server.version).text_sm().muted().w(64).truncate();
                    }
                });
        }
    });
}

fn metric_color(t: Theme, high: bool, elevated: bool) -> Color {
    if high {
        t.danger
    } else if elevated {
        t.warning
    } else {
        t.foreground
    }
}

fn metrics(ui: &mut Ui<'_>, latency: Option<f64>, loss: Option<f64>, s: &Strings) {
    let t = ui.theme();
    let latency_color = metric_color(
        t,
        latency.is_some_and(|v| v > 90.),
        latency.is_some_and(|v| v > 40.),
    );
    ui.text(format_latency(latency))
        .w(68)
        .tabular_nums(true)
        .text_align(Align::End)
        .text_color(latency_color);
    let pct = loss.unwrap_or_default();
    let text = if pct > 0. {
        format!("{} {}", s.chart_loss_label, format_loss(loss))
    } else {
        String::new()
    };
    ui.text(text)
        .text_sm()
        .w(84)
        .text_align(Align::End)
        .tabular_nums(true)
        .text_color(metric_color(t, pct >= 3., pct >= 0.5));
}

pub(super) fn peer_row(ui: &mut Ui<'_>, node: &NodeInfo, s: &Strings) -> (bool, Response) {
    let t = ui.theme();
    ui.key(&node.id, |ui| {
        let ((detail, copied), row) = ui
            .row()
            .w_fill()
            .px(10)
            .h(50)
            .gap(8)
            .items_center()
            .bg(t.surface)
            .rounded(7)
            .hover(|style| style.bg(t.muted))
            .children_with_response(|ui| {
                ui.text(node.display_name())
                    .font_medium()
                    .w_fill()
                    .truncate()
                    .tooltip(node.display_name());
                let copied = ui.row().w(164).gap(2).items_center().children(|ui| {
                    if let Some(ip) = node.virtual_ip {
                        ui.text(ip).mono().text_size(13);
                        ui.copy_button(ip)
                            .small()
                            .aria_label(format!("{} IP", node.display_name()))
                            .clicked()
                    } else {
                        false
                    }
                });
                if node.is_online {
                    let route = s.route_short_label(&node.route);
                    ui.text(&route)
                        .text_size(13)
                        .muted()
                        .w_fill()
                        .truncate()
                        .tooltip(&route);
                    metrics(ui, node.latency_ms, node.packet_loss_pct, s);
                } else {
                    ui.text(s.tr("离线", "Offline")).muted().w_fill();
                }
                let action = ui
                    .button(node.display_name())
                    .icon(IconName::ChevronRight)
                    .small()
                    .ghost()
                    .icon_only()
                    .tooltip(node.display_name())
                    .response();
                (action, copied)
            });
        if row.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        if ui.key_pressed_on(&detail, Key::Copy)
            && let Some(ip) = node.virtual_ip
        {
            ui.copy_text(ip);
        }
        ((row.clicked() && !copied) || detail.clicked(), detail)
    })
}

fn detail(
    ui: &mut Ui<'_>,
    state: &mut AppState,
    node: &NodeInfo,
    s: &Strings,
    cmds: &mut Vec<UiCommand>,
) {
    let t = ui.theme();
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        if ui
            .button(s.tr("返回", "Back"))
            .ghost()
            .icon(IconName::ArrowLeft)
            .clicked()
            || super::dialogs::back_pressed(ui)
        {
            if state.peer_from_home {
                state.navigate(Page::Home);
            } else {
                state.selected_node_id = None;
            }
        }
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text(node.display_name())
                .text_size(19)
                .font_semibold()
                .w_fill()
                .truncate()
                .tooltip(node.display_name());
            if let Some(ip) = node.virtual_ip {
                ui.row().gap(4).items_center().children(|ui| {
                    ui.text(ip).mono().text_size(13);
                    ui.copy_button(ip).small();
                });
            }
        });
        if node.is_online {
            let pinging = state.ping_in_flight.as_deref() == Some(&node.id);
            if let Some(ip) = node.virtual_ip {
                if ui
                    .button(s.btn_ping_probe)
                    .outline()
                    .icon(IconName::Wifi)
                    .loading(pinging)
                    .disabled(state.ping_in_flight.is_some())
                    .clicked()
                {
                    cmds.push(UiCommand::PingPeer {
                        peer_ip: ip,
                        peer_id: node.id.clone(),
                    });
                }
                if ui
                    .button(s.btn_run_speedtest)
                    .outline()
                    .icon(IconName::Zap)
                    .disabled(state.speedtest.running)
                    .clicked()
                {
                    state.speedtest.use_manual = false;
                    state.speedtest.target_peer_ip = ip.to_string();
                    state.speedtest.error = None;
                    state.navigate(Page::SpeedTest);
                }
            }
        } else {
            ui.text(s.tr("离线", "Offline")).muted();
        }
    });
    ui.scroll().fill().gap(16).children(|ui| {
        if node.is_online {
            ui.row().w_fill().gap(20).items_center().children(|ui| {
                stat(ui, s.col_latency, format_latency(node.latency_ms));
                stat(ui, s.stat_jitter, format_latency(node.jitter_ms));
                stat(ui, s.col_loss, format_loss(node.packet_loss_pct));
            });
            ui.column().w_fill().gap(10).children(|ui| {
                route(
                    ui,
                    s.tr("去程", "Forward"),
                    s.detail_you_node,
                    node.display_name(),
                    Some(&node.route),
                    s,
                );
                route(
                    ui,
                    s.tr("回程", "Reverse"),
                    node.display_name(),
                    s.detail_you_node,
                    node.reverse_route.as_ref(),
                    s,
                );
            });
            ui.row()
                .w_fill()
                .items_center()
                .gap(12)
                .border_t(1, t.border)
                .pt(14)
                .children(|ui| {
                    let (label, description) = if s.is_zh {
                        (
                            format!("不通过 {} 中转", node.display_name()),
                            "仍可与这位好友直接联机。",
                        )
                    } else {
                        (
                            format!("Don’t relay through {}", node.display_name()),
                            "You can still connect to this peer directly.",
                        )
                    };
                    ui.column().w_fill().gap(3).children(|ui| {
                        ui.text(&label).font_medium().w_fill().truncate();
                        ui.text(description).text_sm().muted();
                    });
                    if state.relay_pending.as_deref() == Some(&node.id) {
                        ui.spinner();
                    }
                    let mut disallowed = node.disallowed_as_relay;
                    if ui
                        .switch(&mut disallowed, "")
                        .aria_label(&label)
                        .disabled(state.relay_pending.is_some())
                        .changed()
                    {
                        cmds.push(UiCommand::SetPeerRelayDisallowed {
                            peer_key: node.id.clone(),
                            disallowed,
                        });
                    }
                });
        }
        ui.key(&node.id, |ui| {
            ui.collapsible(s.tr("更多诊断", "More diagnostics"))
                .children(|ui| {
                    if let Some(history) = state.peer_history.get(&node.id).filter(|h| h.len() > 1)
                    {
                        ui.row().w_fill().gap(12).children(|ui| {
                            charts::render_traffic_card(ui, s.chart_traffic, history, true, s);
                            charts::render_quality_card(ui, s.chart_ping_loss, history, true, s);
                        });
                    }
                    ui.description_list().children(|list| {
                        if !node.nat_type.is_empty() {
                            list.item("NAT").text(&node.nat_type);
                        }
                        if !node.engine_version.is_empty() {
                            list.item(state.snapshot.engine.display_name())
                                .text(&node.engine_version);
                        }
                        if let Some(version) = &node.meshlink_version {
                            list.item("MeshLink").text(version);
                        }
                        list.item(s.col_tx_rx).text(format!(
                            "{} / {}",
                            format_bytes(node.traffic.tx_bytes),
                            format_bytes(node.traffic.rx_bytes)
                        ));
                    });
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(s.tr("节点 ID", "Node ID")).muted();
                        ui.text(&node.id).mono().w_fill().truncate();
                        ui.copy_button(&node.id).small();
                    });
                });
        });
    });
}

fn stat(ui: &mut Ui<'_>, label: &str, value: String) {
    ui.column().w_fill().gap(4).children(|ui| {
        ui.text(label).muted().text_sm();
        ui.text(value)
            .text_size(18)
            .font_medium()
            .tabular_nums(true);
    });
}

fn route(
    ui: &mut Ui<'_>,
    label: &str,
    from: &str,
    to: &str,
    route: Option<&RoutePath>,
    s: &Strings,
) {
    ui.row().w_fill().gap(12).items_center().children(|ui| {
        ui.text(label).w(65).muted();
        let via = match route {
            None => {
                ui.text(s.detail_no_reverse_route).muted();
                return;
            }
            Some(RoutePath::Unknown) => {
                ui.text(s.route_unknown).muted();
                return;
            }
            Some(RoutePath::Direct) => String::new(),
            Some(RoutePath::Relayed { hops }) if !hops.is_empty() => hops
                .iter()
                .map(|h| h.label.as_str())
                .collect::<Vec<_>>()
                .join(" → "),
            Some(RoutePath::Relayed { .. }) => s.tr("中转", "Relay").into(),
            Some(RoutePath::ServerRelayed { server }) => {
                format!("{} {server}", s.route_server_prefix)
            }
        };
        let chain = if via.is_empty() {
            format!("{from} → {to} ({})", s.route_direct)
        } else {
            format!("{from} → {via} → {to}")
        };
        ui.text(chain).w_fill();
    });
}
