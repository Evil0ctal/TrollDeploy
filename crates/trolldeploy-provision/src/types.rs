//! Shared provisioning types and helpers.

use std::path::PathBuf;

/// TrollDeploy config directory: `TROLLDEPLOY_CONFIG_DIR` if set, else `<config_dir>/trolldeploy`
/// (same directory the GUI uses).
pub fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("TROLLDEPLOY_CONFIG_DIR") {
        Some(p) => Some(PathBuf::from(p)),
        None => dirs::config_dir().map(|d| d.join("trolldeploy")),
    }
}
