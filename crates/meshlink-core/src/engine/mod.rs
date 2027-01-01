pub mod easytier;
pub mod vnt;

use crate::config::schema::{EasyTierProfileConfig, VntProfileConfig};
use crate::model::{EngineKind, MeshSnapshot};
use crate::relay_policy::RelayBlacklist;
use anyhow::bail;
use async_trait::async_trait;
use std::collections::BTreeSet;
use std::net::Ipv4Addr;

#[derive(Debug, Clone)]
pub struct EngineStartSpec {
    pub engine: EngineKind,
    pub hostname: String,
    pub static_ipv4: Option<Ipv4Addr>,
    /// When `true`, skips creating an OS virtual TUN adapter (used for local multi-instance tests).
    pub no_tun: bool,
    pub easytier: Option<EasyTierProfileConfig>,
    pub vnt: Option<VntProfileConfig>,
    pub disallowed_relays: BTreeSet<String>,
}

#[async_trait]
pub trait MeshEngine: Send + Sync {
    fn engine_kind(&self) -> EngineKind;
    async fn start(&mut self, spec: EngineStartSpec) -> anyhow::Result<()>;
    async fn stop(&mut self) -> anyhow::Result<()>;
    async fn snapshot(&self) -> anyhow::Result<MeshSnapshot>;
    async fn set_disallowed_relays(&self, relays: BTreeSet<String>) -> anyhow::Result<()>;
    fn local_virtual_ip(&self) -> Option<Ipv4Addr>;
}

/// Ensures at most one mesh engine instance runs at any time.
#[derive(Default)]
pub struct EngineManager {
    active: Option<Box<dyn MeshEngine>>,
    blacklist: RelayBlacklist,
}

impl EngineManager {
    pub fn new(blacklist: RelayBlacklist) -> Self {
        Self {
            active: None,
            blacklist,
        }
    }

    pub fn active_engine(&self) -> Option<EngineKind> {
        self.active.as_ref().map(|e| e.engine_kind())
    }

    pub fn local_virtual_ip(&self) -> Option<Ipv4Addr> {
        self.active.as_ref().and_then(|e| e.local_virtual_ip())
    }

    pub fn blacklist(&self) -> &RelayBlacklist {
        &self.blacklist
    }

    pub async fn start(&mut self, mut spec: EngineStartSpec) -> anyhow::Result<()> {
        if self.active.is_some() {
            self.stop().await?;
        }
        spec.disallowed_relays = self.blacklist.snapshot();

        let mut engine: Box<dyn MeshEngine> = match spec.engine {
            EngineKind::EasyTier => Box::new(easytier::EasyTierEngine::new()),
            EngineKind::Vnt => Box::new(vnt::VntEngine::new()),
        };

        engine.start(spec).await?;
        self.active = Some(engine);
        Ok(())
    }

    pub async fn stop(&mut self) -> anyhow::Result<()> {
        if let Some(mut engine) = self.active.take() {
            engine.stop().await?;
        }
        Ok(())
    }

    pub async fn snapshot(&self) -> anyhow::Result<MeshSnapshot> {
        let Some(engine) = self.active.as_ref() else {
            bail!("no mesh engine is currently running");
        };
        engine.snapshot().await
    }

    pub async fn apply_blacklist(&self) -> anyhow::Result<()> {
        if let Some(engine) = self.active.as_ref() {
            engine
                .set_disallowed_relays(self.blacklist.snapshot())
                .await?;
        }
        Ok(())
    }

    pub async fn set_peer_relay_disallowed(
        &self,
        peer_key: &str,
        disallowed: bool,
    ) -> anyhow::Result<bool> {
        let changed = self.blacklist.set_disallowed(peer_key, disallowed);
        if changed {
            self.apply_blacklist().await?;
        }
        Ok(changed)
    }
}
