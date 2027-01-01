use serde::{Deserialize, Serialize};
use std::fmt;
use std::net::Ipv4Addr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    #[default]
    #[serde(rename = "easytier", alias = "easy_tier")]
    EasyTier,
    Vnt,
}

impl EngineKind {
    pub fn display_name(self) -> &'static str {
        match self {
            EngineKind::EasyTier => "EasyTier",
            EngineKind::Vnt => "VNT",
        }
    }

    pub fn version(self) -> &'static str {
        match self {
            EngineKind::EasyTier => "v2.7.2",
            EngineKind::Vnt => "v2.0.13",
        }
    }
}

impl fmt::Display for EngineKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnectionState {
    #[default]
    Disconnected,
    Connecting {
        engine: EngineKind,
    },
    Connected {
        engine: EngineKind,
        virtual_ip: Option<Ipv4Addr>,
    },
    Disconnecting {
        engine: EngineKind,
    },
    Error {
        message: String,
    },
}

impl ConnectionState {
    pub fn is_connected(&self) -> bool {
        matches!(self, ConnectionState::Connected { .. })
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            ConnectionState::Connecting { .. } | ConnectionState::Disconnecting { .. }
        )
    }

    pub fn label(&self) -> &'static str {
        match self {
            ConnectionState::Disconnected => "Disconnected",
            ConnectionState::Connecting { .. } => "Connecting…",
            ConnectionState::Connected { .. } => "Connected",
            ConnectionState::Disconnecting { .. } => "Disconnecting…",
            ConnectionState::Error { .. } => "Error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteHop {
    pub id: String,
    pub label: String,
    pub virtual_ip: Option<Ipv4Addr>,
    pub is_server: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RoutePath {
    #[default]
    Unknown,
    Direct,
    Relayed {
        hops: Vec<RouteHop>,
    },
    ServerRelayed {
        server: String,
    },
}

impl RoutePath {
    pub fn short_label(&self) -> String {
        match self {
            RoutePath::Unknown => "Unknown".to_string(),
            RoutePath::Direct => "Direct P2P".to_string(),
            RoutePath::Relayed { hops } => {
                if hops.is_empty() {
                    "Relayed".to_string()
                } else {
                    let names: Vec<&str> = hops.iter().map(|h| h.label.as_str()).collect();
                    format!("via {}", names.join(" → "))
                }
            }
            RoutePath::ServerRelayed { server } => format!("Server: {server}"),
        }
    }

    pub fn is_direct(&self) -> bool {
        matches!(self, RoutePath::Direct)
    }

    pub fn hop_count(&self) -> usize {
        match self {
            RoutePath::Unknown => 0,
            RoutePath::Direct => 1,
            RoutePath::Relayed { hops } => hops.len() + 1,
            RoutePath::ServerRelayed { .. } => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TrafficStats {
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub tx_bps: u64,
    pub rx_bps: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeInfo {
    /// Stable relay-control key for this engine (EasyTier peer_id string, VNT virtual IPv4).
    pub id: String,
    /// Display hostname reported by the mesh engine.
    pub hostname: String,
    /// Friendly nickname synced over MeshLink RPC (if available).
    pub nickname: Option<String>,
    pub virtual_ip: Option<Ipv4Addr>,
    pub is_self: bool,
    pub is_online: bool,
    pub nat_type: String,
    pub route: RoutePath,
    /// Reverse route as reported by the peer over MeshLink RPC.
    pub reverse_route: Option<RoutePath>,
    pub latency_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    pub packet_loss_pct: Option<f64>,
    pub traffic: TrafficStats,
    pub engine_version: String,
    pub meshlink_version: Option<String>,
    pub disallowed_as_relay: bool,
}

impl NodeInfo {
    pub fn display_name(&self) -> &str {
        self.nickname
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if !self.hostname.trim().is_empty() {
                    self.hostname.as_str()
                } else {
                    self.id.as_str()
                }
            })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub id: String,
    pub name: String,
    pub address: String,
    pub connected: bool,
    pub latency_ms: Option<f64>,
    pub packet_loss_pct: Option<f64>,
    pub traffic: TrafficStats,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct MeshSnapshot {
    pub engine: EngineKind,
    pub local_peer_id: Option<String>,
    pub local_virtual_ip: Option<Ipv4Addr>,
    pub local_nat_type: String,
    pub nodes: Vec<NodeInfo>,
    pub servers: Vec<ServerInfo>,
}

impl MeshSnapshot {
    /// RPC 只发给可唯一归属到一个在线成员的虚拟地址。
    pub fn rpc_owner(&self, ip: Ipv4Addr) -> Option<&NodeInfo> {
        if Some(ip) == self.local_virtual_ip
            || ip.is_unspecified()
            || ip.is_loopback()
            || ip.is_multicast()
            || ip.is_broadcast()
        {
            return None;
        }
        let mut owners = self
            .nodes
            .iter()
            .filter(|n| n.is_online && n.virtual_ip == Some(ip));
        let owner = owners.next()?;
        (!owner.is_self && owners.next().is_none()).then_some(owner)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpeedtestProtocol {
    #[default]
    Tcp,
    Udp,
}

impl SpeedtestProtocol {
    pub fn label(self) -> &'static str {
        match self {
            SpeedtestProtocol::Tcp => "TCP",
            SpeedtestProtocol::Udp => "UDP",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpeedtestDirection {
    #[default]
    Upload,
    Download,
    Bidir,
}

impl SpeedtestDirection {
    pub fn label(self) -> &'static str {
        match self {
            SpeedtestDirection::Upload => "Upload",
            SpeedtestDirection::Download => "Download",
            SpeedtestDirection::Bidir => "Bidirectional",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedtestSample {
    pub elapsed_secs: f64,
    pub mbps: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedtestSummary {
    pub target_label: String,
    pub target_addr: String,
    pub protocol: SpeedtestProtocol,
    pub direction: SpeedtestDirection,
    pub duration_secs: u64,
    pub parallel_streams: u32,
    pub send_mbps: f64,
    pub recv_mbps: f64,
    pub jitter_ms: Option<f64>,
    pub packet_loss_pct: Option<f64>,
    pub retransmits: Option<u64>,
    pub timestamp_utc: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerTelemetry {
    pub nickname: String,
    pub app_version: String,
    pub engine: EngineKind,
    pub virtual_ip: Option<Ipv4Addr>,
    pub nat_type: String,
    pub uptime_secs: u64,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub route_to_requester: Option<RoutePath>,
}
