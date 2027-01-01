use crate::config::schema::HostedConfig;
use anyhow::{Context, bail};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use url::Url;

pub const INVITE_PREFIX: &str = "meshlink://v1/";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InviteLink {
    Hosted {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
    },
    Inline {
        config: Box<HostedConfig>,
    },
}

impl InviteLink {
    pub fn hosted(url: impl Into<String>, name: Option<String>, sha256: Option<String>) -> Self {
        Self::Hosted {
            url: url.into(),
            name,
            sha256,
        }
    }

    pub fn inline(config: HostedConfig) -> Self {
        Self::Inline {
            config: Box::new(config),
        }
    }

    pub fn encode(&self) -> anyhow::Result<String> {
        self.validate()?;
        let json = serde_json::to_vec(self).context("failed to serialize invite link")?;
        let encoded = URL_SAFE_NO_PAD.encode(json);
        Ok(format!("{INVITE_PREFIX}{encoded}"))
    }

    /// Parses a `meshlink://v1/...` invite link or a bare `http(s)://...` hosted config URL.
    pub fn parse(input: &str) -> anyhow::Result<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            bail!("invite link or URL cannot be empty");
        }

        if let Some(payload) = trimmed.strip_prefix(INVITE_PREFIX) {
            let decoded = URL_SAFE_NO_PAD
                .decode(payload.trim())
                .context("invalid base64url payload in invite link")?;
            let invite: InviteLink = serde_json::from_slice(&decoded)
                .context("invalid JSON payload in invite link")?;
            invite.validate()?;
            return Ok(invite);
        }

        if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
            let parsed = Url::parse(trimmed).context("invalid hosted config URL")?;
            return Ok(InviteLink::Hosted {
                url: parsed.to_string(),
                name: None,
                sha256: None,
            });
        }

        bail!("expected a '{INVITE_PREFIX}...' invite link or an https:// hosted config URL")
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        match self {
            InviteLink::Hosted { url, .. } => {
                let parsed = Url::parse(url).context("invalid URL in hosted invite")?;
                match parsed.scheme() {
                    "https" | "http" => Ok(()),
                    other => bail!("unsupported URL scheme '{other}' (expected https or http)"),
                }
            }
            InviteLink::Inline { config } => config.validate(),
        }
    }
}
