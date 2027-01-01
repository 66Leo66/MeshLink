use cpui::{Context, Offscreen, Theme, Window};
use meshlink_app::MeshLinkApp;
use meshlink_app::state::{
    AppState, MetricPoint, NodesTab, Page, PendingIperf3Prompt, ProfilePage, SettingsPage,
    parse_test_address,
};
use meshlink_app::ui::should_minimize_to_tray;
use meshlink_core::{
    AppConfig, ConnectionState, EngineKind, HostedConfig, IncomingIperf3Request, InviteLink,
    Language, MeshProfile, MeshSnapshot, NodeInfo, RouteHop, RoutePath, ServerInfo,
    SpeedtestDirection, SpeedtestProtocol, SpeedtestSample, SpeedtestSummary, TrafficStats,
};
use std::collections::VecDeque;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

fn sample_state(lang: Language) -> AppState {
    let mut cfg = AppConfig::default();
    cfg.preferences.language = lang;
    let profile = MeshProfile::new_manual(HostedConfig::default());
    let id = cfg.upsert_profile(profile);
    cfg.active_profile_id = Some(id);
    cfg.record_speedtest(SpeedtestSummary {
        target_label: "Alice".to_string(),
        target_addr: "10.126.126.2:5201".to_string(),
        protocol: SpeedtestProtocol::Tcp,
        direction: SpeedtestDirection::Upload,
        duration_secs: 5,
        parallel_streams: 2,
        send_mbps: 185.4,
        recv_mbps: 182.1,
        jitter_ms: Some(1.4),
        packet_loss_pct: Some(0.0),
        retransmits: Some(2),
        timestamp_utc: "2027-01-01T00:00:00Z".to_string(),
    });

    let mut state = AppState::new(cfg);
    state.local_virtual_ip = Some(Ipv4Addr::new(10, 126, 126, 1));
    state.connection = ConnectionState::Connected {
        engine: EngineKind::EasyTier,
        virtual_ip: state.local_virtual_ip,
    };
    state.snapshot = MeshSnapshot {
        engine: EngineKind::EasyTier,
        local_peer_id: Some("100".to_string()),
        local_virtual_ip: state.local_virtual_ip,
        local_nat_type: "FullCone".to_string(),
        nodes: vec![
            NodeInfo {
                id: "100".to_string(),
                hostname: "my-pc".to_string(),
                nickname: Some("Me".to_string()),
                virtual_ip: Some(Ipv4Addr::new(10, 126, 126, 1)),
                is_self: true,
                is_online: true,
                nat_type: "FullCone".to_string(),
                route: RoutePath::Direct,
                reverse_route: None,
                latency_ms: Some(0.0),
                jitter_ms: Some(0.0),
                packet_loss_pct: Some(0.0),
                traffic: TrafficStats::default(),
                engine_version: "v2.7.2".to_string(),
                meshlink_version: Some("0.2.0".to_string()),
                disallowed_as_relay: false,
            },
            NodeInfo {
                id: "200".to_string(),
                hostname: "alice-pc".to_string(),
                nickname: Some("Alice".to_string()),
                virtual_ip: Some(Ipv4Addr::new(10, 126, 126, 2)),
                is_self: false,
                is_online: true,
                nat_type: "PortRestricted".to_string(),
                route: RoutePath::Relayed {
                    hops: vec![RouteHop {
                        id: "300".to_string(),
                        label: "relay-sg".to_string(),
                        virtual_ip: Some(Ipv4Addr::new(10, 126, 126, 3)),
                        is_server: false,
                    }],
                },
                reverse_route: Some(RoutePath::Direct),
                latency_ms: Some(24.0),
                jitter_ms: Some(2.1),
                packet_loss_pct: Some(1.2),
                traffic: TrafficStats {
                    tx_bytes: 1_500_000,
                    rx_bytes: 2_800_000,
                    tx_bps: 180_000,
                    rx_bps: 420_000,
                },
                engine_version: "v2.7.2".to_string(),
                meshlink_version: Some("0.2.0".to_string()),
                disallowed_as_relay: false,
            },
        ],
        servers: vec![ServerInfo {
            id: "srv-0".to_string(),
            name: "relay-sg".to_string(),
            address: "tcp://relay.example.com:11010".to_string(),
            connected: true,
            latency_ms: Some(12.0),
            packet_loss_pct: Some(0.0),
            traffic: TrafficStats::default(),
            version: "v2.7.2".to_string(),
        }],
    };
    state.selected_node_id = Some("200".to_string());
    state.speedtest.samples = vec![
        SpeedtestSample {
            elapsed_secs: 1.0,
            mbps: 140.0,
        },
        SpeedtestSample {
            elapsed_secs: 2.0,
            mbps: 185.0,
        },
        SpeedtestSample {
            elapsed_secs: 3.0,
            mbps: 192.0,
        },
        SpeedtestSample {
            elapsed_secs: 4.0,
            mbps: 188.0,
        },
    ];
    state.speedtest.latest_result = state.config.speedtest_history.first().cloned();
    let sample_hist: VecDeque<MetricPoint> = (0..20)
        .map(|i| MetricPoint {
            upload_bps: 80_000.0 + (i as f64) * 18_000.0,
            download_bps: 220_000.0 + ((i % 5) as f64) * 90_000.0,
            latency_ms: Some(20.0 + ((i % 4) as f64) * 6.0),
            loss_pct: Some(if i == 11 {
                4.5
            } else if i == 15 {
                1.0
            } else {
                0.0
            }),
        })
        .collect();
    state.mesh_history = sample_hist.clone();
    for history in [
        &mut state.mesh_history,
        state
            .peer_history
            .entry("200".into())
            .or_insert(sample_hist),
    ] {
        let last = history.back_mut().unwrap();
        last.latency_ms = Some(24.0);
        last.loss_pct = Some(1.2);
    }
    state.rpc_peers.insert(
        "200".into(),
        meshlink_app::state::RpcPeer {
            address: Ipv4Addr::new(10, 126, 126, 2),
            seen: Instant::now(),
            quick: Some(meshlink_core::QuickCheckAccess::Allowed),
        },
    );
    state.push_log("Connected to Friday Squad LAN");
    state
}

fn click(ctx: &mut Context, label: &str) {
    click_in(ctx, None, label);
}

fn click_in(ctx: &mut Context, group: Option<&str>, label: &str) {
    use cpui::accesskit::{Action, ActionRequest, Role, TreeId};
    let tree = ctx.accessibility();
    let choices = group.map(|name| {
        tree.nodes
            .iter()
            .find(|(_, n)| n.role() == Role::RadioGroup && n.label() == Some(name))
            .unwrap_or_else(|| panic!("missing control: {name}"))
            .1
            .children()
    });
    let (id, node) = tree
        .nodes
        .iter()
        .find(|(id, n)| {
            choices.is_none_or(|ids| ids.contains(id))
                && n.label() == Some(label)
                && n.supports_action(Action::Click)
        })
        .unwrap_or_else(|| panic!("missing action: {label}"));
    let bounds = node.bounds().unwrap();
    assert!(
        bounds.width() >= 20. && bounds.height() >= 18.,
        "{label} clipped: {bounds:?}"
    );
    assert!(ctx.accessibility_action(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: *id,
        data: None
    }));
}

#[test]
fn first_run_accepts_paste_and_does_not_offer_an_unusable_connection() {
    let mut target = Offscreen::new(840., 560., 1.).unwrap();
    let mut ctx = Context::new(Theme::dark());
    let mut state = AppState::default();
    state.config.preferences.language = Language::En;
    let mut app = MeshLinkApp::new_headless(state);
    ctx.frame(&mut target, &mut app);
    assert!(
        !ctx.accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some("Connect"))
    );
    ctx.input.push_shortcut(cpui::Shortcut::command('v'));
    ctx.input.push_paste("https://example.com/invite");
    ctx.frame(&mut target, &mut app);
    assert_eq!(
        app.state.profile_form.invite_input,
        "https://example.com/invite"
    );
    assert!(app.state.import_task.is_none());
    click(&mut ctx, "Connect");
}

#[test]
fn no_self_inspection_and_no_stale_targets() {
    let mut state = sample_state(Language::ZhCn);
    assert_eq!(state.filtered_nodes().len(), 1);
    state.selected_node_id = state.snapshot.local_peer_id.clone();
    assert!(state.selected_node().is_none());
    state.speedtest.target_peer_ip = "10.126.126.2".into();
    state.reset_session();
    assert!(state.speedtest.target_peer_ip.is_empty());
    assert!(!state.ready());
    assert_eq!(
        parse_test_address("localhost:5201"),
        Some(("localhost".into(), 5201))
    );
    for invalid in [
        "",
        ":5201",
        "host:abc",
        "host:0",
        "host:70000",
        "https://host:1234",
    ] {
        assert!(parse_test_address(invalid).is_none());
    }
}

#[test]
fn peer_detail_supports_accessible_activation_and_returns_to_its_origin() {
    let mut target = Offscreen::new(840., 560., 1.).unwrap();
    let mut ctx = Context::new(Theme::dark());
    let mut app = MeshLinkApp::new_headless(sample_state(Language::En));
    app.state.selected_node_id = None;
    ctx.frame(&mut target, &mut app);
    click(&mut ctx, "Alice");
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.page, Page::Nodes);
    assert_eq!(app.state.selected_node_id.as_deref(), Some("200"));
    ctx.frame(&mut target, &mut app);
    ctx.input.push_key(cpui::Key::Escape);
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.page, Page::Home);
    assert!(app.state.selected_node_id.is_none());
}

#[test]
fn live_profile_name_does_not_follow_saved_configuration() {
    let mut state = sample_state(Language::En);
    let profile = state.config.active_profile().unwrap().clone();
    state.session = Some(meshlink_app::state::Session {
        profile: profile.clone(),
        rpc_port: state.config.preferences.rpc_port,
        broadcast: state.config.preferences.lan_broadcast_forward,
    });
    state.config.active_profile_mut().unwrap().remote.name = "Renamed".into();
    assert_eq!(state.active_profile_name(), profile.remote.name);
    assert!(state.needs_reconnect());
    state.reset_session();
    assert_eq!(state.active_profile_name(), "Renamed");
}

#[test]
fn peer_tools_require_a_recent_rpc_reply_for_the_current_identity() {
    let mut target = Offscreen::new(840., 560., 1.).unwrap();
    let mut ctx = Context::new(Theme::dark());
    let mut app = MeshLinkApp::new_headless(sample_state(Language::En));
    app.state.page = Page::Nodes;
    let has = |ctx: &Context, label: &str| {
        ctx.accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some(label))
    };
    ctx.frame(&mut target, &mut app);
    assert!(has(&ctx, "Quick check"));
    click(&mut ctx, "Quick check");
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.page, Page::Nodes);
    assert!(app.state.incoming_prompt.is_none());
    app.state.rpc_peers.get_mut("200").unwrap().quick = None;
    ctx.frame(&mut target, &mut app);
    assert!(!has(&ctx, "Quick check"));
    assert!(has(&ctx, "Test latency"));
    // 同一 ID 换地址后，不能继承原地址的 RPC 能力或把它放进测速目标。
    app.state.snapshot.nodes[1].virtual_ip = Some(Ipv4Addr::new(10, 126, 126, 3));
    ctx.frame(&mut target, &mut app);
    assert!(!has(&ctx, "Test latency") && !has(&ctx, "Quick check"));
    app.state.navigate(Page::SpeedTest);
    ctx.frame(&mut target, &mut app);
    assert!(!has(&ctx, "Full test") && !has(&ctx, "Request full test"));
    assert!(app.state.speedtest.target_peer_ip.is_empty());
    let node = &mut app.state.snapshot.nodes[1];
    node.virtual_ip = Some(Ipv4Addr::new(10, 126, 126, 2));
    app.state.rpc_peers.get_mut("200").unwrap().seen = Instant::now() - Duration::from_secs(60);
    assert!(!app.state.rpc_peer(&app.state.snapshot.nodes[1]));
}

#[test]
fn overlapping_addresses_never_inherit_peer_permissions() {
    let mut state = sample_state(Language::En);
    let peer = state.snapshot.nodes[1].clone();
    assert!(state.rpc_peer(&peer));
    let mut other = peer.clone();
    other.id = "different-peer".into();
    state.snapshot.nodes.push(other);
    assert!(!state.rpc_peer(&peer));
    assert!(state.quick_access(&peer).is_none());
    assert!(
        state
            .snapshot
            .rpc_owner(state.local_virtual_ip.unwrap())
            .is_none()
    );
}

#[test]
fn historical_members_disappear_immediately_and_leave_no_action_targets() {
    let mut state = sample_state(Language::En);
    state.snapshot.nodes[1].is_online = false;
    assert_eq!(state.online_peer_count(), 0);
    assert!(state.filtered_nodes().is_empty());
    assert!(state.selected_node().is_none());
    assert!(!state.rpc_peer(&state.snapshot.nodes[1]));
    let mut snap = state.snapshot.clone();
    state.record_snapshot(&mut snap, Instant::now());
    assert!(state.peer_history.is_empty());
    assert!(state.prev_peer_bytes.is_empty());
}

#[test]
fn manual_network_editor_prefills_both_engines_and_discards_cancelled_changes() {
    for lang in [Language::En, Language::ZhCn] {
        let mut state = sample_state(lang);
        let s = state.strings();
        let profile = state.config.active_profile_mut().unwrap();
        let id = profile.id.clone();
        let et = profile.remote.easytier.as_mut().unwrap();
        et.network_name = "friends".into();
        et.network_secret = "et-secret".into();
        et.peers = vec!["a.test:1234".into(), "b.test:1234".into()];
        let vnt = profile.remote.vnt.as_mut().unwrap();
        vnt.network_code = "squad".into();
        vnt.password = "vnt-secret".into();
        let original = profile.clone();
        state.navigate(Page::Profiles);
        state.profile_page = ProfilePage::Details(id.clone());
        let mut app = MeshLinkApp::new_headless(state);
        let mut ctx = Context::new(Theme::dark());
        let mut target = Offscreen::new(840., 560., 1.).unwrap();
        let edit = s.tr("编辑网络", "Edit network");
        let export = s.tr("复制托管配置", "Copy hosted config");
        let has = |ctx: &Context, label| {
            ctx.accessibility()
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some(label))
        };
        ctx.frame(&mut target, &mut app);
        assert!(has(&ctx, export));
        click(&mut ctx, edit);
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.state.profile_page, ProfilePage::Edit(id.clone()));
        assert_eq!(app.state.profile_form.manual_name, original.remote.name);
        assert_eq!(app.state.profile_form.easytier.network, "friends");
        assert_eq!(app.state.profile_form.easytier.secret, "et-secret");
        assert_eq!(
            app.state.profile_form.easytier.server,
            "a.test:1234, b.test:1234"
        );
        app.state.profile_form.easytier.secret = "draft".into();
        ctx.frame(&mut target, &mut app);
        click(&mut ctx, "VNT");
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.state.profile_form.manual_engine, EngineKind::Vnt);
        assert_eq!(app.state.profile_form.vnt.network, "squad");
        assert_eq!(app.state.profile_form.vnt.secret, "vnt-secret");
        assert!(has(&ctx, s.tr("保存修改", "Save changes")));
        click(&mut ctx, s.tr("取消", "Cancel"));
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.state.profile_page, ProfilePage::Details(id));
        assert_eq!(app.state.config.active_profile(), Some(&original));
        assert!(app.state.profile_form.easytier.secret.is_empty());
        assert!(app.state.profile_form.vnt.secret.is_empty());
        app.state.config.active_profile_mut().unwrap().source =
            meshlink_core::ProfileSource::Hosted {
                url: "https://example.com/mesh.json".into(),
                etag: None,
                last_sha256: None,
                last_synced_at: None,
            };
        ctx.frame(&mut target, &mut app);
        assert!(!has(&ctx, edit) && !has(&ctx, export));
    }
}

#[test]
fn connection_tuning_is_local_and_visible_in_a_compact_window() {
    for lang in [Language::En, Language::ZhCn] {
        let mut state = sample_state(lang);
        state.page = Page::Profiles;
        state.profile_page =
            ProfilePage::Transport(state.config.active_profile_id.clone().unwrap());
        let mut target = Offscreen::new(840., 560., 1.).unwrap();
        let mut ctx = Context::new(Theme::dark());
        let mut app = MeshLinkApp::new_headless(state);
        ctx.frame(&mut target, &mut app);
        click(&mut ctx, "QUIC");
        ctx.frame(&mut target, &mut app);
        let saved = app.state.config.active_profile().unwrap();
        assert_eq!(
            saved.overrides.transport.tcp_proxy,
            Some(meshlink_core::TcpProxy::Quic)
        );
        assert!(saved.effective_easytier().unwrap().enable_quic_proxy);
        assert!(!saved.remote.easytier.as_ref().unwrap().enable_quic_proxy);
    }
}

#[test]
fn compression_controls_follow_the_active_engine_and_only_change_local_settings() {
    for lang in [Language::En, Language::ZhCn] {
        for engine in [EngineKind::EasyTier, EngineKind::Vnt] {
            let mut state = sample_state(lang);
            let s = state.strings();
            let (control, inherit) = match engine {
                EngineKind::EasyTier => (
                    s.tr("发送压缩 (zstd)", "Send compression (zstd)"),
                    s.tr("跟随配置 (开启)", "Inherit (On)"),
                ),
                EngineKind::Vnt => (
                    s.tr("发送压缩 (LZ4)", "Send compression (LZ4)"),
                    s.tr("跟随配置 (关闭)", "Inherit (Off)"),
                ),
            };
            let profile = state.config.active_profile_mut().unwrap();
            profile.remote.vnt.as_mut().unwrap().compress = false;
            profile.overrides.engine_override = Some(engine);
            state.page = Page::Profiles;
            state.profile_page = ProfilePage::Transport(profile.id.clone());
            state.session = Some(meshlink_app::state::Session {
                profile: profile.clone(),
                rpc_port: state.config.preferences.rpc_port,
                broadcast: state.config.preferences.lan_broadcast_forward,
            });
            let mut target = Offscreen::new(840., 560., 1.).unwrap();
            let mut ctx = Context::new(Theme::dark());
            let mut app = MeshLinkApp::new_headless(state);
            ctx.frame(&mut target, &mut app);
            for (choice, expected) in [
                (s.tr("关闭", "Off"), Some(false)),
                (s.tr("开启", "On"), Some(true)),
                (inherit, None),
            ] {
                click_in(&mut ctx, Some(control), choice);
                ctx.frame(&mut target, &mut app);
                let saved = app.state.config.active_profile().unwrap();
                let local = &saved.overrides.transport;
                let (actual, inherited) = match engine {
                    EngineKind::EasyTier => (local.easytier_compress, true),
                    EngineKind::Vnt => (local.vnt_compress, false),
                };
                assert_eq!(actual, expected);
                assert_eq!(
                    saved.remote,
                    app.state.session.as_ref().unwrap().profile.remote
                );
                let changed = expected.is_some_and(|on| on != inherited);
                assert_eq!(app.state.needs_reconnect(), changed);
                let reconnect = s.tr("立即重连", "Reconnect now");
                assert_eq!(
                    ctx.accessibility().nodes.iter().any(|(_, n)| {
                        n.label() == Some(reconnect) && n.bounds().unwrap().height() >= 18.
                    }),
                    changed
                );
            }
        }
    }
}

#[test]
fn compact_layout_keeps_actions_reachable_in_both_languages() {
    for lang in [Language::ZhCn, Language::En] {
        let mut target = Offscreen::new(840., 560., 1.).unwrap();
        let mut ctx = Context::new(Theme::dark());
        let mut app = MeshLinkApp::new_headless(sample_state(lang));
        let s = app.state.strings();
        app.state.page = Page::SpeedTest;
        app.state.speedtest.protocol = SpeedtestProtocol::Udp;
        app.state.speedtest.advanced = true;
        ctx.frame(&mut target, &mut app);
        click(&mut ctx, s.tr("请求完整测速", "Request full test"));
        ctx.frame(&mut target, &mut app);
        app.state.navigate(Page::Profiles);
        app.state.profile_page = ProfilePage::Create;
        app.state.profile_form.easytier.network = "friends".into();
        ctx.frame(&mut target, &mut app);
        click(&mut ctx, s.tr("保存网络", "Save network"));
        ctx.frame(&mut target, &mut app);
        app.state.navigate(Page::Settings);
        for page in [
            SettingsPage::General,
            SettingsPage::Network,
            SettingsPage::Logs,
        ] {
            app.state.settings_page = page;
            ctx.frame(&mut target, &mut app);
        }
    }
}

#[test]
fn all_pages_and_incoming_dialog_render_in_en_and_zh_cn() {
    for lang in [Language::En, Language::ZhCn] {
        let mut target = Offscreen::new(1060.0, 700.0, 1.0).expect("offscreen target");
        let mut ctx = Context::new(Theme::dark());
        let mut app = MeshLinkApp::new_headless(sample_state(lang));

        for page in [
            Page::Home,
            Page::Nodes,
            Page::SpeedTest,
            Page::Profiles,
            Page::Settings,
        ] {
            app.state.page = page;
            ctx.frame(&mut target, &mut app);
        }

        // Exercise Servers tab on Nodes page
        app.state.page = Page::Nodes;
        app.state.nodes_tab = NodesTab::Servers;
        ctx.frame(&mut target, &mut app);

        // Exercise incoming iperf3 approval dialog
        app.state.page = Page::Home;
        app.state.incoming_prompt = Some(PendingIperf3Prompt {
            request: IncomingIperf3Request {
                test_id: "test-123".to_string(),
                requester_nickname: "Alice".to_string(),
                requester_ip: Ipv4Addr::new(10, 126, 126, 2),
                protocol: SpeedtestProtocol::Udp,
                direction: SpeedtestDirection::Bidir,
                duration_secs: 5,
                parallel_streams: 2,
                udp_bitrate_bps: Some(50_000_000),
            },
            deadline: Instant::now() + Duration::from_secs(25),
        });
        ctx.frame(&mut target, &mut app);
        assert!(!target.snapshot().pixels.is_empty());
    }
}

#[test]
fn user_vnt_invite_profile_renders_without_panicking() {
    const USER_INVITE: &str = "meshlink://v1/eyJraW5kIjoiaW5saW5lIiwiY29uZmlnIjp7InNjaGVtYV92ZXJzaW9uIjoxLCJwcm9maWxlX2lkIjoiMzcwNjAwNjAtNjE1My00NjM0LWEzNDktZDY4OTRmZDIzM2QyIiwibmFtZSI6IlZOVC1HYW1lIiwiZGVzY3JpcHRpb24iOiIiLCJyZXZpc2lvbiI6MSwidXBkYXRlZF9hdCI6bnVsbCwiZW5naW5lIjoidm50IiwicG9sbF9pbnRlcnZhbF9zZWNzIjozMDAsInJwY19wb3J0IjoyNzQyMCwiZWFzeXRpZXIiOnsibmV0d29ya19uYW1lIjoibWVzaGxpbmstZ2FtaW5nIiwibmV0d29ya19zZWNyZXQiOiIiLCJwZWVycyI6W10sImRoY3AiOnRydWUsImlwdjRfY2lkciI6IjEwLjEyNi4xMjYuMC8yNCIsImxpc3RlbmVycyI6WyJ0Y3A6Ly8wLjAuMC4wOjExMDEwIiwidWRwOi8vMC4wLjAuMDoxMTAxMCJdLCJlbmFibGVfa2NwX3Byb3h5IjpmYWxzZSwiZW5hYmxlX3F1aWNfcHJveHkiOmZhbHNlLCJkaXNhYmxlX3AycCI6ZmFsc2UsImxhdGVuY3lfZmlyc3QiOnRydWUsImVuYWJsZV9lbmNyeXB0aW9uIjp0cnVlLCJtdHUiOjEzODB9LCJ2bnQiOnsibmV0d29ya19jb2RlIjoiMDVkOTVkMzMiLCJzZXJ2ZXJfYWRkcnMiOlsidm50Mi5ydXN0dm50LmNvbToyOTg3MiJdLCJwYXNzd29yZCI6IiIsImNlcnRfbW9kZSI6Imluc2VjdXJlIiwidWRwX3N0dW4iOltdLCJ0Y3Bfc3R1biI6W10sImNvbXByZXNzIjpmYWxzZSwiZmVjIjpmYWxzZSwibXR1IjoxMzgwfX19";

    let InviteLink::Inline { config } = InviteLink::parse(USER_INVITE).unwrap() else {
        panic!("expected inline invite link");
    };
    let mut cfg = AppConfig::default();
    let id = cfg.upsert_profile(MeshProfile::new_manual(*config));
    cfg.active_profile_id = Some(id);

    let mut target = Offscreen::new(1060.0, 700.0, 1.0).expect("offscreen target");
    let mut ctx = Context::new(Theme::dark());
    let mut app = MeshLinkApp::new_headless(AppState::new(cfg));

    for page in [Page::Home, Page::Nodes, Page::Profiles] {
        app.state.page = page;
        ctx.frame(&mut target, &mut app);
    }
    assert!(!target.snapshot().pixels.is_empty());
}

#[test]
fn record_snapshot_computes_deltas_without_initial_spike_and_clears() {
    let mut state = AppState::new(AppConfig::default());
    let base = Instant::now();

    let mut snap1 = MeshSnapshot {
        nodes: vec![NodeInfo {
            id: "peer-1".to_string(),
            hostname: "alice".to_string(),
            nickname: None,
            virtual_ip: Some(Ipv4Addr::new(10, 0, 0, 2)),
            is_self: false,
            is_online: true,
            nat_type: "FullCone".to_string(),
            route: RoutePath::Direct,
            reverse_route: None,
            latency_ms: Some(25.0),
            jitter_ms: None,
            packet_loss_pct: Some(0.0),
            traffic: TrafficStats {
                tx_bytes: 1_000_000,
                rx_bytes: 5_000_000,
                tx_bps: 0,
                rx_bps: 0,
            },
            engine_version: "v2.7.2".to_string(),
            meshlink_version: None,
            disallowed_as_relay: false,
        }],
        ..Default::default()
    };

    state.record_snapshot(&mut snap1, base);
    assert_eq!(snap1.nodes[0].traffic.tx_bps, 0);
    assert_eq!(snap1.nodes[0].traffic.rx_bps, 0);
    assert_eq!(state.mesh_history.back().unwrap().upload_bps, 0.0);

    let mut snap2 = snap1.clone();
    snap2.nodes[0].traffic.tx_bytes = 1_200_000;
    snap2.nodes[0].traffic.rx_bytes = 5_800_000;
    snap2.nodes[0].latency_ms = Some(30.0);
    snap2.nodes[0].packet_loss_pct = Some(2.5);
    state.record_snapshot(&mut snap2, base + Duration::from_secs(2));

    assert_eq!(snap2.nodes[0].traffic.tx_bps, 100_000);
    assert_eq!(snap2.nodes[0].traffic.rx_bps, 400_000);
    let last = state.mesh_history.back().unwrap();
    assert_eq!(last.upload_bps, 100_000.0);
    assert_eq!(last.download_bps, 400_000.0);
    assert_eq!(last.latency_ms, Some(30.0));
    assert_eq!(last.loss_pct, Some(2.5));

    state.clear_metrics();
    assert!(state.mesh_history.is_empty());
    assert!(state.peer_history.is_empty());
    assert!(state.prev_peer_bytes.is_empty());
}

#[test]
fn close_button_only_minimizes_when_connected_and_enabled() {
    let connected = ConnectionState::Connected {
        engine: EngineKind::EasyTier,
        virtual_ip: Some(Ipv4Addr::new(10, 0, 0, 1)),
    };
    let disconnected = ConnectionState::Disconnected;

    // Default pref is false -> always close
    assert!(!should_minimize_to_tray(
        Window::MAIN,
        false,
        false,
        true,
        &connected
    ));
    // Disconnected -> always close even if pref is true
    assert!(!should_minimize_to_tray(
        Window::MAIN,
        false,
        true,
        true,
        &disconnected
    ));
    // Force quit -> always close
    assert!(!should_minimize_to_tray(
        Window::MAIN,
        true,
        true,
        true,
        &connected
    ));
    // Connected + pref enabled + tray present -> minimize
    assert!(should_minimize_to_tray(
        Window::MAIN,
        false,
        true,
        true,
        &connected
    ));
}
