use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Config {
    pub tunnel: Option<TunnelConfig>,
    /// Listen on the local network, not just this machine.
    #[serde(default)]
    pub lan: bool,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct TunnelConfig {
    pub name: String,
    pub id: String,
    pub domain: String,
}

fn path(dir: &Path) -> PathBuf {
    dir.join("config.json")
}

impl Config {
    pub fn load(dir: &Path) -> Config {
        std::fs::read(path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(path(dir), serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}
