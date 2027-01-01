use crate::i18n::{self, ResolvedLang, Strings};
use meshlink_core::{
    AppConfig, ConnectionState, EngineKind, HostedSyncStatus, IncomingIperf3Request,
    MeshSnapshot, NodeInfo, SpeedtestDirection, SpeedtestProtocol, SpeedtestSample,
    SpeedtestSummary, ThemeMode,
};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::net::Ipv4Addr;
use std::time::Instant;

pub const MAX_MESH_HISTORY: usize = 60;
pub const MAX_PEER_HISTORY: usize = 45;

#[derive(Debug, Clone, Copy, Default)]
pub struct MetricPoint {
    pub upload_bps: f64,
    pub download_bps: f64,
    pub latency_ms: Option<f64>,
    pub loss_pct: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Home,
    Nodes,
    SpeedTest,
    Profiles,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NodesTab {
    #[default]
    Peers,
    Servers,
}

#[derive(Debug, Clone)]
pub struct PendingIperf3Prompt {
    pub request: IncomingIperf3Request,
    pub seconds_left: u32,
}

#[derive(Debug, Clone)]
pub struct SpeedtestUiState {
    pub target_peer_ip: String,
    pub manual_addr: String,
    pub use_manual: bool,
    pub protocol: SpeedtestProtocol,
    pub direction: SpeedtestDirection,
    pub duration_secs: u32,
    pub parallel_streams: u32,
    pub udp_mbps: u32,
    pub running: bool,
    pub status_text: String,
    pub samples: Vec<SpeedtestSample>,
    pub latest_result: Option<SpeedtestSummary>,
}

impl Default for SpeedtestUiState {
    fn default() -> Self {
        Self {
            target_peer_ip: String::new(),
            manual_addr: "127.0.0.1:5201".to_string(),
            use_manual: false,
            protocol: SpeedtestProtocol::Tcp,
            direction: SpeedtestDirection::Upload,
            duration_secs: 5,
            parallel_streams: 1,
            udp_mbps: 50,
            running: false,
            status_text: "Ready".to_string(),
            samples: Vec::new(),
            latest_result: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProfileFormState {
    pub invite_input: String,
    pub manual_name: String,
    pub manual_engine: EngineKind,
    pub manual_network: String,
    pub manual_secret: String,
    pub manual_server: String,
    pub last_generated_invite: String,
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub page: Page,
    pub nodes_tab: NodesTab,
    pub config: AppConfig,
    pub connection: ConnectionState,
    pub snapshot: MeshSnapshot,
    pub hosted_status: HostedSyncStatus,
    pub node_filter: String,
    pub selected_node_id: Option<String>,
    pub quick_invite_input: String,
    pub speedtest: SpeedtestUiState,
    pub profile_form: ProfileFormState,
    pub incoming_prompt: Option<PendingIperf3Prompt>,
    pub logs: Vec<String>,
    pub toast_queue: Vec<(String, bool)>,
    pub local_virtual_ip: Option<Ipv4Addr>,
    pub disallowed_relays: BTreeSet<String>,
    pub status_message: String,
    pub ping_in_flight: Option<String>,
    pub sync_in_flight: bool,
    pub mesh_history: VecDeque<MetricPoint>,
    pub peer_history: HashMap<String, VecDeque<MetricPoint>>,
    pub last_metrics_at: Option<Instant>,
    pub prev_peer_bytes: HashMap<String, (u64, u64)>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new(AppConfig::default())
    }
}

impl AppState {
    pub fn new(config: AppConfig) -> Self {
        let disallowed_relays = config
            .active_profile()
            .map(|p| p.overrides.disallowed_relays.clone())
            .unwrap_or_default();
        let initial_lang = i18n::resolve_lang(config.preferences.language);
        let initial_strings = i18n::strings(initial_lang);
        let mut speedtest = SpeedtestUiState::default();
        speedtest.status_text = initial_strings.speedtest_ready.to_string();
        Self {
            page: Page::Home,
            nodes_tab: NodesTab::Peers,
            config,
            connection: ConnectionState::Disconnected,
            snapshot: MeshSnapshot::default(),
            hosted_status: HostedSyncStatus::NotHosted,
            node_filter: String::new(),
            selected_node_id: None,
            quick_invite_input: String::new(),
            speedtest,
            profile_form: ProfileFormState::default(),
            incoming_prompt: None,
            logs: Vec::new(),
            toast_queue: Vec::new(),
            local_virtual_ip: None,
            disallowed_relays,
            status_message: initial_strings.status_disconnected.to_string(),
            ping_in_flight: None,
            sync_in_flight: false,
            mesh_history: VecDeque::with_capacity(MAX_MESH_HISTORY),
            peer_history: HashMap::new(),
            last_metrics_at: None,
            prev_peer_bytes: HashMap::new(),
        }
    }

    pub fn resolved_lang(&self) -> ResolvedLang {
        i18n::resolve_lang(self.config.preferences.language)
    }

    pub fn strings(&self) -> &'static Strings {
        i18n::strings(self.resolved_lang())
    }

    pub fn push_log(&mut self, line: impl Into<String>) {
        let ts = chrono::Local::now().format("%H:%M:%S");
        self.logs.push(format!("[{ts}] {}", line.into()));
        const MAX_LOGS: usize = 500;
        if self.logs.len() > MAX_LOGS {
            let drain = self.logs.len() - MAX_LOGS;
            self.logs.drain(..drain);
        }
    }

    pub fn push_toast(&mut self, message: impl Into<String>, is_error: bool) {
        self.toast_queue.push((message.into(), is_error));
    }

    pub fn clear_metrics(&mut self) {
        self.mesh_history.clear();
        self.peer_history.clear();
        self.last_metrics_at = None;
        self.prev_peer_bytes.clear();
    }

    /// Computes per-peer byte/sec rates from counter deltas and appends ring-buffer samples.
    pub fn record_snapshot(&mut self, snap: &mut MeshSnapshot, now: Instant) {
        let dt = self
            .last_metrics_at
            .map(|prev| now.duration_since(prev).as_secs_f64().max(0.25));
        self.last_metrics_at = Some(now);

        let mut total_up = 0.0_f64;
        let mut total_down = 0.0_f64;
        let mut lat_sum = 0.0_f64;
        let mut lat_count = 0usize;
        let mut max_loss: Option<f64> = None;

        for node in &mut snap.nodes {
            if node.is_self {
                continue;
            }
            let (tx_bps, rx_bps) = if let (Some(dt), Some((prev_tx, prev_rx))) =
                (dt, self.prev_peer_bytes.get(&node.id).copied())
            {
                let tx = node.traffic.tx_bytes.saturating_sub(prev_tx) as f64 / dt;
                let rx = node.traffic.rx_bytes.saturating_sub(prev_rx) as f64 / dt;
                (tx, rx)
            } else {
                (0.0, 0.0)
            };
            self.prev_peer_bytes
                .insert(node.id.clone(), (node.traffic.tx_bytes, node.traffic.rx_bytes));
            node.traffic.tx_bps = tx_bps.round() as u64;
            node.traffic.rx_bps = rx_bps.round() as u64;

            let peer_pt = MetricPoint {
                upload_bps: tx_bps,
                download_bps: rx_bps,
                latency_ms: node.latency_ms,
                loss_pct: node.packet_loss_pct,
            };
            let hist = self
                .peer_history
                .entry(node.id.clone())
                .or_insert_with(|| VecDeque::with_capacity(MAX_PEER_HISTORY));
            hist.push_back(peer_pt);
            if hist.len() > MAX_PEER_HISTORY {
                hist.pop_front();
            }

            if node.is_online {
                total_up += tx_bps;
                total_down += rx_bps;
                if let Some(ms) = node.latency_ms {
                    lat_sum += ms;
                    lat_count += 1;
                }
                if let Some(loss) = node.packet_loss_pct {
                    max_loss = Some(max_loss.map_or(loss, |cur| cur.max(loss)));
                }
            }
        }

        let mesh_pt = MetricPoint {
            upload_bps: total_up,
            download_bps: total_down,
            latency_ms: (lat_count > 0).then(|| lat_sum / lat_count as f64),
            loss_pct: max_loss,
        };
        self.mesh_history.push_back(mesh_pt);
        if self.mesh_history.len() > MAX_MESH_HISTORY {
            self.mesh_history.pop_front();
        }
    }

    pub fn active_profile_name(&self) -> &str {
        self.config
            .active_profile()
            .map(|p| p.remote.name.as_str())
            .unwrap_or_else(|| self.strings().no_network_selected)
    }

    pub fn active_engine(&self) -> EngineKind {
        self.config
            .active_profile()
            .map(|p| p.effective_engine())
            .unwrap_or(EngineKind::EasyTier)
    }

    pub fn theme_mode(&self) -> ThemeMode {
        self.config.preferences.theme
    }

    pub fn online_peer_count(&self) -> usize {
        self.snapshot
            .nodes
            .iter()
            .filter(|n| !n.is_self && n.is_online)
            .count()
    }

    pub fn avg_latency_ms(&self) -> Option<f64> {
        let vals: Vec<f64> = self
            .snapshot
            .nodes
            .iter()
            .filter(|n| !n.is_self && n.is_online)
            .filter_map(|n| n.latency_ms)
            .collect();
        if vals.is_empty() {
            None
        } else {
            Some(vals.iter().sum::<f64>() / vals.len() as f64)
        }
    }

    pub fn avg_loss_pct(&self) -> Option<f64> {
        let vals: Vec<f64> = self
            .snapshot
            .nodes
            .iter()
            .filter(|n| !n.is_self && n.is_online)
            .filter_map(|n| n.packet_loss_pct)
            .collect();
        if vals.is_empty() {
            None
        } else {
            Some(vals.iter().copied().fold(0.0_f64, f64::max))
        }
    }

    pub fn selected_node(&self) -> Option<&NodeInfo> {
        let id = self.selected_node_id.as_deref()?;
        self.snapshot.nodes.iter().find(|n| n.id == id)
    }

    pub fn filtered_nodes(&self) -> Vec<&NodeInfo> {
        let q = self.node_filter.trim().to_ascii_lowercase();
        self.snapshot
            .nodes
            .iter()
            .filter(|n| {
                if q.is_empty() {
                    return true;
                }
                n.display_name().to_ascii_lowercase().contains(&q)
                    || n.hostname.to_ascii_lowercase().contains(&q)
                    || n.id.to_ascii_lowercase().contains(&q)
                    || n.virtual_ip
                        .map(|ip| ip.to_string().contains(&q))
                        .unwrap_or(false)
            })
            .collect()
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_speed(bytes_per_sec: f64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let v = bytes_per_sec.max(0.0);
    if v >= GB {
        format!("{:.2} GB/s", v / GB)
    } else if v >= MB {
        format!("{:.1} MB/s", v / MB)
    } else if v >= KB {
        format!("{:.0} KB/s", v / KB)
    } else if v >= 1.0 {
        format!("{v:.0} B/s")
    } else {
        "0 KB/s".to_string()
    }
}

pub fn format_latency(ms: Option<f64>) -> String {
    match ms {
        Some(v) if v < 1.0 => format!("{v:.2} ms"),
        Some(v) => format!("{v:.0} ms"),
        None => "—".to_string(),
    }
}

pub fn format_loss(pct: Option<f64>) -> String {
    match pct {
        Some(v) => format!("{v:.1}%"),
        None => "—".to_string(),
    }
}
