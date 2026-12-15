// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Individual doctor checks.

use std::time::Duration;

use sha2::{Digest, Sha256};

use super::{rec, CheckRecord, CheckStatus};
use crate::helper::pinned::{PINNED_SHA256_HEX, PINNED_URL};
use crate::transport::lockdown::{self, PairState};
use crate::transport::usbmux::{self, DeviceInfo};

const MIN_FREE_BYTES: u64 = 100 * 1024 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(5);

const IOS_NAME: &str = "iOS version window";
const IOS_HINT: &str = "supported: iOS 15.2-16.6.x, 16.7 (20H18) and 17.0 (21A326/7/9, 21A331); iOS 17.0.1+ and 18+ are not supported";

/// Pure check on a bare version string (build unknown). Defers to the transport window logic.
#[must_use]
pub fn check_ios_version_str(version: &str) -> CheckRecord {
    if lockdown::version_may_be_supported(version) {
        rec(IOS_NAME, CheckStatus::Pass, Some(format!("iOS {version}")))
    } else {
        rec(
            IOS_NAME,
            CheckStatus::Fail,
            Some(format!("iOS {version} is outside the window; {IOS_HINT}")),
        )
    }
}

/// Exact check using the device's version and build (uses `is_supported`).
#[must_use]
pub fn check_ios_version(v: &lockdown::DeviceValues) -> CheckRecord {
    match lockdown::is_supported(v) {
        Ok(()) => rec(
            IOS_NAME,
            CheckStatus::Pass,
            Some(format!("iOS {} ({})", v.product_version, v.build_version)),
        ),
        Err(e) => rec(
            IOS_NAME,
            CheckStatus::Fail,
            Some(format!("{e}; {IOS_HINT}")),
        ),
    }
}

pub(super) async fn check_release_url() -> CheckRecord {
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

pub(super) fn check_helper_cache() -> CheckRecord {
    const NAME: &str = "helper cache";
    let path = crate::helper::cache_path();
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
pub(super) fn check_platform_driver() -> CheckRecord {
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
pub(super) fn check_platform_driver() -> CheckRecord {
    rec(
        "platform driver",
        CheckStatus::Skip,
        Some("N/A on this OS".to_owned()),
    )
}

pub(super) async fn check_devices(devices: &[DeviceInfo]) -> CheckRecord {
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

pub(super) fn check_disk_space() -> CheckRecord {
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

    #[tokio::test]
    async fn no_devices_is_skip() {
        assert_eq!(check_devices(&[]).await.status, CheckStatus::Skip);
    }
}
