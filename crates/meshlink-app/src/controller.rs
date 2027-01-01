use crate::platform::broadcast::LanBroadcastForwarder;
use crate::state::{
    AppState, Page, PendingIperf3Prompt, ProfilePage, QuickCheckOutcome, RpcPeer, Session,
    parse_test_address,
};
use async_trait::async_trait;
use cpui::Waker;
use meshlink_core::model::PeerTelemetry;
use meshlink_core::{
    AppConfig, ConfigStorage, ConnectionState, EngineKind, EngineManager, EngineStartSpec,
    HostedConfig, HostedConfigFetcher, HostedFetchOutcome, HostedSyncStatus, IncomingIperf3Request,
    InviteLink, Iperf3Approval, MeshProfile, MeshSnapshot, QuickCheckAccess, QuickCheckError,
    QuickCheckPolicy, RelayBlacklist, RoutePath, RpcClient, RpcServer, RpcServerHandler,
    SpeedtestDirection, SpeedtestParams, SpeedtestProtocol, SpeedtestSample, SpeedtestSummary,
    run_client_test,
};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as AsyncMutex, oneshot};
use tokio_util::sync::CancellationToken;

pub enum UiCommand {
    Connect,
    Disconnect,
    ImportInvite {
        raw: String,
        connect: bool,
    },
    ConnectProfile(String),
    RemoveProfile(String),
    SaveManualProfile,
    CheckHostedUpdate,
    ApplyPendingUpdate,
    SetPeerRelayDisallowed {
        peer_key: String,
        disallowed: bool,
    },
    QuickCheckPeer {
        peer_ip: Ipv4Addr,
        peer_id: String,
    },
    PingPeer {
        peer_ip: Ipv4Addr,
        peer_id: String,
    },
    StartSpeedtest {
        target_label: String,
        target_ip: Option<Ipv4Addr>,
        manual_addr: Option<String>,
        protocol: SpeedtestProtocol,
        direction: SpeedtestDirection,
        duration_secs: u64,
        parallel_streams: u32,
        udp_bitrate_bps: Option<u64>,
    },
    RespondIperf3 {
        test_id: String,
        accept: bool,
        reason: Option<String>,
    },
    SavePreferences,
    SaveNetworkOptions,
    Shutdown,
}

pub enum UiUpdate {
    ConnectionChanged(ConnectionState),
    Snapshot(MeshSnapshot),
    HostedStatus(HostedSyncStatus),
    ImportFinished {
        profile: Result<MeshProfile, String>,
        connect: bool,
    },
    RelayChanged {
        key: String,
        disallowed: bool,
        result: Result<(), String>,
    },
    HostedConfigFetched {
        profile_id: String,
        config: HostedConfig,
        etag: Option<String>,
        sha256: String,
        fetched_at: String,
    },
    PeerTelemetryUpdated {
        peer_id: String,
        virtual_ip: Ipv4Addr,
        telemetry: PeerTelemetry,
        quick: Option<QuickCheckAccess>,
    },
    QuickCheckFinished {
        peer_id: String,
        address: Ipv4Addr,
        outcome: QuickCheckOutcome,
    },
    PingResult {
        peer_id: String,
        rtt_ms: f64,
        jitter_ms: f64,
        loss_pct: f64,
    },
    PingFailed {
        peer_id: String,
        error: String,
    },
    IncomingIperf3(PendingIperf3Prompt),
    SpeedtestStatus(String),
    SpeedtestFinished {
        summary: Option<SpeedtestSummary>,
        samples: Vec<SpeedtestSample>,
        error: Option<String>,
    },
    Log(String),
    SyncInFlight(bool),
    PromptCleared(String),
}

// 在消费时再检查作用域，覆盖“旧会话已入队，切网后才处理”的情况。
#[derive(Clone)]
struct Updates {
    tx: Sender<(CancellationToken, UiUpdate)>,
    scope: CancellationToken,
    waker: Arc<StdMutex<Option<Waker>>>,
}

impl Updates {
    fn scoped(&self, scope: &CancellationToken) -> Self {
        Self {
            scope: scope.clone(),
            ..self.clone()
        }
    }

    fn send(&self, update: UiUpdate) {
        if self.scope.is_cancelled() {
            return;
        }
        let _ = self.tx.send((self.scope.clone(), update));
        if let Some(w) = self.waker.lock().unwrap().as_ref() {
            w.wake();
        }
    }
}

struct AppRpcHandler {
    tx: Updates,
    pending_prompts: Arc<StdMutex<HashMap<String, oneshot::Sender<Iperf3Approval>>>>,
    started_at: Instant,
    nickname: Arc<StdMutex<String>>,
    active_engine: Arc<StdMutex<EngineKind>>,
    local_snapshot: Arc<StdMutex<MeshSnapshot>>,
    quick_policy: Arc<StdMutex<QuickCheckPolicy>>,
    has_shared_secret: bool,
}

#[async_trait]
impl RpcServerHandler for AppRpcHandler {
    fn quick_check_access(&self, peer_ip: Ipv4Addr) -> QuickCheckAccess {
        if !self.tx.scope.is_cancelled()
            && self
                .quick_policy
                .lock()
                .unwrap()
                .allows(self.has_shared_secret)
            && self
                .local_snapshot
                .lock()
                .unwrap()
                .rpc_owner(peer_ip)
                .is_some()
        {
            QuickCheckAccess::Allowed
        } else {
            QuickCheckAccess::Disabled
        }
    }

    async fn telemetry_for(&self, requester_ip: Ipv4Addr) -> PeerTelemetry {
        let snap = self.local_snapshot.lock().unwrap().clone();
        let route_to_requester: Option<RoutePath> = snap
            .nodes
            .iter()
            .find(|n| n.virtual_ip == Some(requester_ip))
            .map(|n| n.route.clone());
        let (tx_bytes, rx_bytes) =
            snap.nodes
                .iter()
                .filter(|n| !n.is_self)
                .fold((0u64, 0u64), |(t, r), n| {
                    (
                        t.saturating_add(n.traffic.tx_bytes),
                        r.saturating_add(n.traffic.rx_bytes),
                    )
                });

        PeerTelemetry {
            nickname: self.nickname.lock().unwrap().clone(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            engine: *self.active_engine.lock().unwrap(),
            virtual_ip: snap.local_virtual_ip,
            nat_type: snap.local_nat_type,
            uptime_secs: self.started_at.elapsed().as_secs(),
            tx_bytes,
            rx_bytes,
            route_to_requester,
        }
    }

    async fn request_iperf3_approval(&self, request: IncomingIperf3Request) -> Iperf3Approval {
        let (reply_tx, reply_rx) = oneshot::channel();
        let test_id = request.test_id.clone();
        {
            let mut pending = self.pending_prompts.lock().unwrap();
            if self.tx.scope.is_cancelled() {
                return Iperf3Approval::Decline {
                    reason: "Connection is closing".into(),
                };
            }
            if !pending.is_empty() {
                return Iperf3Approval::Decline {
                    reason: "Another request is awaiting approval".into(),
                };
            }
            pending.insert(test_id.clone(), reply_tx);
        }
        self.tx.send(UiUpdate::IncomingIperf3(PendingIperf3Prompt {
            request,
            deadline: Instant::now() + Duration::from_secs(30),
        }));

        match tokio::time::timeout(Duration::from_secs(30), reply_rx).await {
            Ok(Ok(decision)) => decision,
            _ => {
                self.pending_prompts.lock().unwrap().remove(&test_id);
                self.tx.send(UiUpdate::PromptCleared(test_id));
                Iperf3Approval::Decline {
                    reason: "request timed out".to_string(),
                }
            }
        }
    }

    async fn on_iperf3_complete(
        &self,
        _test_id: String,
        summary: Option<SpeedtestSummary>,
        error: Option<String>,
    ) {
        if let Some(s) = summary {
            self.tx.send(UiUpdate::Log(format!(
                "Incoming speedtest finished: {:.1} Mbps send / {:.1} Mbps recv",
                s.send_mbps, s.recv_mbps
            )));
        } else if let Some(err) = error {
            self.tx
                .send(UiUpdate::Log(format!("Incoming speedtest error: {err}")));
        }
    }
}

pub struct AppController {
    runtime: tokio::runtime::Runtime,
    engine: Arc<AsyncMutex<EngineManager>>,
    blacklist: RelayBlacklist,
    storage: Arc<ConfigStorage>,
    fetcher: HostedConfigFetcher,
    rpc_server: Arc<AsyncMutex<Option<RpcServer>>>,
    broadcast: Arc<StdMutex<Option<LanBroadcastForwarder>>>,
    pending_prompts: Arc<StdMutex<HashMap<String, oneshot::Sender<Iperf3Approval>>>>,
    nickname_shared: Arc<StdMutex<String>>,
    active_engine_shared: Arc<StdMutex<EngineKind>>,
    local_snapshot_shared: Arc<StdMutex<MeshSnapshot>>,
    quick_policy: Arc<StdMutex<QuickCheckPolicy>>,
    updates_tx: Updates,
    updates_rx: Receiver<(CancellationToken, UiUpdate)>,
    worker: StdMutex<Option<(CancellationToken, tokio::task::JoinHandle<()>)>>,
}

impl AppController {
    pub fn new(config: &AppConfig, storage: ConfigStorage) -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .thread_name("meshlink-rt")
            .build()?;

        let initial_relays = config
            .active_profile()
            .map(|p| p.overrides.disallowed_relays.clone())
            .unwrap_or_default();
        let blacklist = RelayBlacklist::from_set(initial_relays);
        let engine = Arc::new(AsyncMutex::new(EngineManager::new(blacklist.clone())));
        let (updates_tx, updates_rx) = mpsc::channel();

        Ok(Self {
            runtime,
            engine,
            blacklist,
            storage: Arc::new(storage),
            fetcher: HostedConfigFetcher::new()?,
            rpc_server: Arc::new(AsyncMutex::new(None)),
            broadcast: Arc::new(StdMutex::new(None)),
            pending_prompts: Arc::new(StdMutex::new(HashMap::new())),
            nickname_shared: Arc::new(StdMutex::new(config.preferences.nickname.clone())),
            active_engine_shared: Arc::new(StdMutex::new(
                config
                    .active_profile()
                    .map(|p| p.effective_engine())
                    .unwrap_or(EngineKind::EasyTier),
            )),
            local_snapshot_shared: Arc::new(StdMutex::new(MeshSnapshot::default())),
            quick_policy: Arc::new(StdMutex::new(config.preferences.quick_checks)),
            updates_tx: Updates {
                tx: updates_tx,
                scope: CancellationToken::new(),
                waker: Arc::new(StdMutex::new(None)),
            },
            updates_rx,
            worker: StdMutex::new(None),
        })
    }

    pub fn set_waker(&self, waker: Waker) {
        *self.updates_tx.waker.lock().unwrap() = Some(waker);
    }

    /// Drains pending background updates into `AppState` and persists config changes when needed.
    pub fn drain_updates(&self, state: &mut AppState) {
        let mut config_dirty = false;
        while let Ok((scope, update)) = self.updates_rx.try_recv() {
            if scope.is_cancelled() {
                continue;
            }
            match update {
                UiUpdate::ConnectionChanged(conn) => {
                    if matches!(state.connection, ConnectionState::Disconnecting { .. })
                        && !matches!(
                            conn,
                            ConnectionState::Disconnected | ConnectionState::Error { .. }
                        )
                    {
                        continue;
                    }
                    if let ConnectionState::Connected { virtual_ip, .. } = &conn {
                        state.local_virtual_ip = *virtual_ip;
                    } else if matches!(
                        conn,
                        ConnectionState::Disconnected | ConnectionState::Error { .. }
                    ) {
                        state.reset_session();
                    }
                    state.connection = conn;
                    if matches!(state.connection, ConnectionState::Disconnected)
                        && let Some(id) = state.switch_after_disconnect.take()
                    {
                        self.connect_profile(state, id);
                    } else if matches!(state.connection, ConnectionState::Error { .. }) {
                        state.switch_after_disconnect = None;
                    }
                }
                UiUpdate::Snapshot(mut snap) => {
                    if !state.connection.is_connected() {
                        continue;
                    }
                    state.rpc_peers.retain(|id, rpc| {
                        rpc.seen.elapsed() <= crate::state::RPC_PEER_FRESHNESS
                            && snap.rpc_owner(rpc.address).is_some_and(|n| n.id == *id)
                    });
                    state
                        .quick_records
                        .retain(|id, r| snap.rpc_owner(r.address).is_some_and(|n| n.id == *id));
                    // 只有同一在线节点的已验证 RPC 信息可以跨快照保留。
                    for node in &mut snap.nodes {
                        if state.rpc_peers.contains_key(&node.id)
                            && let Some(prev) = state
                                .snapshot
                                .nodes
                                .iter()
                                .find(|p| p.id == node.id && p.virtual_ip == node.virtual_ip)
                        {
                            if node.nickname.is_none() {
                                node.nickname = prev.nickname.clone();
                            }
                            if node.meshlink_version.is_none() {
                                node.meshlink_version = prev.meshlink_version.clone();
                            }
                            if node.reverse_route.is_none() {
                                node.reverse_route = prev.reverse_route.clone();
                            }
                            if node.jitter_ms.is_none() {
                                node.jitter_ms = prev.jitter_ms;
                            }
                        }
                    }
                    state.local_virtual_ip = snap.local_virtual_ip;
                    state.record_snapshot(&mut snap, Instant::now());
                    *self.local_snapshot_shared.lock().unwrap() = snap.clone();
                    state.snapshot = snap;
                }
                UiUpdate::HostedStatus(status) => {
                    state.hosted_status = status;
                }
                UiUpdate::ImportFinished { profile, connect } => {
                    state.import_task = None;
                    match profile {
                        Ok(profile) => self.store_profile(state, profile, connect),
                        Err(error) => {
                            state.push_log(format!("Import: {error}"));
                            state.profile_form.error = Some(state.strings().tr(
                                "无法下载或读取配置，请检查地址后重试。", "Could not load the network. Check the address and try again.").into());
                        }
                    }
                }
                UiUpdate::RelayChanged {
                    key,
                    disallowed,
                    result,
                } => {
                    state.relay_pending = None;
                    if let Err(err) = result {
                        state.push_log(err);
                        state.push_toast(
                            state.strings().tr(
                                "未能更新中转设置，请重试。",
                                "Could not change relay settings. Try again.",
                            ),
                            true,
                        );
                        continue;
                    }
                    if disallowed {
                        state.disallowed_relays.insert(key.clone());
                    } else {
                        state.disallowed_relays.remove(&key);
                    }
                    if let Some(profile) = state.config.active_profile_mut() {
                        profile.overrides.disallowed_relays = state.disallowed_relays.clone();
                    }
                    if let Some(node) = state.snapshot.nodes.iter_mut().find(|node| node.id == key)
                    {
                        node.disallowed_as_relay = disallowed;
                    }
                    config_dirty = true;
                }
                UiUpdate::HostedConfigFetched {
                    profile_id,
                    config,
                    etag,
                    sha256,
                    fetched_at,
                } => {
                    if let Some(profile) = state
                        .config
                        .profiles
                        .iter_mut()
                        .find(|p| p.id == profile_id)
                    {
                        if state.config.preferences.auto_apply_hosted_updates {
                            profile.apply_remote_update(config, etag, sha256, fetched_at.clone());
                            state.hosted_status = HostedSyncStatus::Synced {
                                synced_at: fetched_at,
                            };
                        } else {
                            let rev = config.revision;
                            profile.pending_update = Some(config);
                            state.hosted_status =
                                HostedSyncStatus::UpdateAvailable { revision: rev };
                        }
                        config_dirty = true;
                    }
                }
                UiUpdate::PeerTelemetryUpdated {
                    peer_id,
                    virtual_ip,
                    telemetry,
                    quick,
                } => {
                    if telemetry.virtual_ip != Some(virtual_ip)
                        || telemetry.engine != state.snapshot.engine
                        || !state
                            .snapshot
                            .rpc_owner(virtual_ip)
                            .is_some_and(|node| node.id == peer_id)
                    {
                        continue;
                    }
                    if let Some(node) = state.snapshot.nodes.iter_mut().find(|n| n.id == peer_id) {
                        node.nickname = Some(telemetry.nickname);
                        node.meshlink_version = Some(telemetry.app_version);
                        node.reverse_route = telemetry.route_to_requester;
                        state.rpc_peers.insert(
                            peer_id,
                            RpcPeer {
                                address: virtual_ip,
                                seen: Instant::now(),
                                quick,
                            },
                        );
                    }
                }
                UiUpdate::QuickCheckFinished {
                    peer_id,
                    address,
                    outcome,
                } => {
                    state.finish_quick_check(peer_id, address, outcome);
                }
                UiUpdate::PingResult {
                    peer_id,
                    rtt_ms,
                    jitter_ms,
                    loss_pct,
                } => {
                    state.ping_in_flight = None;
                    if let Some(node) = state.snapshot.nodes.iter_mut().find(|n| n.id == peer_id) {
                        node.latency_ms = Some(rtt_ms);
                        node.jitter_ms = Some(jitter_ms);
                        node.packet_loss_pct = Some(loss_pct);
                    }
                    state.push_log(format!(
                        "Ping probe: {rtt_ms:.1} ms avg, {jitter_ms:.1} ms jitter, {loss_pct:.0}% loss"
                    ));
                    let message = if state.strings().is_zh {
                        format!(
                            "平均延迟 {rtt_ms:.1} ms，抖动 {jitter_ms:.1} ms，丢包 {loss_pct:.0}%"
                        )
                    } else {
                        format!(
                            "Ping {rtt_ms:.1} ms, jitter {jitter_ms:.1} ms, loss {loss_pct:.0}%"
                        )
                    };
                    state.push_toast(message, false);
                }
                UiUpdate::PingFailed { peer_id: _, error } => {
                    state.ping_in_flight = None;
                    state.push_log(format!("Ping probe failed: {error}"));
                    state.push_toast(
                        state
                            .strings()
                            .tr("好友未响应延迟测试。", "No response to the ping test."),
                        true,
                    );
                }
                UiUpdate::IncomingIperf3(prompt) => {
                    if state.ready() && prompt.deadline > Instant::now() {
                        state.incoming_prompt = Some(prompt);
                    } else {
                        self.pending_prompts
                            .lock()
                            .unwrap()
                            .remove(&prompt.request.test_id);
                    }
                }
                UiUpdate::PromptCleared(id) => {
                    if state
                        .incoming_prompt
                        .as_ref()
                        .is_some_and(|p| p.request.test_id == id)
                    {
                        state.incoming_prompt = None;
                    }
                }
                UiUpdate::SpeedtestStatus(text) => {
                    state.speedtest.status_text = text;
                }
                UiUpdate::SpeedtestFinished {
                    summary,
                    samples,
                    error,
                } => {
                    state.speedtest.running = false;
                    if let Some(s) = summary {
                        state.speedtest.status_text.clear();
                        state.speedtest.samples = samples;
                        state.speedtest.latest_result = Some(s.clone());
                        state.config.record_speedtest(s);
                        config_dirty = true;
                        if state.page != Page::SpeedTest {
                            state.push_toast(
                                state.strings().tr(
                                    "测速完成，可在测速页查看结果。",
                                    "Results are ready in Speed Test.",
                                ),
                                false,
                            );
                        }
                    } else if let Some(err) = error {
                        let s = state.strings();
                        state.speedtest.status_text.clear();
                        state.push_log(format!("Speedtest failed: {err}"));
                        let msg = match err.as_str() {
                            "declined by user" | "declined by peer" => {
                                s.tr("好友拒绝了请求。", "Your peer declined the request.")
                            }
                            "request timed out" => s.tr(
                                "好友未在 30 秒内回应。",
                                "Your peer did not respond within 30 seconds.",
                            ),
                            _ => s.tr(
                                "测速失败，请检查对方是否在线或查看诊断日志。",
                                "Speed test failed. Check the target or open the diagnostic log.",
                            ),
                        };
                        state.speedtest.error = Some(msg.to_string());
                        if state.page != Page::SpeedTest {
                            state.push_toast(msg, true);
                        }
                    }
                }
                UiUpdate::Log(line) => {
                    state.push_log(line);
                }
                UiUpdate::SyncInFlight(in_flight) => {
                    state.sync_in_flight = in_flight;
                }
            }
        }

        if config_dirty {
            self.persist(state);
        }
    }

    fn persist(&self, state: &mut AppState) {
        state.preferences_dirty = false;
        match self.storage.save(&state.config) {
            Ok(()) => state.save_failed = false,
            Err(err) => {
                state.save_failed = true;
                state.push_log(format!("Save: {err:#}"));
            }
        }
    }

    fn select(&self, state: &mut AppState, id: String) {
        state.config.active_profile_id = Some(id);
        state.disallowed_relays = state
            .config
            .active_profile()
            .map(|p| p.overrides.disallowed_relays.clone())
            .unwrap_or_default();
        self.blacklist.replace(state.disallowed_relays.clone());
        state.reset_sync();
        state.connection = ConnectionState::Disconnected;
    }

    fn connect_profile(&self, state: &mut AppState, id: String) {
        if state.connection.is_busy()
            || state.import_task.is_some()
            || state.relay_pending.is_some()
            || !state.config.profiles.iter().any(|p| p.id == id)
        {
            return;
        }
        state.navigate(Page::Home);
        if state.connection.is_connected() {
            // 断开完成后再切换，旧会话的快照绝不显示在新网络下。
            state.switch_after_disconnect = Some(id);
            self.start_disconnect(state);
        } else {
            self.select(state, id);
            self.persist(state);
            self.start_connect(state);
        }
    }

    fn store_profile(&self, state: &mut AppState, profile: MeshProfile, connect: bool) {
        let live = state.connection.is_busy() || state.connection.is_connected();
        if live && state.config.active_profile_id.as_ref() == Some(&profile.id) {
            state.profile_form.error = Some(
                state
                    .strings()
                    .tr(
                        "请先断开当前网络，再替换它的配置。",
                        "Disconnect before replacing this network.",
                    )
                    .to_string(),
            );
            return;
        }
        let id = state.config.upsert_profile(profile);
        state.profile_form = Default::default();
        if !live && connect {
            self.select(state, id.clone());
        } else if !live && state.config.active_profile_id.as_ref() == Some(&id) {
            state.reset_sync();
        }
        self.persist(state);
        if connect && !live {
            state.navigate(Page::Home);
            self.start_connect(state);
        } else {
            state.navigate(Page::Profiles);
            state.profile_page = ProfilePage::Details(id);
        }
    }

    fn save_manual_profile(&self, state: &mut AppState) {
        if state.connection.is_busy()
            || state.import_task.is_some()
            || state.relay_pending.is_some()
        {
            return;
        }
        let existing = match &state.profile_page {
            ProfilePage::Create => None,
            ProfilePage::Edit(id) => {
                let Some(profile) = state.config.profiles.iter_mut().find(|p| {
                    &p.id == id && matches!(p.source, meshlink_core::ProfileSource::Manual)
                }) else {
                    state.navigate(Page::Profiles);
                    return;
                };
                Some(profile)
            }
            _ => return,
        };
        let mut cfg = existing
            .as_ref()
            .map(|p| p.remote.clone())
            .unwrap_or_default();
        let form = &state.profile_form;
        cfg.engine = form.manual_engine;
        let (fields, network, secret, servers) = match cfg.engine {
            EngineKind::EasyTier => {
                let et = cfg.easytier.get_or_insert_default();
                (
                    &form.easytier,
                    &mut et.network_name,
                    &mut et.network_secret,
                    &mut et.peers,
                )
            }
            EngineKind::Vnt => {
                let vnt = cfg.vnt.get_or_insert_default();
                (
                    &form.vnt,
                    &mut vnt.network_code,
                    &mut vnt.password,
                    &mut vnt.server_addrs,
                )
            }
        };
        if fields.network != *network {
            *network = fields.network.trim().to_string();
        }
        secret.clone_from(&fields.secret);
        if fields.server != servers.join(", ") {
            *servers = fields
                .server
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
        }
        if form.manual_name.trim().is_empty() {
            cfg.name.clone_from(network);
        } else if form.manual_name != cfg.name {
            cfg.name = form.manual_name.trim().to_string();
        }
        if let Err(err) = cfg.validate() {
            state.push_log(err.to_string());
            state.profile_form.error = Some(
                state
                    .strings()
                    .tr(
                        "请检查网络名称和服务器地址。",
                        "Check the network name and server address.",
                    )
                    .into(),
            );
            return;
        }
        if let Some(profile) = existing {
            // 仅更新保存的配置；在线会话继续使用连接时的引擎和密钥。
            if profile.effective_engine() == cfg.engine {
                cfg.engine = profile.remote.engine;
            } else {
                profile.overrides.engine_override = None;
            }
            profile.remote = cfg;
            let id = profile.id.clone();
            state.navigate(Page::Profiles);
            state.profile_page = ProfilePage::Details(id);
            self.persist(state);
        } else {
            self.store_profile(state, MeshProfile::new_manual(cfg), false);
        }
    }

    fn session_updates(&self) -> Updates {
        match self.worker.lock().unwrap().as_ref() {
            Some((token, _)) => self.updates_tx.scoped(token),
            None => self.updates_tx.clone(),
        }
    }

    pub fn dispatch(&self, state: &mut AppState, cmd: UiCommand) {
        match cmd {
            UiCommand::Connect => self.start_connect(state),
            UiCommand::Disconnect => self.start_disconnect(state),
            UiCommand::ImportInvite { raw, connect } => self.import_invite(state, raw, connect),
            UiCommand::ConnectProfile(id) => self.connect_profile(state, id),
            UiCommand::RemoveProfile(id) => {
                let active = state.config.active_profile_id.as_ref() == Some(&id);
                if state.connection.is_busy()
                    || (active && state.connection.is_connected())
                    || state.import_task.is_some()
                {
                    return;
                }
                if state.config.remove_profile(&id) {
                    if active {
                        state.reset_sync();
                        state.connection = ConnectionState::Disconnected;
                        state.disallowed_relays = state
                            .config
                            .active_profile()
                            .map(|p| p.overrides.disallowed_relays.clone())
                            .unwrap_or_default();
                    }
                    state.navigate(Page::Profiles);
                    self.persist(state);
                }
            }
            UiCommand::SaveManualProfile => self.save_manual_profile(state),
            UiCommand::CheckHostedUpdate => {
                if !state.sync_in_flight
                    && let Some(profile) = state
                        .config
                        .active_profile()
                        .filter(|p| p.hosted_url().is_some())
                        .cloned()
                {
                    state.sync_in_flight = true;
                    self.check_hosted_update(profile, &state.sync_scope);
                }
            }
            UiCommand::ApplyPendingUpdate => {
                if let Some(profile) = state.config.active_profile_mut()
                    && let Some(pending) = profile.pending_update.take()
                {
                    let sha = HostedConfig::content_sha256(
                        serde_json::to_vec(&pending).unwrap_or_default().as_slice(),
                    );
                    profile.apply_remote_update(
                        pending,
                        None,
                        sha,
                        chrono::Utc::now().to_rfc3339(),
                    );
                    self.persist(state);
                    state.hosted_status = HostedSyncStatus::Synced {
                        synced_at: chrono::Utc::now().to_rfc3339(),
                    };
                }
            }
            UiCommand::SetPeerRelayDisallowed {
                peer_key,
                disallowed,
            } => {
                if !state.ready()
                    || state.relay_pending.is_some()
                    || !state
                        .snapshot
                        .nodes
                        .iter()
                        .any(|n| n.id == peer_key && !n.is_self)
                {
                    return;
                }
                state.relay_pending = Some(peer_key.clone());
                let engine = self.engine.clone();
                let tx = self.session_updates();
                self.runtime.spawn(async move {
                    let guard = engine.lock().await;
                    let result = guard
                        .set_peer_relay_disallowed(&peer_key, disallowed)
                        .await
                        .map(|_| ())
                        .map_err(|err| err.to_string());
                    if result.is_err() {
                        let _ = guard
                            .set_peer_relay_disallowed(&peer_key, !disallowed)
                            .await;
                    }
                    tx.send(UiUpdate::RelayChanged {
                        key: peer_key,
                        disallowed,
                        result,
                    });
                });
            }
            UiCommand::QuickCheckPeer { peer_ip, peer_id } => {
                self.start_quick_check(state, peer_id, peer_ip)
            }
            UiCommand::PingPeer { peer_ip, peer_id } => {
                if !state.ready()
                    || state.ping_in_flight.is_some()
                    || !state.snapshot.nodes.iter().any(|n| {
                        n.id == peer_id && state.rpc_peer(n) && n.virtual_ip == Some(peer_ip)
                    })
                {
                    return;
                }
                state.ping_in_flight = Some(peer_id.clone());
                let secret = state
                    .current_profile()
                    .map(|p| {
                        p.remote
                            .active_network_secret(p.effective_engine())
                            .to_string()
                    })
                    .unwrap_or_default();
                let port = state.rpc_port();
                let tx = self.session_updates();
                self.runtime.spawn(async move {
                    let client = RpcClient::new(&secret).with_timeout(Duration::from_secs(10));
                    let addr = SocketAddr::new(peer_ip.into(), port);
                    match client.ping_probe(addr, 5).await {
                        Ok(res) => {
                            tx.send(UiUpdate::PingResult {
                                peer_id,
                                rtt_ms: res.rtt_ms,
                                jitter_ms: res.jitter_ms,
                                loss_pct: res.loss_pct,
                            });
                        }
                        Err(err) => {
                            tx.send(UiUpdate::PingFailed {
                                peer_id,
                                error: err.to_string(),
                            });
                        }
                    }
                });
            }
            UiCommand::StartSpeedtest {
                target_label,
                target_ip,
                manual_addr,
                protocol,
                direction,
                duration_secs,
                parallel_streams,
                udp_bitrate_bps,
            } => {
                if state.speedtest.running || state.quick_in_flight.is_some() {
                    return;
                }
                let s = state.strings();
                if manual_addr.is_none()
                    && (!state.ready()
                        || target_ip.is_none()
                        || !state
                            .snapshot
                            .nodes
                            .iter()
                            .any(|n| state.rpc_peer(n) && n.virtual_ip == target_ip))
                {
                    state.speedtest.error = Some(
                        s.tr("请选择在线好友。", "Choose an online peer.")
                            .to_string(),
                    );
                    return;
                }
                let manual = manual_addr.as_deref().and_then(parse_test_address);
                if manual_addr.is_some() && manual.is_none() {
                    state.speedtest.error = Some(
                        s.tr(
                            "请检查服务器地址和端口。",
                            "Check the server address and port.",
                        )
                        .to_string(),
                    );
                    return;
                }
                state.speedtest.running = true;
                state.speedtest.error = None;
                state.speedtest.latest_result = None;
                state.speedtest.samples.clear();
                state.speedtest.status_text = s.tr("正在请求测速…", "Requesting test…").to_string();
                let secret = state
                    .current_profile()
                    .map(|p| {
                        p.remote
                            .active_network_secret(p.effective_engine())
                            .to_string()
                    })
                    .unwrap_or_default();
                let rpc_port = state.rpc_port();
                let my_nick = state.config.preferences.nickname.clone();
                let my_ip = state.local_virtual_ip.unwrap_or(Ipv4Addr::LOCALHOST);
                let tx = if manual.is_some() {
                    self.updates_tx.clone()
                } else {
                    self.session_updates()
                };

                let cancel = tx.scope.clone();
                self.runtime.spawn(async move {
                    cancel
                        .run_until_cancelled(async move {
                            let emit = |u| tx.send(u);

                            if let Some((host, port)) = manual {
                                emit(UiUpdate::SpeedtestStatus(s.btn_running.into()));
                                let params = SpeedtestParams {
                                    target_label,
                                    target_host: host,
                                    port,
                                    protocol,
                                    direction,
                                    duration_secs,
                                    parallel_streams,
                                    udp_bitrate_bps,
                                };
                                match run_client_test(&params, None).await {
                                    Ok(out) => emit(UiUpdate::SpeedtestFinished {
                                        summary: Some(out.summary),
                                        samples: out.samples,
                                        error: None,
                                    }),
                                    Err(err) => emit(UiUpdate::SpeedtestFinished {
                                        summary: None,
                                        samples: Vec::new(),
                                        error: Some(err.to_string()),
                                    }),
                                }
                                return;
                            }

                            let Some(peer_ip) = target_ip else {
                                emit(UiUpdate::SpeedtestFinished {
                                    summary: None,
                                    samples: Vec::new(),
                                    error: Some("no target peer selected".to_string()),
                                });
                                return;
                            };

                            let client =
                                RpcClient::new(&secret).with_timeout(Duration::from_secs(35));
                            let rpc_addr = SocketAddr::new(peer_ip.into(), rpc_port);
                            let test_id = uuid::Uuid::new_v4().to_string();
                            emit(UiUpdate::SpeedtestStatus(
                                s.tr("等待好友同意…", "Waiting for approval…").into(),
                            ));
                            let decision = match client
                                .request_iperf3(
                                    rpc_addr,
                                    IncomingIperf3Request {
                                        test_id: test_id.clone(),
                                        requester_nickname: my_nick,
                                        requester_ip: my_ip,
                                        protocol,
                                        direction,
                                        duration_secs,
                                        parallel_streams,
                                        udp_bitrate_bps,
                                    },
                                )
                                .await
                            {
                                Ok(d) => d,
                                Err(err) => {
                                    emit(UiUpdate::SpeedtestFinished {
                                        summary: None,
                                        samples: Vec::new(),
                                        error: Some(err.to_string()),
                                    });
                                    return;
                                }
                            };
                            if !decision.accepted {
                                let reason = decision
                                    .reason
                                    .unwrap_or_else(|| "declined by peer".to_string());
                                emit(UiUpdate::SpeedtestFinished {
                                    summary: None,
                                    samples: Vec::new(),
                                    error: Some(reason),
                                });
                                return;
                            }
                            let Some(port) = decision.port else {
                                emit(UiUpdate::SpeedtestFinished {
                                    summary: None,
                                    samples: Vec::new(),
                                    error: Some("peer did not provide test port".to_string()),
                                });
                                return;
                            };

                            emit(UiUpdate::SpeedtestStatus(s.btn_running.into()));
                            let params = SpeedtestParams {
                                target_label,
                                target_host: peer_ip.to_string(),
                                port,
                                protocol,
                                direction,
                                duration_secs,
                                parallel_streams,
                                udp_bitrate_bps,
                            };
                            match run_client_test(&params, None).await {
                                Ok(out) => {
                                    let _ = client
                                        .report_iperf3_complete(
                                            rpc_addr,
                                            test_id,
                                            Some(out.summary.clone()),
                                            None,
                                        )
                                        .await;
                                    emit(UiUpdate::SpeedtestFinished {
                                        summary: Some(out.summary),
                                        samples: out.samples,
                                        error: None,
                                    });
                                }
                                Err(err) => {
                                    let _ = client
                                        .report_iperf3_complete(
                                            rpc_addr,
                                            test_id,
                                            None,
                                            Some(err.to_string()),
                                        )
                                        .await;
                                    emit(UiUpdate::SpeedtestFinished {
                                        summary: None,
                                        samples: Vec::new(),
                                        error: Some(err.to_string()),
                                    });
                                }
                            }
                        })
                        .await;
                });
            }
            UiCommand::RespondIperf3 {
                test_id,
                accept,
                reason,
            } => {
                if !state
                    .incoming_prompt
                    .as_ref()
                    .is_some_and(|p| p.request.test_id == test_id)
                {
                    return;
                }
                let accept = accept
                    && state
                        .incoming_prompt
                        .as_ref()
                        .is_some_and(|p| p.deadline > Instant::now());
                state.incoming_prompt = None;
                if let Some(tx) = self.pending_prompts.lock().unwrap().remove(&test_id) {
                    let decision = if accept {
                        Iperf3Approval::Accept
                    } else {
                        Iperf3Approval::Decline {
                            reason: reason.unwrap_or_else(|| "declined by user".to_string()),
                        }
                    };
                    let _ = tx.send(decision);
                }
            }
            UiCommand::SaveNetworkOptions => self.persist(state),
            UiCommand::SavePreferences => {
                *self.quick_policy.lock().unwrap() = state.config.preferences.quick_checks;
                let nick = &state.config.preferences.nickname;
                *self.nickname_shared.lock().unwrap() = state
                    .current_profile()
                    .map_or_else(|| nick.clone(), |p| p.effective_nickname(nick));
                self.persist(state);
            }
            UiCommand::Shutdown => {
                state.switch_after_disconnect = None;
                self.start_disconnect(state);
            }
        }
    }

    fn start_quick_check(&self, state: &mut AppState, peer_id: String, address: Ipv4Addr) {
        let Some(local_ip) = state.local_virtual_ip else {
            return;
        };
        let Some(node) = state
            .snapshot
            .nodes
            .iter()
            .find(|n| n.id == peer_id && n.virtual_ip == Some(address))
        else {
            return;
        };
        if state.quick_access(node) != Some(QuickCheckAccess::Allowed)
            || state.quick_in_flight.is_some()
            || state.speedtest.running
            || state.incoming_prompt.is_some()
            || state.quick_wait(node).is_some()
        {
            return;
        }
        let Some(profile) = state.current_profile() else {
            return;
        };
        let client = RpcClient::new(
            profile
                .remote
                .active_network_secret(profile.effective_engine()),
        );
        let endpoint = SocketAddr::from((address, state.rpc_port()));
        let tx = self.session_updates();
        let scope = tx.scope.clone();
        state.last_quick_start = Some(Instant::now());
        state.quick_in_flight = Some(peer_id.clone());
        state.quick_records.remove(&peer_id);
        self.runtime.spawn(async move {
            let Some(result) = scope
                .run_until_cancelled(client.quick_check(endpoint, local_ip))
                .await
            else {
                return;
            };
            let outcome = match result {
                Ok(report) => QuickCheckOutcome::Measured(report),
                Err(QuickCheckError::Busy) => QuickCheckOutcome::Busy,
                Err(QuickCheckError::Cooldown) => QuickCheckOutcome::Cooldown,
                Err(QuickCheckError::Unavailable) => QuickCheckOutcome::Unavailable,
                Err(QuickCheckError::Transport(error)) => {
                    tx.send(UiUpdate::Log(format!("Quick check: {error:#}")));
                    QuickCheckOutcome::Failed
                }
            };
            tx.send(UiUpdate::QuickCheckFinished {
                peer_id,
                address,
                outcome,
            });
        });
    }

    fn start_connect(&self, state: &mut AppState) {
        if state.connection.is_connected()
            || state.connection.is_busy()
            || state.import_task.is_some()
        {
            return;
        }
        let Some(profile) = state.config.active_profile().cloned() else {
            state.navigate(Page::Home);
            return;
        };
        let engine_kind = profile.effective_engine();
        let nickname = profile.effective_nickname(&state.config.preferences.nickname);
        let static_ipv4 = profile
            .overrides
            .static_ipv4
            .as_deref()
            .and_then(|s| s.parse::<Ipv4Addr>().ok());
        let rpc_port = state.config.preferences.rpc_port;
        let lan_bcast = state.config.preferences.lan_broadcast_forward;
        let secret = profile
            .remote
            .active_network_secret(engine_kind)
            .to_string();
        let profile_id = profile.id.clone();
        let hosted_url = profile.hosted_url().map(str::to_string);
        let poll_interval_secs = if hosted_url.is_some() && profile.remote.poll_interval_secs > 0 {
            profile.remote.effective_poll_interval_secs()
        } else {
            0
        };
        let (initial_etag, initial_sha) = match &profile.source {
            meshlink_core::ProfileSource::Hosted {
                etag, last_sha256, ..
            } => (etag.clone(), last_sha256.clone()),
            _ => (None, None),
        };

        *self.nickname_shared.lock().unwrap() = nickname.clone();
        *self.active_engine_shared.lock().unwrap() = engine_kind;
        self.blacklist
            .replace(profile.overrides.disallowed_relays.clone());

        *self.local_snapshot_shared.lock().unwrap() = MeshSnapshot::default();
        state.session = Some(Session {
            profile: profile.clone(),
            rpc_port,
            broadcast: lan_bcast,
        });
        state.connection = ConnectionState::Connecting {
            engine: engine_kind,
        };
        state.push_log(format!(
            "Connecting to '{}' via {engine_kind}…",
            profile.remote.name
        ));

        let engine = self.engine.clone();
        let fetcher = self.fetcher.clone();
        let rpc_server = self.rpc_server.clone();
        let broadcast = self.broadcast.clone();
        let token = CancellationToken::new();
        let stop = token.clone();
        let tx = self.updates_tx.scoped(&token);
        let pending_prompts = self.pending_prompts.clone();
        let nick_shared = self.nickname_shared.clone();
        let eng_shared = self.active_engine_shared.clone();
        let snap_shared = self.local_snapshot_shared.clone();
        let quick_policy = self.quick_policy.clone();

        let task = self.runtime.spawn(async move {
            let emit = |u| tx.send(u);

            let spec = EngineStartSpec {
                engine: engine_kind,
                hostname: nickname.clone(),
                static_ipv4,
                no_tun: false,
                easytier: profile.effective_easytier(),
                vnt: profile.effective_vnt(),
                disallowed_relays: profile.overrides.disallowed_relays.clone(),
            };

            {
                use futures::FutureExt;
                let mut guard = engine.lock().await;
                let start_res = std::panic::AssertUnwindSafe(guard.start(spec))
                    .catch_unwind()
                    .await;
                let err_msg = match start_res {
                    Ok(Ok(())) => None,
                    Ok(Err(err)) => Some((err.to_string(), format!("Connect failed: {err:#}"))),
                    Err(panic_payload) => {
                        let detail = if let Some(s) = panic_payload.downcast_ref::<&str>() {
                            (*s).to_string()
                        } else if let Some(s) = panic_payload.downcast_ref::<String>() {
                            s.clone()
                        } else {
                            "unexpected engine panic".to_string()
                        };
                        Some((
                            format!("Engine panic: {detail}"),
                            format!("Connect panicked: {detail}"),
                        ))
                    }
                };
                if let Some((short_msg, log_msg)) = err_msg {
                    emit(UiUpdate::ConnectionChanged(ConnectionState::Error {
                        message: short_msg.clone(),
                    }));
                    emit(UiUpdate::Log(log_msg));
                    return;
                }
            }

            if stop.is_cancelled() {return;}
            let vip = engine.lock().await.local_virtual_ip();
            emit(UiUpdate::ConnectionChanged(ConnectionState::Connected {
                engine: engine_kind,
                virtual_ip: vip,
            }));
            emit(UiUpdate::Log(format!(
                "Connected ({engine_kind}), virtual IP: {}",
                vip.map(|i| i.to_string()).unwrap_or_else(|| "assigning…".to_string())
            )));

            let rpc_handler = Arc::new(AppRpcHandler {
                tx: tx.clone(),

                pending_prompts,
                started_at: Instant::now(),
                nickname: nick_shared,
                active_engine: eng_shared,
                local_snapshot: snap_shared,
                quick_policy,
                has_shared_secret: !secret.trim().is_empty(),
            });
            let mut announced_ip = vip;
            let mut rpc_started = false;
            let mut bcast_started = !lan_bcast;

            let maybe_start_ip_services = async |ip: Ipv4Addr,
                                                 rpc_started: &mut bool,
                                                 bcast_started: &mut bool| {
                if !*bcast_started && let Ok(fwd) = LanBroadcastForwarder::start(ip) {
                    *broadcast.lock().unwrap() = Some(fwd);
                    *bcast_started = true;
                }
                if !*rpc_started {
                    match RpcServer::start(ip, rpc_port, &secret, rpc_handler.clone()).await {
                        Ok(srv) => {
                            *rpc_server.lock().await = Some(srv);
                            *rpc_started = true;
                            emit(UiUpdate::Log(format!(
                                "MeshLink RPC v1 listening on {ip}:{rpc_port}"
                            )));
                        }
                        Err(err) => {
                            emit(UiUpdate::Log(format!("RPC server warning: {err:#}")));
                        }
                    }
                }
            };

            if let Some(ip) = vip {
                maybe_start_ip_services(ip, &mut rpc_started, &mut bcast_started).await;
            }

            // Start periodic snapshot, peer RPC telemetry sync, and hosted config polling loop.
            let rpc_client = RpcClient::new(&secret).with_timeout(Duration::from_secs(3));
            let hosted_validators = Arc::new(StdMutex::new((initial_etag, initial_sha)));
            let mut last_hosted_poll = Instant::now();
            let mut tick = 0u64;
            loop {
                tokio::select! {
                    _ = stop.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {
                        tick += 1;
                        let snap_res = engine.lock().await.snapshot().await;
                        if let Ok(snap) = snap_res {
                            let my_ip = snap.local_virtual_ip;
                            if announced_ip != my_ip {
                                if let Some(srv)=rpc_server.lock().await.take(){srv.stop().await;}
                                if let Some(fwd)=broadcast.lock().unwrap().take(){fwd.stop();}
                                rpc_started=false;
                                bcast_started=!lan_bcast;
                                announced_ip=my_ip;
                                emit(UiUpdate::ConnectionChanged(ConnectionState::Connected {
                                    engine: engine_kind,
                                    virtual_ip: my_ip,
                                }));
                            }
                            if let Some(ip)=my_ip && (!rpc_started || !bcast_started) {
                                maybe_start_ip_services(ip, &mut rpc_started, &mut bcast_started).await;
                            }
                            let peers_to_sync: Vec<(String,Ipv4Addr)> = if tick % 3 == 1 {
                                snap.nodes
                                    .iter()
                                    .filter(|n| !n.is_self && n.is_online)
                                    .filter_map(|n| {let ip=n.virtual_ip?; snap.rpc_owner(ip).map(|_|(n.id.clone(),ip))})
                                    .collect()
                            } else {
                                Vec::new()
                            };
                            emit(UiUpdate::Snapshot(snap));
                            if let Some(requester_ip) = my_ip {
                                for (peer_id,peer_ip) in peers_to_sync {
                                    let client = rpc_client.clone();
                                    let tx2 = tx.clone();
                                    let cancel = stop.clone();
                                    tokio::spawn(async move {
                                        let addr = SocketAddr::new(peer_ip.into(), rpc_port);
                                        if let Ok(tel) = client.fetch_telemetry(addr, requester_ip).await {
                                            if cancel.is_cancelled() {return;}
                                            // 仅向确认过的 MeshLink 成员发送扩展探测；旧版仍使用不变的遥测帧。
                                            let quick = client.quick_check_access(addr).await.ok();
                                            tx2.send(UiUpdate::PeerTelemetryUpdated {peer_id, virtual_ip:peer_ip,telemetry:tel,quick});
                                        }
                                    });
                                }
                            }
                        }

                        if poll_interval_secs > 0
                            && last_hosted_poll.elapsed() >= Duration::from_secs(poll_interval_secs)
                            && let Some(url) = hosted_url.clone()
                        {
                            last_hosted_poll = Instant::now();
                            let fetcher2 = fetcher.clone();
                            let validators = hosted_validators.clone();
                            let pid = profile_id.clone();
                            let tx2 = tx.clone();
                            tokio::spawn(async move {
                                let (prev_etag, prev_sha) = validators.lock().unwrap().clone();
                                let emit2 = |u| tx2.send(u);
                                match fetcher2
                                    .fetch(&url, prev_etag.as_deref(), prev_sha.as_deref())
                                    .await
                                {
                                    Ok(HostedFetchOutcome::NotModified { checked_at }) => {
                                        emit2(UiUpdate::HostedStatus(HostedSyncStatus::UpToDate {
                                            checked_at,
                                        }));
                                    }
                                    Ok(HostedFetchOutcome::Updated {
                                        config,
                                        etag,
                                        sha256,
                                        fetched_at,
                                    }) => {
                                        *validators.lock().unwrap() =
                                            (etag.clone(), Some(sha256.clone()));
                                        emit2(UiUpdate::HostedConfigFetched {
                                            profile_id: pid,
                                            config,
                                            etag,
                                            sha256,
                                            fetched_at,

                                        });
                                    }
                                    Err(err) => {
                                        emit2(UiUpdate::HostedStatus(HostedSyncStatus::Failed {
                                            message: err.to_string(),
                                        }));
                                    }
                                }
                            });
                        }
                    }
                }
            }
        });
        *self.worker.lock().unwrap() = Some((token, task));
    }

    fn start_disconnect(&self, state: &mut AppState) {
        let engine_kind = match state.connection {
            ConnectionState::Connected { engine, .. } | ConnectionState::Connecting { engine } => {
                engine
            }
            _ => return,
        };
        state.connection = ConnectionState::Disconnecting {
            engine: engine_kind,
        };
        state.incoming_prompt = None;
        let engine = self.engine.clone();
        let rpc_server = self.rpc_server.clone();
        let broadcast = self.broadcast.clone();
        let worker = self.worker.lock().unwrap().take();
        if let Some((token, _)) = &worker {
            token.cancel();
        }
        self.pending_prompts.lock().unwrap().clear();
        state.reset_sync();
        let tx = self.updates_tx.clone();
        self.runtime.spawn(async move {
            if let Some((_, task)) = worker {
                let _ = task.await;
            }
            if let Some(srv) = rpc_server.lock().await.take() {
                srv.stop().await;
            }
            if let Some(fwd) = broadcast.lock().unwrap().take() {
                fwd.stop();
            }
            let result = match engine.lock().await.stop().await {
                Ok(()) => ConnectionState::Disconnected,
                Err(err) => ConnectionState::Error {
                    message: err.to_string(),
                },
            };
            tx.send(UiUpdate::ConnectionChanged(result));
        });
    }

    fn import_invite(&self, state: &mut AppState, raw: String, connect: bool) {
        if state.import_task.is_some()
            || state.connection.is_busy()
            || (connect && state.connection.is_connected())
        {
            return;
        }
        state.profile_form.error = None;
        match InviteLink::parse(&raw) {
            Err(_) => {
                state.profile_form.error = Some(
                    state
                        .strings()
                        .tr(
                            "邀请无效，请粘贴完整的邀请链接或配置地址。",
                            "Paste a complete invitation link or configuration URL.",
                        )
                        .into(),
                )
            }
            Ok(InviteLink::Inline { config }) => {
                self.store_profile(state, MeshProfile::new_manual(*config), connect)
            }
            Ok(InviteLink::Hosted { url, .. }) => {
                let task = CancellationToken::new();
                state.import_task = Some(task.clone());
                let fetcher = self.fetcher.clone();
                let tx = self.updates_tx.scoped(&task);
                self.runtime.spawn(async move {
                    let Some(result) = task
                        .run_until_cancelled(fetcher.fetch(&url, None, None))
                        .await
                    else {
                        return;
                    };
                    let profile = match result {
                        Ok(HostedFetchOutcome::Updated {
                            config,
                            etag,
                            sha256,
                            fetched_at,
                        }) => Ok(MeshProfile::new_hosted(
                            url, config, etag, sha256, fetched_at,
                        )),
                        Ok(HostedFetchOutcome::NotModified { .. }) => {
                            Err("No configuration returned".into())
                        }
                        Err(error) => Err(error.to_string()),
                    };
                    tx.send(UiUpdate::ImportFinished { profile, connect });
                });
            }
        }
    }

    fn check_hosted_update(&self, profile: MeshProfile, scope: &CancellationToken) {
        let Some(url) = profile.hosted_url().map(str::to_string) else {
            return;
        };
        let (prev_etag, prev_sha) = match &profile.source {
            meshlink_core::ProfileSource::Hosted {
                etag, last_sha256, ..
            } => (etag.clone(), last_sha256.clone()),
            _ => (None, None),
        };
        let fetcher = self.fetcher.clone();
        let tx = self.updates_tx.scoped(scope);
        self.runtime.spawn(async move {
            let emit = |u| tx.send(u);
            match fetcher
                .fetch(&url, prev_etag.as_deref(), prev_sha.as_deref())
                .await
            {
                Ok(HostedFetchOutcome::NotModified { checked_at }) => {
                    emit(UiUpdate::HostedStatus(HostedSyncStatus::UpToDate {
                        checked_at,
                    }));
                }
                Ok(HostedFetchOutcome::Updated {
                    config,
                    etag,
                    sha256,
                    fetched_at,
                }) => {
                    emit(UiUpdate::HostedConfigFetched {
                        profile_id: profile.id,
                        config,
                        etag,
                        sha256,
                        fetched_at,
                    });
                }
                Err(err) => {
                    emit(UiUpdate::HostedStatus(HostedSyncStatus::Failed {
                        message: err.to_string(),
                    }));
                }
            }
            emit(UiUpdate::SyncInFlight(false));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_edits_preserve_identity_preferences_and_the_connected_session() {
        use crate::state::ProfileFormState;
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let path =
            std::env::temp_dir().join(format!("meshlink-edit-{}.toml", uuid::Uuid::new_v4()));
        let mut state = AppState::default();
        let ctrl = AppController::new(&state.config, ConfigStorage::new(&path)).unwrap();
        state.navigate(Page::Profiles);
        state.profile_page = ProfilePage::Create;
        state.profile_form.easytier.network = "original".into();
        state.profile_form.easytier.secret = "old secret".into();
        ctrl.dispatch(&mut state, UiCommand::SaveManualProfile);
        let profile = state.config.active_profile_mut().unwrap();
        let id = profile.id.clone();
        assert_eq!(profile.remote.name, "original");
        profile.overrides.transport.easytier_compress = Some(false);
        profile.overrides.disallowed_relays.insert("123".into());
        profile.remote.easytier.as_mut().unwrap().mtu = 1300;
        profile.remote.easytier.as_mut().unwrap().network_name = "original ".into();
        let mut expected = profile.clone();
        state.session = Some(Session {
            profile: profile.clone(),
            rpc_port: state.config.preferences.rpc_port,
            broadcast: state.config.preferences.lan_broadcast_forward,
        });
        state.connection = ConnectionState::Connected {
            engine: EngineKind::EasyTier,
            virtual_ip: None,
        };
        state.profile_page = ProfilePage::Edit(id.clone());
        state.profile_form = ProfileFormState::for_edit(&expected);
        state.profile_form.manual_name = "Updated".into();
        ctrl.dispatch(&mut state, UiCommand::SaveManualProfile);
        expected.remote.name = "Updated".into();
        assert_eq!(state.config.active_profile(), Some(&expected));

        state.profile_page = ProfilePage::Edit(id.clone());
        state.profile_form = ProfileFormState::for_edit(&expected);
        state.profile_form.easytier.network = " friends ".into();
        state.profile_form.easytier.secret = " new secret ".into();
        state.profile_form.easytier.server = "relay.test:1234, , udp://relay.test:5678".into();
        ctrl.dispatch(&mut state, UiCommand::SaveManualProfile);
        let et = expected.remote.easytier.as_mut().unwrap();
        et.network_name = "friends".into();
        et.network_secret = " new secret ".into();
        et.peers = vec!["relay.test:1234".into(), "udp://relay.test:5678".into()];
        assert_eq!(state.config.profiles, [expected.clone()]);
        assert_eq!(state.config.active_profile(), Some(&expected));
        assert_eq!(state.profile_page, ProfilePage::Details(id.clone()));
        assert!(state.profile_form.easytier.secret.is_empty());
        assert!(state.connection.is_connected() && state.needs_reconnect());
        assert_eq!(
            state
                .current_profile()
                .unwrap()
                .remote
                .active_network_secret(EngineKind::EasyTier),
            "old secret"
        );
        assert_eq!(ctrl.storage.load().unwrap(), state.config);

        state.profile_page = ProfilePage::Edit(id.clone());
        state.profile_form = ProfileFormState::for_edit(&expected);
        state.profile_form.manual_engine = EngineKind::Vnt;
        state.profile_form.vnt.network = "vnt-game".into();
        state.profile_form.vnt.server.clear();
        ctrl.dispatch(&mut state, UiCommand::SaveManualProfile);
        assert!(state.profile_form.error.is_some());
        assert_eq!(state.config.active_profile(), Some(&expected));
        state.profile_form.vnt.server = "127.0.0.1:29872".into();
        state.profile_form.vnt.secret = "vnt password".into();
        ctrl.dispatch(&mut state, UiCommand::SaveManualProfile);
        let saved = ctrl.storage.load().unwrap();
        let profile = saved.active_profile().unwrap();
        assert_eq!(saved.profiles.len(), 1);
        assert_eq!(profile.id, id);
        assert_eq!(profile.effective_engine(), EngineKind::Vnt);
        assert_eq!(profile.remote.easytier, expected.remote.easytier);
        assert_eq!(
            profile.remote.active_network_secret(EngineKind::Vnt),
            "vnt password"
        );
        assert_eq!(profile.overrides, expected.overrides);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn completed_events_from_cancelled_operations_are_discarded() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut state = AppState::default();
        let path =
            std::env::temp_dir().join(format!("meshlink-test-{}.toml", uuid::Uuid::new_v4()));
        let ctrl = AppController::new(&state.config, ConfigStorage::new(path)).unwrap();
        let scope = CancellationToken::new();
        let tx = ctrl.updates_tx.scoped(&scope);
        tx.send(UiUpdate::Log("cancelled".into()));
        scope.cancel();
        ctrl.updates_tx.send(UiUpdate::Log("current".into()));
        ctrl.drain_updates(&mut state);
        assert_eq!(state.logs.len(), 1);
        assert!(state.logs[0].ends_with("current"));
    }
}
