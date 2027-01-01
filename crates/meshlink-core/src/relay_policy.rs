use parking_lot::RwLock;
use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::sync::Arc;

/// Thread-safe client-side relay blacklist shared between UI/config and the active engine.
#[derive(Debug, Clone, Default)]
pub struct RelayBlacklist {
    inner: Arc<RwLock<BTreeSet<String>>>,
}

impl RelayBlacklist {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_set(set: BTreeSet<String>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(normalize_set(set))),
        }
    }

    pub fn snapshot(&self) -> BTreeSet<String> {
        self.inner.read().clone()
    }

    pub fn replace(&self, set: BTreeSet<String>) {
        *self.inner.write() = normalize_set(set);
    }

    pub fn contains(&self, key: &str) -> bool {
        let trimmed = key.trim();
        !trimmed.is_empty() && self.inner.read().contains(trimmed)
    }

    /// Sets whether a peer key is disallowed as a transit relay.
    /// Returns `true` if the underlying set changed.
    pub fn set_disallowed(&self, key: &str, disallowed: bool) -> bool {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return false;
        }
        let mut guard = self.inner.write();
        if disallowed {
            guard.insert(trimmed.to_string())
        } else {
            guard.remove(trimmed)
        }
    }

    pub fn toggle(&self, key: &str) -> bool {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return false;
        }
        let mut guard = self.inner.write();
        if guard.contains(trimmed) {
            guard.remove(trimmed);
            false
        } else {
            guard.insert(trimmed.to_string());
            true
        }
    }

    /// Extracts all valid EasyTier numeric `u32` peer IDs from the blacklist.
    pub fn as_easytier_peer_ids(&self) -> BTreeSet<u32> {
        self.inner
            .read()
            .iter()
            .filter_map(|s| s.parse::<u32>().ok())
            .collect()
    }

    /// Extracts all valid IPv4 addresses from the blacklist (for VNT and EasyTier IP fallback).
    pub fn as_ipv4_addrs(&self) -> BTreeSet<Ipv4Addr> {
        self.inner
            .read()
            .iter()
            .filter_map(|s| s.parse::<Ipv4Addr>().ok())
            .collect()
    }
}

fn normalize_set(set: BTreeSet<String>) -> BTreeSet<String> {
    set.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}
