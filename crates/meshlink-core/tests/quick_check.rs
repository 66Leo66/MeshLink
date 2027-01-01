use async_trait::async_trait;
use meshlink_core::model::PeerTelemetry;
use meshlink_core::rpc::{
    QUICK_CHECK_BYTES_PER_DIRECTION, QUICK_CHECK_RATE_MBPS, QuickCheckDecision, RpcPayload,
    derive_rpc_key,
    protocol::{read_frame, write_frame},
    sign_envelope, verify_envelope,
};
use meshlink_core::{
    IncomingIperf3Request, Iperf3Approval, QuickCheckAccess, QuickCheckError, QuickCheckPolicy,
    RpcClient, RpcServer, RpcServerHandler,
};
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
const SECRET: &str = "quick-check-local-test";

struct Peer(QuickCheckAccess);

#[async_trait]
impl RpcServerHandler for Peer {
    fn quick_check_access(&self, peer_ip: Ipv4Addr) -> QuickCheckAccess {
        assert_eq!(peer_ip, LOCAL);
        self.0
    }

    async fn telemetry_for(&self, _: Ipv4Addr) -> PeerTelemetry {
        unreachable!()
    }

    async fn request_iperf3_approval(&self, _: IncomingIperf3Request) -> Iperf3Approval {
        panic!("quick checks must not start an interactive iperf3 server")
    }
}

async fn server(access: QuickCheckAccess) -> RpcServer {
    RpcServer::start(LOCAL, 0, SECRET, Arc::new(Peer(access)))
        .await
        .unwrap()
}

#[tokio::test]
async fn quick_check_measures_both_directions_with_a_bounded_payload() {
    let server = server(QuickCheckAccess::Allowed).await;
    let addr = server.local_addr();
    let client = RpcClient::new(SECRET);
    assert_eq!(
        client.quick_check_access(addr).await.unwrap(),
        QuickCheckAccess::Allowed
    );
    let result = client.quick_check(addr, LOCAL).await.unwrap();
    assert_eq!(result.rtt_ms.len(), 8);
    assert!(result.rtt_ms.iter().all(|rtt| rtt.is_finite() && *rtt > 0.));
    for tp in [result.upload.unwrap(), result.download.unwrap()] {
        assert!(tp.bytes > 0 && tp.bytes <= QUICK_CHECK_BYTES_PER_DIRECTION);
        assert!(tp.mbps() > 0. && tp.mbps() <= QUICK_CHECK_RATE_MBPS as f64);
    }
    assert!(matches!(
        client.quick_check(addr, LOCAL).await,
        Err(QuickCheckError::Cooldown)
    ));
    assert!(client.ping_probe(addr, 1).await.is_ok());
    server.stop().await;
}

#[tokio::test]
async fn opt_out_never_launches_the_data_phase() {
    let server = server(QuickCheckAccess::Disabled).await;
    let addr = server.local_addr();
    let client = RpcClient::new(SECRET);
    assert_eq!(
        client.quick_check_access(addr).await.unwrap(),
        QuickCheckAccess::Disabled
    );
    assert!(matches!(
        client.quick_check(addr, LOCAL).await,
        Err(QuickCheckError::Unavailable)
    ));
    server.stop().await;
}

#[tokio::test]
async fn a_pending_check_is_exclusive_and_does_not_outlive_the_session() {
    use tokio::io::AsyncReadExt;
    let server = server(QuickCheckAccess::Allowed).await;
    let addr = server.local_addr();
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let key = derive_rpc_key(SECRET);
    write_frame(
        &mut stream,
        &sign_envelope(RpcPayload::QuickCheckRequest, &key).unwrap(),
    )
    .await
    .unwrap();
    let reply = read_frame(&mut stream).await.unwrap();
    verify_envelope(&reply, &key).unwrap();
    assert!(matches!(
        reply.payload,
        RpcPayload::QuickCheckReply {
            decision: QuickCheckDecision::Accepted
        }
    ));
    assert!(matches!(
        RpcClient::new(SECRET).quick_check(addr, LOCAL).await,
        Err(QuickCheckError::Busy)
    ));
    server.stop().await;
    assert!(
        tokio::time::timeout(Duration::from_secs(2), stream.read_u8())
            .await
            .unwrap()
            .is_err()
    );
}

#[test]
fn upgrading_does_not_enable_unattended_checks_on_open_networks() {
    let old: meshlink_core::AppPreferences = toml::from_str("nickname = 'Alice'").unwrap();
    assert!(!old.quick_checks.allows(false));
    assert!(old.quick_checks.allows(true));
    assert!(QuickCheckPolicy::AllNetworks.allows(false));
    assert!(!QuickCheckPolicy::Off.allows(true));
}
