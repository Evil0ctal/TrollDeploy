// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! `trolldeploy doctor`: diagnose the host environment and attached devices.

use std::io::IsTerminal;
use std::time::Duration;

use serde::Serialize;
use sha2::{Digest, Sha256};
use trolldeploy_core::helper::pinned::{PINNED_SHA256_HEX, PINNED_URL};
use trolldeploy_core::transport::lockdown::{self, PairState};
use trolldeploy_core::transport::usbmux::{self, DeviceInfo};

const MIN_FREE_BYTES: u64 = 100 * 1024 * 1024;
const ANSI_BOLD: &str = "\x1b[1m";
const ANSI_RESET: &str = "\x1b[0m";
const HEAD_TIMEOUT: Duration = Duration::from_secs(5);

/// Outcome of one check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Pass,
    Fail,
    Skip,
}

impl CheckStatus {
    fn ansi(self) -> &'static str {
        match self {
            Self::Pass => "\x1b[32m",
            Self::Fail => "\x1b[31m",
            Self::Skip => "\x1b[33m",
        }
    }

    fn label(self) -> &'static str {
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

fn rec(name: &str, status: CheckStatus, hint: Option<String>) -> CheckRecord {
    CheckRecord {
        name: name.to_owned(),
        status,
        hint,
    }
}

/// Run `trolldeploy doctor`; returns the process exit code.
pub async fn run(json: bool) -> i32 {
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

    let checks = vec![
        usbmuxd,
        check_release_url().await,
        check_helper_cache(),
        check_platform_driver(),
        check_devices(devices).await,
        check_disk_space(),
    ];

    if json {
        println!("{}", serde_json::json!({ "checks": checks }));
    } else {
        print_table(&checks, std::io::stdout().is_terminal());
    }
    i32::from(checks.iter().any(|c| c.status == CheckStatus::Fail))
}

fn print_table(checks: &[CheckRecord], color: bool) {
    let width = checks
        .iter()
        .map(|c| c.name.len())
        .max()
        .unwrap_or(5)
        .max(5);
    println!("{}", header_line(width, color));
    for c in checks {
        println!("{}", row_line(c, width, color));
    }
}

fn header_line(width: usize, color: bool) -> String {
    let line = format!("{:<width$}  {:<6}  HINT", "CHECK", "STATUS");
    if color {
        format!("{ANSI_BOLD}{line}{ANSI_RESET}")
    } else {
        line
    }
}

fn row_line(c: &CheckRecord, width: usize, color: bool) -> String {
    // Pad before colorizing so escape codes do not break column alignment.
    let status = format!("{:<6}", c.status.label());
    let status = if color {
        format!("{}{status}{ANSI_RESET}", c.status.ansi())
    } else {
        status
    };
    format!(
        "{:<width$}  {status}  {}",
        c.name,
        c.hint.as_deref().unwrap_or("")
    )
}

async fn check_release_url() -> CheckRecord {
    const NAME: &str = "helper release URL";
    let hint = Some("check network / proxy settings".to_owned());
    let client = match reqwest::Client::builder().timeout(HEAD_TIMEOUT).build() {
        Ok(c) => c,
        Err(e) => return rec(NAME, CheckStatus::Fail, Some(format!("http client: {e}"))),
    };
    match client.head(PINNED_URL).send().await {
        Ok(r) if r.status().is_success() => rec(NAME, CheckStatus::Pass, None),
        Ok(r) => rec(
            NAME,
            CheckStatus::Fail,
            Some(format!(
                "HTTP {}; check network / proxy settings",
                r.status()
            )),
        ),
        Err(_) => rec(NAME, CheckStatus::Fail, hint),
    }
}

fn check_helper_cache() -> CheckRecord {
    const NAME: &str = "helper cache";
    let path = trolldeploy_core::helper::cache_path();
    match std::fs::read(&path) {
        Ok(bytes) => {
            let got = hex::encode(Sha256::digest(&bytes));
            if got == PINNED_SHA256_HEX {
                rec(NAME, CheckStatus::Pass, None)
            } else {
                rec(
                    NAME,
                    CheckStatus::Fail,
                    Some(format!("expected {PINNED_SHA256_HEX}, got {got}")),
                )
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => rec(
            NAME,
            CheckStatus::Skip,
            Some("will download on first install".to_owned()),
        ),
        Err(e) => rec(
            NAME,
            CheckStatus::Fail,
            Some(format!("{}: {e}", path.display())),
        ),
    }
}

#[cfg(windows)]
fn check_platform_driver() -> CheckRecord {
    use winreg::{enums::HKEY_LOCAL_MACHINE, RegKey};
    let path = r"SYSTEM\CurrentControlSet\Services\Apple Mobile Device Service";
    if RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path).is_ok() {
        rec("platform driver", CheckStatus::Pass, None)
    } else {
        rec(
            "platform driver",
            CheckStatus::Fail,
            Some("install iTunes or Apple Mobile Device Support".to_owned()),
        )
    }
}

#[cfg(not(windows))]
fn check_platform_driver() -> CheckRecord {
    rec(
        "platform driver",
        CheckStatus::Skip,
        Some("N/A on this OS".to_owned()),
    )
}

async fn check_devices(devices: &[DeviceInfo]) -> CheckRecord {
    const NAME: &str = "devices";
    if devices.is_empty() {
        return rec(
            NAME,
            CheckStatus::Skip,
            Some("no devices attached".to_owned()),
        );
    }
    let mut ok = true;
    let mut lines = Vec::new();
    for d in devices {
        let (pass, line) = check_one_device(&d.udid).await;
        ok &= pass;
        lines.push(format!("{}: {line}", d.udid));
    }
    let status = if ok {
        CheckStatus::Pass
    } else {
        CheckStatus::Fail
    };
    rec(NAME, status, Some(lines.join("; ")))
}

async fn check_one_device(udid: &str) -> (bool, String) {
    let handle = match usbmux::connect(udid).await {
        Ok(h) => h,
        Err(e) => return (false, format!("fail: connect: {e}")),
    };
    match lockdown::pair_state(&handle).await {
        Ok(PairState::Paired) => {}
        Ok(PairState::Unpaired) => {
            return (
                false,
                "fail: not paired; tap Trust on the device".to_owned(),
            )
        }
        Err(e) => return (false, format!("fail: pair state: {e}")),
    }
    match lockdown::device_values(&handle).await {
        Ok(v) => match lockdown::is_supported(&v) {
            Ok(()) => match lockdown::find_my_enabled(&handle).await {
                Ok(Some(false)) => (
                    true,
                    format!("pass: iOS {}; Find My off", v.product_version),
                ),
                Ok(Some(true)) => (
                    false,
                    format!(
                        "fail: iOS {}; Find My ON, disable it before install",
                        v.product_version
                    ),
                ),
                Ok(None) | Err(_) => (
                    true,
                    format!(
                        "pass: iOS {}; Find My status unknown, check manually",
                        v.product_version
                    ),
                ),
            },
            Err(e) => (false, format!("fail: {}", e.with_hint())),
        },
        Err(e) => (false, format!("fail: device values: {e}")),
    }
}

fn check_disk_space() -> CheckRecord {
    const NAME: &str = "disk space";
    let tmp = std::env::temp_dir();
    match fs2::available_space(&tmp) {
        Ok(n) if n >= MIN_FREE_BYTES => rec(NAME, CheckStatus::Pass, None),
        Ok(_) => rec(
            NAME,
            CheckStatus::Fail,
            Some(format!(
                "clean up {} (need at least 100 MiB)",
                tmp.display()
            )),
        ),
        Err(e) => rec(
            NAME,
            CheckStatus::Fail,
            Some(format!("{}: {e}", tmp.display())),
        ),
    }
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
    fn color_only_when_requested() {
        let c = rec("x", CheckStatus::Pass, None);
        assert!(row_line(&c, 5, true).contains("\x1b[32mpass  \x1b[0m"));
        assert!(!row_line(&c, 5, false).contains('\x1b'));
        assert!(!header_line(5, false).contains('\x1b'));
    }

    #[tokio::test]
    async fn no_devices_is_skip() {
        assert_eq!(check_devices(&[]).await.status, CheckStatus::Skip);
    }
}
