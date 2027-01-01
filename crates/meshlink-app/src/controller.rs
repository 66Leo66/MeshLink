use crate::platform::broadcast::LanBroadcastForwarder;
use crate::state::{AppState, PendingIperf3Prompt};
use async_trait::async_trait;
use cpui::Waker;
use meshlink_core::model::PeerTelemetry;
use meshlink_core::{
    AppConfig, ConfigStorage, ConnectionState, EasyTierProfileConfig, EngineKind, EngineManager,
    EngineStartSpec, HostedConfig, HostedConfigFetcher, HostedFetchOutcome, HostedSyncStatus,
    IncomingIperf3Request, InviteLink, Iperf3Approval, MeshProfile, MeshSnapshot, RelayBlacklist,
    RoutePath, RpcClient, RpcServer, RpcServerHandler, SpeedtestDirection, SpeedtestParams,
    SpeedtestProtocol, SpeedtestSample, SpeedtestSummary, VntProfileConfig, run_client_test,
};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as AsyncMutex, oneshot};

pub enum UiCommand {
    Connect,
    Disconnect,
    ImportInvite(String),
    SelectProfile(String),
    RemoveProfile(String),
    CreateManualProfile {
        name: String,
        engine: EngineKind,
        network: String,
        secret: String,
        server: String,
    },
    CheckHostedUpdate,
    ApplyPendingUpdate,
    SetPeerRelayDisallowed {
        peer_key: String,
        disallowed: bool,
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
    Shutdown,
}

pub enum UiUpdate {
    ConnectionChanged(ConnectionState),
    Snapshot(MeshSnapshot),
    HostedStatus(HostedSyncStatus),
    ProfileUpdated(MeshProfile),
    HostedConfigFetched {
        profile_id: String,
        config: HostedConfig,
        etag: Option<String>,
        sha256: String,
        fetched_at: String,
        auto_apply: bool,
    },
    PeerTelemetryUpdated {
        virtual_ip: Ipv4Addr,
        telemetry: PeerTelemetry,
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
    IncomingIperf3(IncomingIperf3Request),
    SpeedtestStatus(String),
    SpeedtestFinished {
        summary: Option<SpeedtestSummary>,
        samples: Vec<SpeedtestSample>,
        error: Option<String>,
    },
    Log(String),
    Toast {
        message: String,
        is_error: bool,
    },
    SyncInFlight(bool),
    PromptCleared,
}

struct AppRpcHandler {
    tx: Sender<UiUpdate>,
    waker: Arc<StdMutex<Option<Waker>>>,
    pending_prompts: Arc<StdMutex<HashMap<String, oneshot::Sender<Iperf3Approval>>>>,
    started_at: Instant,
    nickname: Arc<StdMutex<String>>,
    active_engine: Arc<StdMutex<EngineKind>>,
    local_snapshot: Arc<StdMutex<MeshSnapshot>>,
}

impl AppRpcHandler {
    fn emit(&self, update: UiUpdate) {
        let _ = self.tx.send(update);
        if let Some(w) = self.waker.lock().unwrap().as_ref() {
            w.wake();
        }
    }
}

#[async_trait]
impl RpcServerHandler for AppRpcHandler {
    async fn telemetry_for(&self, requester_ip: Ipv4Addr) -> PeerTelemetry {
        let snap = self.local_snapshot.lock().unwrap().clone();
        let route_to_requester: Option<RoutePath> = snap
            .nodes
            .iter()
            .find(|n| n.virtual_ip == Some(requester_ip))
            .map(|n| n.route.clone());
        let (tx_bytes, rx_bytes) = snap
            .nodes
            .iter()
            .filter(|n| !n.is_self)
            .fold((0u64, 0u64), |(t, r), n| {
                (t.saturating_add(n.traffic.tx_bytes), r.saturating_add(n.traffic.rx_bytes))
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
        self.pending_prompts
            .lock()
            .unwrap()
            .insert(test_id.clone(), reply_tx);
        self.emit(UiUpdate::IncomingIperf3(request));

        match tokio::time::timeout(Duration::from_secs(30), reply_rx).await {
            Ok(Ok(decision)) => decision,
            _ => {
                self.pending_prompts.lock().unwrap().remove(&test_id);
                self.emit(UiUpdate::PromptCleared);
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
            self.emit(UiUpdate::Log(format!(
                "Incoming speedtest finished: {:.1} Mbps send / {:.1} Mbps recv",
                s.send_mbps, s.recv_mbps
            )));
        } else if let Some(err) = error {
            self.emit(UiUpdate::Log(format!("Incoming speedtest error: {err}")));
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
    updates_tx: Sender<UiUpdate>,
    updates_rx: Receiver<UiUpdate>,
    waker: Arc<StdMutex<Option<Waker>>>,
    poll_stop: Arc<AsyncMutex<Option<tokio_util::sync::CancellationToken>>>,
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
            updates_tx,
            updates_rx,
            waker: Arc::new(StdMutex::new(None)),
            poll_stop: Arc::new(AsyncMutex::new(None)),
        })
    }

    pub fn set_waker(&self, waker: Waker) {
        *self.waker.lock().unwrap() = Some(waker);
    }

    /// Drains pending background updates into `AppState` and persists config changes when needed.
    pub fn drain_updates(&self, state: &mut AppState) {
        let mut config_dirty = false;
        while let Ok(update) = self.updates_rx.try_recv() {
            match update {
                UiUpdate::ConnectionChanged(conn) => {
                    if let ConnectionState::Connected { virtual_ip, .. } = &conn {
                        state.local_virtual_ip = *virtual_ip;
                    } else if matches!(conn, ConnectionState::Disconnected) {
                        state.local_virtual_ip = None;
                        state.snapshot = MeshSnapshot::default();
                        state.clear_metrics();
                    }
                    state.status_message = state.strings().connection_label(&conn).to_string();
                    state.connection = conn;
                }
                UiUpdate::Snapshot(mut snap) => {
                    // Preserve RPC-synced nickname, meshlink_version, reverse_route, and jitter across engine polls.
                    for node in &mut snap.nodes {
                        if let Some(prev) = state.snapshot.nodes.iter().find(|p| p.id == node.id) {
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
                    if snap.local_virtual_ip.is_some() {
                        state.local_virtual_ip = snap.local_virtual_ip;
                    }
                    state.record_snapshot(&mut snap, Instant::now());
                    *self.local_snapshot_shared.lock().unwrap() = snap.clone();
                    state.snapshot = snap;
                }
                UiUpdate::HostedStatus(status) => {
                    state.hosted_status = status;
                }
                UiUpdate::ProfileUpdated(profile) => {
                    let id = profile.id.clone();
                    state.config.upsert_profile(profile);
                    if state.config.active_profile_id.is_none() {
                        state.config.active_profile_id = Some(id);
                    }
                    config_dirty = true;
                }
                UiUpdate::HostedConfigFetched {
                    profile_id,
                    config,
                    etag,
                    sha256,
                    fetched_at,
                    auto_apply,
                } => {
                    if let Some(profile) =
                        state.config.profiles.iter_mut().find(|p| p.id == profile_id)
                    {
                        if auto_apply {
                            profile.apply_remote_update(config, etag, sha256, fetched_at.clone());
                            state.hosted_status = HostedSyncStatus::Synced {
                                synced_at: fetched_at,
                            };
                            state.push_toast(
                                "Hosted config updated (local overrides preserved)",
                                false,
                            );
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
                    virtual_ip,
                    telemetry,
                } => {
                    if let Some(node) = state
                        .snapshot
                        .nodes
                        .iter_mut()
                        .find(|n| n.virtual_ip == Some(virtual_ip))
                    {
                        node.nickname = Some(telemetry.nickname);
                        node.meshlink_version = Some(telemetry.app_version);
                        node.reverse_route = telemetry.route_to_requester;
                    }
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
                    state.push_toast(
                        format!("Ping: {rtt_ms:.1} ms (jitter {jitter_ms:.1} ms)"),
                        false,
                    );
                }
                UiUpdate::PingFailed { peer_id: _, error } => {
                    state.ping_in_flight = None;
                    state.push_log(format!("Ping probe failed: {error}"));
                    state.push_toast(format!("Ping failed: {error}"), true);
                }
                UiUpdate::IncomingIperf3(request) => {
                    state.incoming_prompt = Some(PendingIperf3Prompt {
                        request,
                        seconds_left: 30,
                    });
                }
                UiUpdate::PromptCleared => {
                    state.incoming_prompt = None;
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
                        state.speedtest.status_text = format!(
                            "Done — {:.1} Mbps send / {:.1} Mbps recv",
                            s.send_mbps, s.recv_mbps
                        );
                        state.speedtest.samples = samples;
                        state.speedtest.latest_result = Some(s.clone());
                        state.config.record_speedtest(s);
                        config_dirty = true;
                        state.push_toast("Speed test completed", false);
                    } else if let Some(err) = error {
                        state.speedtest.status_text = format!("Failed: {err}");
                        state.push_log(format!("Speedtest failed: {err}"));
                        state.push_toast(format!("Speed test failed: {err}"), true);
                    }
                }
                UiUpdate::Log(line) => {
                    state.push_log(line);
                }
                UiUpdate::Toast { message, is_error } => {
                    state.push_toast(message, is_error);
                }
                UiUpdate::SyncInFlight(in_flight) => {
                    state.sync_in_flight = in_flight;
                }
            }
        }

        if config_dirty {
            let _ = self.storage.save(&state.config);
        }
    }

    pub fn dispatch(&self, state: &mut AppState, cmd: UiCommand) {
        match cmd {
            UiCommand::Connect => self.start_connect(state),
            UiCommand::Disconnect => self.start_disconnect(),
            UiCommand::ImportInvite(raw) => self.import_invite(state, raw),
            UiCommand::SelectProfile(id) => {
                state.config.active_profile_id = Some(id);
                let relays = state
                    .config
                    .active_profile()
                    .map(|p| p.overrides.disallowed_relays.clone())
                    .unwrap_or_default();
                self.blacklist.replace(relays.clone());
                state.disallowed_relays = relays;
                state.hosted_status = if state
                    .config
                    .active_profile()
                    .and_then(|p| p.hosted_url())
                    .is_some()
                {
                    HostedSyncStatus::default()
                } else {
                    HostedSyncStatus::NotHosted
                };
                let _ = self.storage.save(&state.config);
                state.push_toast("Switched active network", false);
            }
            UiCommand::RemoveProfile(id) => {
                if state.config.remove_profile(&id) {
                    let _ = self.storage.save(&state.config);
                    state.push_toast("Removed network profile", false);
                }
            }
            UiCommand::CreateManualProfile {
                name,
                engine,
                network,
                secret,
                server,
            } => {
                let mut cfg = HostedConfig::default();
                cfg.name = if name.trim().is_empty() {
                    format!("{engine} Mesh")
                } else {
                    name.trim().to_string()
                };
                cfg.engine = engine;
                match engine {
                    EngineKind::EasyTier => {
                        let peers = server
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect();
                        cfg.easytier = Some(EasyTierProfileConfig {
                            network_name: network.trim().to_string(),
                            network_secret: secret,
                            peers,
                            ..Default::default()
                        });
                    }
                    EngineKind::Vnt => {
                        let addrs = server
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect();
                        cfg.vnt = Some(VntProfileConfig {
                            network_code: network.trim().to_string(),
                            password: secret,
                            server_addrs: addrs,
                            ..Default::default()
                        });
                    }
                }
                if let Err(err) = cfg.validate() {
                    state.push_toast(format!("Invalid profile: {err}"), true);
                    return;
                }
                let profile = MeshProfile::new_manual(cfg);
                let id = state.config.upsert_profile(profile);
                state.config.active_profile_id = Some(id);
                let _ = self.storage.save(&state.config);
                state.profile_form.manual_name.clear();
                state.profile_form.manual_network.clear();
                state.profile_form.manual_secret.clear();
                state.push_toast("Created network profile", false);
            }
            UiCommand::CheckHostedUpdate => {
                if let Some(profile) = state.config.active_profile().cloned() {
                    self.check_hosted_update(profile, state.config.preferences.auto_apply_hosted_updates);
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
                    let _ = self.storage.save(&state.config);
                    state.hosted_status = HostedSyncStatus::Synced {
                        synced_at: chrono::Utc::now().to_rfc3339(),
                    };
                    state.push_toast("Applied hosted config update", false);
                }
            }
            UiCommand::SetPeerRelayDisallowed {
                peer_key,
                disallowed,
            } => {
                if disallowed {
                    state.disallowed_relays.insert(peer_key.clone());
                } else {
                    state.disallowed_relays.remove(&peer_key);
                }
                if let Some(profile) = state.config.active_profile_mut() {
                    if disallowed {
                        profile.overrides.disallowed_relays.insert(peer_key.clone());
                    } else {
                        profile.overrides.disallowed_relays.remove(&peer_key);
                    }
                    let _ = self.storage.save(&state.config);
                }
                if let Some(node) = state.snapshot.nodes.iter_mut().find(|n| n.id == peer_key) {
                    node.disallowed_as_relay = disallowed;
                }
                let engine = self.engine.clone();
                let tx = self.updates_tx.clone();
                let waker = self.waker.clone();
                self.runtime.spawn(async move {
                    let guard = engine.lock().await;
                    let _ = guard.set_peer_relay_disallowed(&peer_key, disallowed).await;
                    let action = if disallowed { "Blocked" } else { "Allowed" };
                    let _ = tx.send(UiUpdate::Log(format!("{action} peer {peer_key} as relay")));
                    if let Some(w) = waker.lock().unwrap().as_ref() {
                        w.wake();
                    }
                });
            }
            UiCommand::PingPeer { peer_ip, peer_id } => {
                state.ping_in_flight = Some(peer_id.clone());
                let secret = state
                    .config
                    .active_profile()
                    .map(|p| p.remote.active_network_secret(p.effective_engine()).to_string())
                    .unwrap_or_default();
                let port = state.config.preferences.rpc_port;
                let tx = self.updates_tx.clone();
                let waker = self.waker.clone();
                self.runtime.spawn(async move {
                    let client = RpcClient::new(&secret).with_timeout(Duration::from_secs(10));
                    let addr = SocketAddr::new(peer_ip.into(), port);
                    match client.ping_probe(addr, 5).await {
                        Ok(res) => {
                            let _ = tx.send(UiUpdate::PingResult {
                                peer_id,
                                rtt_ms: res.rtt_ms,
                                jitter_ms: res.jitter_ms,
                                loss_pct: res.loss_pct,
                            });
                        }
                        Err(err) => {
                            let _ = tx.send(UiUpdate::PingFailed {
                                peer_id,
                                error: err.to_string(),
                            });
                        }
                    }
                    if let Some(w) = waker.lock().unwrap().as_ref() {
                        w.wake();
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
                state.speedtest.running = true;
                state.speedtest.samples.clear();
                state.speedtest.status_text = "Requesting test…".to_string();
                let secret = state
                    .config
                    .active_profile()
                    .map(|p| p.remote.active_network_secret(p.effective_engine()).to_string())
                    .unwrap_or_default();
                let rpc_port = state.config.preferences.rpc_port;
                let my_nick = state.config.preferences.nickname.clone();
                let my_ip = state.local_virtual_ip.unwrap_or(Ipv4Addr::LOCALHOST);
                let tx = self.updates_tx.clone();
                let waker = self.waker.clone();

                self.runtime.spawn(async move {
                    let emit = |u: UiUpdate| {
                        let _ = tx.send(u);
                        if let Some(w) = waker.lock().unwrap().as_ref() {
                            w.wake();
                        }
                    };

                    if let Some(addr_str) = manual_addr {
                        let (host, port) = match addr_str.rsplit_once(':') {
                            Some((h, p)) => (h.to_string(), p.parse::<u16>().unwrap_or(5201)),
                            None => (addr_str, 5201),
                        };
                        emit(UiUpdate::SpeedtestStatus(format!("Testing {host}:{port}…")));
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

                    let client = RpcClient::new(&secret).with_timeout(Duration::from_secs(35));
                    let rpc_addr = SocketAddr::new(peer_ip.into(), rpc_port);
                    let test_id = uuid::Uuid::new_v4().to_string();
                    emit(UiUpdate::SpeedtestStatus("Waiting for peer to accept…".to_string()));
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

                    emit(UiUpdate::SpeedtestStatus(format!(
                        "Running {} test ({duration_secs}s)…",
                        protocol.label()
                    )));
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
                });
            }
            UiCommand::RespondIperf3 {
                test_id,
                accept,
                reason,
            } => {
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
            UiCommand::SavePreferences => {
                *self.nickname_shared.lock().unwrap() = state.config.preferences.nickname.clone();
                let _ = self.storage.save(&state.config);
                state.push_toast("Settings saved", false);
            }
            UiCommand::Shutdown => {
                self.start_disconnect();
            }
        }
    }

    fn start_connect(&self, state: &mut AppState) {
        let Some(profile) = state.config.active_profile().cloned() else {
            state.push_toast("Add or import a network profile first", true);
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
        let auto_apply_hosted = state.config.preferences.auto_apply_hosted_updates;
        let secret = profile.remote.active_network_secret(engine_kind).to_string();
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
        self.blacklist.replace(profile.overrides.disallowed_relays.clone());

        state.connection = ConnectionState::Connecting {
            engine: engine_kind,
        };
        state.push_log(format!("Connecting to '{}' via {engine_kind}…", profile.remote.name));

        let engine = self.engine.clone();
        let fetcher = self.fetcher.clone();
        let rpc_server = self.rpc_server.clone();
        let broadcast = self.broadcast.clone();
        let poll_stop = self.poll_stop.clone();
        let tx = self.updates_tx.clone();
        let waker = self.waker.clone();
        let pending_prompts = self.pending_prompts.clone();
        let nick_shared = self.nickname_shared.clone();
        let eng_shared = self.active_engine_shared.clone();
        let snap_shared = self.local_snapshot_shared.clone();

        self.runtime.spawn(async move {
            let emit = |u: UiUpdate| {
                let _ = tx.send(u);
                if let Some(w) = waker.lock().unwrap().as_ref() {
                    w.wake();
                }
            };

            let spec = EngineStartSpec {
                engine: engine_kind,
                hostname: nickname.clone(),
                static_ipv4,
                no_tun: false,
                easytier: profile.remote.easytier.clone(),
                vnt: profile.remote.vnt.clone(),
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
                    emit(UiUpdate::Toast {
                        message: format!("Connect failed: {short_msg}"),
                        is_error: true,
                    });
                    return;
                }
            }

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
                waker: waker.clone(),
                pending_prompts,
                started_at: Instant::now(),
                nickname: nick_shared,
                active_engine: eng_shared,
                local_snapshot: snap_shared,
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
            let stop = tokio_util::sync::CancellationToken::new();
            *poll_stop.lock().await = Some(stop.clone());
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
                            if let Some(ip) = my_ip {
                                if announced_ip != Some(ip) {
                                    announced_ip = Some(ip);
                                    emit(UiUpdate::ConnectionChanged(ConnectionState::Connected {
                                        engine: engine_kind,
                                        virtual_ip: Some(ip),
                                    }));
                                }
                                if !rpc_started || !bcast_started {
                                    maybe_start_ip_services(ip, &mut rpc_started, &mut bcast_started).await;
                                }
                            }
                            let peers_to_sync: Vec<Ipv4Addr> = if tick % 3 == 1 {
                                snap.nodes
                                    .iter()
                                    .filter(|n| !n.is_self && n.is_online)
                                    .filter_map(|n| n.virtual_ip)
                                    .collect()
                            } else {
                                Vec::new()
                            };
                            emit(UiUpdate::Snapshot(snap));
                            if let Some(requester_ip) = my_ip {
                                for peer_ip in peers_to_sync {
                                    let client = rpc_client.clone();
                                    let tx2 = tx.clone();
                                    let w2 = waker.clone();
                                    tokio::spawn(async move {
                                        let addr = SocketAddr::new(peer_ip.into(), rpc_port);
                                        if let Ok(tel) = client.fetch_telemetry(addr, requester_ip).await {
                                            let _ = tx2.send(UiUpdate::PeerTelemetryUpdated {
                                                virtual_ip: peer_ip,
                                                telemetry: tel,
                                            });
                                            if let Some(w) = w2.lock().unwrap().as_ref() {
                                                w.wake();
                                            }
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
                            let w2 = waker.clone();
                            tokio::spawn(async move {
                                let (prev_etag, prev_sha) = validators.lock().unwrap().clone();
                                let emit2 = |u: UiUpdate| {
                                    let _ = tx2.send(u);
                                    if let Some(w) = w2.lock().unwrap().as_ref() {
                                        w.wake();
                                    }
                                };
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
                                            auto_apply: auto_apply_hosted,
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
    }

    fn start_disconnect(&self) {
        let engine = self.engine.clone();
        let rpc_server = self.rpc_server.clone();
        let broadcast = self.broadcast.clone();
        let poll_stop = self.poll_stop.clone();
        let tx = self.updates_tx.clone();
        let waker = self.waker.clone();

        self.runtime.spawn(async move {
            if let Some(stop) = poll_stop.lock().await.take() {
                stop.cancel();
            }
            if let Some(srv) = rpc_server.lock().await.take() {
                srv.stop().await;
            }
            if let Some(fwd) = broadcast.lock().unwrap().take() {
                fwd.stop();
            }
            let _ = engine.lock().await.stop().await;
            let _ = tx.send(UiUpdate::ConnectionChanged(ConnectionState::Disconnected));
            let _ = tx.send(UiUpdate::Log("Disconnected".to_string()));
            if let Some(w) = waker.lock().unwrap().as_ref() {
                w.wake();
            }
        });
    }

    fn import_invite(&self, state: &mut AppState, raw: String) {
        let parsed = match InviteLink::parse(&raw) {
            Ok(inv) => inv,
            Err(err) => {
                state.push_toast(format!("Invalid invite link: {err}"), true);
                return;
            }
        };

        match parsed {
            InviteLink::Inline { config } => {
                let profile = MeshProfile::new_manual(*config);
                let id = state.config.upsert_profile(profile);
                state.config.active_profile_id = Some(id);
                state.quick_invite_input.clear();
                state.profile_form.invite_input.clear();
                let _ = self.storage.save(&state.config);
                state.push_toast("Imported network profile", false);
            }
            InviteLink::Hosted { url, .. } => {
                state.quick_invite_input.clear();
                state.profile_form.invite_input.clear();
                state.sync_in_flight = true;
                let fetcher = self.fetcher.clone();
                let tx = self.updates_tx.clone();
                let waker = self.waker.clone();
                self.runtime.spawn(async move {
                    let emit = |u: UiUpdate| {
                        let _ = tx.send(u);
                        if let Some(w) = waker.lock().unwrap().as_ref() {
                            w.wake();
                        }
                    };
                    match fetcher.fetch(&url, None, None).await {
                        Ok(HostedFetchOutcome::Updated {
                            config,
                            etag,
                            sha256,
                            fetched_at,
                        }) => {
                            let profile = MeshProfile::new_hosted(
                                url,
                                config,
                                etag,
                                sha256,
                                fetched_at.clone(),
                            );
                            emit(UiUpdate::ProfileUpdated(profile));
                            emit(UiUpdate::HostedStatus(HostedSyncStatus::Synced {
                                synced_at: fetched_at,
                            }));
                            emit(UiUpdate::Toast {
                                message: "Hosted network imported!".to_string(),
                                is_error: false,
                            });
                        }
                        Ok(HostedFetchOutcome::NotModified { checked_at }) => {
                            emit(UiUpdate::HostedStatus(HostedSyncStatus::UpToDate {
                                checked_at,
                            }));
                        }
                        Err(err) => {
                            emit(UiUpdate::HostedStatus(HostedSyncStatus::Failed {
                                message: err.to_string(),
                            }));
                            emit(UiUpdate::Toast {
                                message: format!("Import failed: {err}"),
                                is_error: true,
                            });
                        }
                    }
                    emit(UiUpdate::SyncInFlight(false));
                });
            }
        }
    }

    fn check_hosted_update(&self, mut profile: MeshProfile, auto_apply: bool) {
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
        let tx = self.updates_tx.clone();
        let waker = self.waker.clone();
        self.runtime.spawn(async move {
            let emit = |u: UiUpdate| {
                let _ = tx.send(u);
                if let Some(w) = waker.lock().unwrap().as_ref() {
                    w.wake();
                }
            };
            emit(UiUpdate::SyncInFlight(true));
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
                    if auto_apply {
                        profile.apply_remote_update(config, etag, sha256, fetched_at.clone());
                        emit(UiUpdate::ProfileUpdated(profile));
                        emit(UiUpdate::HostedStatus(HostedSyncStatus::Synced {
                            synced_at: fetched_at,
                        }));
                        emit(UiUpdate::Toast {
                            message: "Hosted config updated (local overrides preserved)".to_string(),
                            is_error: false,
                        });
                    } else {
                        let rev = config.revision;
                        profile.pending_update = Some(config);
                        emit(UiUpdate::ProfileUpdated(profile));
                        emit(UiUpdate::HostedStatus(HostedSyncStatus::UpdateAvailable {
                            revision: rev,
                        }));
                    }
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
