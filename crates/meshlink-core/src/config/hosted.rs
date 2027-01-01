use crate::config::schema::HostedConfig;
use anyhow::{Context, bail};
use chrono::Utc;
use reqwest::header::{ETAG, IF_NONE_MATCH};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum HostedSyncStatus {
    #[default]
    NotHosted,
    Synced {
        synced_at: String,
    },
    UpToDate {
        checked_at: String,
    },
    UpdateAvailable {
        revision: u64,
    },
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostedFetchOutcome {
    NotModified {
        checked_at: String,
    },
    Updated {
        config: HostedConfig,
        etag: Option<String>,
        sha256: String,
        fetched_at: String,
    },
}

#[derive(Clone)]
pub struct HostedConfigFetcher {
    client: reqwest::Client,
}

impl Default for HostedConfigFetcher {
    fn default() -> Self {
        Self::new().expect("failed to build HTTP client")
    }
}

impl HostedConfigFetcher {
    pub fn new() -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent(concat!("MeshLink/", env!("CARGO_PKG_VERSION")))
            .build()
            .context("failed to initialize HTTPS client")?;
        Ok(Self { client })
    }

    pub async fn fetch(
        &self,
        url: &str,
        previous_etag: Option<&str>,
        previous_sha256: Option<&str>,
    ) -> anyhow::Result<HostedFetchOutcome> {
        let mut req = self.client.get(url);
        if let Some(etag) = previous_etag.filter(|e| !e.trim().is_empty()) {
            req = req.header(IF_NONE_MATCH, etag);
        }

        let resp = req
            .send()
            .await
            .with_context(|| format!("failed to fetch hosted config from {url}"))?;

        let now = Utc::now().to_rfc3339();
        if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(HostedFetchOutcome::NotModified { checked_at: now });
        }

        if !resp.status().is_success() {
            bail!("hosted config server returned HTTP {}", resp.status());
        }

        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());

        let bytes = resp
            .bytes()
            .await
            .context("failed to read hosted config response body")?;
        if bytes.len() > 1024 * 1024 {
            bail!("hosted config exceeds 1 MiB limit");
        }

        let sha256 = HostedConfig::content_sha256(&bytes);
        if previous_sha256.is_some_and(|prev| prev.eq_ignore_ascii_case(&sha256)) {
            return Ok(HostedFetchOutcome::NotModified { checked_at: now });
        }

        let text = std::str::from_utf8(&bytes).context("hosted config is not valid UTF-8")?;
        let config = HostedConfig::parse_auto(text, content_type.as_deref())?;

        Ok(HostedFetchOutcome::Updated {
            config,
            etag,
            sha256,
            fetched_at: now,
        })
    }
}
