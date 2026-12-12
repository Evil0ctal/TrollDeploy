// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Async workers that bridge `trolldeploy-core` to the egui UI thread.
//!
//! All blocking work runs inside a Tokio runtime owned by `main`; the
//! workers push [`UiEvent`]s to a [`tokio::sync::mpsc::UnboundedSender`]
//! and nudge egui with `request_repaint()` so the UI wakes between
//! events.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use trolldeploy_core::doctor;
use trolldeploy_core::error::Error;
use trolldeploy_core::helper::probe::HELPER_SENTINEL_BUNDLE_IDS;
use trolldeploy_core::install::{self, InstallEvent, InstallOptions, PipelineOutcome};
use trolldeploy_core::transport::installation_proxy::{self, AppSource};
use trolldeploy_core::transport::lockdown::{self, PairState};
use trolldeploy_core::transport::usbmux;

use crate::state::{DeviceDetails, UiEvent};

/// Clonable wake-up handle: send an event, then repaint.
#[derive(Clone)]
pub struct Notifier {
    tx: UnboundedSender<UiEvent>,
    ctx: egui::Context,
}

impl Notifier {
    #[must_use]
    pub fn new(tx: UnboundedSender<UiEvent>, ctx: egui::Context) -> Self {
        Self { tx, ctx }
    }

    /// Fire-and-forget: drop the event if the UI receiver is gone (app closed).
    pub fn emit(&self, ev: UiEvent) {
        let _ = self.tx.send(ev);
        self.ctx.request_repaint();
    }
}

/// Spawn the recurring device-list poller. Returns the join handle so the
/// app can abort it on exit.
pub fn spawn_device_poller(
    handle: tokio::runtime::Handle,
    notifier: Notifier,
    interval: Duration,
) -> JoinHandle<()> {
    handle.spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        // Fire immediately, then every `interval`.
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            match usbmux::list().await {
                Ok(list) => notifier.emit(UiEvent::DevicesRefreshed(list)),
                Err(e) => tracing::debug!(error = %e, "usbmux poll failed"),
            }
        }
    })
}

/// Trigger one eager device refresh (ignores outcome).
pub fn trigger_refresh(handle: &tokio::runtime::Handle, notifier: Notifier) {
    handle.spawn(async move {
        match usbmux::list().await {
            Ok(list) => notifier.emit(UiEvent::DevicesRefreshed(list)),
            Err(e) => tracing::debug!(error = %e, "usbmux eager refresh failed"),
        }
    });
}

/// Fetch lockdownd values for one UDID and emit a `DeviceDetails` event.
pub fn spawn_detail_probe(
    handle: &tokio::runtime::Handle,
    notifier: Notifier,
    udid: String,
) -> JoinHandle<()> {
    handle.spawn(async move {
        let result = async {
            let h = usbmux::connect(&udid).await?;
            // Values are readable without a pairing session.
            let values = lockdown::device_values(&h).await?;
            let supported = lockdown::is_supported(&values).is_ok();
            Ok::<_, Error>(DeviceDetails {
                udid: udid.clone(),
                device_class: values.device_class,
                product_version: values.product_version,
                build_version: values.build_version,
                supported,
            })
        }
        .await;
        match result {
            Ok(details) => notifier.emit(UiEvent::DeviceDetails(details)),
            Err(e) => tracing::debug!(udid = %udid, error = %e, "detail probe failed"),
        }
    })
}

/// A simple job coordinator so only one install/uninstall runs at a time.
///
/// `tokio::sync::Mutex` is cheap and lets the UI short-circuit (via
/// `try_lock`) rather than queuing presses.
#[derive(Default)]
pub struct JobGate {
    lock: Mutex<()>,
}

impl JobGate {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

/// Spawn one install job on `handle`; emits progress to `notifier`.
pub fn spawn_install(
    handle: &tokio::runtime::Handle,
    notifier: Notifier,
    gate: Arc<JobGate>,
    udid: String,
    app: Option<String>,
    reinstall: bool,
    reboot: bool,
) -> JoinHandle<()> {
    handle.spawn(async move {
        let Ok(_permit) = gate.lock.try_lock() else {
            notifier.emit(UiEvent::JobFinished {
                udid: udid.clone(),
                result: Err("another job is already running".into()),
                elapsed: Duration::from_millis(0),
            });
            return;
        };
        let started = Instant::now();
        let opts = InstallOptions {
            app: app
                .filter(|s| !s.trim().is_empty())
                .map_or(AppSource::DefaultWithFallback, AppSource::Explicit),
            reboot,
            reinstall,
            helper: None,
            helper_unverified: false,
        };
        let log_notifier = notifier.clone();
        let on_event = move |ev: InstallEvent| {
            log_notifier.emit(UiEvent::Log(format_install_event(&ev)));
        };
        let outcome = install::install_one(&udid, &opts, &on_event).await;
        let elapsed = started.elapsed();
        let result = match outcome {
            Ok(PipelineOutcome::Installed) => Ok("Installed".to_string()),
            Ok(PipelineOutcome::Skipped) => Ok("Skipped (helper already present)".to_string()),
            Ok(PipelineOutcome::Unsupported) => {
                Ok("Unsupported iOS build (no install attempted)".to_string())
            }
            Err(e) => Err(e.to_string()),
        };
        notifier.emit(UiEvent::JobFinished {
            udid,
            result,
            elapsed,
        });
    })
}

/// Render one [`InstallEvent`] as a single log line for the GUI.
#[must_use]
pub fn format_install_event(ev: &InstallEvent) -> String {
    match ev {
        InstallEvent::PairCheck { paired: true } => "[pair] paired".to_string(),
        InstallEvent::PairCheck { paired: false } => {
            "[pair] UNPAIRED - trust this computer first".to_string()
        }
        InstallEvent::AppResolved { bundle_name, via } => {
            format!("[app] resolved via {via}: {bundle_name}")
        }
        InstallEvent::ProbeResult {
            already_installed: true,
        } => "[probe] helper already present".to_string(),
        InstallEvent::ProbeResult {
            already_installed: false,
        } => "[probe] helper not present".to_string(),
        InstallEvent::ProbeFailed { message } => format!("[probe] failed, proceeding: {message}"),
        InstallEvent::SkippedAlreadyInstalled { bundle_name } => {
            format!("[skip] helper already installed in {bundle_name}")
        }
        InstallEvent::Unsupported { message } => format!("[unsupported] {message}"),
        InstallEvent::RestoreStart => "[restore] sending sparse MobileBackup2".to_string(),
        InstallEvent::RestoreComplete => "[restore] device accepted restore".to_string(),
        InstallEvent::Rebooting => "[reboot] requested device restart".to_string(),
    }
}

/// Spawn an "uninstall check": matches the CLI's `uninstall` behaviour —
/// probe for the helper sentinel, print guidance, and emit a final result.
pub fn spawn_uninstall_check(
    handle: &tokio::runtime::Handle,
    notifier: Notifier,
    gate: Arc<JobGate>,
    udid: String,
) -> JoinHandle<()> {
    handle.spawn(async move {
        let Ok(_permit) = gate.lock.try_lock() else {
            notifier.emit(UiEvent::JobFinished {
                udid: udid.clone(),
                result: Err("another job is already running".into()),
                elapsed: Duration::from_millis(0),
            });
            return;
        };
        let started = Instant::now();
        let outcome = async {
            let h = usbmux::connect(&udid).await?;
            match lockdown::pair_state(&h).await? {
                PairState::Paired => {
                    notifier.emit(UiEvent::Log("[pair] paired".into()));
                }
                PairState::Unpaired => {
                    return Err(Error::Unpaired { udid: udid.clone() });
                }
            }
            let values = lockdown::device_values(&h).await?;
            if lockdown::is_supported(&values).is_err() {
                return Ok::<_, Error>(UninstallVerdict::Unsupported);
            }
            let apps = installation_proxy::list_system_apps(&h).await?;
            let present = apps.iter().any(|a| {
                a.bundle_identifier
                    .as_deref()
                    .is_some_and(|id| HELPER_SENTINEL_BUNDLE_IDS.contains(&id))
            });
            if present {
                notifier.emit(UiEvent::Log(
                    "[probe] helper sentinel detected on device".into(),
                ));
                notifier.emit(UiEvent::Log(
                    "TrollDeploy cannot remove the helper automatically.".into(),
                ));
                notifier.emit(UiEvent::Log(
                    "Manual steps: delete the install-vector app (e.g. Tips) on the device, \
                     then reinstall it from the App Store, then check again."
                        .into(),
                ));
                Ok(UninstallVerdict::StillPresent)
            } else {
                notifier.emit(UiEvent::Log("[probe] no helper sentinel found".into()));
                Ok(UninstallVerdict::Absent)
            }
        }
        .await;
        let elapsed = started.elapsed();
        let result = match outcome {
            Ok(UninstallVerdict::Absent) => Ok("Absent (no helper detected)".to_string()),
            Ok(UninstallVerdict::StillPresent) => {
                Ok("Still present - follow the manual steps above".to_string())
            }
            Ok(UninstallVerdict::Unsupported) => Ok("Unsupported iOS build".to_string()),
            Err(e) => Err(e.to_string()),
        };
        notifier.emit(UiEvent::JobFinished {
            udid,
            result,
            elapsed,
        });
    })
}

/// Run the full Doctor suite on the Tokio runtime and emit a single
/// [`UiEvent::DoctorResults`] when it completes. Emits
/// [`UiEvent::DoctorStarted`] synchronously so the UI can show a spinner.
pub fn spawn_doctor(handle: &tokio::runtime::Handle, notifier: Notifier) -> JoinHandle<()> {
    notifier.emit(UiEvent::DoctorStarted);
    handle.spawn(async move {
        let records = doctor::run_checks().await;
        notifier.emit(UiEvent::DoctorResults(records));
    })
}

#[derive(Debug, Clone, Copy)]
enum UninstallVerdict {
    Absent,
    StillPresent,
    Unsupported,
}
