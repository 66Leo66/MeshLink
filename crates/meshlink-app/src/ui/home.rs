use super::{charts, nodes, profiles};
use crate::controller::UiCommand;
use crate::state::{AppState, NodesTab, Page, SettingsPage};
use cpui::{IconName, Ui};
use meshlink_core::{ConnectionState, HostedSyncStatus};

pub fn render(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    if state.connection.is_connected() || state.connection.is_busy() {
        session(ui, state, cmds);
    } else if state.joining || state.config.profiles.is_empty() {
        profiles::invite(ui, state, cmds, true);
    } else {
        launch(ui, state, cmds);
    }
}

fn launch(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    let t = ui.theme();
    let active = state.config.active_profile();
    let failed = matches!(state.connection, ConnectionState::Error { .. });
    let mut logs = false;
    ui.column()
        .fill()
        .items_center()
        .justify_center()
        .children(|ui| {
            ui.column().w(528).gap(18).children(|ui| {
                ui.title(s.tr("连接到网络", "Connect to a network"));
                let others = state
                    .config
                    .profiles
                    .iter()
                    .rev()
                    .filter(|p| Some(&p.id) != active.map(|p| &p.id));
                for profile in active
                    .into_iter()
                    .chain(others)
                    .take(if failed { 1 } else { 3 })
                {
                    ui.key(&profile.id, |ui| {
                        ui.row()
                            .w_fill()
                            .h(58)
                            .px(14)
                            .gap(12)
                            .bg_surface()
                            .rounded(8)
                            .items_center()
                            .children(|ui| {
                                ui.icon(IconName::Globe)
                                    .size(18)
                                    .text_color(t.muted_foreground);
                                ui.text(&profile.remote.name)
                                    .w_fill()
                                    .font_semibold()
                                    .text_size(16)
                                    .truncate();
                                let label = if failed {
                                    s.tr("重试", "Retry")
                                } else {
                                    s.btn_connect
                                };
                                let button = ui
                                    .button(label)
                                    .icon(IconName::Power)
                                    .disabled(state.import_task.is_some());
                                let button = if active.is_some_and(|a| a.id == profile.id) {
                                    button.primary()
                                } else {
                                    button.outline()
                                };
                                if button.clicked() {
                                    cmds.push(UiCommand::ConnectProfile(profile.id.clone()));
                                }
                            });
                    });
                }
                if failed {
                    ui.column().w_fill().gap(6).children(|ui| {
                        ui.text(s.tr(
                            "连接失败，请检查网络或配置后重试。",
                            "Connection failed. Check your network or configuration and try again.",
                        ))
                        .text_color(t.danger);
                        logs = ui.button(s.diag_log_title).ghost().small().clicked();
                    });
                }
                ui.row().w_fill().items_center().children(|ui| {
                    if ui
                        .button(s.tr("用邀请链接加入", "Join with an invite"))
                        .ghost()
                        .icon(IconName::Link)
                        .clicked()
                    {
                        state.joining = true;
                        state.profile_form.error = None;
                    }
                    ui.spacer();
                    if ui.button(s.quick_join_manage).ghost().clicked() {
                        state.page = Page::Profiles;
                    }
                });
            });
        });
    if logs {
        state.navigate(Page::Settings);
        state.settings_page = SettingsPage::Logs;
    }
}

fn session(ui: &mut Ui<'_>, state: &mut AppState, cmds: &mut Vec<UiCommand>) {
    let s = state.strings();
    let compact = ui.window_size().0 < 980. || ui.window_size().1 < 650.;
    let ready = state.ready();
    let stopping = matches!(state.connection, ConnectionState::Disconnecting { .. });
    let t = ui.theme();
    if !ready {
        ui.column()
            .fill()
            .items_center()
            .justify_center()
            .gap(16)
            .children(|ui| {
                ui.text(state.active_profile_name())
                    .font_semibold()
                    .text_size(20)
                    .truncate();
                ui.row().items_center().gap(8).children(|ui| {
                    ui.spinner();
                    ui.text(state.connection_label());
                });
                if !stopping
                    && !state.snapshot.servers.is_empty()
                    && ui.button(s.tab_servers).ghost().clicked()
                {
                    state.navigate(Page::Nodes);
                    state.nodes_tab = NodesTab::Servers;
                }
                if !stopping
                    && ui
                        .button(s.tr("取消连接", "Cancel connection"))
                        .outline()
                        .clicked()
                {
                    cmds.push(UiCommand::Disconnect);
                }
            });
        return;
    }
    ui.row().w_fill().gap(12).items_center().children(|ui| {
        ui.text(state.active_profile_name())
            .text_size(23)
            .font_semibold()
            .truncate()
            .w_fill();
        ui.text(s.status_connected).text_color(t.success);
        if ui
            .button(s.btn_disconnect)
            .outline()
            .icon(IconName::Power)
            .clicked()
        {
            cmds.push(UiCommand::Disconnect);
        }
    });

    ui.row()
        .w_fill()
        .gap(10)
        .items_center()
        .pb(14)
        .border_b(1, t.border)
        .children(|ui| {
            if let Some(ip) = state.local_virtual_ip {
                ui.column().gap(2).children(|ui| {
                    ui.text(s.tr("本机虚拟 IP", "Your virtual IP"))
                        .text_sm()
                        .muted();
                    ui.text(ip).mono().text_size(20).font_semibold();
                });
                ui.copy_button(ip)
                    .large()
                    .aria_label(s.tr("复制本机 IP", "Copy your IP"));
            }
            ui.spacer();
            if let Some(profile) = state.config.active_profile() {
                profiles::copy_invite(ui, profile, s);
            }
        });
    let pending = state
        .config
        .active_profile()
        .is_some_and(|p| p.pending_update.is_some());
    let sync_error = matches!(state.hosted_status, HostedSyncStatus::Failed { .. });
    let reconnect = state.needs_reconnect();
    if pending {
        profiles::sync(ui, state, cmds);
    } else if reconnect {
        profiles::reconnect(ui, state, cmds);
    } else if sync_error && let Some(id) = state.config.active_profile_id.clone() {
        let s = state.strings();
        ui.row().w_fill().gap(10).items_center().children(|ui| {
            ui.text(s.tr(
                "托管配置同步失败，当前连接不受影响。",
                "Could not sync the hosted configuration. Your connection is unchanged.",
            ))
            .w_fill()
            .muted();
            if ui
                .button(s.tr("查看配置", "View configuration"))
                .outline()
                .small()
                .clicked()
            {
                state.navigate(Page::Profiles);
                state.profile_page = crate::state::ProfilePage::Details(id);
            }
        });
    }
    let count = state.online_peer_count();
    if count == 0 {
        ui.column()
            .fill()
            .items_center()
            .justify_center()
            .gap(8)
            .children(|ui| {
                if state.last_metrics_at.is_none() && state.snapshot.nodes.is_empty() {
                    ui.text(s.tr("正在查找好友…", "Looking for peers…")).muted();
                } else if state.snapshot.engine == meshlink_core::EngineKind::EasyTier
                    && !state.snapshot.servers.is_empty()
                    && !state.snapshot.servers.iter().any(|server| server.connected)
                {
                    ui.text(s.tr(
                        "尚未连上配置中的服务器",
                        "No configured server is connected",
                    ))
                    .font_semibold()
                    .text_size(16);
                    ui.text(s.tr(
                        "请检查服务器地址和协议是否与好友一致。",
                        "Check that the server address and protocol match your friend’s.",
                    ))
                    .muted();
                    if ui
                        .button(s.tr("查看服务器", "View servers"))
                        .outline()
                        .clicked()
                    {
                        state.navigate(Page::Nodes);
                        state.nodes_tab = NodesTab::Servers;
                    }
                } else {
                    ui.text(s.tr("暂时没有其他好友在线", "No other peers online yet"))
                        .font_semibold()
                        .text_size(16);
                    ui.text(s.tr(
                        "发送邀请链接，好友加入后会出现在这里。",
                        "Share the invite link to bring your friends here.",
                    ))
                    .muted();
                }
            });
        return;
    }
    let mut open = None;
    let mut all = false;
    let limit = if pending || reconnect || sync_error || state.save_failed {
        1
    } else if compact {
        2
    } else {
        3
    };
    ui.column().w_fill().gap(6).children(|ui| {
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(s.stat_peers_online).font_semibold().text_size(16);
            if count > limit {
                ui.text(count).muted();
            }
            ui.spacer();
            all = ui
                .button(s.tr("查看全部节点", "All nodes"))
                .small()
                .ghost()
                .icon(IconName::ChevronRight)
                .clicked();
        });
        for peer in state
            .snapshot
            .nodes
            .iter()
            .filter(|n| !n.is_self && n.is_online)
            .take(limit)
        {
            if nodes::peer_row(ui, peer, s).0 {
                open = Some(peer.id.clone());
            }
        }
    });
    if all || open.is_some() {
        state.navigate(Page::Nodes);
        state.nodes_tab = NodesTab::Peers;
        state.peer_from_home = open.is_some();
        state.selected_node_id = open;
        state.node_filter.clear();
    }
    if state.mesh_history.len() > 1 {
        ui.row().w_fill().gap(12).children(|ui| {
            charts::render_traffic_card(ui, s.chart_traffic, &state.mesh_history, compact, s);
            charts::render_quality_card(ui, s.stat_avg_latency, &state.mesh_history, compact, s);
        });
    }
}
