use meshlink_core::engine::easytier::EasyTierEngine;
use meshlink_core::{EasyTierProfileConfig, EngineKind, EngineStartSpec, MeshEngine, RoutePath};
use std::collections::BTreeSet;
use std::net::{Ipv4Addr, TcpListener};
use std::time::Duration;

fn free_loopback_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn make_spec(
    hostname: &str,
    ip: Ipv4Addr,
    network_name: &str,
    listen_port: Option<u16>,
    peers: Vec<String>,
) -> EngineStartSpec {
    let listeners = listen_port
        .map(|p| vec![format!("tcp://127.0.0.1:{p}")])
        .unwrap_or_default();

    EngineStartSpec {
        engine: EngineKind::EasyTier,
        hostname: hostname.to_string(),
        static_ipv4: Some(ip),
        no_tun: true,
        easytier: Some(EasyTierProfileConfig {
            network_name: network_name.to_string(),
            network_secret: "meshlink-test-secret".to_string(),
            peers,
            dhcp: false,
            ipv4_cidr: Some(format!("{ip}/24")),
            listeners,
            enable_kcp_proxy: false,
            enable_quic_proxy: false,
            enable_fec: false,
            compress: true,
            disable_p2p: true,
            latency_first: false,
            enable_encryption: true,
            mtu: 1380,
        }),
        vnt: None,
        disallowed_relays: BTreeSet::new(),
    }
}

async fn wait_for_node(
    engine: &EasyTierEngine,
    target_ip: Ipv4Addr,
    timeout: Duration,
) -> meshlink_core::NodeInfo {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Ok(snap) = engine.snapshot().await
            && let Some(node) = snap
                .nodes
                .into_iter()
                .find(|n| n.virtual_ip == Some(target_ip))
        {
            return node;
        }
        if tokio::time::Instant::now() >= deadline {
            let snap = engine.snapshot().await.unwrap();
            let raw_peers = engine
                .raw_instance()
                .unwrap()
                .peer_manager()
                .list_peer_snapshots()
                .await;
            let raw_routes = engine
                .raw_instance()
                .unwrap()
                .peer_manager()
                .list_route_snapshots()
                .await;
            panic!(
                "timed out waiting for EasyTier node {target_ip}\nraw_peers: {raw_peers:#?}\nraw_routes: {raw_routes:#?}\nsnap: {snap:#?}"
            );
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_port_joins_an_existing_mesh_with_a_custom_dhcp_subnet() {
    let net = format!("meshlink-join-{}", uuid::Uuid::new_v4().simple());
    let ip = Ipv4Addr::new(10, 182, 34, 1);
    let port = free_loopback_port();
    let mut host = EasyTierEngine::new();
    let mut client = EasyTierEngine::new();
    host.start(make_spec("existing-host", ip, &net, Some(port), vec![]))
        .await
        .unwrap();
    let mut join = make_spec(
        "new-player",
        ip,
        &net,
        None,
        vec![format!("127.0.0.1:{port}")],
    );
    join.static_ipv4 = None;
    let config = join.easytier.as_mut().unwrap();
    config.dhcp = true;
    config.ipv4_cidr = Some("10.182.34.0/24".into());
    client.start(join).await.unwrap();
    {
        let instance = client.raw_instance().unwrap();
        let runtime = instance.runtime_handle().expect("EasyTier data plane");
        assert_eq!(
            runtime.runtime_flavor(),
            tokio::runtime::RuntimeFlavor::MultiThread
        );
        assert_eq!(runtime.metrics().num_workers(), 2);
        assert_ne!(runtime.id(), tokio::runtime::Handle::current().id());
    }
    let peer = wait_for_node(&client, ip, Duration::from_secs(25)).await;
    assert_eq!(peer.hostname, "existing-host");
    let snap = client.snapshot().await.unwrap();
    assert_eq!(snap.servers.len(), 1);
    assert!(snap.servers[0].connected);
    client.stop().await.unwrap();
    host.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn easytier_real_mesh_reroutes_when_transit_relay_disallowed() {
    let net_name = format!("meshlink-test-{}", uuid::Uuid::new_v4().simple());

    let port_b = free_loopback_port();
    let port_d = free_loopback_port();
    let ip_a = Ipv4Addr::new(10, 200, 1, 1);
    let ip_b = Ipv4Addr::new(10, 200, 1, 2);
    let ip_c = Ipv4Addr::new(10, 200, 1, 3);
    let ip_d = Ipv4Addr::new(10, 200, 1, 4);

    let mut relay_b = EasyTierEngine::new();
    let mut relay_d = EasyTierEngine::new();
    let mut node_a = EasyTierEngine::new();
    let mut node_c = EasyTierEngine::new();

    relay_b
        .start(make_spec("relay-b", ip_b, &net_name, Some(port_b), vec![]))
        .await
        .expect("relay_b start");
    relay_d
        .start(make_spec("relay-d", ip_d, &net_name, Some(port_d), vec![]))
        .await
        .expect("relay_d start");

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", port_b))
            .await
            .is_ok(),
        "relay_b is not listening on 127.0.0.1:{port_b}"
    );
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", port_d))
            .await
            .is_ok(),
        "relay_d is not listening on 127.0.0.1:{port_d}"
    );

    let relay_urls = vec![
        format!("tcp://127.0.0.1:{port_b}"),
        format!("tcp://127.0.0.1:{port_d}"),
    ];
    node_a
        .start(make_spec(
            "node-a",
            ip_a,
            &net_name,
            None,
            relay_urls.clone(),
        ))
        .await
        .expect("node_a start");
    node_c
        .start(make_spec("node-c", ip_c, &net_name, None, relay_urls))
        .await
        .expect("node_c start");

    // Wait for A to discover both relays and node C via one of the relays.
    let node_b_view = wait_for_node(&node_a, ip_b, Duration::from_secs(20)).await;
    let node_d_view = wait_for_node(&node_a, ip_d, Duration::from_secs(20)).await;
    let node_c_view = wait_for_node(&node_a, ip_c, Duration::from_secs(20)).await;

    let snapshot = node_a.snapshot().await.unwrap();
    assert_eq!(snapshot.servers.len(), 2);
    assert!(
        snapshot.servers.iter().all(|server| server.connected),
        "{:?}",
        snapshot.servers
    );
    let id_b = node_b_view.id.clone();
    let id_d = node_d_view.id.clone();
    assert_eq!(node_b_view.route, RoutePath::Direct);
    assert_eq!(node_d_view.route, RoutePath::Direct);

    let initial_relay_id = match &node_c_view.route {
        RoutePath::Relayed { hops } => {
            assert_eq!(hops.len(), 1, "expected 1 relay hop, got {hops:?}");
            hops[0].id.clone()
        }
        other => panic!("expected A -> C to be Relayed, got {other:?}"),
    };
    assert!(
        initial_relay_id == id_b || initial_relay_id == id_d,
        "unexpected relay id {initial_relay_id} (b={id_b}, d={id_d})"
    );
    let expected_backup_id = if initial_relay_id == id_b {
        id_d.clone()
    } else {
        id_b.clone()
    };

    // Disallow the currently active relay on A -> must immediately switch to backup relay!
    node_a
        .set_disallowed_relays(BTreeSet::from([initial_relay_id.clone()]))
        .await
        .unwrap();

    let snap_after_block_one = node_a.snapshot().await.unwrap();
    let c_after = snap_after_block_one
        .nodes
        .iter()
        .find(|n| n.virtual_ip == Some(ip_c))
        .expect("C must still be reachable via backup relay");
    match &c_after.route {
        RoutePath::Relayed { hops } => {
            assert_eq!(hops.len(), 1);
            assert_eq!(
                hops[0].id, expected_backup_id,
                "expected reroute to backup relay {expected_backup_id}, got {:?}",
                hops
            );
        }
        other => panic!("expected rerouted Relayed path, got {other:?}"),
    }

    // Disallowed relay itself MUST still remain directly reachable.
    let blocked_relay_view = snap_after_block_one
        .nodes
        .iter()
        .find(|n| n.id == initial_relay_id)
        .expect("disallowed relay must stay directly reachable");
    assert_eq!(blocked_relay_view.route, RoutePath::Direct);
    assert!(blocked_relay_view.disallowed_as_relay);

    // Disallow BOTH relays -> C becomes unreachable while both relays stay directly reachable!
    node_a
        .set_disallowed_relays(BTreeSet::from([id_b.clone(), id_d.clone()]))
        .await
        .unwrap();

    let snap_after_block_both = node_a.snapshot().await.unwrap();
    assert!(
        snap_after_block_both
            .nodes
            .iter()
            .all(|n| n.virtual_ip != Some(ip_c)),
        "C must not be reachable when all relays are disallowed"
    );
    assert_eq!(
        snap_after_block_both
            .nodes
            .iter()
            .find(|n| n.id == id_b)
            .map(|n| &n.route),
        Some(&RoutePath::Direct)
    );
    assert_eq!(
        snap_after_block_both
            .nodes
            .iter()
            .find(|n| n.id == id_d)
            .map(|n| &n.route),
        Some(&RoutePath::Direct)
    );

    node_a.stop().await.unwrap();
    node_c.stop().await.unwrap();
    relay_b.stop().await.unwrap();
    relay_d.stop().await.unwrap();
}
