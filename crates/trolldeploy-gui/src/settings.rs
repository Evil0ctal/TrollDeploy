// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Persisted GUI preferences.
//!
//! Stored at `<config_dir>/trolldeploy/gui.toml`. Keep the schema small on
//! purpose: anything that cannot be reloaded without reopening the app
//! does not belong here.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Minimum and maximum --concurrency the UI slider offers.
pub const CONCURRENCY_MIN: u8 = 1;
pub const CONCURRENCY_MAX: u8 = 8;
/// Default --concurrency used when the config file is missing or malformed.
pub const CONCURRENCY_DEFAULT: u8 = 4;

/// Operator preferences persisted between runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuiSettings {
    /// Preferred install vector app (empty = use the fallback chain).
    #[serde(default)]
    pub app: String,
    /// `--concurrency` for future batch flows; the single-device Install
    /// buttons ignore it today.
    #[serde(default = "default_concurrency")]
    pub concurrency: u8,
    /// Default to `--reinstall` on the Install button.
    #[serde(default)]
    pub reinstall_default: bool,
    /// Reboot the device after a successful restore.
    #[serde(default = "default_true")]
    pub reboot: bool,
}

fn default_concurrency() -> u8 {
    CONCURRENCY_DEFAULT
}

const fn default_true() -> bool {
    true
}

impl Default for GuiSettings {
    fn default() -> Self {
        Self {
            app: String::new(),
            concurrency: CONCURRENCY_DEFAULT,
            reinstall_default: false,
            reboot: true,
        }
    }
}

impl GuiSettings {
    /// Clamp the concurrency into the UI's allowed range.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.concurrency = self.concurrency.clamp(CONCURRENCY_MIN, CONCURRENCY_MAX);
        self
    }
}

/// Resolve the on-disk path for `gui.toml` (does not create anything).
#[must_use]
pub fn config_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("trolldeploy").join("gui.toml"))
}

/// Load settings from disk; return [`GuiSettings::default`] on any error.
///
/// Parse failures are logged at warn-level so a corrupted file does not
/// silently drop the operator's preferences.
#[must_use]
pub fn load() -> GuiSettings {
    let Some(path) = config_path() else {
        return GuiSettings::default();
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<GuiSettings>(&text) {
            Ok(s) => s.normalized(),
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "gui.toml parse failed; using defaults");
                GuiSettings::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => GuiSettings::default(),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "gui.toml read failed; using defaults");
            GuiSettings::default()
        }
    }
}

/// Persist settings to disk; log and swallow any error.
pub fn save(settings: &GuiSettings) {
    let Some(path) = config_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            tracing::warn!(path = %parent.display(), error = %e, "mkdir failed");
            return;
        }
    }
    let serialized = match toml::to_string_pretty(settings) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "gui.toml serialize failed");
            return;
        }
    };
    if let Err(e) = std::fs::write(&path, serialized) {
        tracing::warn!(path = %path.display(), error = %e, "gui.toml write failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_clamps_concurrency_low() {
        let s = GuiSettings {
            concurrency: 0,
            ..Default::default()
        }
        .normalized();
        assert_eq!(s.concurrency, CONCURRENCY_MIN);
    }

    #[test]
    fn normalized_clamps_concurrency_high() {
        let s = GuiSettings {
            concurrency: 99,
            ..Default::default()
        }
        .normalized();
        assert_eq!(s.concurrency, CONCURRENCY_MAX);
    }

    #[test]
    fn default_is_reboot_true_and_no_reinstall() {
        let s = GuiSettings::default();
        assert!(s.reboot);
        assert!(!s.reinstall_default);
        assert!(s.app.is_empty());
    }
}
