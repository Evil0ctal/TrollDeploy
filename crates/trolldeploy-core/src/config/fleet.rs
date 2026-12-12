//! Fleet configuration: a TOML list of devices plus shared defaults.

use std::collections::HashSet;
use std::path::Path;

use serde::Deserialize;

use crate::error::{Error, Result};

const UDID_LEN: usize = 40;
const CONCURRENCY_RANGE: std::ops::RangeInclusive<u8> = 1..=8;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Defaults {
    pub app: Option<String>,
    pub concurrency: Option<u8>,
    pub retry_failed: Option<u32>,
    pub reboot: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceEntry {
    pub udid: String,
    pub app: Option<String>,
    pub reboot: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FleetConfig {
    #[serde(default)]
    pub defaults: Defaults,
    #[serde(default)]
    pub devices: Vec<DeviceEntry>,
}

/// Read, parse and validate a fleet TOML file.
///
/// # Errors
/// Returns `Error::ConfigParse` on I/O failure, malformed TOML, unknown
/// fields, or any failed validation.
pub fn parse(path: &Path) -> Result<FleetConfig> {
    let fail = |reason: String| Error::ConfigParse {
        path: path.to_path_buf(),
        reason,
    };
    let text = std::fs::read_to_string(path).map_err(|e| fail(e.to_string()))?;
    let cfg: FleetConfig = toml::from_str(&text).map_err(|e| fail(e.to_string()))?;
    validate(&cfg).map_err(fail)?;
    Ok(cfg)
}

fn validate(cfg: &FleetConfig) -> std::result::Result<(), String> {
    if cfg.devices.is_empty() {
        return Err("empty `[[devices]]` — at least one entry required".into());
    }
    let mut seen = HashSet::new();
    for d in &cfg.devices {
        if !is_valid_udid(&d.udid) {
            return Err(format!("invalid UDID shape: {}", d.udid));
        }
        if !seen.insert(d.udid.as_str()) {
            return Err(format!("duplicate device UDID: {}", d.udid));
        }
    }
    if let Some(n) = cfg.defaults.concurrency {
        if !CONCURRENCY_RANGE.contains(&n) {
            return Err(format!("concurrency must be in 1..=8, got {n}"));
        }
    }
    Ok(())
}

fn is_valid_udid(s: &str) -> bool {
    s.len() == UDID_LEN && s.bytes().all(|b| b.is_ascii_hexdigit())
}
