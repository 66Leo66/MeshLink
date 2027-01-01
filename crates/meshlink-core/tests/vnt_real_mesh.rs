use meshlink_core::engine::vnt::VntEngine;
use meshlink_core::{VntCertMode, VntProfileConfig};
use rustp2p_core::route_table::{Protocol, RouteKey};
use std::collections::HashSet;
use std::net::Ipv4Addr;
use vnt_core::context::config::DeviceMode;
use vnt_core::tls::verifier::CertValidationMode;
use vnt_core::internal_bench::{Route, RouteTable};

#[test]
fn vnt_engine_builds_valid_config_for_no_tun_and_tun_modes() {
    let profile = VntProfileConfig {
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

    let tun_cfg = VntEngine::build_vnt_config(&profile, "alice-pc", None, false).unwrap();
    assert_eq!(tun_cfg.device_mode, DeviceMode::Tun);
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
