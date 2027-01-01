use async_trait::async_trait;
use meshlink_core::model::{
    EngineKind, PeerTelemetry, RouteHop, RoutePath, SpeedtestDirection, SpeedtestProtocol,
    SpeedtestSummary,
};
use meshlink_core::{
    IncomingIperf3Request, Iperf3Approval, RpcClient, RpcServer, RpcServerHandler,
    SpeedtestParams, run_client_test,
};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};

struct TestHandler {
    approve: bool,
    nickname: &'static str,
    completed: Arc<Mutex<Vec<(String, Option<SpeedtestSummary>, Option<String>)>>>,
}

#[async_trait]
impl RpcServerHandler for TestHandler {
    async fn telemetry_for(&self, requester_ip: Ipv4Addr) -> PeerTelemetry {
        PeerTelemetry {
            nickname: self.nickname.to_string(),
            app_version: "0.1.0".to_string(),
            engine: EngineKind::EasyTier,
            virtual_ip: Some(Ipv4Addr::LOCALHOST),
            nat_type: "FullCone".to_string(),
            uptime_secs: 42,
            tx_bytes: 1024,
            rx_bytes: 2048,
            route_to_requester: Some(RoutePath::Relayed {
                hops: vec![RouteHop {
                    id: "99".to_string(),
                    label: "relay-sg".to_string(),
                    virtual_ip: Some(requester_ip),
                    is_server: false,
                }],
            }),
        }
    }

    async fn request_iperf3_approval(&self, _request: IncomingIperf3Request) -> Iperf3Approval {
        if self.approve {
            Iperf3Approval::Accept
        } else {
            Iperf3Approval::Decline {
                reason: "in a ranked match".to_string(),
            }
        }
    }

    async fn on_iperf3_complete(
        &self,
        test_id: String,
        summary: Option<SpeedtestSummary>,
        error: Option<String>,
    ) {
        self.completed.lock().unwrap().push((test_id, summary, error));
    }
}

#[tokio::test]
async fn rpc_auth_rejection_telemetry_ping_and_iperf3_decline() {
    let completed = Arc::new(Mutex::new(Vec::new()));
    let handler = Arc::new(TestHandler {
        approve: false,
        nickname: "Bob",
        completed,
    });
    let server = RpcServer::start(Ipv4Addr::LOCALHOST, 0, "mesh-secret-1", handler)
        .await
        .unwrap();
    let addr = server.local_addr();

    // Wrong secret must be rejected via HMAC check.
    let bad_client = RpcClient::new("wrong-secret");
    let err = bad_client
        .fetch_telemetry(addr, Ipv4Addr::LOCALHOST)
        .await
        .expect_err("wrong secret should fail");
    assert!(
        err.to_string().to_ascii_lowercase().contains("hmac")
            || err.to_string().to_ascii_lowercase().contains("auth"),
        "unexpected error: {err:#}"
    );

    // Correct secret succeeds for telemetry (including reverse route), ping/jitter, and decline.
    let client = RpcClient::new("mesh-secret-1");
    let tel = client
        .fetch_telemetry(addr, Ipv4Addr::new(10, 126, 126, 2))
        .await
        .unwrap();
    assert_eq!(tel.nickname, "Bob");
    assert!(matches!(tel.route_to_requester, Some(RoutePath::Relayed { .. })));

    let ping = client.ping_probe(addr, 4).await.unwrap();
    assert_eq!(ping.samples_ms.len(), 4);
    assert_eq!(ping.loss_pct, 0.0);
    assert!(ping.rtt_ms >= 0.0);

    let decision = client
        .request_iperf3(
            addr,
            IncomingIperf3Request {
                test_id: "t-decline".to_string(),
                requester_nickname: "Alice".to_string(),
                requester_ip: Ipv4Addr::LOCALHOST,
                protocol: SpeedtestProtocol::Tcp,
                direction: SpeedtestDirection::Upload,
                duration_secs: 1,
                parallel_streams: 1,
                udp_bitrate_bps: None,
            },
        )
        .await
        .unwrap();
    assert!(!decision.accepted);
    assert!(decision.port.is_none());
    assert_eq!(decision.reason.as_deref(), Some("in a ranked match"));

    server.stop().await;
}

#[tokio::test]
async fn rpc_iperf3_accept_and_real_tcp_udp_transfer() {
    let completed = Arc::new(Mutex::new(Vec::new()));
    let handler = Arc::new(TestHandler {
        approve: true,
        nickname: "Charlie",
        completed: completed.clone(),
    });
    let server = RpcServer::start(Ipv4Addr::LOCALHOST, 0, "gaming-secret", handler)
        .await
        .unwrap();
    let addr = server.local_addr();
    let client = RpcClient::new("gaming-secret");

    // 1. TCP test negotiated over RPC v1 -> real embedded riperf3 transfer
    let tcp_decision = client
        .request_iperf3(
            addr,
            IncomingIperf3Request {
                test_id: "tcp-1".to_string(),
                requester_nickname: "Alice".to_string(),
                requester_ip: Ipv4Addr::LOCALHOST,
                protocol: SpeedtestProtocol::Tcp,
                direction: SpeedtestDirection::Upload,
                duration_secs: 1,
                parallel_streams: 1,
                udp_bitrate_bps: None,
            },
        )
        .await
        .unwrap();
    assert!(tcp_decision.accepted);
    let tcp_port = tcp_decision.port.expect("accepted test must return port");

    let tcp_out = run_client_test(
        &SpeedtestParams {
            target_label: "Charlie".to_string(),
            target_host: "127.0.0.1".to_string(),
            port: tcp_port,
            protocol: SpeedtestProtocol::Tcp,
            direction: SpeedtestDirection::Upload,
            duration_secs: 1,
            parallel_streams: 1,
            udp_bitrate_bps: None,
        },
        None,
    )
    .await
    .unwrap();
    assert!(
        tcp_out.summary.send_mbps > 0.0,
        "expected positive TCP throughput, got {:?}",
        tcp_out.summary
    );

    client
        .report_iperf3_complete(addr, "tcp-1".to_string(), Some(tcp_out.summary), None)
        .await
        .unwrap();
    assert_eq!(completed.lock().unwrap().len(), 1);

    // 2. UDP test negotiated over RPC v1 -> real embedded riperf3 transfer
    let udp_decision = client
        .request_iperf3(
            addr,
            IncomingIperf3Request {
                test_id: "udp-1".to_string(),
                requester_nickname: "Alice".to_string(),
                requester_ip: Ipv4Addr::LOCALHOST,
                protocol: SpeedtestProtocol::Udp,
                direction: SpeedtestDirection::Upload,
                duration_secs: 1,
                parallel_streams: 1,
                udp_bitrate_bps: Some(10_000_000),
            },
        )
        .await
        .unwrap();
    assert!(udp_decision.accepted);
    let udp_port = udp_decision.port.expect("accepted UDP test must return port");

    let udp_out = run_client_test(
        &SpeedtestParams {
            target_label: "Charlie".to_string(),
            target_host: "127.0.0.1".to_string(),
            port: udp_port,
            protocol: SpeedtestProtocol::Udp,
            direction: SpeedtestDirection::Upload,
            duration_secs: 1,
            parallel_streams: 1,
            udp_bitrate_bps: Some(10_000_000),
        },
        None,
    )
    .await
    .unwrap();
    assert!(
        udp_out.summary.send_mbps > 0.0,
        "expected positive UDP throughput, got {:?}",
        udp_out.summary
    );

    server.stop().await;
}
