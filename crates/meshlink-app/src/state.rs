use crate::i18n::{self, ResolvedLang, Strings};
use meshlink_core::{
    AppConfig, ConnectionState, EngineKind, HostedSyncStatus, IncomingIperf3Request, MeshProfile,
    MeshSnapshot, NodeInfo, QuickCheckAccess, QuickCheckReport, SpeedtestDirection,
    SpeedtestProtocol, SpeedtestSample, SpeedtestSummary, ThemeMode,
};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::net::Ipv4Addr;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

pub const MAX_MESH_HISTORY: usize = 60;
pub const MAX_PEER_HISTORY: usize = 45;
pub(crate) const RPC_PEER_FRESHNESS: std::time::Duration = std::time::Duration::from_secs(18);

#[derive(Debug, Clone, PartialEq)]
pub enum QuickCheckOutcome {
    Measured(QuickCheckReport),
    Busy,
    Cooldown,
    Unavailable,
    Failed,
}

#[derive(Debug, Clone)]
pub struct RpcPeer {
    pub address: Ipv4Addr,
    pub seen: Instant,
    pub quick: Option<QuickCheckAccess>,
}

#[derive(Debug, Clone)]
pub struct QuickCheckRecord {
    pub address: Ipv4Addr,
    pub finished: Instant,
    pub outcome: QuickCheckOutcome,
}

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
    pub deadline: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsPage {
    #[default]
    General,
    Network,
    Logs,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ProfilePage {
    #[default]
    List,
    Import,
    Create,
    Edit(String),
    Details(String),
    Transport(String),
}

/// 连接建立时的快照，不能随托管配置更新或设置编辑而改变。
#[derive(Debug, Clone)]
pub struct Session {
    pub profile: MeshProfile,
    pub rpc_port: u16,
    pub broadcast: bool,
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
    pub history_open: bool,
    pub chart_open: bool,
    pub advanced: bool,
    pub error: Option<String>,
    pub status_text: String,
    pub samples: Vec<SpeedtestSample>,
    pub latest_result: Option<SpeedtestSummary>,
}

impl Default for SpeedtestUiState {
    fn default() -> Self {
        Self {
            target_peer_ip: String::new(),
            manual_addr: String::new(),
            use_manual: false,
            protocol: SpeedtestProtocol::Tcp,
            direction: SpeedtestDirection::Upload,
            duration_secs: 5,
            parallel_streams: 1,
            udp_mbps: 50,
            running: false,
            history_open: false,
            chart_open: false,
            advanced: false,
            error: None,
            status_text: "Ready".to_string(),
            samples: Vec::new(),
            latest_result: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ManualNetworkFields {
    pub network: String,
    pub secret: String,
    pub server: String,
}

#[derive(Debug, Clone, Default)]
pub struct ProfileFormState {
    pub invite_input: String,
    pub manual_name: String,
    pub manual_engine: EngineKind,
    pub easytier: ManualNetworkFields,
    pub vnt: ManualNetworkFields,
    pub error: Option<String>,
}

impl ProfileFormState {
    pub fn for_edit(profile: &MeshProfile) -> Self {
        let mut form = Self {
            manual_name: profile.remote.name.clone(),
            manual_engine: profile.effective_engine(),
            ..Default::default()
        };
        if let Some(cfg) = &profile.remote.easytier {
            form.easytier = ManualNetworkFields {
                network: cfg.network_name.clone(),
                secret: cfg.network_secret.clone(),
                server: cfg.peers.join(", "),
            };
        }
        if let Some(cfg) = &profile.remote.vnt {
            form.vnt = ManualNetworkFields {
                network: cfg.network_code.clone(),
                secret: cfg.password.clone(),
                server: cfg.server_addrs.join(", "),
            };
        }
        form
    }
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
    pub peer_from_home: bool,
    pub preferences_dirty: bool,
    pub settings_page: SettingsPage,
    pub profile_page: ProfilePage,
    pub joining: bool,
    pub import_task: Option<CancellationToken>,
    pub sync_scope: CancellationToken,
    pub session: Option<Session>,
    pub switch_after_disconnect: Option<String>,
    pub save_failed: bool,
    pub relay_pending: Option<String>,
    pub speedtest: SpeedtestUiState,
    pub profile_form: ProfileFormState,
    pub incoming_prompt: Option<PendingIperf3Prompt>,
    pub logs: Vec<String>,
    pub toast_queue: Vec<(String, bool)>,
    pub local_virtual_ip: Option<Ipv4Addr>,
    pub disallowed_relays: BTreeSet<String>,
    pub ping_in_flight: Option<String>,
    pub rpc_peers: HashMap<String, RpcPeer>,
    pub(crate) quick_records: HashMap<String, QuickCheckRecord>,
    pub quick_in_flight: Option<String>,
    pub(crate) last_quick_start: Option<Instant>,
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
            peer_from_home: false,
            preferences_dirty: false,
            settings_page: SettingsPage::General,
            profile_page: ProfilePage::List,
            joining: false,
            import_task: None,
            sync_scope: CancellationToken::new(),
            session: None,
            switch_after_disconnect: None,
            save_failed: false,
            relay_pending: None,
            speedtest,
            profile_form: ProfileFormState::default(),
            incoming_prompt: None,
            logs: Vec::new(),
            toast_queue: Vec::new(),
            local_virtual_ip: None,
            disallowed_relays,
            ping_in_flight: None,
            rpc_peers: HashMap::new(),
            quick_records: HashMap::new(),
            quick_in_flight: None,
            last_quick_start: None,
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

        let online: std::collections::HashSet<&str> = snap
            .nodes
            .iter()
            .filter(|n| !n.is_self && n.is_online)
            .map(|n| n.id.as_str())
            .collect();
        self.prev_peer_bytes
            .retain(|id, _| online.contains(id.as_str()));
        self.peer_history
            .retain(|id, _| online.contains(id.as_str()));
        for node in &mut snap.nodes {
            if node.is_self || !node.is_online {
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
            self.prev_peer_bytes.insert(
                node.id.clone(),
                (node.traffic.tx_bytes, node.traffic.rx_bytes),
            );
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

    pub fn navigate(&mut self, page: Page) {
        self.page = page;
        self.peer_from_home = false;
        self.selected_node_id = None;
        self.settings_page = SettingsPage::General;
        if matches!(
            self.profile_page,
            ProfilePage::Edit(_) | ProfilePage::Create
        ) {
            self.profile_form = ProfileFormState::default();
        }
        self.profile_page = ProfilePage::List;
        self.speedtest.history_open = false;
        self.speedtest.chart_open = false;
        self.joining = false;
        self.cancel_import();
        self.profile_form.error = None;
    }

    pub fn cancel_import(&mut self) {
        if let Some(task) = self.import_task.take() {
            task.cancel();
        }
    }

    pub fn reset_sync(&mut self) {
        self.sync_scope.cancel();
        self.sync_scope = CancellationToken::new();
        self.sync_in_flight = false;
        self.hosted_status = HostedSyncStatus::NotHosted;
    }

    pub fn current_profile(&self) -> Option<&MeshProfile> {
        self.session
            .as_ref()
            .map(|session| &session.profile)
            .or_else(|| self.config.active_profile())
    }

    pub fn active_profile_name(&self) -> &str {
        self.current_profile()
            .map(|p| p.remote.name.as_str())
            .unwrap_or_else(|| self.strings().no_network_selected)
    }

    pub fn rpc_port(&self) -> u16 {
        self.session
            .as_ref()
            .map_or(self.config.preferences.rpc_port, |s| s.rpc_port)
    }

    pub fn needs_reconnect(&self) -> bool {
        let (Some(session), Some(saved)) = (&self.session, self.config.active_profile()) else {
            return false;
        };
        let old = &session.profile.remote;
        let new = &saved.remote;
        session.rpc_port != self.config.preferences.rpc_port
            || session.broadcast != self.config.preferences.lan_broadcast_forward
            || session.profile.effective_engine() != saved.effective_engine()
            || old.name != new.name
            || match saved.effective_engine() {
                EngineKind::EasyTier => {
                    session.profile.effective_easytier() != saved.effective_easytier()
                }
                EngineKind::Vnt => session.profile.effective_vnt() != saved.effective_vnt(),
            }
    }

    pub fn ready(&self) -> bool {
        self.connection.is_connected() && self.local_virtual_ip.is_some()
    }

    pub fn connection_label(&self) -> &'static str {
        let s = self.strings();
        if self.connection.is_connected() && !self.ready() {
            s.tr("正在获取虚拟 IP…", "Waiting for an IP…")
        } else {
            s.connection_label(&self.connection)
        }
    }

    fn rpc_presence(&self, node: &NodeInfo) -> Option<&RpcPeer> {
        self.rpc_peers.get(&node.id).filter(|rpc| {
            !node.is_self
                && node.is_online
                && node.virtual_ip == Some(rpc.address)
                && self
                    .snapshot
                    .rpc_owner(rpc.address)
                    .is_some_and(|owner| owner.id == node.id)
                && rpc.seen.elapsed() <= RPC_PEER_FRESHNESS
        })
    }

    pub fn rpc_peer(&self, node: &NodeInfo) -> bool {
        self.ready() && self.rpc_presence(node).is_some()
    }

    pub fn quick_access(&self, node: &NodeInfo) -> Option<QuickCheckAccess> {
        self.rpc_presence(node)
            .filter(|_| self.ready())
            .and_then(|rpc| rpc.quick)
    }

    pub fn finish_quick_check(
        &mut self,
        peer_id: String,
        address: Ipv4Addr,
        outcome: QuickCheckOutcome,
    ) {
        if self.quick_in_flight.as_ref() != Some(&peer_id) {
            return;
        }
        self.quick_in_flight = None;
        if self
            .snapshot
            .nodes
            .iter()
            .any(|n| n.id == peer_id && n.virtual_ip == Some(address) && self.rpc_peer(n))
        {
            self.quick_records.insert(
                peer_id,
                QuickCheckRecord {
                    address,
                    finished: Instant::now(),
                    outcome,
                },
            );
        }
    }

    pub fn quick_result(&self, node: &NodeInfo) -> Option<&QuickCheckOutcome> {
        self.quick_records
            .get(&node.id)
            .filter(|r| {
                node.virtual_ip == Some(r.address)
                    && self.rpc_peer(node)
                    && r.finished.elapsed() < std::time::Duration::from_secs(300)
            })
            .map(|r| &r.outcome)
    }

    pub fn quick_wait(&self, node: &NodeInfo) -> Option<std::time::Duration> {
        let cooldown = meshlink_core::rpc::QUICK_CHECK_COOLDOWN;
        let local = self
            .last_quick_start
            .and_then(|at| cooldown.checked_sub(at.elapsed()));
        let remote = self
            .quick_records
            .get(&node.id)
            .filter(|r| {
                node.virtual_ip == Some(r.address)
                    && matches!(r.outcome, QuickCheckOutcome::Cooldown)
            })
            .and_then(|r| cooldown.checked_sub(r.finished.elapsed()));
        local.max(remote).filter(|wait| !wait.is_zero())
    }

    pub fn reset_session(&mut self) {
        self.session = None;
        self.local_virtual_ip = None;
        self.snapshot = MeshSnapshot::default();
        self.selected_node_id = None;
        self.node_filter.clear();
        self.ping_in_flight = None;
        self.rpc_peers.clear();
        self.quick_records.clear();
        self.quick_in_flight = None;
        self.relay_pending = None;
        self.incoming_prompt = None;
        self.speedtest.target_peer_ip.clear();
        if !self.speedtest.use_manual {
            self.speedtest.running = false;
            self.speedtest.status_text.clear();
            self.speedtest.error = None;
            self.speedtest.latest_result = None;
            self.speedtest.samples.clear();
        }
        self.clear_metrics();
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
        self.snapshot
            .nodes
            .iter()
            .find(|n| !n.is_self && n.is_online && n.id == id)
    }

    pub fn filtered_nodes(&self) -> Vec<&NodeInfo> {
        let q = self.node_filter.trim().to_ascii_lowercase();
        self.snapshot
            .nodes
            .iter()
            .filter(|n| {
                if n.is_self || !n.is_online {
                    return false;
                }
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

pub fn parse_test_address(input: &str) -> Option<(String, u16)> {
    let input = input.trim();
    let (host, port) = match input.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().ok()?),
        None => (input, 5201),
    };
    if port == 0
        || host.is_empty()
        || host
            .chars()
            .any(|c| c.is_whitespace() || "/:@?#".contains(c))
    {
        return None;
    }
    Some((host.to_string(), port))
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
