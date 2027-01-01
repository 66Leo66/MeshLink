use crate::controller::UiCommand;
use crate::state::{AppState, ProfilePage};
use cpui::{IconName, Ui};
use meshlink_core::{EngineKind, TcpProxy};

pub(super) fn transport(
    ui: &mut Ui<'_>,
    state: &mut AppState,
    cmds: &mut Vec<UiCommand>,
    id: &str,
) {
    let s = state.strings();
    let Some(profile) = state.config.profiles.iter_mut().find(|p| p.id == id) else {
        state.profile_page = ProfilePage::List;
        return;
    };
    ui.row().w_fill().items_center().gap(10).children(|ui| {
        if ui
            .button(s.tr("返回", "Back"))
            .ghost()
            .icon(IconName::ArrowLeft)
            .clicked()
            || super::super::dialogs::back_pressed(ui)
        {
            state.profile_page = ProfilePage::Details(id.to_owned());
        }
        ui.title(s.tr("连接优化", "Connection tuning"));
        ui.spacer();
        ui.text(&profile.remote.name)
            .muted()
            .truncate()
            .w_fill()
            .text_align(cpui::Align::End);
    });
    let engine = profile.effective_engine();
    let t = ui.theme();
    let local = &mut profile.overrides.transport;
    let before = local.clone();
    let fallback = s.tr("跟随配置", "Inherit");
    let on = s.tr("开启", "On");
    let off = s.tr("关闭", "Off");
    ui.text(s.tr(
        "只影响这台电脑。切回“跟随配置”可恢复邀请或托管网络的设置。",
        "Only affects this PC. Inherit uses the settings supplied by the network.",
    ))
    .muted();
    if engine == EngineKind::EasyTier {
        let prefer_latency = profile
            .remote
            .easytier
            .as_ref()
            .is_some_and(|cfg| cfg.latency_first);
        let least_hops = s.tr("少跳优先", "Fewer hops");
        let least_latency = s.tr("低延迟优先", "Lower latency");
        let default = if prefer_latency {
            least_latency
        } else {
            least_hops
        };
        let label = s.tr("路径选择", "Routing");
        ui.column().w_fill().gap(5).border_t(1,t.border).pt(12).children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                ui.text(label).font_medium();
                ui.spacer();
                ui.segmented(&mut local.latency_first).aria_label(label).children(|seg| {
                    seg.item(None,format!("{fallback} ({default})"));
                    seg.item(Some(false),least_hops);
                    seg.item(Some(true),least_latency);
                });
            });
            ui.text(s.tr("默认少跳，适合直连稳定的游戏。低延迟优先可能增加中转，不考虑抖动和丢包。", "Start with fewer hops. Lower latency may add relays and ignores jitter and loss.")).text_sm().muted();
        });
    }
    let (setting, inherited, note) = match engine {
        EngineKind::EasyTier => (
            &mut local.easytier_fec,
            profile
                .remote
                .easytier
                .as_ref()
                .is_some_and(|cfg| cfg.enable_fec),
            s.tr(
                "仅在 UDP 直连丢包时尝试。需要双方支持，会增加流量。",
                "Try on lossy direct UDP links. Both ends need support. Uses extra data.",
            ),
        ),
        EngineKind::Vnt => (
            &mut local.vnt_fec,
            profile.remote.vnt.as_ref().is_some_and(|cfg| cfg.fec),
            s.tr(
                "为发往好友的数据添加冗余。丢包时可尝试，但会增加流量和等待时间。",
                "Adds redundancy to outgoing traffic. May help loss but costs bandwidth and delay.",
            ),
        ),
    };
    let label = s.tr("前向纠错 (FEC)", "Forward error correction (FEC)");
    ui.column()
        .w_fill()
        .gap(5)
        .border_t(1, t.border)
        .pt(12)
        .children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                ui.text(label).font_medium();
                ui.spacer();
                ui.segmented(setting).aria_label(label).children(|seg| {
                    seg.item(
                        None,
                        format!("{fallback} ({})", if inherited { on } else { off }),
                    );
                    seg.item(Some(true), on);
                    seg.item(Some(false), off);
                });
            });
            ui.text(note).text_sm().muted();
        });
    if engine == EngineKind::EasyTier {
        let inherited = match profile
            .remote
            .easytier
            .as_ref()
            .map(|cfg| (cfg.enable_kcp_proxy, cfg.enable_quic_proxy))
        {
            Some((true, true)) => "KCP + QUIC",
            Some((true, false)) => "KCP",
            Some((false, true)) => "QUIC",
            _ => off,
        };
        let label = s.tr("TCP 代理", "TCP proxy");
        ui.column()
            .w_fill()
            .gap(5)
            .border_t(1, t.border)
            .pt(12)
            .children(|ui| {
                ui.row().w_fill().items_center().children(|ui| {
                    ui.text(label).font_medium();
                    ui.spacer();
                    ui.segmented(&mut local.tcp_proxy)
                        .aria_label(label)
                        .children(|seg| {
                            seg.item(None, format!("{fallback} ({inherited})"));
                            seg.item(Some(TcpProxy::Off), off);
                            seg.item(Some(TcpProxy::Kcp), "KCP");
                            seg.item(Some(TcpProxy::Quic), "QUIC");
                        });
                });
                ui.text(s.tr(
                    "用于改善高丢包链路上的 TCP 传输，不会加速游戏原生 UDP。",
                    "For TCP over lossy links. Does not accelerate native UDP game traffic.",
                ))
                .text_sm()
                .muted();
            });
    }
    if before != *local {
        cmds.push(UiCommand::SaveNetworkOptions);
    }
    if state.config.active_profile_id.as_deref() == Some(id)
        && state.connection.is_connected()
        && state.needs_reconnect()
    {
        super::reconnect(ui, state, cmds);
    }
}
