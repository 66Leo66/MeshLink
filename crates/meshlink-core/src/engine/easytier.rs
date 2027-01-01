use crate::config::schema::EasyTierProfileConfig;
use crate::engine::{EngineStartSpec, MeshEngine};
use crate::model::{
    EngineKind, MeshSnapshot, NodeInfo, RouteHop, RoutePath, ServerInfo, TrafficStats,
};
use anyhow::{Context, bail};
use async_trait::async_trait;
use easytier::instance::factory::{NativeCoreInstance, create_native_instance};
use easytier::proto::common::CompressionAlgoPb;
use easytier_core::config::DhcpConfig;
use easytier_core::config::toml::{ConfigLoader as _, PeerConfig, TomlConfig};
use easytier_core::connectivity::manual::{ManualConnectorStatus, validate_manual_url};
use easytier_core::peers::NextHopPolicy;
use parking_lot::RwLock;
use std::collections::{BTreeSet, HashMap};
use std::net::Ipv4Addr;
use std::sync::Arc;
use url::Url;
use uuid::Uuid;

pub struct EasyTierEngine {
    instance: Option<Arc<NativeCoreInstance>>,
    configured_peers: Vec<String>,
    disallowed: Arc<RwLock<BTreeSet<String>>>,
    static_ipv4: Option<Ipv4Addr>,
    hostname: String,
    network_name: String,
    latency_first: bool,
}

#[derive(Clone, Copy, Default)]
struct PeerAggregate {
    traffic: TrafficStats,
    latency_ms: Option<f64>,
    packet_loss_pct: Option<f64>,
    is_direct: bool,
}

impl Default for EasyTierEngine {
    fn default() -> Self {
        Self::new()
    }
}

fn parse_peer_uri(raw: &str) -> anyhow::Result<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("EasyTier peer address cannot be empty");
    }
    let uri: Url = if trimmed.contains("://") {
        trimmed
            .parse()
            .with_context(|| format!("invalid EasyTier peer URL '{raw}'"))?
    } else {
        let candidate = format!("tcp://{trimmed}");
        let uri: Url = candidate.parse().with_context(|| {
            format!("invalid EasyTier peer address '{raw}' (expected tcp://host:port)")
        })?;
        if uri.port().is_none() {
            bail!("invalid EasyTier peer address '{raw}': missing port (expected tcp://host:port)");
        }
        uri
    };
    if uri.scheme() != "derp" {
        validate_manual_url(&uri)
            .with_context(|| format!("unsupported EasyTier peer URL '{raw}'"))?;
    }
    Ok(uri)
}

fn parse_listener_uri(raw: &str) -> anyhow::Result<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("EasyTier listener address cannot be empty");
    }
    let uri: Url = trimmed
        .parse()
        .with_context(|| format!("invalid EasyTier listener URL '{raw}'"))?;
    if uri.host_str().is_none() && uri.scheme() != "unix" {
        bail!("invalid EasyTier listener URL '{raw}': missing host");
    }
    Ok(uri)
}

fn ipv4_prefix_from_cidr(cidr: &str) -> Option<u8> {
    let (_, prefix) = cidr.trim().split_once('/')?;
    prefix.parse::<u8>().ok().filter(|prefix| *prefix <= 32)
}

fn peer_url_matches(configured: &Url, observed: &str) -> bool {
    let observed = observed.trim();
    if observed.is_empty() {
        return false;
    }
    match Url::parse(observed) {
        Ok(observed) => {
            configured.scheme().eq_ignore_ascii_case(observed.scheme())
                && configured.port() == observed.port()
                && match (configured.host_str(), observed.host_str()) {
                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                    _ => false,
                }
        }
        Err(_) => configured.as_str().trim_end_matches('/') == observed.trim_end_matches('/'),
    }
}

fn resolve_disallowed_peer_ids<I>(relays: &BTreeSet<String>, peers: I) -> BTreeSet<u32>
where
    I: IntoIterator<Item = (u32, Option<Ipv4Addr>)>,
{
    let peers: Vec<(u32, Option<Ipv4Addr>)> = peers.into_iter().collect();
    let mut ids = BTreeSet::new();
    for key in relays {
        let key = key.trim();
        if let Ok(peer_id) = key.parse::<u32>() {
            ids.insert(peer_id);
        } else if let Ok(ip) = key.parse::<Ipv4Addr>() {
            for (peer_id, vip) in &peers {
                if *vip == Some(ip) {
                    ids.insert(*peer_id);
                }
            }
        }
    }
    ids
}

impl EasyTierEngine {
    pub fn new() -> Self {
        Self {
            instance: None,
            configured_peers: Vec::new(),
            disallowed: Arc::new(RwLock::new(BTreeSet::new())),
            static_ipv4: None,
            hostname: String::new(),
            network_name: String::new(),
            latency_first: false,
        }
    }

    pub fn build_toml_config(
        cfg: &EasyTierProfileConfig,
        hostname: &str,
        static_ipv4: Option<Ipv4Addr>,
        no_tun: bool,
    ) -> anyhow::Result<TomlConfig> {
        let toml = TomlConfig::default();
        toml.set_inst_name(format!("meshlink-{}", Uuid::new_v4()));
        toml.set_hostname(Some(hostname.to_string()));
        toml.set_network_identity(easytier_core::config::toml::NetworkIdentity::new(
            cfg.network_name.clone(),
            cfg.network_secret.clone(),
        ));

        let mut listeners = Vec::with_capacity(cfg.listeners.len());
        for raw in &cfg.listeners {
            listeners.push(parse_listener_uri(raw)?);
        }
        toml.set_listeners(listeners);

        let mut peers = Vec::with_capacity(cfg.peers.len());
        for raw in &cfg.peers {
            peers.push(PeerConfig {
                uri: parse_peer_uri(raw)?,
                peer_public_key: None,
            });
        }
        toml.set_peers(peers);

        let configured_ipv4_cidr = cfg
            .ipv4_cidr
            .as_deref()
            .map(str::trim)
            .filter(|cidr| !cidr.is_empty());

        if let Some(ip) = static_ipv4 {
            toml.set_dhcp(false);
            let prefix = configured_ipv4_cidr
                .and_then(ipv4_prefix_from_cidr)
                .unwrap_or(24);
            let cidr_str = format!("{ip}/{prefix}");
            let cidr = cidr_str.parse().with_context(|| {
                format!("failed to format static EasyTier IPv4 CIDR '{cidr_str}'")
            })?;
            toml.set_ipv4(Some(cidr));
        } else if cfg.dhcp {
            if let Some(cidr_str) = configured_ipv4_cidr {
                let dhcp = DhcpConfig::from_cidr(cidr_str)
                    .with_context(|| format!("invalid EasyTier ipv4_cidr '{cidr_str}'"))?;
                toml.set_dhcp_config(dhcp);
            } else {
                toml.set_dhcp(true);
            }
            toml.set_ipv4(None);
        } else if let Some(cidr_str) = configured_ipv4_cidr {
            let cidr = cidr_str
                .parse()
                .with_context(|| format!("invalid EasyTier ipv4_cidr '{cidr_str}'"))?;
            toml.set_dhcp(false);
            toml.set_ipv4(Some(cidr));
        } else {
            toml.set_dhcp(false);
            toml.set_ipv4(None);
        }

        let mut flags = toml.get_flags();
        // EasyTier 数据面有独立的运行时，不使用 MeshLink 控制器的线程池。
        flags.multi_thread = true;
        flags.multi_thread_count = 2;
        flags.no_tun = no_tun;
        flags.enable_encryption = cfg.enable_encryption;
        flags.set_data_compress_algo(if cfg.compress {
            CompressionAlgoPb::Zstd
        } else {
            CompressionAlgoPb::None
        });
        flags.enable_kcp_proxy = cfg.enable_kcp_proxy;
        flags.enable_quic_proxy = cfg.enable_quic_proxy;
        flags.enable_udp_fec = cfg.enable_fec;
        flags.disable_p2p = cfg.disable_p2p;
        flags.latency_first = cfg.latency_first;
        flags.mtu = u32::from(cfg.mtu.clamp(1280, 1500));
        if no_tun {
            // Keep isolated loopback tests deterministic and offline.
            flags.private_mode = false;
            flags.bind_device = false;
        }
        toml.set_flags(flags);

        Ok(toml)
    }

    pub fn raw_instance(&self) -> Option<Arc<NativeCoreInstance>> {
        self.instance.clone()
    }
}

#[async_trait]
impl MeshEngine for EasyTierEngine {
    fn engine_kind(&self) -> EngineKind {
        EngineKind::EasyTier
    }

    async fn start(&mut self, spec: EngineStartSpec) -> anyhow::Result<()> {
        let cfg = spec
            .easytier
            .as_ref()
            .context("missing EasyTier profile configuration")?;

        let toml = Self::build_toml_config(cfg, &spec.hostname, spec.static_ipv4, spec.no_tun)?;
        let configured_peers = cfg.peers.clone();
        let hostname = spec.hostname.clone();
        let network_name = cfg.network_name.clone();
        let latency_first = cfg.latency_first;

        // Stop any previous instance first so reconnect never overlaps listeners
        // or leaves a stale peer manager behind.
        self.stop().await?;

        let instance =
            create_native_instance(toml).context("failed to create EasyTier instance")?;
        if let Err(error) = instance.start().await {
            instance.stop().await;
            return Err(error).context("failed to start EasyTier instance");
        }

        self.configured_peers = configured_peers;
        self.static_ipv4 = spec.static_ipv4;
        self.hostname = hostname;
        self.network_name = network_name;
        self.latency_first = latency_first;
        self.instance = Some(instance);
        if let Err(err) = self.set_disallowed_relays(spec.disallowed_relays).await {
            let _ = self.stop().await;
            return Err(err);
        }
        Ok(())
    }

    async fn stop(&mut self) -> anyhow::Result<()> {
        if let Some(instance) = self.instance.take() {
            instance.stop().await;
        }
        self.configured_peers.clear();
        self.static_ipv4 = None;
        self.hostname.clear();
        self.network_name.clear();
        self.latency_first = false;
        Ok(())
    }

    async fn snapshot(&self) -> anyhow::Result<MeshSnapshot> {
        let Some(instance) = self.instance.as_ref() else {
            bail!("EasyTier engine is not running");
        };

        let pm = instance.peer_manager();
        let my_peer_id = pm.my_peer_id();
        let peer_snapshots = pm.list_peer_snapshots().await;
        let route_snapshots = pm.list_route_snapshots().await;
        let policy = if self.latency_first {
            NextHopPolicy::LeastCost
        } else {
            NextHopPolicy::LeastHop
        };
        let disallowed = self.disallowed.read().clone();

        // Re-resolve IP-based blacklist entries as peers/routes appear (for
        // example right after a reconnect) so EasyTier's route table enforces
        // the same relay restrictions reported in the snapshot.
        let desired_relay_peer_ids = resolve_disallowed_peer_ids(
            &disallowed,
            route_snapshots.iter().map(|r| {
                let vip = r
                    .ipv4_addr
                    .as_ref()
                    .and_then(|a| a.address.as_ref().map(|v| Ipv4Addr::from(v.addr)));
                (r.peer_id, vip)
            }),
        );
        if pm.disallowed_relay_peers().await != desired_relay_peer_ids {
            pm.set_disallowed_relay_peers(desired_relay_peer_ids).await;
        }

        let route_paths = pm.list_route_paths(policy).await;

        let mut peer_stats: HashMap<u32, PeerAggregate> = HashMap::new();
        let mut peer_remote_urls: HashMap<u32, Vec<String>> = HashMap::new();
        for ps in &peer_snapshots {
            let mut agg = PeerAggregate::default();
            let mut has_live_conn = false;
            let mut loss_count = 0usize;
            let mut loss_sum = 0.0f64;

            for conn in &ps.conns {
                if conn.is_closed {
                    continue;
                }
                if !self.network_name.is_empty() && conn.network_name != self.network_name {
                    continue;
                }
                has_live_conn = true;
                if let Some(stats) = &conn.stats {
                    agg.traffic.tx_bytes = agg.traffic.tx_bytes.saturating_add(stats.tx_bytes);
                    agg.traffic.rx_bytes = agg.traffic.rx_bytes.saturating_add(stats.rx_bytes);
                    if stats.latency_us > 0 {
                        let ms = stats.latency_us as f64 / 1000.0;
                        agg.latency_ms = Some(agg.latency_ms.map_or(ms, |cur| cur.min(ms)));
                    }
                }
                if conn.loss_rate.is_finite() && conn.loss_rate >= 0.0 {
                    loss_sum += f64::from(conn.loss_rate).clamp(0.0, 1.0) * 100.0;
                    loss_count += 1;
                }
                if let Some(tunnel) = &conn.tunnel {
                    let observed = tunnel
                        .remote_addr
                        .as_ref()
                        .filter(|u| !u.url.is_empty())
                        .or_else(|| {
                            tunnel
                                .resolved_remote_addr
                                .as_ref()
                                .filter(|u| !u.url.is_empty())
                        });
                    if let Some(url) = observed {
                        peer_remote_urls
                            .entry(ps.peer_id)
                            .or_default()
                            .push(url.url.clone());
                    }
                }
            }
            if has_live_conn {
                if loss_count > 0 {
                    agg.packet_loss_pct = Some(loss_sum / loss_count as f64);
                }
                agg.is_direct = !ps.directly_connected_conns.is_empty();
                peer_stats.insert(ps.peer_id, agg);
            }
        }

        let my_ip = pm.my_ipv4().or(self.static_ipv4);
        let my_nat = pm.my_nat_type();

        // Map peer_id -> (hostname, virtual_ip) for friendly hop labels.
        let mut peer_labels: HashMap<u32, (String, Option<Ipv4Addr>)> = HashMap::new();
        peer_labels.insert(my_peer_id, (self.hostname.clone(), my_ip));
        for r in &route_snapshots {
            let vip = r
                .ipv4_addr
                .as_ref()
                .and_then(|a| a.address.as_ref().map(|v| Ipv4Addr::from(v.addr)));
            let label = if r.hostname.trim().is_empty() {
                r.peer_id.to_string()
            } else {
                r.hostname.clone()
            };
            peer_labels.insert(r.peer_id, (label, vip));
        }

        let mut nodes = Vec::with_capacity(route_snapshots.len() + peer_stats.len() + 1);
        nodes.push(NodeInfo {
            id: my_peer_id.to_string(),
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
            engine_version: EngineKind::EasyTier.version().to_string(),
            meshlink_version: Some(env!("CARGO_PKG_VERSION").to_string()),
            disallowed_as_relay: false,
        });

        let mut seen_peer_ids: BTreeSet<u32> = BTreeSet::from([my_peer_id]);
        for r in &route_snapshots {
            if !seen_peer_ids.insert(r.peer_id) {
                continue;
            }
            let peer_id_str = r.peer_id.to_string();
            let vip = r
                .ipv4_addr
                .as_ref()
                .and_then(|a| a.address.as_ref().map(|ip| Ipv4Addr::from(ip.addr)));
            let agg = peer_stats.get(&r.peer_id).copied().unwrap_or_default();

            let (next_hop_peer_id, cost, path_latency) = if self.latency_first {
                (
                    r.next_hop_peer_id_latency_first
                        .unwrap_or(r.next_hop_peer_id),
                    r.cost_latency_first.unwrap_or(r.cost),
                    r.path_latency_latency_first.unwrap_or(r.path_latency),
                )
            } else {
                (r.next_hop_peer_id, r.cost, r.path_latency)
            };
            let route = build_route_path(
                r.peer_id,
                my_peer_id,
                next_hop_peer_id,
                cost,
                agg.is_direct,
                &route_paths,
                &peer_labels,
            );
            let path_latency_ms = (path_latency > 0).then_some(path_latency as f64);
            let latency_ms = if route.is_direct() {
                agg.latency_ms.or(path_latency_ms)
            } else {
                path_latency_ms.or(agg.latency_ms)
            };

            let nat_type = r
                .stun_info
                .as_ref()
                .map(|s| format!("{:?}", s.udp_nat_type()))
                .unwrap_or_else(|| "Unknown".to_string());

            let is_disallowed = disallowed.contains(&peer_id_str)
                || vip.is_some_and(|ip| disallowed.contains(&ip.to_string()));

            nodes.push(NodeInfo {
                id: peer_id_str,
                hostname: r.hostname.clone(),
                nickname: None,
                virtual_ip: vip,
                is_self: false,
                is_online: true,
                nat_type,
                route,
                reverse_route: None,
                latency_ms,
                jitter_ms: None,
                packet_loss_pct: agg.packet_loss_pct,
                traffic: agg.traffic,
                engine_version: r.version.clone(),
                meshlink_version: None,
                disallowed_as_relay: is_disallowed,
            });
        }

        // Directly connected local peers can appear before their OSPF route
        // info arrives. Keep them visible as direct nodes instead of hiding
        // members until route table sync completes.
        let mut extra_peer_ids: Vec<u32> = peer_stats
            .iter()
            .filter_map(|(&peer_id, agg)| {
                (agg.is_direct && peer_id != my_peer_id && !seen_peer_ids.contains(&peer_id))
                    .then_some(peer_id)
            })
            .collect();
        extra_peer_ids.sort_unstable();
        for peer_id in extra_peer_ids {
            let agg = peer_stats.get(&peer_id).copied().unwrap_or_default();
            let peer_id_str = peer_id.to_string();
            nodes.push(NodeInfo {
                id: peer_id_str.clone(),
                hostname: String::new(),
                nickname: None,
                virtual_ip: None,
                is_self: false,
                is_online: true,
                nat_type: "Unknown".to_string(),
                route: RoutePath::Direct,
                reverse_route: None,
                latency_ms: agg.latency_ms,
                jitter_ms: None,
                packet_loss_pct: agg.packet_loss_pct,
                traffic: agg.traffic,
                engine_version: String::new(),
                meshlink_version: None,
                disallowed_as_relay: disallowed.contains(&peer_id_str),
            });
        }

        // 公共中继可能不属于好友网络，按连接器状态判断，不依赖好友列表是否非空。
        let connectors = instance.list_connectors();
        let servers = self
            .configured_peers
            .iter()
            .enumerate()
            .map(|(idx, addr)| {
                let configured = parse_peer_uri(addr).ok();
                let matched_peer = configured.as_ref().and_then(|target| {
                    peer_remote_urls.iter().find_map(|(peer_id, urls)| {
                        urls.iter()
                            .any(|url| peer_url_matches(target, url))
                            .then_some(*peer_id)
                    })
                });
                let connected = configured
                    .as_ref()
                    .and_then(|url| connectors.iter().find(|c| c.url == *url))
                    .map(|c| c.status == ManualConnectorStatus::Connected)
                    .unwrap_or_else(|| matched_peer.is_some());
                let agg = matched_peer
                    .and_then(|peer_id| peer_stats.get(&peer_id))
                    .copied()
                    .unwrap_or_default();
                let version = matched_peer
                    .and_then(|peer_id| {
                        route_snapshots
                            .iter()
                            .find(|r| r.peer_id == peer_id)
                            .map(|r| r.version.clone())
                    })
                    .unwrap_or_default();
                ServerInfo {
                    id: format!("et-srv-{idx}"),
                    name: addr.clone(),
                    address: addr.clone(),
                    connected,
                    latency_ms: if connected { agg.latency_ms } else { None },
                    packet_loss_pct: if connected { agg.packet_loss_pct } else { None },
                    traffic: if connected {
                        agg.traffic
                    } else {
                        TrafficStats::default()
                    },
                    version,
                }
            })
            .collect();

        Ok(MeshSnapshot {
            engine: EngineKind::EasyTier,
            local_peer_id: Some(my_peer_id.to_string()),
            local_virtual_ip: my_ip,
            local_nat_type: my_nat,
            nodes,
            servers,
        })
    }

    async fn set_disallowed_relays(&self, relays: BTreeSet<String>) -> anyhow::Result<()> {
        *self.disallowed.write() = relays.clone();
        let Some(instance) = self.instance.as_ref() else {
            return Ok(());
        };

        let pm = instance.peer_manager();
        let route_snapshots = pm.list_route_snapshots().await;
        let peer_ids = resolve_disallowed_peer_ids(
            &relays,
            route_snapshots.iter().map(|r| {
                let vip = r
                    .ipv4_addr
                    .as_ref()
                    .and_then(|a| a.address.as_ref().map(|v| Ipv4Addr::from(v.addr)));
                (r.peer_id, vip)
            }),
        );
        pm.set_disallowed_relay_peers(peer_ids).await;
        Ok(())
    }

    fn local_virtual_ip(&self) -> Option<Ipv4Addr> {
        self.instance
            .as_ref()
            .and_then(|inst| inst.peer_manager().my_ipv4().or(self.static_ipv4))
    }
}

fn build_route_path(
    dst_peer_id: u32,
    my_peer_id: u32,
    next_hop_peer_id: u32,
    cost: i32,
    has_direct_conn: bool,
    route_paths: &HashMap<u32, Vec<u32>>,
    labels: &HashMap<u32, (String, Option<Ipv4Addr>)>,
) -> RoutePath {
    if let Some(chain) = route_paths.get(&dst_peer_id) {
        // chain is [my_peer_id, hop1, hop2, ..., dst_peer_id]
        let hops: Vec<RouteHop> = chain
            .iter()
            .skip(1)
            .take(chain.len().saturating_sub(2))
            .filter(|id| **id != my_peer_id)
            .map(|id| {
                let (label, virtual_ip) = labels
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| (id.to_string(), None));
                RouteHop {
                    id: id.to_string(),
                    label,
                    virtual_ip,
                    is_server: false,
                }
            })
            .collect();
        return if hops.is_empty() {
            RoutePath::Direct
        } else {
            RoutePath::Relayed { hops }
        };
    }

    if has_direct_conn || next_hop_peer_id == dst_peer_id || cost <= 2 {
        RoutePath::Direct
    } else {
        let (label, virtual_ip) = labels
            .get(&next_hop_peer_id)
            .cloned()
            .unwrap_or_else(|| (next_hop_peer_id.to_string(), None));
        RoutePath::Relayed {
            hops: vec![RouteHop {
                id: next_hop_peer_id.to_string(),
                label,
                virtual_ip,
                is_server: false,
            }],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_cfg() -> EasyTierProfileConfig {
        EasyTierProfileConfig {
            network_name: "test-net".to_string(),
            network_secret: "test-secret".to_string(),
            peers: vec!["tcp://relay.example.com:11010".to_string()],
            dhcp: true,
            ipv4_cidr: Some("10.42.0.0/16".to_string()),
            listeners: vec!["tcp://0.0.0.0:11010".to_string()],
            enable_kcp_proxy: true,
            enable_quic_proxy: true,
            enable_fec: true,
            disable_p2p: true,
            latency_first: true,
            enable_encryption: true,
            mtu: 1400,
            ..Default::default()
        }
    }

    #[test]
    fn mesh_uses_a_multi_thread_runtime_with_or_without_tun() {
        for no_tun in [false, true] {
            let config = EasyTierEngine::build_toml_config(
                &EasyTierProfileConfig::default(),
                "player",
                None,
                no_tun,
            )
            .unwrap();
            let flags = config.get_flags();
            assert!(flags.multi_thread);
            assert_eq!(flags.multi_thread_count, 2);
        }
    }

    #[test]
    fn compression_uses_built_in_zstd_by_default_and_can_be_disabled() {
        assert!(easytier_core::packet::CompressorAlgo::ZstdDefault.is_available());
        let mut cfg = EasyTierProfileConfig::default();
        let algorithm = |cfg: &EasyTierProfileConfig| {
            EasyTierEngine::build_toml_config(cfg, "player", None, false)
                .unwrap()
                .get_flags()
                .data_compress_algo()
        };
        assert_eq!(algorithm(&cfg), CompressionAlgoPb::Zstd);
        cfg.compress = false;
        assert_eq!(algorithm(&cfg), CompressionAlgoPb::None);
    }

    #[test]
    fn build_config_maps_identity_dhcp_fec_and_proxy_flags() {
        let toml = EasyTierEngine::build_toml_config(&test_cfg(), "host-a", None, false).unwrap();

        let identity = toml.get_network_identity();
        assert_eq!(identity.network_name, "test-net");
        assert_eq!(identity.network_secret.as_deref(), Some("test-secret"));
        let expected =
            easytier_core::config::NetworkIdentity::new("test-net".into(), "test-secret".into());
        assert_eq!(identity.network_secret_digest, expected.secret_digest());

        assert!(toml.get_dhcp());
        assert_eq!(
            toml.get_dhcp_config().cidr().map(|cidr| cidr.to_string()),
            Some("10.42.0.0/16".to_string())
        );
        assert!(toml.get_ipv4().is_none());

        let peers = toml.get_peers();
        assert_eq!(peers.len(), 1);
        let peer_uri = &peers[0].uri;
        assert_eq!(peer_uri.scheme(), "tcp");
        assert_eq!(peer_uri.host_str(), Some("relay.example.com"));
        assert_eq!(peer_uri.port(), Some(11010));
        assert_eq!(toml.get_listeners().unwrap().len(), 1);

        let flags = toml.get_flags();
        assert!(flags.enable_encryption);
        assert!(flags.enable_kcp_proxy);
        assert!(flags.enable_quic_proxy);
        assert!(flags.enable_udp_fec);
        // 按上游默认策略，不给已有可靠传输再叠加冗余。
        assert!(!flags.enable_udp_fec_kcp);
        assert!(!flags.enable_udp_fec_quic);
        assert!(flags.disable_p2p);
        assert!(flags.latency_first);
        assert_eq!(flags.mtu, 1400);
    }

    #[test]
    fn static_address_uses_configured_prefix_and_empty_secret_matches_standard_identity() {
        let mut cfg = test_cfg();
        cfg.network_secret.clear();
        let ip: Ipv4Addr = "10.42.0.5".parse().unwrap();
        let toml = EasyTierEngine::build_toml_config(&cfg, "host-a", Some(ip), true).unwrap();

        assert!(!toml.get_dhcp());
        let inet = toml.get_ipv4().unwrap();
        assert_eq!(inet.address(), ip);
        assert_eq!(inet.network_length(), 16);

        let identity = toml.get_network_identity();
        assert_eq!(identity.network_secret.as_deref(), Some(""));
        let expected =
            easytier_core::config::NetworkIdentity::new("test-net".into(), String::new());
        assert_eq!(identity.network_secret_digest, expected.secret_digest());

        let flags = toml.get_flags();
        assert!(flags.no_tun);
        assert!(!flags.private_mode);
        assert!(!flags.bind_device);
    }

    #[test]
    fn peer_addresses_accept_bare_host_port_and_reject_invalid_input() {
        let uri = parse_peer_uri("relay.example.com:11010").unwrap();
        assert_eq!(uri.scheme(), "tcp");
        assert_eq!(uri.host_str(), Some("relay.example.com"));
        assert_eq!(uri.port(), Some(11010));
        assert!(parse_peer_uri("not a peer").is_err());
        assert!(parse_peer_uri("relay.example.com").is_err());

        let mut cfg = test_cfg();
        cfg.peers = vec!["bad peer".to_string()];
        assert!(EasyTierEngine::build_toml_config(&cfg, "host-a", None, false).is_err());
    }

    #[test]
    fn server_url_matching_compares_scheme_host_and_port() {
        let target = parse_peer_uri("relay.example.com:11010").unwrap();
        assert!(peer_url_matches(&target, "tcp://RELAY.example.com:11010"));
        assert!(!peer_url_matches(&target, "tcp://relay.example.com:11011"));
        assert!(!peer_url_matches(&target, "udp://relay.example.com:11010"));
    }

    #[test]
    fn route_path_uses_chain_directness_and_path_len_threshold() {
        let labels = HashMap::new();
        let paths = HashMap::from([(2u32, vec![1u32, 2u32]), (3u32, vec![1u32, 2u32, 3u32])]);
        assert_eq!(
            build_route_path(2, 1, 2, 2, false, &paths, &labels),
            RoutePath::Direct
        );
        match build_route_path(3, 1, 2, 3, false, &paths, &labels) {
            RoutePath::Relayed { hops } => {
                assert_eq!(hops.len(), 1);
                assert_eq!(hops[0].id, "2");
            }
            other => panic!("expected relayed path, got {other:?}"),
        }

        let empty = HashMap::new();
        assert_eq!(
            build_route_path(4, 1, 4, 2, false, &empty, &labels),
            RoutePath::Direct
        );
        assert_eq!(
            build_route_path(5, 1, 0, 3, true, &empty, &labels),
            RoutePath::Direct
        );
        match build_route_path(6, 1, 4, 3, false, &empty, &labels) {
            RoutePath::Relayed { hops } => assert_eq!(hops[0].id, "4"),
            other => panic!("expected relayed path, got {other:?}"),
        }
    }

    #[test]
    fn disallowed_relays_resolve_peer_ids_and_virtual_ips() {
        let relays = BTreeSet::from([
            "1001".to_string(),
            "10.0.0.9".to_string(),
            "invalid".to_string(),
        ]);
        let ids = resolve_disallowed_peer_ids(
            &relays,
            [(7u32, Some("10.0.0.9".parse().unwrap())), (8u32, None)],
        );
        assert_eq!(ids, BTreeSet::from([7, 1001]));
    }
}
