use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct SavedDevice {
    pub address: String,
    pub name: String,
    pub transport: String,
}

pub(crate) fn load() -> Option<SavedDevice> {
    let path = config_path();
    let bytes = std::fs::read(&path).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(saved) => Some(saved),
        Err(err) => {
            log::warn!("ignoring {} ({err})", path.display());
            None
        }
    }
}

pub(crate) fn save(address: &str, name: &str, transport: &str) -> Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let saved = SavedDevice {
        address: address.to_owned(),
        name: name.to_owned(),
        transport: transport.to_owned(),
    };
    let body = serde_json::to_vec_pretty(&saved).context("encoding the saved device")?;
    std::fs::write(&path, body).with_context(|| format!("writing {}", path.display()))?;
    log::info!("remembered {name} at {}", path.display());
    Ok(())
}

fn config_path() -> PathBuf {
    config_dir().join("device.json")
}

fn config_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("nord-companion")
}
