use crate::model::{SpeedtestDirection, SpeedtestProtocol, SpeedtestSample, SpeedtestSummary};
use anyhow::{Context, bail};
use chrono::Utc;
use riperf3::{ClientBuilder, Report, ServerBuilder, TransportProtocol};
use std::net::{IpAddr, Ipv4Addr, TcpListener};
use tokio::sync::watch;

#[derive(Debug, Clone)]
pub struct SpeedtestParams {
    pub target_label: String,
    pub target_host: String,
    pub port: u16,
    pub protocol: SpeedtestProtocol,
    pub direction: SpeedtestDirection,
    pub duration_secs: u64,
    pub parallel_streams: u32,
    pub udp_bitrate_bps: Option<u64>,
}

impl Default for SpeedtestParams {
    fn default() -> Self {
        Self {
            target_label: String::new(),
            target_host: String::new(),
            port: 5201,
            protocol: SpeedtestProtocol::Tcp,
            direction: SpeedtestDirection::Upload,
            duration_secs: 5,
            parallel_streams: 1,
            udp_bitrate_bps: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SpeedtestOutput {
    pub summary: SpeedtestSummary,
    pub samples: Vec<SpeedtestSample>,
}

/// Reserves a free ephemeral TCP port on `bind_ip` for a one-shot embedded riperf3 server.
pub fn pick_ephemeral_port(bind_ip: Ipv4Addr) -> anyhow::Result<u16> {
    let listener = TcpListener::bind((IpAddr::V4(bind_ip), 0))
        .with_context(|| format!("failed to allocate ephemeral port on {bind_ip}"))?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}

/// Runs a single one-shot embedded `riperf3` server bound to `bind_ip:port`.
/// Exits automatically once one client finishes (or when `cancel` fires or idle timeout expires).
pub async fn run_one_shot_server(
    bind_ip: Ipv4Addr,
    port: u16,
    idle_timeout_secs: u32,
    max_duration_secs: u32,
    cancel: Option<watch::Receiver<Option<String>>>,
) -> anyhow::Result<Report> {
    let bind_str = bind_ip.to_string();
    let mut builder = ServerBuilder::new()
        .bind_address(&bind_str)
        .port(Some(port))
        .one_off(true)
        .idle_timeout(idle_timeout_secs)
        .server_max_duration(max_duration_secs);

    if let Some(rx) = cancel {
        builder = builder.interrupt(rx);
    }

    let server = builder.build().context("failed to build riperf3 server")?;
    let report = server
        .run_once()
        .await
        .context("embedded riperf3 server run failed")?;
    Ok(report)
}

/// Runs an embedded `riperf3` client test against either another MeshLink peer or a standard `iperf3 -s`.
pub async fn run_client_test(
    params: &SpeedtestParams,
    cancel: Option<watch::Receiver<Option<String>>>,
) -> anyhow::Result<SpeedtestOutput> {
    if params.target_host.trim().is_empty() {
        bail!("speedtest target host cannot be empty");
    }
    let duration = u32::try_from(params.duration_secs.clamp(1, 120)).unwrap_or(10);
    let streams = params.parallel_streams.clamp(1, 16);

    let proto = match params.protocol {
        SpeedtestProtocol::Tcp => TransportProtocol::Tcp,
        SpeedtestProtocol::Udp => TransportProtocol::Udp,
    };

    let mut builder = ClientBuilder::new(params.target_host.trim())
        .port(Some(params.port))
        .protocol(proto)
        .duration(duration)
        .num_streams(streams);

    match params.direction {
        SpeedtestDirection::Upload => {}
        SpeedtestDirection::Download => {
            builder = builder.reverse(true);
        }
        SpeedtestDirection::Bidir => {
            builder = builder.bidir(true);
        }
    }

    if params.protocol == SpeedtestProtocol::Udp {
        let bps = params.udp_bitrate_bps.unwrap_or(50_000_000);
        builder = builder.bandwidth(bps);
    }

    if let Some(rx) = cancel {
        builder = builder.interrupt(rx);
    }

    let client = builder.build().context("failed to build riperf3 client")?;
    let report = client
        .run()
        .await
        .context("embedded riperf3 client run failed")?;

    Ok(extract_output(params, &report))
}

fn extract_output(params: &SpeedtestParams, report: &Report) -> SpeedtestOutput {
    let mut samples = Vec::with_capacity(report.intervals.len());
    for interval in &report.intervals {
        let sum = &interval.sum;
        samples.push(SpeedtestSample {
            elapsed_secs: sum.end,
            mbps: sum.bits_per_second / 1_000_000.0,
        });
    }

    let send_mbps = report
        .end
        .sum_sent
        .as_ref()
        .or(report.end.sum.as_ref())
        .map(|s| s.bits_per_second / 1_000_000.0)
        .unwrap_or(0.0);

    let recv_mbps = report
        .end
        .sum_received
        .as_ref()
        .or(report.end.sum.as_ref())
        .map(|s| s.bits_per_second / 1_000_000.0)
        .unwrap_or(send_mbps);

    let udp_sum = report
        .end
        .sum
        .as_ref()
        .or(report.end.sum_received.as_ref())
        .or(report.end.sum_sent.as_ref());

    let jitter_ms = udp_sum.and_then(|s| s.jitter_ms);
    let packet_loss_pct = udp_sum.and_then(|s| s.lost_percent);
    let retransmits = report
        .end
        .sum_sent
        .as_ref()
        .and_then(|s| s.retransmits)
        .and_then(|r| u64::try_from(r).ok());

    let target_label = if params.target_label.trim().is_empty() {
        format!("{}:{}", params.target_host, params.port)
    } else {
        params.target_label.clone()
    };

    let summary = SpeedtestSummary {
        target_label,
        target_addr: format!("{}:{}", params.target_host, params.port),
        protocol: params.protocol,
        direction: params.direction,
        duration_secs: params.duration_secs,
        parallel_streams: params.parallel_streams,
        send_mbps,
        recv_mbps,
        jitter_ms,
        packet_loss_pct,
        retransmits,
        timestamp_utc: Utc::now().to_rfc3339(),
    };

    SpeedtestOutput { summary, samples }
}
