use super::protocol::{RpcPayload, read_frame, sign_envelope, verify_envelope, write_frame};
use anyhow::{Context, ensure};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio::time::{Instant as TokioInstant, sleep, sleep_until, timeout};

pub const QUICK_CHECK_COOLDOWN: Duration = Duration::from_secs(20);
pub const QUICK_CHECK_RATE_MBPS: u64 = 125;
// 每轮 9 个等长块。接收方从首块结束开始计时，剔除建连及往返开销。
const BLOCKS: usize = 9;
const STEPS: [(usize, u64); 3] = [(4_000, 4), (16_000, 20), (125_000, QUICK_CHECK_RATE_MBPS)];
pub const QUICK_CHECK_BYTES_PER_DIRECTION: u64 =
    ((STEPS[0].0 + STEPS[1].0 + STEPS[2].0) * BLOCKS) as u64;
pub(super) const DEADLINE: Duration = Duration::from_secs(8);
const RTT_SAMPLES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickCheckAccess {
    Allowed,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickCheckDecision {
    Accepted,
    Busy,
    Cooldown,
    Unavailable,
}

#[derive(Debug, thiserror::Error)]
pub enum QuickCheckError {
    #[error("Peer is already running a quick check")]
    Busy,
    #[error("Peer is cooling down after a recent quick check")]
    Cooldown,
    #[error("Peer does not allow quick checks")]
    Unavailable,
    #[error(transparent)]
    Transport(#[from] anyhow::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickThroughput {
    pub bytes: u64,
    pub elapsed_us: u64,
}

impl QuickThroughput {
    pub fn mbps(self) -> f64 {
        self.bytes as f64 * 8.0 / self.elapsed_us.max(1) as f64
    }

    pub fn near_limit(self) -> bool {
        self.mbps() >= QUICK_CHECK_RATE_MBPS as f64 * 0.85
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuickCheckReport {
    pub rtt_ms: Vec<f64>,
    pub upload: Option<QuickThroughput>,
    pub download: Option<QuickThroughput>,
}

#[derive(Default)]
pub(super) struct QuickCheckGate {
    last_started: Mutex<Option<Instant>>,
}

impl QuickCheckGate {
    pub async fn serve(
        &self,
        stream: &mut TcpStream,
        key: &[u8; 32],
        access: QuickCheckAccess,
    ) -> anyhow::Result<()> {
        timeout(DEADLINE, async {
            if access != QuickCheckAccess::Allowed {
                return reply(stream, key, QuickCheckDecision::Unavailable).await;
            }
            let Ok(mut last) = self.last_started.try_lock() else {
                return reply(stream, key, QuickCheckDecision::Busy).await;
            };
            if last.is_some_and(|last| last.elapsed() < QUICK_CHECK_COOLDOWN) {
                return reply(stream, key, QuickCheckDecision::Cooldown).await;
            }
            *last = Some(Instant::now());
            stream.set_nodelay(true)?;
            reply(stream, key, QuickCheckDecision::Accepted).await?;
            for _ in 0..RTT_SAMPLES {
                let marker = stream.read_u8().await?;
                stream.write_u8(marker).await?;
            }
            let upload = receive_burst(stream).await?;
            let frame = sign_envelope(RpcPayload::QuickCheckUpload { upload }, key)?;
            write_frame(stream, &frame).await?;
            send_burst(stream).await?;
            // 全程持有锁；冷却是接收端全局预算，而不是由对端指定。
            drop(last);
            Ok(())
        })
        .await
        .context("quick check timed out")?
    }
}

async fn reply(
    stream: &mut TcpStream,
    key: &[u8; 32],
    decision: QuickCheckDecision,
) -> anyhow::Result<()> {
    let frame = sign_envelope(RpcPayload::QuickCheckReply { decision }, key)?;
    write_frame(stream, &frame).await
}

pub(super) async fn measure(
    stream: &mut TcpStream,
    key: &[u8; 32],
) -> anyhow::Result<QuickCheckReport> {
    let mut rtt_ms = Vec::with_capacity(RTT_SAMPLES);
    for seq in 0..RTT_SAMPLES as u8 {
        let start = Instant::now();
        stream.write_u8(seq).await?;
        ensure!(
            stream.read_u8().await? == seq,
            "unexpected quick check echo"
        );
        rtt_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        if usize::from(seq) + 1 < RTT_SAMPLES {
            sleep(Duration::from_millis(45)).await;
        }
    }
    send_burst(stream).await?;
    let frame = read_frame(stream).await?;
    verify_envelope(&frame, key)?;
    let RpcPayload::QuickCheckUpload { upload } = frame.payload else {
        anyhow::bail!("missing quick check upload result");
    };
    let upload = upload
        .filter(|m| m.bytes > 0 && m.bytes <= QUICK_CHECK_BYTES_PER_DIRECTION && m.elapsed_us > 0);
    let download = receive_burst(stream).await?;
    Ok(QuickCheckReport {
        rtt_ms,
        upload,
        download,
    })
}

// 双方独立使用同一套固定上限，不接收对端指定的时长、速率、地址或并发数。
async fn send_burst(stream: &mut TcpStream) -> anyhow::Result<()> {
    let mut payload = vec![0; STEPS.last().unwrap().0];
    rand::thread_rng().fill_bytes(&mut payload);
    for (block, rate) in STEPS {
        let period = Duration::from_micros(block as u64 * 8 / rate);
        let mut next = TokioInstant::now();
        for _ in 0..BLOCKS {
            next += period;
            sleep_until(next).await;
            stream.write_all(&payload[..block]).await?;
            // 传输阻塞时不把落后的多个时隙补成一个大突发。
            next = next.max(TokioInstant::now() - period);
        }
        if stream.read_u8().await? == 0 {
            break;
        }
    }
    Ok(())
}

fn should_step_up(result: QuickThroughput, rate: u64) -> bool {
    rate < QUICK_CHECK_RATE_MBPS && result.mbps() >= rate as f64 * 0.65
}

async fn receive_burst(stream: &mut TcpStream) -> anyhow::Result<Option<QuickThroughput>> {
    let mut buffer = vec![0; STEPS.last().unwrap().0];
    let mut measured = None;
    for (block, rate) in STEPS {
        // 先读首块再计时，不把协商 RTT、调度和对端准备时间算成传输时间。
        stream.read_exact(&mut buffer[..block]).await?;
        let start = Instant::now();
        for _ in 1..BLOCKS {
            stream.read_exact(&mut buffer[..block]).await?;
        }
        let bytes = ((BLOCKS - 1) * block) as u64;
        let result = QuickThroughput {
            bytes,
            // 重传或接收合并可能让计时看似快过发送端，不能据此推断超出探测速率的容量。
            elapsed_us: (start.elapsed().as_micros() as u64).max(bytes * 8 / rate),
        };
        measured = Some(result);
        let proceed = should_step_up(result, rate);
        stream.write_u8(u8::from(proceed)).await?;
        if !proceed {
            break;
        }
    }
    Ok(measured)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_links_stop_before_the_expensive_stage() {
        let at_rate = |mbps: u64| QuickThroughput {
            bytes: 125_000,
            elapsed_us: 1_000_000 / mbps,
        };
        assert!(!should_step_up(at_rate(1), 4));
        assert!(should_step_up(at_rate(4), 4));
        assert!(!should_step_up(at_rate(10), 20));
        assert!(should_step_up(at_rate(20), 20));
        assert!(!should_step_up(at_rate(125), QUICK_CHECK_RATE_MBPS));
        assert_eq!(QUICK_CHECK_BYTES_PER_DIRECTION, 1_305_000);
    }
}
