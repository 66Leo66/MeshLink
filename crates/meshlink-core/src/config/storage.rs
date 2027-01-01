use crate::config::schema::AppConfig;
use anyhow::Context;
use std::path::{Path, PathBuf};

pub struct ConfigStorage {
    path: PathBuf,
}

impl ConfigStorage {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn default_path() -> PathBuf {
        #[cfg(windows)]
        {
            if let Ok(appdata) = std::env::var("APPDATA") {
                return PathBuf::from(appdata).join("MeshLink").join("config.toml");
            }
        }
        #[cfg(not(windows))]
        {
            if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
                && !xdg.trim().is_empty()
            {
                return PathBuf::from(xdg).join("meshlink").join("config.toml");
            }
            if let Ok(home) = std::env::var("HOME") {
                return PathBuf::from(home)
                    .join(".config")
                    .join("meshlink")
                    .join("config.toml");
            }
        }
        PathBuf::from("meshlink-config.toml")
    }

    pub fn open_default() -> Self {
        Self::new(Self::default_path())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> anyhow::Result<AppConfig> {
        if !self.path.exists() {
            return Ok(AppConfig::default());
        }
        let raw = std::fs::read_to_string(&self.path)
            .with_context(|| format!("failed to read config at {}", self.path.display()))?;
        let cfg: AppConfig = toml::from_str(&raw)
            .with_context(|| format!("failed to parse config TOML at {}", self.path.display()))?;
        Ok(cfg)
    }

    pub fn save(&self, config: &AppConfig) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("failed to create config directory {}", parent.display())
            })?;
        }
        let serialized = toml::to_string_pretty(config).context("failed to serialize AppConfig")?;
        let tmp_path = self.path.with_extension("toml.tmp");
        std::fs::write(&tmp_path, serialized)
            .with_context(|| format!("failed to write temp config {}", tmp_path.display()))?;
        std::fs::rename(&tmp_path, &self.path).with_context(|| {
            format!(
                "failed to atomically replace config at {}",
                self.path.display()
            )
        })?;
        Ok(())
    }
}
