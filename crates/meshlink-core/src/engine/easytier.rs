use crate::config::schema::EasyTierProfileConfig;
use crate::engine::{EngineStartSpec, MeshEngine};
use crate::model::{
    EngineKind, MeshSnapshot, NodeInfo, RouteHop, RoutePath, ServerInfo, TrafficStats,
};
use anyhow::{Context, bail};
use async_trait::async_trait;
use easytier::instance::factory::{NativeCoreInstance, create_native_instance};
use easytier_core::config::toml::{ConfigLoader as _, PeerConfig, TomlConfig};
use easytier_core::peers::NextHopPolicy;
use parking_lot::RwLock;
use std::collections::{BTreeSet, HashMap};
use std::net::Ipv4Addr;
use std::sync::Arc;
use uuid::Uuid;

pub struct EasyTierEngine {
    instance: Option<Arc<NativeCoreInstance>>,
    configured_peers: Vec<String>,
    disallowed: Arc<RwLock<BTreeSet<String>>>,
    static_ipv4: Option<Ipv4Addr>,
    hostname: String,
    latency_first: bool,
}

impl Default for EasyTierEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl EasyTierEngine {
    pub fn new() -> Self {
        Self {
            instance: None,
            configured_peers: Vec::new(),
            disallowed: Arc::new(RwLock::new(BTreeSet::new())),
            static_ipv4: None,
            hostname: String::new(),
            latency_first: true,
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

        let listeners: Vec<url::Url> = cfg
            .listeners
            .iter()
            .filter_map(|s| s.trim().parse().ok())
            .collect();
        toml.set_listeners(listeners);

        let peers: Vec<PeerConfig> = cfg
            .peers
            .iter()
            .filter_map(|raw| {
                let uri = raw.trim().parse().ok()?;
                Some(PeerConfig {
                    uri,
                    peer_public_key: None,
                })
            })
            .collect();
        toml.set_peers(peers);

        if let Some(ip) = static_ipv4 {
            toml.set_dhcp(false);
            let cidr = format!("{ip}/24")
                .parse()
                .context("failed to format static EasyTier IPv4 CIDR")?;
            toml.set_ipv4(Some(cidr));
        } else if cfg.dhcp {
            toml.set_dhcp(true);
            toml.set_ipv4(None);
        } else if let Some(ref cidr_str) = cfg.ipv4_cidr
            && let Ok(cidr) = cidr_str.parse()
        {
            toml.set_dhcp(false);
            toml.set_ipv4(Some(cidr));
        }

        let mut flags = toml.get_flags();
        flags.no_tun = no_tun;
        flags.enable_encryption = cfg.enable_encryption;
        flags.enable_kcp_proxy = cfg.enable_kcp_proxy;
        flags.enable_quic_proxy = cfg.enable_quic_proxy;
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
        self.configured_peers = cfg.peers.clone();
        self.static_ipv4 = spec.static_ipv4;
        self.hostname = spec.hostname.clone();
        self.latency_first = cfg.latency_first;

        let instance = create_native_instance(toml).context("failed to create EasyTier instance")?;
        instance
            .start()
            .await
            .context("failed to start EasyTier instance")?;

        self.instance = Some(instance);
        self.set_disallowed_relays(spec.disallowed_relays).await?;
        Ok(())
    }

    async fn stop(&mut self) -> anyhow::Result<()> {
        if let Some(instance) = self.instance.take() {
            instance.stop().await;
        }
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
        let route_paths = pm.list_route_paths(policy).await;
        let disallowed = self.disallowed.read().clone();

        let mut peer_stats: HashMap<u32, (TrafficStats, Option<f64>, Option<f64>, bool)> =
            HashMap::new();
        for ps in &peer_snapshots {
            let mut tx_bytes = 0u64;
            let mut rx_bytes = 0u64;
            let mut best_latency: Option<f64> = None;
            let mut avg_loss: Option<f64> = None;
            let mut loss_count = 0usize;
            let mut loss_sum = 0.0f64;

            for conn in &ps.conns {
                if let Some(stats) = &conn.stats {
                    tx_bytes = tx_bytes.saturating_add(stats.tx_bytes);
                    rx_bytes = rx_bytes.saturating_add(stats.rx_bytes);
                    if stats.latency_us > 0 {
                        let ms = stats.latency_us as f64 / 1000.0;
                        best_latency = Some(best_latency.map_or(ms, |cur| cur.min(ms)));
                    }
                }
                if conn.loss_rate >= 0.0 {
                    loss_sum += f64::from(conn.loss_rate) * 100.0;
                    loss_count += 1;
                }
            }
            if loss_count > 0 {
                avg_loss = Some(loss_sum / loss_count as f64);
            }
            let is_direct = !ps.directly_connected_conns.is_empty();
            peer_stats.insert(
                ps.peer_id,
                (
                    TrafficStats {
                        tx_bytes,
                        rx_bytes,
                        tx_bps: 0,
                        rx_bps: 0,
                    },
                    best_latency,
                    avg_loss,
                    is_direct,
                ),
            );
        }

        let my_ip = pm.my_ipv4().or(self.static_ipv4);
        let my_nat = pm.my_nat_type();

        // Map peer_id -> (hostname, virtual_ip) for friendly hop labels.
        let mut peer_labels: HashMap<u32, (String, Option<Ipv4Addr>)> = HashMap::new();
        peer_labels.insert(my_peer_id, (self.hostname.clone(), my_ip));
        for r in &route_snapshots {
            let vip = r.ipv4_addr.as_ref().map(|a| Ipv4Addr::from(a.address.map(|v| v.addr).unwrap_or(0)));
            let label = if r.hostname.trim().is_empty() {
                r.peer_id.to_string()
            } else {
                r.hostname.clone()
            };
            peer_labels.insert(r.peer_id, (label, vip));
        }

        let mut nodes = Vec::with_capacity(route_snapshots.len() + 1);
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

        for r in &route_snapshots {
            let peer_id_str = r.peer_id.to_string();
            let vip = r.ipv4_addr.as_ref().and_then(|a| {
                a.address.as_ref().map(|ip| Ipv4Addr::from(ip.addr))
            });
            let (traffic, direct_lat, loss_pct, _has_direct_conn) = peer_stats
                .get(&r.peer_id)
                .copied()
                .unwrap_or((TrafficStats::default(), None, None, false));

            let route = build_route_path(r.peer_id, my_peer_id, r.next_hop_peer_id, r.cost, &route_paths, &peer_labels);
            let latency_ms = direct_lat.or_else(|| {
                let path_lat = if self.latency_first {
                    r.path_latency_latency_first.unwrap_or(r.path_latency)
                } else {
                    r.path_latency
                };
                (path_lat > 0).then_some(path_lat as f64)
            });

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
                packet_loss_pct: loss_pct,
                traffic,
                engine_version: r.version.clone(),
                meshlink_version: None,
                disallowed_as_relay: is_disallowed,
            });
        }

        let servers = self
            .configured_peers
            .iter()
            .enumerate()
            .map(|(idx, addr)| ServerInfo {
                id: format!("et-srv-{idx}"),
                name: addr.clone(),
                address: addr.clone(),
                connected: !peer_snapshots.is_empty(),
                latency_ms: None,
                packet_loss_pct: None,
                traffic: TrafficStats::default(),
                version: EngineKind::EasyTier.version().to_string(),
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
        let mut peer_ids: BTreeSet<u32> = BTreeSet::new();
        let route_snapshots = pm.list_route_snapshots().await;
        for key in &relays {
            if let Ok(pid) = key.parse::<u32>() {
                peer_ids.insert(pid);
            } else if let Ok(ip) = key.parse::<Ipv4Addr>() {
                for r in &route_snapshots {
                    let vip = r
                        .ipv4_addr
                        .as_ref()
                        .and_then(|a| a.address.as_ref().map(|v| Ipv4Addr::from(v.addr)));
                    if vip == Some(ip) {
                        peer_ids.insert(r.peer_id);
                    }
                }
            }
        }
        pm.set_disallowed_relay_peers(peer_ids).await;
        Ok(())
    }

    fn local_virtual_ip(&self) -> Option<Ipv4Addr> {
        self.instance
            .as_ref()
            .and_then(|inst| inst.peer_manager().my_ipv4())
            .or(self.static_ipv4)
    }
}

fn build_route_path(
    dst_peer_id: u32,
    my_peer_id: u32,
    next_hop_peer_id: u32,
    cost: i32,
    route_paths: &HashMap<u32, Vec<u32>>,
    labels: &HashMap<u32, (String, Option<Ipv4Addr>)>,
) -> RoutePath {
    if let Some(chain) = route_paths.get(&dst_peer_id) {
        // chain is [my_peer_id, hop1, hop2, ..., dst_peer_id]
        if chain.len() <= 2 {
            return RoutePath::Direct;
        }
        let hops = chain[1..chain.len() - 1]
            .iter()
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
        return RoutePath::Relayed { hops };
    }

    if cost <= 1 || next_hop_peer_id == dst_peer_id {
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
