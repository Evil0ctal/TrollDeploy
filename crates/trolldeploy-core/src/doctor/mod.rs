// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Environment and device diagnostics shared by the CLI and GUI.

mod checks;

pub use checks::{check_ios_version, check_ios_version_str};

use serde::Serialize;

use crate::transport::usbmux::{self, DeviceInfo};

/// Outcome of one check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Pass,
    Fail,
    Skip,
}

impl CheckStatus {
    /// Lowercase label (`pass`, `fail`, `skip`).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Skip => "skip",
        }
    }
}

/// One row of the doctor report.
#[derive(Debug, Clone, Serialize)]
pub struct CheckRecord {
    pub name: String,
    pub status: CheckStatus,
    pub hint: Option<String>,
}

/// Whether any record failed.
#[must_use]
pub fn has_failures(checks: &[CheckRecord]) -> bool {
    checks.iter().any(|c| c.status == CheckStatus::Fail)
}

pub(crate) fn rec(name: &str, status: CheckStatus, hint: Option<String>) -> CheckRecord {
    CheckRecord {
        name: name.to_owned(),
        status,
        hint,
    }
}

/// Run all checks in fixed order. Infallible: failures become `Fail` records.
pub async fn run_checks() -> Vec<CheckRecord> {
    let listing = usbmux::list().await;
    let usbmuxd = match &listing {
        Ok(d) => rec(
            "usbmuxd",
            CheckStatus::Pass,
            Some(format!("{} device(s)", d.len())),
        ),
        Err(e) => rec(
            "usbmuxd",
            CheckStatus::Fail,
            Some(format!("is usbmuxd daemon running? ({e})")),
        ),
    };
    let devices: &[DeviceInfo] = listing.as_deref().unwrap_or(&[]);

    vec![
        usbmuxd,
        checks::check_release_url().await,
        checks::check_helper_cache(),
        checks::check_platform_driver(),
        checks::check_devices(devices).await,
        checks::check_disk_space(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_serializes_snake_case() {
        let v = serde_json::to_value(CheckStatus::Skip).unwrap();
        assert_eq!(v, "skip");
    }

    #[test]
    fn labels() {
        assert_eq!(CheckStatus::Pass.label(), "pass");
        assert_eq!(CheckStatus::Fail.label(), "fail");
        assert_eq!(CheckStatus::Skip.label(), "skip");
    }

    #[test]
    fn failures_detected() {
        assert!(!has_failures(&[rec("a", CheckStatus::Skip, None)]));
        assert!(has_failures(&[rec("a", CheckStatus::Fail, None)]));
    }
}
