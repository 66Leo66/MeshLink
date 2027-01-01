use crate::model::{EngineKind, SpeedtestSummary};
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use uuid::Uuid;

pub const SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_RPC_PORT: u16 = 27420;
pub const DEFAULT_POLL_INTERVAL_SECS: u64 = 300;
pub const MIN_POLL_INTERVAL_SECS: u64 = 30;
pub const DEFAULT_MTU: u16 = 1380;
pub const MAX_SPEEDTEST_HISTORY: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VntCertMode {
    #[default]
    Insecure,
    Strict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EasyTierProfileConfig {
    pub network_name: String,
    #[serde(default)]
    pub network_secret: String,
    #[serde(default)]
    pub peers: Vec<String>,
    #[serde(default = "default_true")]
    pub dhcp: bool,
    #[serde(default)]
    pub ipv4_cidr: Option<String>,
    #[serde(default = "default_easytier_listeners")]
    pub listeners: Vec<String>,
    #[serde(default)]
    pub enable_kcp_proxy: bool,
    #[serde(default)]
    pub enable_quic_proxy: bool,
    #[serde(default, rename = "enable_udp_fec", alias = "enable_fec")]
    pub enable_fec: bool,
    #[serde(default = "default_true")]
    pub compress: bool,
    #[serde(default)]
    pub disable_p2p: bool,
    #[serde(default)]
    pub latency_first: bool,
    #[serde(default = "default_true")]
    pub enable_encryption: bool,
    #[serde(default = "default_mtu")]
    pub mtu: u16,
}

impl Default for EasyTierProfileConfig {
    fn default() -> Self {
        Self {
            network_name: "meshlink-gaming".to_string(),
            network_secret: String::new(),
            peers: Vec::new(),
            dhcp: true,
            ipv4_cidr: Some("10.126.126.0/24".to_string()),
            listeners: default_easytier_listeners(),
            enable_kcp_proxy: false,
            enable_quic_proxy: false,
            enable_fec: false,
            compress: true,
            disable_p2p: false,
            latency_first: false,
            enable_encryption: true,
            mtu: DEFAULT_MTU,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VntProfileConfig {
    pub network_code: String,
    #[serde(default)]
    pub server_addrs: Vec<String>,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub cert_mode: VntCertMode,
    #[serde(default)]
    pub udp_stun: Vec<String>,
    #[serde(default)]
    pub tcp_stun: Vec<String>,
    #[serde(default = "default_true")]
    pub compress: bool,
    #[serde(default)]
    pub fec: bool,
    #[serde(default = "default_mtu")]
    pub mtu: u16,
}

impl Default for VntProfileConfig {
    fn default() -> Self {
        Self {
            network_code: "meshlink-gaming".to_string(),
            server_addrs: vec!["vnt2.rustvnt.com:29872".to_string()],
            password: String::new(),
            cert_mode: VntCertMode::Insecure,
            udp_stun: Vec::new(),
            tcp_stun: Vec::new(),
            compress: true,
            fec: false,
            mtu: DEFAULT_MTU,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostedConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub profile_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_revision")]
    pub revision: u64,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub engine: EngineKind,
    #[serde(default = "default_poll_interval_secs")]
    pub poll_interval_secs: u64,
    #[serde(default = "default_rpc_port")]
    pub rpc_port: u16,
    #[serde(default)]
    pub easytier: Option<EasyTierProfileConfig>,
    #[serde(default)]
    pub vnt: Option<VntProfileConfig>,
}

impl Default for HostedConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            profile_id: Uuid::new_v4().to_string(),
            name: "Gaming Mesh".to_string(),
            description: String::new(),
            revision: 1,
            updated_at: None,
            engine: EngineKind::EasyTier,
            poll_interval_secs: DEFAULT_POLL_INTERVAL_SECS,
            rpc_port: DEFAULT_RPC_PORT,
            easytier: Some(EasyTierProfileConfig::default()),
            vnt: Some(VntProfileConfig::default()),
        }
    }
}

impl HostedConfig {
    /// Parses either TOML or JSON hosted config automatically.
    pub fn parse_auto(body: &str, content_type: Option<&str>) -> anyhow::Result<Self> {
        let trimmed = body.trim_start();
        let is_json = content_type
            .map(|ct| ct.to_ascii_lowercase().contains("json"))
            .unwrap_or(false)
            || trimmed.starts_with('{');

        let cfg: Self = if is_json {
            serde_json::from_str(trimmed).context("failed to parse hosted config as JSON")?
        } else {
            toml::from_str(trimmed).context("failed to parse hosted config as TOML")?
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if self.schema_version != SCHEMA_VERSION {
            bail!(
                "unsupported MeshLink config schema_version {} (expected {})",
                self.schema_version,
                SCHEMA_VERSION
            );
        }
        if self.name.trim().is_empty() {
            bail!("profile name cannot be empty");
        }
        if self.rpc_port == 0 {
            bail!("rpc_port must be greater than 0");
        }
        match self.engine {
            EngineKind::EasyTier => {
                let et = self
                    .easytier
                    .as_ref()
                    .context("engine is 'easytier' but [easytier] config is missing")?;
                if et.network_name.trim().is_empty() {
                    bail!("easytier.network_name cannot be empty");
                }
            }
            EngineKind::Vnt => {
                let vnt = self
                    .vnt
                    .as_ref()
                    .context("engine is 'vnt' but [vnt] config is missing")?;
                if vnt.network_code.trim().is_empty() {
                    bail!("vnt.network_code cannot be empty");
                }
                if vnt.server_addrs.is_empty() {
                    bail!("vnt.server_addrs must contain at least one server address");
                }
            }
        }
        Ok(())
    }

    pub fn effective_poll_interval_secs(&self) -> u64 {
        self.poll_interval_secs.max(MIN_POLL_INTERVAL_SECS)
    }

    /// Returns the shared secret used for MeshLink peer RPC HMAC authentication.
    pub fn active_network_secret(&self, engine: EngineKind) -> &str {
        match engine {
            EngineKind::EasyTier => self
                .easytier
                .as_ref()
                .map(|c| c.network_secret.as_str())
                .unwrap_or(""),
            EngineKind::Vnt => self.vnt.as_ref().map(|c| c.password.as_str()).unwrap_or(""),
        }
    }

    /// Computes a stable SHA-256 hex digest of the canonical JSON representation.
    pub fn content_sha256(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex::encode(hasher.finalize())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TcpProxy {
    Off,
    Kcp,
    Quic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TransportOverrides {
    #[serde(default)]
    pub latency_first: Option<bool>,
    #[serde(default)]
    pub easytier_fec: Option<bool>,
    #[serde(default)]
    pub easytier_compress: Option<bool>,
    #[serde(default)]
    pub tcp_proxy: Option<TcpProxy>,
    #[serde(default)]
    pub vnt_fec: Option<bool>,
    #[serde(default)]
    pub vnt_compress: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LocalOverrides {
    #[serde(default)]
    pub transport: TransportOverrides,
    #[serde(default)]
    pub nickname: Option<String>,
    #[serde(default)]
    pub disallowed_relays: BTreeSet<String>,
    #[serde(default)]
    pub engine_override: Option<EngineKind>,
    #[serde(default)]
    pub static_ipv4: Option<String>,
    #[serde(default)]
    pub auto_connect: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProfileSource {
    Manual,
    Hosted {
        url: String,
        #[serde(default)]
        etag: Option<String>,
        #[serde(default)]
        last_sha256: Option<String>,
        #[serde(default)]
        last_synced_at: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshProfile {
    pub id: String,
    pub source: ProfileSource,
    pub remote: HostedConfig,
    #[serde(default)]
    pub overrides: LocalOverrides,
    #[serde(default)]
    pub pending_update: Option<HostedConfig>,
}

impl MeshProfile {
    pub fn new_manual(config: HostedConfig) -> Self {
        let id = if config.profile_id.trim().is_empty() {
            Uuid::new_v4().to_string()
        } else {
            config.profile_id.clone()
        };
        Self {
            id,
            source: ProfileSource::Manual,
            remote: config,
            overrides: LocalOverrides::default(),
            pending_update: None,
        }
    }

    pub fn new_hosted(
        url: String,
        config: HostedConfig,
        etag: Option<String>,
        sha256: String,
        synced_at: String,
    ) -> Self {
        let id = if config.profile_id.trim().is_empty() {
            Uuid::new_v4().to_string()
        } else {
            config.profile_id.clone()
        };
        Self {
            id,
            source: ProfileSource::Hosted {
                url,
                etag,
                last_sha256: Some(sha256),
                last_synced_at: Some(synced_at),
            },
            remote: config,
            overrides: LocalOverrides::default(),
            pending_update: None,
        }
    }

    pub fn effective_engine(&self) -> EngineKind {
        self.overrides.engine_override.unwrap_or(self.remote.engine)
    }

    /// 在启动引擎时合并本机偏好，不改写托管快照或好友收到的邀请。
    pub fn effective_easytier(&self) -> Option<EasyTierProfileConfig> {
        let mut cfg = self.remote.easytier.clone()?;
        let local = &self.overrides.transport;
        cfg.latency_first = local.latency_first.unwrap_or(cfg.latency_first);
        cfg.enable_fec = local.easytier_fec.unwrap_or(cfg.enable_fec);
        cfg.compress = local.easytier_compress.unwrap_or(cfg.compress);
        if let Some(proxy) = local.tcp_proxy {
            cfg.enable_kcp_proxy = proxy == TcpProxy::Kcp;
            cfg.enable_quic_proxy = proxy == TcpProxy::Quic;
        }
        Some(cfg)
    }

    pub fn effective_vnt(&self) -> Option<VntProfileConfig> {
        let mut cfg = self.remote.vnt.clone()?;
        let local = &self.overrides.transport;
        cfg.fec = local.vnt_fec.unwrap_or(cfg.fec);
        cfg.compress = local.vnt_compress.unwrap_or(cfg.compress);
        Some(cfg)
    }

    pub fn hosted_url(&self) -> Option<&str> {
        match &self.source {
            ProfileSource::Hosted { url, .. } => Some(url.as_str()),
            ProfileSource::Manual => None,
        }
    }

    /// Merges a newly fetched hosted config without touching `self.overrides`.
    /// Returns `true` if network-affecting parameters changed.
    pub fn apply_remote_update(
        &mut self,
        new_remote: HostedConfig,
        new_etag: Option<String>,
        new_sha256: String,
        synced_at: String,
    ) -> bool {
        let changed = self.remote != new_remote;
        self.remote = new_remote;
        self.pending_update = None;
        if let ProfileSource::Hosted {
            etag,
            last_sha256,
            last_synced_at,
            ..
        } = &mut self.source
        {
            *etag = new_etag;
            *last_sha256 = Some(new_sha256);
            *last_synced_at = Some(synced_at);
        }
        changed
    }

    pub fn effective_nickname(&self, global_default: &str) -> String {
        self.overrides
            .nickname
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(global_default)
            .to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    System,
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Auto,
    En,
    ZhCn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QuickCheckPolicy {
    #[default]
    PrivateNetworks,
    AllNetworks,
    Off,
}

impl QuickCheckPolicy {
    pub fn allows(self, shared_secret: bool) -> bool {
        matches!(self, Self::AllNetworks) || (self == Self::PrivateNetworks && shared_secret)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPreferences {
    #[serde(default = "default_nickname")]
    pub nickname: String,
    #[serde(default)]
    pub language: Language,
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub close_behavior_chosen: bool,
    #[serde(default = "default_true")]
    pub lan_broadcast_forward: bool,
    #[serde(default = "default_rpc_port")]
    pub rpc_port: u16,
    #[serde(default = "default_true")]
    pub auto_apply_hosted_updates: bool,
    #[serde(default)]
    pub quick_checks: QuickCheckPolicy,
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            nickname: default_nickname(),
            language: Language::Auto,
            theme: ThemeMode::Dark,
            minimize_to_tray: false,
            close_behavior_chosen: false,
            lan_broadcast_forward: true,
            rpc_port: DEFAULT_RPC_PORT,
            auto_apply_hosted_updates: true,
            quick_checks: QuickCheckPolicy::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AppConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub preferences: AppPreferences,
    #[serde(default)]
    pub active_profile_id: Option<String>,
    #[serde(default)]
    pub profiles: Vec<MeshProfile>,
    #[serde(default)]
    pub speedtest_history: Vec<SpeedtestSummary>,
}

impl AppConfig {
    pub fn active_profile(&self) -> Option<&MeshProfile> {
        let id = self.active_profile_id.as_deref()?;
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn active_profile_mut(&mut self) -> Option<&mut MeshProfile> {
        let id = self.active_profile_id.clone()?;
        self.profiles.iter_mut().find(|p| p.id == id)
    }

    pub fn upsert_profile(&mut self, profile: MeshProfile) -> String {
        let id = profile.id.clone();
        if let Some(existing) = self.profiles.iter_mut().find(|p| p.id == id) {
            // Preserve local overrides when replacing by the same profile ID.
            let overrides = existing.overrides.clone();
            *existing = profile;
            existing.overrides = overrides;
        } else {
            self.profiles.push(profile);
        }
        if self.active_profile_id.is_none() {
            self.active_profile_id = Some(id.clone());
        }
        id
    }

    pub fn remove_profile(&mut self, id: &str) -> bool {
        let before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        if self.active_profile_id.as_deref() == Some(id) {
            self.active_profile_id = self.profiles.first().map(|p| p.id.clone());
        }
        self.profiles.len() != before
    }

    pub fn record_speedtest(&mut self, summary: SpeedtestSummary) {
        self.speedtest_history.insert(0, summary);
        self.speedtest_history.truncate(MAX_SPEEDTEST_HISTORY);
    }
}

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}
fn default_revision() -> u64 {
    1
}
fn default_true() -> bool {
    true
}
fn default_mtu() -> u16 {
    DEFAULT_MTU
}
fn default_rpc_port() -> u16 {
    DEFAULT_RPC_PORT
}
fn default_poll_interval_secs() -> u64 {
    DEFAULT_POLL_INTERVAL_SECS
}
fn default_easytier_listeners() -> Vec<String> {
    vec![
        "tcp://0.0.0.0:11010".to_string(),
        "udp://0.0.0.0:11010".to_string(),
    ]
}
fn default_nickname() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Player".to_string())
}
