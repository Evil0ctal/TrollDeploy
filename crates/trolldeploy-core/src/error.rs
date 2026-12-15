//! Core error type shared by every `TrollDeploy` module.

/// Errors produced by `trolldeploy-core`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("transport failure: {0}")]
    Transport(String),
    #[error("lockdown failure: {0}")]
    Lockdown(String),
    #[error("{os} {version} ({build}) is not supported")]
    Unsupported {
        os: String,
        version: String,
        build: String,
    },
    #[error("device {udid} is not paired")]
    Unpaired { udid: String },
    #[error("app not found: {name}; available: [{}]", join_list(.available))]
    AppNotFound {
        name: String,
        available: Vec<String>,
    },
    #[error("app is blocked from use as an install vector: {name}")]
    BlockedApp { name: String },
    #[error(
        "no suitable target app found; tried [{}]; available: [{}]",
        join_list(.tried),
        join_list(.available)
    )]
    NoSuitableApp {
        tried: Vec<String>,
        available: Vec<String>,
    },
    #[error("config error in {}: {reason}", .path.display())]
    ConfigParse {
        path: std::path::PathBuf,
        reason: String,
    },
    #[error("watch cancelled by SIGINT")]
    WatchCancelled,
    #[error("app is not removable: {name}")]
    AppNotRemovable { name: String },
    #[error("system app list not available yet — the device may still be in Setup Assistant")]
    AppListUnavailable,
    #[error("Find My must be disabled before restore")]
    FindMyEnabled,
    #[error(
        "sparse restore completed but {bundle_name} still holds the stock app; the helper did not land"
    )]
    RestoreNotApplied { bundle_name: String },
    #[error("helper SHA-256 mismatch: expected {expected_sha256}, got {got_sha256}")]
    HelperMismatch {
        expected_sha256: String,
        got_sha256: String,
    },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("HTTP error: {0}")]
    Http(String),
    #[error("plist error: {0}")]
    Plist(String),
}

impl Error {
    /// One-line, user-actionable hint for errors the user can fix.
    #[must_use]
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            Error::Unpaired { .. } => Some(
                "Open Finder/iTunes with the device plugged in and tap 'Trust This Computer' on the device.",
            ),
            Error::Unsupported { .. } => Some(
                "This iOS build is outside the TrollStore helper's supported window; see the README for the current list.",
            ),
            Error::FindMyEnabled => Some(
                "Settings → [Your Name] → Find My → Find My iPhone → Off. Then unplug and replug the device.",
            ),
            Error::RestoreNotApplied { .. } => Some(
                "The restore reported success but the target app is still stock. Re-run with --reinstall; if it keeps failing, reboot the device and retry, or pick a different install vector with --app.",
            ),
            Error::AppNotFound { .. } => Some(
                "Pass --app with an app from the available list, or let the default fallback chain pick one.",
            ),
            Error::NoSuitableApp { .. } => Some(
                "No removable system app available. Reinstall Tips, GarageBand, iMovie, or similar from the App Store.",
            ),
            Error::AppNotRemovable { .. } => Some(
                "Only apps under /private/var/containers/Bundle/Application can be used as install vectors.",
            ),
            Error::AppListUnavailable => Some(
                "The device hasn't reported any apps yet. If it's still in Setup Assistant, finish setup (or reach the Home screen) and retry.",
            ),
            Error::BlockedApp { .. } => Some(
                "This app is reserved and cannot be used as an install vector. Pick a non-system app like Tips or GarageBand.",
            ),
            Error::HelperMismatch { .. } => Some(
                "The helper binary on disk doesn't match the pinned SHA-256. Pass --helper-unverified only if you know why.",
            ),
            Error::ConfigParse { .. } => Some("Open your devices.toml and fix the reported field."),
            _ => None,
        }
    }

    /// Display text followed by an indented `hint:` line when one exists.
    #[must_use]
    pub fn with_hint(&self) -> String {
        match self.hint() {
            Some(h) => format!("{self}\n  hint: {h}"),
            None => self.to_string(),
        }
    }
}

fn join_list(items: &[String]) -> String {
    items.join(", ")
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Error::Http(e.to_string())
    }
}

impl From<plist::Error> for Error {
    fn from(e: plist::Error) -> Self {
        Error::Plist(e.to_string())
    }
}

/// Crate-wide result alias.
pub type Result<T> = core::result::Result<T, Error>;
