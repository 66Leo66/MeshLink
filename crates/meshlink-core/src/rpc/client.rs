use crate::model::{PeerTelemetry, SpeedtestSummary};
use crate::rpc::protocol::{
    IncomingIperf3Request, RpcPayload, derive_rpc_key, now_micros, read_frame, sign_envelope,
    verify_envelope, write_frame,
};
use crate::rpc::quick::{
    self, QuickCheckAccess, QuickCheckDecision, QuickCheckError, QuickCheckReport,
};
use anyhow::{Context, bail};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpStream;

#[derive(Debug, Clone)]
pub struct PingProbeResult {
    pub rtt_ms: f64,
    pub jitter_ms: f64,
    pub loss_pct: f64,
    pub samples_ms: Vec<f64>,
}

#[derive(Debug, Clone)]
pub struct Iperf3DecisionResult {
    pub accepted: bool,
    pub port: Option<u16>,
    pub reason: Option<String>,
}

#[derive(Clone)]
pub struct RpcClient {
    key: [u8; 32],
    timeout: Duration,
}

impl RpcClient {
    pub fn new(network_secret: &str) -> Self {
        Self {
            key: derive_rpc_key(network_secret),
            timeout: Duration::from_secs(45),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    async fn call(&self, addr: SocketAddr, payload: RpcPayload) -> anyhow::Result<RpcPayload> {
        tokio::time::timeout(self.timeout, async {
            let mut stream = TcpStream::connect(addr)
                .await
                .with_context(|| format!("failed to connect to MeshLink peer RPC at {addr}"))?;
            let env = sign_envelope(payload, &self.key)?;
            write_frame(&mut stream, &env).await?;
            let reply = read_frame(&mut stream).await?;
            verify_envelope(&reply, &self.key)?;
            Ok(reply.payload)
        })
        .await
        .with_context(|| format!("MeshLink RPC request to {addr} timed out"))?
    }

    pub async fn fetch_telemetry(
        &self,
        addr: SocketAddr,
        requester_ip: std::net::Ipv4Addr,
    ) -> anyhow::Result<PeerTelemetry> {
        match self
            .call(addr, RpcPayload::TelemetryRequest { requester_ip })
            .await?
        {
            RpcPayload::TelemetrySnapshot { telemetry } => Ok(telemetry),
            RpcPayload::Error { code, message } => bail!("RPC error [{code}]: {message}"),
            other => bail!("unexpected RPC telemetry reply: {other:?}"),
        }
    }

    pub async fn quick_check_access(&self, addr: SocketAddr) -> anyhow::Result<QuickCheckAccess> {
        match self.call(addr, RpcPayload::QuickCheckCapabilities).await? {
            RpcPayload::QuickCheckCapability { access } => Ok(access),
            _ => bail!("unexpected quick check capability reply"),
        }
    }

    pub async fn quick_check(
        &self,
        addr: SocketAddr,
        bind_ip: std::net::Ipv4Addr,
    ) -> Result<QuickCheckReport, QuickCheckError> {
        tokio::time::timeout(self.timeout.min(quick::DEADLINE), async {
            let socket = tokio::net::TcpSocket::new_v4().context("open quick check socket")?;
            socket
                .bind(SocketAddr::from((bind_ip, 0)))
                .context("bind quick check source")?;
            let mut stream = socket.connect(addr).await.context("connect quick check")?;
            stream
                .set_nodelay(true)
                .context("set quick check socket options")?;
            let request = sign_envelope(RpcPayload::QuickCheckRequest, &self.key)?;
            write_frame(&mut stream, &request).await?;
            let reply = read_frame(&mut stream).await?;
            verify_envelope(&reply, &self.key)?;
            match reply.payload {
                RpcPayload::QuickCheckReply {
                    decision: QuickCheckDecision::Accepted,
                } => Ok(quick::measure(&mut stream, &self.key).await?),
                RpcPayload::QuickCheckReply {
                    decision: QuickCheckDecision::Busy,
                } => Err(QuickCheckError::Busy),
                RpcPayload::QuickCheckReply {
                    decision: QuickCheckDecision::Cooldown,
                } => Err(QuickCheckError::Cooldown),
                _ => Err(QuickCheckError::Unavailable),
            }
        })
        .await
        .context("quick check timed out")?
    }

    pub async fn ping_probe(
        &self,
        addr: SocketAddr,
        count: u32,
    ) -> anyhow::Result<PingProbeResult> {
        let count = count.clamp(1, 20);
        let mut samples = Vec::new();
        for seq in 0..count {
            let sent = now_micros();
            let reply = self
                .call(
                    addr,
                    RpcPayload::Ping {
                        seq: u64::from(seq),
                        sent_at_us: sent,
                    },
                )
                .await;
            if let Ok(RpcPayload::Pong { sent_at_us, .. }) = reply {
                let rtt_us = now_micros().saturating_sub(sent_at_us);
                samples.push(rtt_us as f64 / 1000.0);
            }
            if seq + 1 < count {
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
        }

        if samples.is_empty() {
            bail!("all {count} ping probes to {addr} failed");
        }
        let avg = samples.iter().sum::<f64>() / samples.len() as f64;
        let jitter = if samples.len() >= 2 {
            let diffs: f64 = samples.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
            diffs / (samples.len() - 1) as f64
        } else {
            0.0
        };
        let loss_pct = ((count as usize - samples.len()) as f64 / count as f64) * 100.0;
        Ok(PingProbeResult {
            rtt_ms: avg,
            jitter_ms: jitter,
            loss_pct,
            samples_ms: samples,
        })
    }

    pub async fn request_iperf3(
        &self,
        addr: SocketAddr,
        req: IncomingIperf3Request,
    ) -> anyhow::Result<Iperf3DecisionResult> {
        let payload = RpcPayload::Iperf3Request {
            test_id: req.test_id,
            requester_nickname: req.requester_nickname,
            requester_ip: req.requester_ip,
            protocol: req.protocol,
            direction: req.direction,
            duration_secs: req.duration_secs,
            parallel_streams: req.parallel_streams,
            udp_bitrate_bps: req.udp_bitrate_bps,
        };
        match self.call(addr, payload).await? {
            RpcPayload::Iperf3Decision {
                accepted,
                port,
                reason,
                ..
            } => Ok(Iperf3DecisionResult {
                accepted,
                port,
                reason,
            }),
            RpcPayload::Error { code, message } => bail!("RPC error [{code}]: {message}"),
            other => bail!("unexpected RPC iperf3 reply: {other:?}"),
        }
    }

    pub async fn report_iperf3_complete(
        &self,
        addr: SocketAddr,
        test_id: String,
        summary: Option<SpeedtestSummary>,
        error: Option<String>,
    ) -> anyhow::Result<()> {
        let _ = self
            .call(
                addr,
                RpcPayload::Iperf3Complete {
                    test_id,
                    summary,
                    error,
                },
            )
            .await?;
        Ok(())
    }
}
