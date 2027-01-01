use meshlink_core::engine::vnt::VntEngine;
use meshlink_core::{VntCertMode, VntProfileConfig};
use rustp2p_core::route_table::{Protocol, RouteKey};
use std::collections::HashSet;
use std::net::Ipv4Addr;
use vnt_core::context::config::DeviceMode;
use vnt_core::internal_bench::{Route, RouteTable};
use vnt_core::tls::verifier::CertValidationMode;

#[test]
fn vnt_engine_builds_valid_config_for_no_tun_and_tun_modes() {
    let mut profile = VntProfileConfig {
        network_code: "friends-vnt".to_string(),
        server_addrs: vec!["tcp://127.0.0.1:29872".to_string()],
        password: "secret".to_string(),
        cert_mode: VntCertMode::Strict,
        udp_stun: vec!["stun.example.com:3478".to_string()],
        tcp_stun: vec![],
        compress: true,
        fec: true,
        mtu: 1400,
    };
    let no_tun_cfg = VntEngine::build_vnt_config(
        &profile,
        "alice-pc",
        Some(Ipv4Addr::new(10, 26, 0, 10)),
        true,
    )
    .unwrap();
    assert_eq!(no_tun_cfg.device_mode, DeviceMode::No);
    assert_eq!(no_tun_cfg.network_code, "friends-vnt");
    assert_eq!(no_tun_cfg.password.as_deref(), Some("secret"));
    assert_eq!(no_tun_cfg.cert_mode, CertValidationMode::Standard);
    assert!(no_tun_cfg.compress);
    assert!(no_tun_cfg.fec);
    assert_eq!(no_tun_cfg.mtu, Some(1400));
    assert_eq!(no_tun_cfg.ip.unwrap().ip(), Ipv4Addr::new(10, 26, 0, 10));

    profile.compress = false;
    let tun_cfg = VntEngine::build_vnt_config(&profile, "alice-pc", None, false).unwrap();
    assert_eq!(tun_cfg.device_mode, DeviceMode::Tun);
    assert!(!tun_cfg.compress);
}

#[test]
fn vnt_route_table_enforces_client_side_relay_blacklist_while_preserving_direct() {
    let table = RouteTable::new();
    let relay_b = Ipv4Addr::new(10, 26, 0, 2);
    let target_c = Ipv4Addr::new(10, 26, 0, 3);
    let relay_d = Ipv4Addr::new(10, 26, 0, 4);

    let key_b = RouteKey::new(
        Protocol::UDP,
        "127.0.0.1:4100".parse().unwrap(),
        "127.0.0.1:4200".parse().unwrap(),
    );
    let key_d = RouteKey::new(
        Protocol::UDP,
        "127.0.0.1:4101".parse().unwrap(),
        "127.0.0.1:4201".parse().unwrap(),
    );

    // Register direct owners for RelayB and RelayD.
    table.add_owner_route(relay_b, key_b);
    table.add_owner_route(relay_d, key_d);

    // Add 2-hop relay routes to C: RelayB has better RTT (10ms) than RelayD (40ms).
    table.add_gossip_relay_route(target_c, Route::from(key_b, 2, 10));
    table.add_gossip_relay_route(target_c, Route::from(key_d, 2, 40));

    // Before blacklist: C picks RelayB (lower RTT).
    let initial = table.get_route_by_id(&target_c).unwrap();
    assert_eq!(table.route_owner(&initial.route_key()), Some(relay_b));

    // Disallow RelayB as transit relay -> C MUST switch to RelayD!
    table.set_disallowed_relay_peers(HashSet::from([relay_b]));
    let rerouted = table.get_route_by_id(&target_c).unwrap();
    assert_eq!(table.route_owner(&rerouted.route_key()), Some(relay_d));

    // Direct route to RelayB itself MUST still work.
    let direct_b = table.get_route_by_id(&relay_b).unwrap();
    assert!(direct_b.is_direct());
    assert_eq!(table.route_owner(&direct_b.route_key()), Some(relay_b));

    // Broadcast routes to C must NOT include RelayB.
    let bcast = table.broadcast_routes();
    let c_bcast = bcast
        .iter()
        .find(|(ip, _)| *ip == target_c)
        .map(|(_, cands)| cands.clone())
        .unwrap_or_default();
    assert!(c_bcast.iter().all(|(owner, _)| *owner != relay_b));
    assert!(c_bcast.iter().any(|(owner, _)| *owner == relay_d));

    // Direct opportunity-forwarding candidate for C must NOT pick RelayB.
    let (cand_ip, _) = table.direct_candidate(target_c, None).unwrap();
    assert_eq!(cand_ip, relay_d);

    // Disallow BOTH relays -> C becomes unreachable while both relays stay direct!
    table.set_disallowed_relay_peers(HashSet::from([relay_b, relay_d]));
    assert!(table.get_route_by_id(&target_c).is_err());
    assert!(table.get_route_by_id(&relay_b).unwrap().is_direct());
    assert!(table.get_route_by_id(&relay_d).unwrap().is_direct());
}

#[tokio::test]
async fn vnt_engine_starts_and_stops_with_real_invite_profile() {
    use meshlink_core::engine::{EngineStartSpec, MeshEngine};
    use meshlink_core::{EngineKind, InviteLink};
    use std::collections::BTreeSet;

    const USER_INVITE: &str = "meshlink://v1/eyJraW5kIjoiaW5saW5lIiwiY29uZmlnIjp7InNjaGVtYV92ZXJzaW9uIjoxLCJwcm9maWxlX2lkIjoiMzcwNjAwNjAtNjE1My00NjM0LWEzNDktZDY4OTRmZDIzM2QyIiwibmFtZSI6IlZOVC1HYW1lIiwiZGVzY3JpcHRpb24iOiIiLCJyZXZpc2lvbiI6MSwidXBkYXRlZF9hdCI6bnVsbCwiZW5naW5lIjoidm50IiwicG9sbF9pbnRlcnZhbF9zZWNzIjozMDAsInJwY19wb3J0IjoyNzQyMCwiZWFzeXRpZXIiOnsibmV0d29ya19uYW1lIjoibWVzaGxpbmstZ2FtaW5nIiwibmV0d29ya19zZWNyZXQiOiIiLCJwZWVycyI6W10sImRoY3AiOnRydWUsImlwdjRfY2lkciI6IjEwLjEyNi4xMjYuMC8yNCIsImxpc3RlbmVycyI6WyJ0Y3A6Ly8wLjAuMC4wOjExMDEwIiwidWRwOi8vMC4wLjAuMDoxMTAxMCJdLCJlbmFibGVfa2NwX3Byb3h5IjpmYWxzZSwiZW5hYmxlX3F1aWNfcHJveHkiOmZhbHNlLCJkaXNhYmxlX3AycCI6ZmFsc2UsImxhdGVuY3lfZmlyc3QiOnRydWUsImVuYWJsZV9lbmNyeXB0aW9uIjp0cnVlLCJtdHUiOjEzODB9LCJ2bnQiOnsibmV0d29ya19jb2RlIjoiMDVkOTVkMzMiLCJzZXJ2ZXJfYWRkcnMiOlsidm50Mi5ydXN0dm50LmNvbToyOTg3MiJdLCJwYXNzd29yZCI6IiIsImNlcnRfbW9kZSI6Imluc2VjdXJlIiwidWRwX3N0dW4iOltdLCJ0Y3Bfc3R1biI6W10sImNvbXByZXNzIjpmYWxzZSwiZmVjIjpmYWxzZSwibXR1IjoxMzgwfX19";

    let InviteLink::Inline { config } = InviteLink::parse(USER_INVITE).unwrap() else {
        panic!("expected inline invite link");
    };
    let mut vnt_cfg = config.vnt.clone().expect("vnt config present");
    assert_eq!(vnt_cfg.network_code, "05d95d33");
    // Point to localhost so the test stays completely offline/deterministic.
    vnt_cfg.server_addrs = vec!["127.0.0.1:29872".to_string()];

    let mut engine = VntEngine::new();
    let spec = EngineStartSpec {
        engine: EngineKind::Vnt,
        hostname: "player-one-with-a-very-long-display-name-0123456789abcdefghijklmnopqrstuvwxyz"
            .to_string(),
        static_ipv4: None,
        no_tun: true,
        easytier: config.easytier,
        vnt: Some(vnt_cfg),
        disallowed_relays: BTreeSet::new(),
    };

    engine
        .start(spec)
        .await
        .expect("VNT engine should start without panicking");
    let snap = engine.snapshot().await.expect("snapshot should succeed");
    assert_eq!(snap.engine, EngineKind::Vnt);
    engine
        .set_disallowed_relays(BTreeSet::from(["10.26.0.2".to_string()]))
        .await
        .expect("relay blacklist update should succeed");
    engine.stop().await.expect("VNT engine should stop cleanly");
}
