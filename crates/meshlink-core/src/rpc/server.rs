use crate::model::{PeerTelemetry, SpeedtestSummary};
use crate::rpc::protocol::{
    IncomingIperf3Request, Iperf3Approval, RpcPayload, derive_rpc_key, now_micros, read_frame,
    sign_envelope, verify_envelope, write_frame,
};
use crate::rpc::quick::{QuickCheckAccess, QuickCheckGate};
use crate::speedtest::{pick_ephemeral_port, run_one_shot_server};
use anyhow::Context;
use async_trait::async_trait;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[async_trait]
pub trait RpcServerHandler: Send + Sync + 'static {
    fn quick_check_access(&self, _peer_ip: Ipv4Addr) -> QuickCheckAccess {
        QuickCheckAccess::Disabled
    }
    async fn telemetry_for(&self, requester_ip: Ipv4Addr) -> PeerTelemetry;
    async fn request_iperf3_approval(&self, request: IncomingIperf3Request) -> Iperf3Approval;
    async fn on_iperf3_complete(
        &self,
        _test_id: String,
        _summary: Option<SpeedtestSummary>,
        _error: Option<String>,
    ) {
    }
}

pub struct RpcServer {
    local_addr: SocketAddr,
    cancel: CancellationToken,
    join: tokio::task::JoinHandle<()>,
}

impl RpcServer {
    pub async fn start(
        bind_ip: Ipv4Addr,
        port: u16,
        network_secret: &str,
        handler: Arc<dyn RpcServerHandler>,
    ) -> anyhow::Result<Self> {
        let listener = TcpListener::bind((bind_ip, port))
            .await
            .with_context(|| format!("failed to bind MeshLink RPC server on {bind_ip}:{port}"))?;
        let local_addr = listener.local_addr()?;
        let key = derive_rpc_key(network_secret);
        let cancel = CancellationToken::new();
        let loop_cancel = cancel.clone();
        let quick_gate = Arc::new(QuickCheckGate::default());

        let join = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = loop_cancel.cancelled() => break,
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, peer_addr)) => {
                                let handler = handler.clone();
                                let quick_gate = quick_gate.clone();
                                let cancelled = loop_cancel.clone();
                                tokio::spawn(async move {
                                    if let Some(Err(err)) = cancelled.run_until_cancelled(
                                        handle_conn(stream, peer_addr, bind_ip, &key, handler, &quick_gate)
                                    ).await {
                                        log::debug!("MeshLink RPC connection from {peer_addr} ended: {err:#}");
                                    }
                                });
                            }
                            Err(err) => {
                                log::warn!("MeshLink RPC accept error: {err}");
                                break;
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            local_addr,
            cancel,
            join,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub async fn stop(self) {
        self.cancel.cancel();
        let _ = self.join.await;
    }
}

async fn handle_conn(
    mut stream: TcpStream,
    peer_addr: SocketAddr,
    bind_ip: Ipv4Addr,
    key: &[u8; 32],
    handler: Arc<dyn RpcServerHandler>,
    quick_gate: &QuickCheckGate,
) -> anyhow::Result<()> {
    let io_timeout = Duration::from_secs(3);
    let env = tokio::time::timeout(io_timeout, read_frame(&mut stream)).await??;
    let quick_access = || match peer_addr.ip() {
        std::net::IpAddr::V4(ip) => handler.quick_check_access(ip),
        _ => QuickCheckAccess::Disabled,
    };
    if let Err(err) = verify_envelope(&env, key) {
        let reply = sign_envelope(
            RpcPayload::Error {
                code: "auth_failed".to_string(),
                message: err.to_string(),
            },
            key,
        )?;
        let _ = tokio::time::timeout(io_timeout, write_frame(&mut stream, &reply)).await;
        return Err(err);
    }

    let response_payload = match env.payload {
        RpcPayload::Hello { .. } => {
            let tel = handler.telemetry_for(bind_ip).await;
            RpcPayload::TelemetrySnapshot { telemetry: tel }
        }
        RpcPayload::TelemetryRequest { requester_ip } => {
            let tel = handler.telemetry_for(requester_ip).await;
            RpcPayload::TelemetrySnapshot { telemetry: tel }
        }
        RpcPayload::QuickCheckCapabilities => RpcPayload::QuickCheckCapability {
            access: quick_access(),
        },
        RpcPayload::QuickCheckRequest => {
            return quick_gate.serve(&mut stream, key, quick_access()).await;
        }
        RpcPayload::Ping { seq, sent_at_us } => RpcPayload::Pong {
            seq,
            sent_at_us,
            peer_rx_us: now_micros(),
        },
        RpcPayload::Iperf3Request {
            test_id,
            requester_nickname,
            requester_ip,
            protocol,
            direction,
            duration_secs,
            parallel_streams,
            udp_bitrate_bps,
        } => {
            let req = IncomingIperf3Request {
                test_id: test_id.clone(),
                requester_nickname,
                requester_ip,
                protocol,
                direction,
                duration_secs,
                parallel_streams,
                udp_bitrate_bps,
            };
            match handler.request_iperf3_approval(req).await {
                Iperf3Approval::Accept => match pick_ephemeral_port(bind_ip) {
                    Ok(port) => {
                        let (ready_tx, ready_rx) = oneshot::channel();
                        let max_dur =
                            u32::try_from(duration_secs.saturating_add(15).clamp(20, 180))
                                .unwrap_or(60);
                        tokio::spawn(async move {
                            let _ = ready_tx.send(());
                            if let Err(err) =
                                run_one_shot_server(bind_ip, port, 15, max_dur, None).await
                            {
                                log::warn!(
                                    "one-shot riperf3 server on {bind_ip}:{port} failed: {err:#}"
                                );
                            }
                        });
                        let _ = ready_rx.await;
                        // Give the spawned task a brief tick to bind the TCP listener.
                        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                        RpcPayload::Iperf3Decision {
                            test_id,
                            accepted: true,
                            port: Some(port),
                            reason: None,
                        }
                    }
                    Err(err) => RpcPayload::Iperf3Decision {
                        test_id,
                        accepted: false,
                        port: None,
                        reason: Some(format!("failed to open test port: {err}")),
                    },
                },
                Iperf3Approval::Decline { reason } => RpcPayload::Iperf3Decision {
                    test_id,
                    accepted: false,
                    port: None,
                    reason: Some(reason),
                },
            }
        }
        RpcPayload::Iperf3Complete {
            test_id,
            summary,
            error,
        } => {
            handler
                .on_iperf3_complete(test_id.clone(), summary, error)
                .await;
            RpcPayload::Error {
                code: "ok".to_string(),
                message: "recorded".to_string(),
            }
        }
        other => RpcPayload::Error {
            code: "unexpected_payload".to_string(),
            message: format!("unexpected request payload: {other:?}"),
        },
    };

    let reply = sign_envelope(response_payload, key)?;
    tokio::time::timeout(io_timeout, write_frame(&mut stream, &reply)).await??;
    Ok(())
}
