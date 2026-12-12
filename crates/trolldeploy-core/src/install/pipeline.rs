// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Per-device install pipeline (one attempt, no retry).
//!
//! `install_one` runs the full sequence used by the CLI and the GUI:
//!
//! 1. Open a usbmux session.
//! 2. Probe the pairing state via lockdownd.
//! 3. Read device identity values and check the iOS support window.
//! 4. Check Find My status (best-effort; unknown values are allowed through).
//! 5. Enumerate system apps and pick the install vector.
//! 6. Pre-flight probe for an already-installed helper.
//! 7. Resolve the pinned helper bytes (download + verify as needed).
//! 8. Send the sparse `MobileBackup2` restore.
//! 9. Optionally reboot the device via `diagnostics_relay`.
//!
//! Progress is reported through a caller-supplied closure. The closure
//! receives semantic [`InstallEvent`] values; it is up to the caller to
//! map them onto NDJSON events, a GUI log, a progress bar, etc.
//!
//! Retries and batch counters are outside the scope of this function;
//! callers wrap it as needed (see `trolldeploy-cli` for the retry curve
//! and `trolldeploy-gui` for interactive single-device use).

use std::path::PathBuf;

use crate::backup::bundle::Backup;
use crate::error::{Error, Result};
use crate::helper;
use crate::helper::probe;
use crate::transport::installation_proxy::{self, AppSource};
use crate::transport::lockdown::PairState;
use crate::transport::usbmux::DeviceHandle;
use crate::transport::{backup2, diagnostics, lockdown, usbmux};

/// Options for a single install attempt.
#[derive(Debug, Clone)]
pub struct InstallOptions {
    /// How to pick the install vector app.
    pub app: AppSource,
    /// Reboot after a successful restore.
    pub reboot: bool,
    /// Proceed even when the helper is already detected on the device.
    pub reinstall: bool,
    /// Explicit helper binary path; `None` means "use the pinned download".
    pub helper: Option<PathBuf>,
    /// Skip SHA-256 verification; honored only when `helper` is `Some`.
    pub helper_unverified: bool,
}

/// Semantic progress events emitted by [`install_one`].
///
/// Presentation (log lines, NDJSON, UI badges, …) is the caller's concern.
#[derive(Debug, Clone)]
pub enum InstallEvent {
    /// Pairing state observed at the start of the run.
    PairCheck { paired: bool },
    /// Install vector resolved to `bundle_name` via the given mechanism.
    ///
    /// `via` is `"explicit"` for a user-named app and `"default"` for a
    /// fallback-chain pick.
    AppResolved {
        bundle_name: String,
        via: &'static str,
    },
    /// Pre-flight probe result.
    ProbeResult { already_installed: bool },
    /// Pre-flight probe failed; pipeline proceeds (fail-open).
    ProbeFailed { message: String },
    /// Helper already present and `reinstall == false`; no restore is sent.
    SkippedAlreadyInstalled { bundle_name: String },
    /// Device outside the supported build window; no restore is sent.
    Unsupported { message: String },
    /// About to send the sparse restore.
    RestoreStart,
    /// Restore confirmed by the device.
    RestoreComplete,
    /// About to request a reboot via `diagnostics_relay`.
    Rebooting,
}

/// Terminal outcome of one pipeline attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipelineOutcome {
    /// Restore (and optional reboot) completed.
    Installed,
    /// Helper already present; restore skipped.
    Skipped,
    /// Device outside the supported build window.
    Unsupported,
}

/// Run one install attempt against `udid`, emitting progress via `on_event`.
///
/// The callback is invoked synchronously between awaits. It must not block
/// for long; keep heavy work out of it (e.g. push onto a channel).
///
/// # Errors
/// Propagates any transport, lockdown, helper or restore error from the
/// underlying modules.
pub async fn install_one<F>(
    udid: &str,
    opts: &InstallOptions,
    on_event: &F,
) -> Result<PipelineOutcome>
where
    F: Fn(InstallEvent) + Send + Sync + ?Sized,
{
    let handle: DeviceHandle = usbmux::connect(udid).await?;

    match lockdown::pair_state(&handle).await? {
        PairState::Paired => on_event(InstallEvent::PairCheck { paired: true }),
        PairState::Unpaired => {
            on_event(InstallEvent::PairCheck { paired: false });
            return Err(Error::Unpaired {
                udid: udid.to_string(),
            });
        }
    }

    let values = lockdown::device_values(&handle).await?;
    if let Err(e) = lockdown::is_supported(&values) {
        on_event(InstallEvent::Unsupported {
            message: e.to_string(),
        });
        return Ok(PipelineOutcome::Unsupported);
    }

    match lockdown::find_my_enabled(&handle).await {
        Ok(Some(true)) => return Err(Error::FindMyEnabled),
        Ok(Some(false)) => {}
        Ok(None) | Err(_) => {
            tracing::warn!(udid, "Find My status unknown; proceeding");
        }
    }

    let apps = installation_proxy::list_system_apps(&handle).await?;
    let app = installation_proxy::resolve_target(&apps, opts.app.clone())?;
    let via = match opts.app {
        AppSource::Explicit(_) => "explicit",
        AppSource::DefaultWithFallback => "default",
    };
    on_event(InstallEvent::AppResolved {
        bundle_name: app.bundle_name.clone(),
        via,
    });

    match probe::probe_installed(&handle, app).await {
        Ok(true) if !opts.reinstall => {
            on_event(InstallEvent::ProbeResult {
                already_installed: true,
            });
            on_event(InstallEvent::SkippedAlreadyInstalled {
                bundle_name: app.bundle_name.clone(),
            });
            return Ok(PipelineOutcome::Skipped);
        }
        Ok(true) => on_event(InstallEvent::ProbeResult {
            already_installed: true,
        }),
        Ok(false) => on_event(InstallEvent::ProbeResult {
            already_installed: false,
        }),
        Err(e) => on_event(InstallEvent::ProbeFailed {
            message: e.to_string(),
        }),
    }

    let helper = helper::resolve(opts.helper.as_deref(), opts.helper_unverified).await?;

    let backup = Backup::trollstore_helper(&helper.0, &app.bundle_name, &app.container_uuid);
    on_event(InstallEvent::RestoreStart);
    backup2::restore_sparse(&handle, &backup).await?;
    on_event(InstallEvent::RestoreComplete);

    if opts.reboot {
        on_event(InstallEvent::Rebooting);
        diagnostics::restart(&handle).await?;
    }

    Ok(PipelineOutcome::Installed)
}
