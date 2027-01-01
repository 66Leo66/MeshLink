use cpui::{Context, Offscreen, Theme};
use meshlink_app::state::{AppState, NodesTab, Page, PendingIperf3Prompt};
use meshlink_app::MeshLinkApp;
use meshlink_core::{
    AppConfig, ConnectionState, EngineKind, HostedConfig, IncomingIperf3Request, MeshProfile,
    MeshSnapshot, NodeInfo, RouteHop, RoutePath, ServerInfo, SpeedtestDirection,
    SpeedtestProtocol, SpeedtestSample, SpeedtestSummary, TrafficStats,
};
use std::net::Ipv4Addr;

fn sample_state() -> AppState {
    let mut cfg = AppConfig::default();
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
                meshlink_version: Some("0.1.0".to_string()),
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
                packet_loss_pct: Some(0.0),
                traffic: TrafficStats {
                    tx_bytes: 1_500_000,
                    rx_bytes: 2_800_000,
                    tx_bps: 0,
                    rx_bps: 0,
                },
                engine_version: "v2.7.2".to_string(),
                meshlink_version: Some("0.1.0".to_string()),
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
        SpeedtestSample { elapsed_secs: 1.0, mbps: 140.0 },
        SpeedtestSample { elapsed_secs: 2.0, mbps: 185.0 },
        SpeedtestSample { elapsed_secs: 3.0, mbps: 192.0 },
        SpeedtestSample { elapsed_secs: 4.0, mbps: 188.0 },
    ];
    state.speedtest.latest_result = state.config.speedtest_history.first().cloned();
    state.push_log("Connected to Friday Squad LAN");
    state
}

#[test]
fn all_pages_and_incoming_dialog_render_offscreen_without_panicking() {
    let mut target = Offscreen::new(1060.0, 700.0, 1.0).expect("offscreen target");
    let mut ctx = Context::new(Theme::dark());
    let mut app = MeshLinkApp::new_headless(sample_state());

    let pages = [
        Page::Home,
        Page::Nodes,
        Page::SpeedTest,
        Page::Profiles,
        Page::Settings,
    ];
    for page in pages {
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
        seconds_left: 25,
    });
    ctx.frame(&mut target, &mut app);
    assert!(!target.snapshot().pixels.is_empty());
}
