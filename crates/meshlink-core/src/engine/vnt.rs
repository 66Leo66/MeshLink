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
use std::time::{Duration, Instant};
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
    directory: RwLock<NativeDirectory>,
}

#[derive(Default)]
struct NativeDirectory {
    names: HashMap<Ipv4Addr, (String, String)>,
    refreshed: Option<Instant>,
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

/// Normalizes a native VNT device name for display.
///
/// Blank names and names that merely echo the node's virtual IP are treated as
/// absent so callers never synthesize an IP-shaped "name" that duplicates the
/// separate virtual IP column. The UI is responsible for rendering unnamed
/// nodes as pure IPs.
fn sanitize_native_device_name(raw: &str, ip: Option<Ipv4Addr>) -> String {
    let name = raw.trim();
    if name.is_empty() {
        return String::new();
    }
    if ip.is_some_and(|ip| name.parse::<Ipv4Addr>().ok() == Some(ip)) {
        return String::new();
    }
    name.to_string()
}

/// Merges one native VNT identity source into the per-IP name/version map.
/// `prefer` gives the server client list priority over gossip identities while
/// preserving any non-empty gossip name/version when the newer source lacks it.
fn merge_native_identity(
    identities: &mut HashMap<Ipv4Addr, (String, String)>,
    ip: Ipv4Addr,
    raw_name: &str,
    raw_version: &str,
    prefer: bool,
) {
    let name = sanitize_native_device_name(raw_name, Some(ip));
    let version = raw_version.trim();
    let entry = identities.entry(ip).or_default();
    if prefer {
        if !name.is_empty() {
            entry.0 = name;
        }
        if !version.is_empty() {
            entry.1 = version.to_string();
        }
    } else {
        if entry.0.is_empty() && !name.is_empty() {
            entry.0 = name;
        }
        if entry.1.is_empty() && !version.is_empty() {
            entry.1 = version.to_string();
        }
    }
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
            directory: RwLock::new(NativeDirectory::default()),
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
            let start_res =
                tokio::time::timeout(std::time::Duration::from_secs(30), manager.start_device())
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
        *self.directory.write() = NativeDirectory::default();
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
            merge_native_identity(&mut names, node.ip, &node.name, &node.version, false);
        }
        // 中转连接不一定有 gossip 记录。只在有在线成员时补查，避免阻塞每次快照和断开。
        let online: HashSet<_> = clients
            .iter()
            .filter(|c| c.online)
            .map(|c| Ipv4Addr::from(c.ip))
            .filter(|ip| Some(*ip) != my_ip)
            .collect();
        let refresh = {
            let mut directory = self.directory.write();
            directory.names.retain(|ip, _| online.contains(ip));
            let interval = if online.iter().all(|ip| directory.names.contains_key(ip)) {
                30
            } else {
                6
            };
            !online.is_empty()
                && !self.configured_servers.is_empty()
                && directory
                    .refreshed
                    .is_none_or(|last| last.elapsed() >= Duration::from_secs(interval))
        };
        if refresh {
            let response =
                tokio::time::timeout(Duration::from_millis(750), api.server_rpc().client_list())
                    .await;
            let mut directory = self.directory.write();
            directory.refreshed = Some(Instant::now());
            if let Ok(Ok(server_clients)) = response {
                for client in server_clients.list.into_iter().filter(|c| c.online) {
                    let ip = Ipv4Addr::from(client.ip);
                    if online.contains(&ip) {
                        merge_native_identity(
                            &mut directory.names,
                            ip,
                            &client.name,
                            &client.version,
                            true,
                        );
                    }
                }
            }
        }
        for (ip, (name, version)) in &self.directory.read().names {
            merge_native_identity(&mut names, *ip, name, version, true);
        }

        let self_hostname = api
            .get_config()
            .map(|config| sanitize_native_device_name(&config.device_name, my_ip))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| sanitize_native_device_name(&self.hostname, my_ip));

        let mut nodes = Vec::with_capacity(clients.len() + 1);
        nodes.push(NodeInfo {
            id: my_ip
                .map(|ip| ip.to_string())
                .unwrap_or_else(|| "local".to_string()),
            hostname: self_hostname,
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
            let (name, version) = names.get(&vip).cloned().unwrap_or_default();
            let engine_version = version;

            let route = if api.is_direct(&vip) {
                RoutePath::Direct
            } else if let Some(best) = api.find_route(&vip) {
                if let Some(owner_ip) = api.route_owner(&best.route_key()) {
                    let owner_label = names
                        .get(&owner_ip)
                        .map(|(n, _)| n.clone())
                        .filter(|n| !n.is_empty())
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
                engine_version,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_device_name_is_trimmed_and_preserved() {
        let ip = Ipv4Addr::new(10, 26, 0, 5);
        assert_eq!(
            sanitize_native_device_name("  Alice-PC  ", Some(ip)),
            "Alice-PC"
        );
    }

    #[test]
    fn missing_native_name_never_falls_back_to_virtual_ip() {
        let ip = Ipv4Addr::new(10, 26, 0, 5);
        assert_eq!(sanitize_native_device_name("", Some(ip)), "");
        assert_eq!(sanitize_native_device_name("   ", Some(ip)), "");
        assert_eq!(sanitize_native_device_name("10.26.0.5", Some(ip)), "");
    }

    #[test]
    fn server_client_name_overrides_gossip_without_losing_fallback() {
        let ip = Ipv4Addr::new(10, 26, 0, 5);
        let mut identities = HashMap::new();
        merge_native_identity(&mut identities, ip, "gossip-name", "2.0.13", false);
        assert_eq!(
            identities.get(&ip),
            Some(&("gossip-name".to_string(), "2.0.13".to_string()))
        );

        merge_native_identity(&mut identities, ip, "", "", true);
        assert_eq!(identities[&ip].0, "gossip-name");

        merge_native_identity(&mut identities, ip, "server-name", "2.0.14", true);
        assert_eq!(
            identities.get(&ip),
            Some(&("server-name".to_string(), "2.0.14".to_string()))
        );

        merge_native_identity(&mut identities, ip, "10.26.0.5", "2.0.14", true);
        assert_eq!(identities[&ip].0, "server-name");
    }

    #[test]
    fn unnamed_peer_keeps_empty_hostname_for_ui_ip_fallback() {
        let ip = Ipv4Addr::new(10, 26, 0, 5);
        let mut identities = HashMap::new();
        merge_native_identity(&mut identities, ip, "", "", false);
        assert_eq!(identities.get(&ip), Some(&(String::new(), String::new())));
        assert_ne!(identities[&ip].0, ip.to_string());
    }
}
