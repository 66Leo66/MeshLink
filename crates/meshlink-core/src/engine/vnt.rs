use crate::config::schema::{VntCertMode, VntProfileConfig};
use crate::engine::{EngineStartSpec, MeshEngine};
use crate::model::{
    EngineKind, MeshSnapshot, NodeInfo, RouteHop, RoutePath, ServerInfo, TrafficStats,
};
use anyhow::{Context, bail};
use async_trait::async_trait;
use parking_lot::RwLock;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::Ipv4Addr;
use std::sync::Arc;
use vnt_core::api::VntApi;
use vnt_core::context::config::{Config, DeviceMode, VirtualIp};
use vnt_core::core::NetworkManager;
use vnt_core::log_manager::InstanceLog;
use vnt_core::tls::verifier::CertValidationMode;
use vnt_core::tunnel_core::server::transport::config::ProtocolAddress;
use vnt_core::utils::task_control::{TaskGroupGuard, TaskGroupManager};

pub struct VntEngine {
    manager: Option<NetworkManager>,
    api: Option<VntApi>,
    _task_manager: TaskGroupManager,
    _task_guard: Option<TaskGroupGuard>,
    disallowed: Arc<RwLock<BTreeSet<String>>>,
    hostname: String,
    configured_servers: Vec<String>,
}

impl Default for VntEngine {
    fn default() -> Self {
        Self::new()
    }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

impl VntEngine {
    pub fn new() -> Self {
        Self {
            manager: None,
            api: None,
            _task_manager: TaskGroupManager::new(),
            _task_guard: None,
            disallowed: Arc::new(RwLock::new(BTreeSet::new())),
            hostname: String::new(),
            configured_servers: Vec::new(),
        }
    }

    pub fn build_vnt_config(
        cfg: &VntProfileConfig,
        hostname: &str,
        static_ipv4: Option<Ipv4Addr>,
        no_tun: bool,
    ) -> anyhow::Result<Box<Config>> {
        let mut vnt_cfg = Config::default();
        vnt_cfg.network_code = cfg.network_code.clone();
        let raw_device_id = format!("meshlink-{hostname}");
        vnt_cfg.device_id = truncate_utf8(&raw_device_id, 64).to_string();
        vnt_cfg.device_name = truncate_utf8(hostname, 128).to_string();
        vnt_cfg.device_mode = if no_tun {
            DeviceMode::No
        } else {
            DeviceMode::Tun
        };
        vnt_cfg.password = (!cfg.password.trim().is_empty()).then(|| cfg.password.clone());
        vnt_cfg.compress = cfg.compress;
        vnt_cfg.fec = cfg.fec;
        vnt_cfg.mtu = Some(cfg.mtu.clamp(1280, 1500));
        vnt_cfg.udp_stun = cfg.udp_stun.clone();
        vnt_cfg.tcp_stun = cfg.tcp_stun.clone();
        vnt_cfg.cert_mode = match cfg.cert_mode {
            VntCertMode::Insecure => CertValidationMode::InsecureSkipVerification,
            VntCertMode::Strict => CertValidationMode::Standard,
        };

        if let Some(ip) = static_ipv4 {
            vnt_cfg.ip = Some(VirtualIp::new(ip, 24)?);
        }

        let mut servers = Vec::with_capacity(cfg.server_addrs.len());
        for raw in &cfg.server_addrs {
            let addr: ProtocolAddress = raw
                .trim()
                .parse()
                .map_err(|e: String| anyhow::anyhow!("invalid VNT server '{raw}': {e}"))?;
            servers.push(addr);
        }
        vnt_cfg.server_addr = servers;

        Ok(Box::new(vnt_cfg))
    }
}

#[async_trait]
impl MeshEngine for VntEngine {
    fn engine_kind(&self) -> EngineKind {
        EngineKind::Vnt
    }

    async fn start(&mut self, spec: EngineStartSpec) -> anyhow::Result<()> {
        // Ensure a process-level rustls CryptoProvider is installed before vnt-core
        // builds TLS/QUIC configs (both `ring` and `aws-lc-rs` features are active).
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();

        let cfg = spec
            .vnt
            .as_ref()
            .context("missing VNT profile configuration")?;
        let vnt_cfg = Self::build_vnt_config(cfg, &spec.hostname, spec.static_ipv4, spec.no_tun)?;
        self.hostname = spec.hostname.clone();
        self.configured_servers = cfg.server_addrs.clone();

        let (task_group, task_guard) = self._task_manager.create_task()?;
        let log = Arc::new(InstanceLog::new("meshlink-vnt"));
        let (routes_tx, _routes_rx) = tokio::sync::watch::channel(Vec::new());

        let mut manager = NetworkManager::create_network(vnt_cfg, task_group, log, routes_tx)
            .await
            .context("failed to create VNT network instance")?;
        if !spec.no_tun {
            let start_res = tokio::time::timeout(
                std::time::Duration::from_secs(30),
                manager.start_device(),
            )
            .await;
            match start_res {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    manager.stop().await;
                    return Err(err).context("failed to start VNT virtual TUN adapter");
                }
                Err(_) => {
                    manager.stop().await;
                    bail!("timed out waiting for VNT server registration / TUN adapter startup");
                }
            }
        }
        let api = manager.vnt_api();
        self.api = Some(api);
        self.manager = Some(manager);
        self._task_guard = Some(task_guard);

        self.set_disallowed_relays(spec.disallowed_relays).await?;
        Ok(())
    }

    async fn stop(&mut self) -> anyhow::Result<()> {
        self.api = None;
        if let Some(manager) = self.manager.take() {
            manager.stop().await;
        }
        self._task_guard = None;
        Ok(())
    }

    async fn snapshot(&self) -> anyhow::Result<MeshSnapshot> {
        let Some(api) = self.api.as_ref() else {
            bail!("VNT engine is not running");
        };

        let my_ip = api.network().map(|n| n.ip);
        let my_nat = api
            .nat_info()
            .map(|n| format!("{:?}", n.nat_type))
            .unwrap_or_else(|| "Unknown".to_string());
        let clients = api.client_ips();
        let gossip = api.gossip_node_list();
        let disallowed = self.disallowed.read().clone();

        let mut names: HashMap<Ipv4Addr, (String, String)> = HashMap::new();
        for node in gossip {
            names.insert(node.ip, (node.name, node.version));
        }
        for c in &clients {
            let ip = Ipv4Addr::from(c.ip);
            names
                .entry(ip)
                .or_insert_with(|| (ip.to_string(), EngineKind::Vnt.version().to_string()));
        }

        let mut nodes = Vec::with_capacity(clients.len() + 1);
        nodes.push(NodeInfo {
            id: my_ip
                .map(|ip| ip.to_string())
                .unwrap_or_else(|| "local".to_string()),
            hostname: self.hostname.clone(),
            nickname: None,
            virtual_ip: my_ip,
            is_self: true,
            is_online: true,
            nat_type: my_nat.clone(),
            route: RoutePath::Direct,
            reverse_route: None,
            latency_ms: Some(0.0),
            jitter_ms: None,
            packet_loss_pct: Some(0.0),
            traffic: TrafficStats::default(),
            engine_version: EngineKind::Vnt.version().to_string(),
            meshlink_version: Some(env!("CARGO_PKG_VERSION").to_string()),
            disallowed_as_relay: false,
        });

        for client in clients {
            let vip = Ipv4Addr::from(client.ip);
            if my_ip == Some(vip) {
                continue;
            }
            let (name, version) = names
                .get(&vip)
                .cloned()
                .unwrap_or_else(|| (vip.to_string(), EngineKind::Vnt.version().to_string()));

            let route = if api.is_direct(&vip) {
                RoutePath::Direct
            } else if let Some(best) = api.find_route(&vip) {
                if let Some(owner_ip) = api.route_owner(&best.route_key()) {
                    let owner_label = names
                        .get(&owner_ip)
                        .map(|(n, _)| n.clone())
                        .unwrap_or_else(|| owner_ip.to_string());
                    RoutePath::Relayed {
                        hops: vec![RouteHop {
                            id: owner_ip.to_string(),
                            label: owner_label,
                            virtual_ip: Some(owner_ip),
                            is_server: false,
                        }],
                    }
                } else {
                    RoutePath::ServerRelayed {
                        server: self
                            .configured_servers
                            .first()
                            .cloned()
                            .unwrap_or_else(|| "VNT Server".to_string()),
                    }
                }
            } else {
                RoutePath::ServerRelayed {
                    server: self
                        .configured_servers
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "VNT Server".to_string()),
                }
            };

            let traffic = api
                .traffic_info(&vip)
                .map(|t| TrafficStats {
                    tx_bytes: t.tx_bytes,
                    rx_bytes: t.rx_bytes,
                    tx_bps: 0,
                    rx_bps: 0,
                })
                .unwrap_or_default();

            let loss_pct = api
                .packet_loss_info(&vip)
                .map(|l| (l.loss_rate * 100.0).clamp(0.0, 100.0));
            let latency_ms = api.get_rtt(&vip).map(|rtt| rtt as f64);
            let nat_type = api
                .peer_nat_info(&vip)
                .map(|n| format!("{:?}", n.nat_type))
                .unwrap_or_else(|| "Unknown".to_string());

            let ip_key = vip.to_string();
            let disallowed_as_relay = disallowed.contains(&ip_key);

            nodes.push(NodeInfo {
                id: ip_key,
                hostname: name,
                nickname: None,
                virtual_ip: Some(vip),
                is_self: false,
                is_online: client.online,
                nat_type,
                route,
                reverse_route: None,
                latency_ms,
                jitter_ms: None,
                packet_loss_pct: loss_pct,
                traffic,
                engine_version: version,
                meshlink_version: None,
                disallowed_as_relay,
            });
        }

        let servers = api
            .server_node_list()
            .into_iter()
            .enumerate()
            .map(|(idx, s)| {
                let addr_str = s.server_addr.to_string();
                ServerInfo {
                    id: format!("vnt-srv-{idx}"),
                    name: addr_str.clone(),
                    address: addr_str,
                    connected: s.connected,
                    latency_ms: s.rtt.map(|r| r as f64),
                    packet_loss_pct: None,
                    traffic: TrafficStats::default(),
                    version: s.server_version.unwrap_or_default(),
                }
            })
            .collect();

        Ok(MeshSnapshot {
            engine: EngineKind::Vnt,
            local_peer_id: my_ip.map(|ip| ip.to_string()),
            local_virtual_ip: my_ip,
            local_nat_type: my_nat,
            nodes,
            servers,
        })
    }

    async fn set_disallowed_relays(&self, relays: BTreeSet<String>) -> anyhow::Result<()> {
        *self.disallowed.write() = relays.clone();
        let Some(api) = self.api.as_ref() else {
            return Ok(());
        };
        let ips: HashSet<Ipv4Addr> = relays
            .iter()
            .filter_map(|s| s.parse::<Ipv4Addr>().ok())
            .collect();
        api.set_disallowed_relay_peers(ips);
        Ok(())
    }

    fn local_virtual_ip(&self) -> Option<Ipv4Addr> {
        self.api.as_ref()?.network().map(|n| n.ip)
    }
}
