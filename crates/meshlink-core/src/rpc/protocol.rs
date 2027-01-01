use crate::model::{
    EngineKind, PeerTelemetry, RoutePath, SpeedtestDirection, SpeedtestProtocol, SpeedtestSummary,
};
use anyhow::{Context, bail};
use chrono::Utc;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::Ipv4Addr;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

pub const RPC_PROTOCOL_VERSION: u32 = 1;
pub const MAX_RPC_FRAME_BYTES: usize = 1024 * 1024;
pub const MAX_CLOCK_SKEW_MS: i64 = 5 * 60 * 1000;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcEnvelope {
    pub version: u32,
    pub msg_id: String,
    pub timestamp_ms: i64,
    pub mac: String,
    pub payload: RpcPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RpcPayload {
    Hello {
        nickname: String,
        app_version: String,
        engine: EngineKind,
        virtual_ip: Option<Ipv4Addr>,
        nat_type: String,
    },
    TelemetryRequest {
        requester_ip: Ipv4Addr,
    },
    TelemetrySnapshot {
        telemetry: PeerTelemetry,
    },
    QuickCheckCapabilities,
    QuickCheckCapability {
        access: super::quick::QuickCheckAccess,
    },
    QuickCheckRequest,
    QuickCheckReply {
        decision: super::quick::QuickCheckDecision,
    },
    QuickCheckUpload {
        upload: Option<super::quick::QuickThroughput>,
    },
    Ping {
        seq: u64,
        sent_at_us: u64,
    },
    Pong {
        seq: u64,
        sent_at_us: u64,
        peer_rx_us: u64,
    },
    Iperf3Request {
        test_id: String,
        requester_nickname: String,
        requester_ip: Ipv4Addr,
        protocol: SpeedtestProtocol,
        direction: SpeedtestDirection,
        duration_secs: u64,
        parallel_streams: u32,
        udp_bitrate_bps: Option<u64>,
    },
    Iperf3Decision {
        test_id: String,
        accepted: bool,
        port: Option<u16>,
        reason: Option<String>,
    },
    Iperf3Complete {
        test_id: String,
        summary: Option<SpeedtestSummary>,
        error: Option<String>,
    },
    Error {
        code: String,
        message: String,
    },
}

/// Derives the 32-byte HMAC key for MeshLink RPC v1 from the active network secret.
pub fn derive_rpc_key(network_secret: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"meshlink-rpc-v1:");
    hasher.update(network_secret.as_bytes());
    let digest = hasher.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&digest);
    key
}

pub fn sign_envelope(payload: RpcPayload, key: &[u8; 32]) -> anyhow::Result<RpcEnvelope> {
    let version = RPC_PROTOCOL_VERSION;
    let msg_id = Uuid::new_v4().to_string();
    let timestamp_ms = Utc::now().timestamp_millis();
    let mac = compute_mac(version, &msg_id, timestamp_ms, &payload, key)?;
    Ok(RpcEnvelope {
        version,
        msg_id,
        timestamp_ms,
        mac,
        payload,
    })
}

pub fn verify_envelope(env: &RpcEnvelope, key: &[u8; 32]) -> anyhow::Result<()> {
    if env.version != RPC_PROTOCOL_VERSION {
        bail!(
            "unsupported MeshLink RPC version {} (expected {})",
            env.version,
            RPC_PROTOCOL_VERSION
        );
    }
    let now_ms = Utc::now().timestamp_millis();
    if (now_ms - env.timestamp_ms).abs() > MAX_CLOCK_SKEW_MS {
        bail!("RPC timestamp outside allowed clock skew window");
    }
    let expected = compute_mac(
        env.version,
        &env.msg_id,
        env.timestamp_ms,
        &env.payload,
        key,
    )?;
    let expected_bytes = hex::decode(expected).context("internal MAC hex decode error")?;
    let actual_bytes = hex::decode(&env.mac).context("invalid RPC MAC hex encoding")?;
    if expected_bytes.len() != actual_bytes.len()
        || !bool::from(expected_bytes.ct_eq(&actual_bytes))
    {
        bail!("RPC authentication failed: invalid HMAC");
    }
    Ok(())
}

fn compute_mac(
    version: u32,
    msg_id: &str,
    timestamp_ms: i64,
    payload: &RpcPayload,
    key: &[u8; 32],
) -> anyhow::Result<String> {
    let payload_json = serde_json::to_vec(payload).context("failed to serialize RPC payload")?;
    let mut mac = HmacSha256::new_from_slice(key).context("invalid HMAC key length")?;
    mac.update(&version.to_be_bytes());
    mac.update(b"|");
    mac.update(msg_id.as_bytes());
    mac.update(b"|");
    mac.update(&timestamp_ms.to_be_bytes());
    mac.update(b"|");
    mac.update(&payload_json);
    Ok(hex::encode(mac.finalize().into_bytes()))
}

pub async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    env: &RpcEnvelope,
) -> anyhow::Result<()> {
    let json = serde_json::to_vec(env).context("failed to serialize RPC envelope")?;
    if json.len() > MAX_RPC_FRAME_BYTES {
        bail!("RPC frame exceeds {MAX_RPC_FRAME_BYTES} byte limit");
    }
    let len = u32::try_from(json.len()).context("RPC frame length overflow")?;
    writer.write_all(&len.to_be_bytes()).await?;
    writer.write_all(&json).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> anyhow::Result<RpcEnvelope> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_RPC_FRAME_BYTES {
        bail!("invalid RPC frame length {len}");
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;
    let env: RpcEnvelope =
        serde_json::from_slice(&buf).context("failed to deserialize RPC envelope")?;
    Ok(env)
}

pub fn now_micros() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IncomingIperf3Request {
    pub test_id: String,
    pub requester_nickname: String,
    pub requester_ip: Ipv4Addr,
    pub protocol: SpeedtestProtocol,
    pub direction: SpeedtestDirection,
    pub duration_secs: u64,
    pub parallel_streams: u32,
    pub udp_bitrate_bps: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Iperf3Approval {
    Accept,
    Decline { reason: String },
}

pub fn build_route_label(path: &Option<RoutePath>) -> String {
    path.as_ref()
        .map(RoutePath::short_label)
        .unwrap_or_else(|| "Unknown".to_string())
}
