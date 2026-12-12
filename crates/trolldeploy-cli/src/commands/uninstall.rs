// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! `trolldeploy uninstall`: guide the user through removing the `TrollStore`
//! helper from one or more devices.
//!
//! # Why this is a guided flow, not a backup-restore flow
//!
//! `install` works by sending a sparse `MobileBackup2` restore whose MBDB
//! records are strictly additive — every record either creates a file or
//! overwrites one in place. The MBDB wire format
//! (`trolldeploy_core::backup::mbdb`) has no delete primitive: there is no
//! tombstone record, no "remove" flag, nothing that instructs the restore
//! to unlink a path. Upstream `TrollRestore` documents the same limitation
//! and its own README states that the only way back to the original app is
//! to delete it and re-install it from the App Store. Consequently this
//! subcommand cannot reverse the restore on-device; it can only:
//!
//! 1. Detect whether the helper is currently present (via the same sentinel
//!    bundle-id check `install` uses to skip an already-installed target).
//! 2. Print the manual steps the user must perform on the device (delete
//!    the app that was used as the install vector from the Home Screen or
//!    Settings, then re-install the stock app from the App Store).
//! 3. Re-probe to report whether the helper is still present.
//!
//! # Known limitation: the orphaned helper sibling bundle
//!
//! The install bundle also drops a `MBHelperApp.app` sibling bundle as a
//! side effect of the hard-link-break trick used to write the helper.
//! There is no MBDB delete primitive to remove it, and removing it would
//! require on-device filesystem access (Filza, SSH, or the helper itself),
//! which is a chicken-and-egg problem once the helper is being uninstalled.
//! This subcommand reports it as a non-fatal, manual-cleanup caveat; it
//! never attempts to remove it.

use tokio::task::JoinSet;
use trolldeploy_core::config::fleet;
use trolldeploy_core::error::{Error, Result};
use trolldeploy_core::helper::probe::HELPER_SENTINEL_BUNDLE_IDS;
use trolldeploy_core::telemetry::events::{classify_error, Emitter, Event, UninstallSummaryCounts};
use trolldeploy_core::transport::installation_proxy::{self, SystemApp};
use trolldeploy_core::transport::lockdown::PairState;
use trolldeploy_core::transport::usbmux::{ConnectionType, DeviceHandle};
use trolldeploy_core::transport::{lockdown, usbmux};

use crate::cli::UninstallArgs;

/// Exit code: config / fatal error (per Design §5.4).
const EXIT_CONFIG_FATAL: i32 = 2;
/// Exit code: every requested device was unsupported.
const EXIT_ALL_UNSUPPORTED: i32 = 3;
/// Exit code: at least one device still shows the helper, or failed.
const EXIT_PARTIAL_FAILURE: i32 = 1;
/// Exit code: every requested device is confirmed free of the helper.
const EXIT_SUCCESS: i32 = 0;

/// Valid range for `--concurrency`.
const CONCURRENCY_MIN: u8 = 1;
const CONCURRENCY_MAX: u8 = 8;
/// Compile-time default used when `--concurrency` isn't supplied.
const CONCURRENCY_DEFAULT: u8 = 4;

/// Outcome of checking a single device.
#[derive(Debug, Clone, Copy)]
enum DeviceOutcome {
    /// The helper sentinel wasn't found; nothing to do.
    Absent,
    /// The helper is present; guidance was printed. Still present at
    /// return time since removal requires a manual, on-device App Store
    /// step this process cannot trigger or await.
    StillPresent,
    /// Device is outside the supported iOS build window.
    Unsupported,
}

/// Run `trolldeploy uninstall`. Returns the process exit code.
pub async fn run(args: &UninstallArgs, json: bool) -> i32 {
    if let Some(n) = args.concurrency {
        if !(CONCURRENCY_MIN..=CONCURRENCY_MAX).contains(&n) {
            eprintln!("error: --concurrency must be in 1..=8, got {n}");
            return EXIT_CONFIG_FATAL;
        }
    }

    let udids = match resolve_udids(args).await {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return EXIT_CONFIG_FATAL;
        }
    };
    if udids.is_empty() {
        eprintln!("error: no devices selected for uninstall");
        return EXIT_CONFIG_FATAL;
    }

    let concurrency = args.concurrency.unwrap_or(CONCURRENCY_DEFAULT);
    run_batch(udids, concurrency, json).await
}

/// Resolve the device UDIDs from exactly one of `--udid`, `--all`, `--config`
/// (clap's `ArgGroup` guarantees exactly one is set).
async fn resolve_udids(args: &UninstallArgs) -> Result<Vec<String>> {
    if !args.udid.is_empty() {
        return Ok(args.udid.clone());
    }
    if args.all {
        let devices = usbmux::list().await?;
        let mut udids = Vec::with_capacity(devices.len());
        for d in devices {
            match d.connection_type {
                ConnectionType::Usb => udids.push(d.udid),
                ConnectionType::Wifi => {
                    eprintln!("warning: skipping Wi-Fi device {}", d.udid);
                }
            }
        }
        return Ok(udids);
    }
    let path: &std::path::Path = args
        .config
        .as_deref()
        .expect("clap ArgGroup guarantees one of --udid/--all/--config is set");
    let cfg = fleet::parse(path)?;
    Ok(cfg.devices.into_iter().map(|d| d.udid).collect())
}

/// Drive the plan through a bounded pool of concurrent per-device checks.
async fn run_batch(udids: Vec<String>, concurrency: u8, json: bool) -> i32 {
    let total = udids.len();
    let emitter = if json {
        Emitter::stdout_json()
    } else {
        Emitter::disabled()
    };
    let mut set: JoinSet<(String, Result<DeviceOutcome>)> = JoinSet::new();
    let mut queue: std::collections::VecDeque<String> = udids.into();

    let mut absent = 0usize;
    let mut still_present = 0usize;
    let mut failed = 0usize;
    let mut unsupported = 0usize;

    let concurrency_usize = usize::from(concurrency);
    while !queue.is_empty() || !set.is_empty() {
        while !queue.is_empty() && set.len() < concurrency_usize {
            let Some(udid) = queue.pop_front() else {
                break;
            };
            spawn_one(&mut set, udid);
        }
        let Some(joined) = set.join_next().await else {
            break;
        };
        match joined {
            Ok((udid, Ok(DeviceOutcome::Absent))) => {
                absent += 1;
                emitter.emit(&udid, Event::UninstallCheck { outcome: "clean" });
                if !json {
                    println!("ABSENT {udid}: no helper detected on this device");
                }
            }
            Ok((udid, Ok(DeviceOutcome::StillPresent))) => {
                still_present += 1;
                emitter.emit(
                    &udid,
                    Event::UninstallCheck {
                        outcome: "needs_appstore_redownload",
                    },
                );
                if !json {
                    println!("MANUAL-STEP-REQUIRED {udid}");
                }
            }
            Ok((udid, Ok(DeviceOutcome::Unsupported))) => {
                unsupported += 1;
                emitter.emit(
                    &udid,
                    Event::UninstallCheck {
                        outcome: "unsupported",
                    },
                );
            }
            Ok((udid, Err(e))) => {
                failed += 1;
                emitter.emit(
                    &udid,
                    Event::Failed {
                        error: &e.to_string(),
                        classified: classify_error(&e),
                    },
                );
                if !json {
                    eprintln!("error: {udid}: {}", e.with_hint());
                }
            }
            Err(e) => {
                failed += 1;
                eprintln!("error: uninstall task panicked or was cancelled: {e}");
            }
        }
    }

    if total > 1 && !json {
        eprintln!(
            "summary: {absent} absent, {still_present} need-manual-step, {failed} failed, \
             {unsupported} unsupported"
        );
    }

    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    emitter.uninstall_summary(UninstallSummaryCounts {
        total: count(total),
        clean: count(absent),
        needs_appstore_redownload: count(still_present),
        failed: count(failed),
        unsupported: count(unsupported),
    });

    classify_exit(absent, still_present, failed, unsupported, total)
}

fn spawn_one(set: &mut JoinSet<(String, Result<DeviceOutcome>)>, udid: String) {
    set.spawn(async move {
        let outcome = check_one(&udid).await;
        (udid, outcome)
    });
}

/// Translate final counters into a process exit code.
fn classify_exit(
    absent: usize,
    still_present: usize,
    failed: usize,
    unsupported: usize,
    total: usize,
) -> i32 {
    if total == 0 {
        return EXIT_CONFIG_FATAL;
    }
    if unsupported == total {
        return EXIT_ALL_UNSUPPORTED;
    }
    if failed == 0 && still_present == 0 && absent + unsupported == total {
        return EXIT_SUCCESS;
    }
    EXIT_PARTIAL_FAILURE
}

/// Check a single device for the helper sentinel and print guidance when
/// found. No filesystem mutation is attempted (see module docs).
async fn check_one(udid: &str) -> Result<DeviceOutcome> {
    let handle: DeviceHandle = usbmux::connect(udid).await?;

    match lockdown::pair_state(&handle).await? {
        PairState::Paired => {}
        PairState::Unpaired => {
            return Err(Error::Unpaired {
                udid: udid.to_string(),
            });
        }
    }

    let values = lockdown::device_values(&handle).await?;
    if lockdown::is_supported(&values).is_err() {
        return Ok(DeviceOutcome::Unsupported);
    }

    let apps = installation_proxy::list_system_apps(&handle).await?;
    if !helper_sentinel_present(&apps) {
        return Ok(DeviceOutcome::Absent);
    }

    print_guidance(udid);
    Ok(DeviceOutcome::StillPresent)
}

/// True when any app on the device carries one of the helper sentinel
/// bundle ids — the same check `helper::probe` uses to skip a re-install.
fn helper_sentinel_present(apps: &[SystemApp]) -> bool {
    apps.iter().any(|a| {
        a.bundle_identifier
            .as_deref()
            .is_some_and(|id| HELPER_SENTINEL_BUNDLE_IDS.contains(&id))
    })
}

/// Print the manual steps required to restore the device to its pre-helper
/// state. Written to stderr (operator diagnostics, not data) so stdout stays
/// reserved for `--json` NDJSON events.
fn print_guidance(udid: &str) {
    eprintln!(
        "{udid}: TrollStore helper detected.\n\
         This tool cannot remove the TrollStore helper automatically: the backup\n\
         restore mechanism used to install it has no delete primitive, so it can\n\
         only overwrite files, never remove them.\n\
         To restore the device to its original state:\n\
         \u{20}  1. Delete the app that was used as the install vector (e.g. Tips) from\n\
         \u{20}     the Home Screen or Settings > General > iPhone Storage.\n\
         \u{20}  2. Re-install that app from the App Store.\n\
         \u{20}  3. Re-run `trolldeploy uninstall` to confirm the helper is gone.\n\
         Note: a sibling helper bundle (MBHelperApp) may remain on disk after this.\n\
         It cannot be removed through a backup restore either; it is inert once the\n\
         app above is reinstalled, and would require filesystem access (e.g. Filza)\n\
         to delete manually."
    );
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn system_app(bundle_identifier: Option<&str>) -> SystemApp {
        SystemApp {
            bundle_name: "Tips.app".into(),
            path: PathBuf::from("/private/var/containers/Bundle/Application/X/Tips.app"),
            container_uuid: "X".into(),
            bundle_identifier: bundle_identifier.map(str::to_owned),
        }
    }

    #[test]
    fn helper_sentinel_present_true_when_matched() {
        let apps = vec![system_app(Some("com.apple.MBHelperApp"))];
        assert!(helper_sentinel_present(&apps));
    }

    #[test]
    fn helper_sentinel_present_false_when_absent() {
        let apps = vec![system_app(Some("com.apple.tips"))];
        assert!(!helper_sentinel_present(&apps));
    }

    #[test]
    fn helper_sentinel_present_false_on_empty() {
        assert!(!helper_sentinel_present(&[]));
    }

    #[test]
    fn classify_exit_all_absent_is_zero() {
        assert_eq!(classify_exit(3, 0, 0, 0, 3), EXIT_SUCCESS);
    }

    #[test]
    fn classify_exit_absent_and_unsupported_is_zero() {
        assert_eq!(classify_exit(2, 0, 0, 1, 3), EXIT_SUCCESS);
    }

    #[test]
    fn classify_exit_all_unsupported_is_three() {
        assert_eq!(classify_exit(0, 0, 0, 3, 3), EXIT_ALL_UNSUPPORTED);
    }

    #[test]
    fn classify_exit_still_present_is_partial() {
        assert_eq!(classify_exit(1, 1, 0, 0, 2), EXIT_PARTIAL_FAILURE);
    }

    #[test]
    fn classify_exit_any_failure_is_partial() {
        assert_eq!(classify_exit(1, 0, 1, 0, 2), EXIT_PARTIAL_FAILURE);
    }

    #[test]
    fn classify_exit_empty_is_config_fatal() {
        assert_eq!(classify_exit(0, 0, 0, 0, 0), EXIT_CONFIG_FATAL);
    }
}
