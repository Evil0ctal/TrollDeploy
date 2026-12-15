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
use tokio::sync::{Mutex, Semaphore};
use tokio::task::JoinHandle;

use trolldeploy_core::doctor;
use trolldeploy_core::error::Error;
use trolldeploy_core::helper::probe::{self, HELPER_SENTINEL_BUNDLE_IDS};
use trolldeploy_core::install::{self, InstallEvent, InstallOptions, PipelineOutcome};
use trolldeploy_core::transport::installation_proxy::{self, AppSource};
use trolldeploy_core::transport::lockdown::{self, PairState};
use trolldeploy_core::transport::usbmux;

use crate::state::{BatchKind, BatchResult, DeviceDetails, ProbeStatus, UiEvent};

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
        InstallEvent::ReinstallProceeding => {
            "[probe] skipped under reinstall; proceeding to restore".to_string()
        }
        InstallEvent::Unsupported { message } => format!("[unsupported] {message}"),
        InstallEvent::RestoreStart => "[restore] sending sparse MobileBackup2".to_string(),
        InstallEvent::RestoreComplete => "[restore] device accepted restore".to_string(),
        InstallEvent::Rebooting => "[reboot] requested device restart".to_string(),
        InstallEvent::RestoreVerified {
            bundle_name,
            confirmed: true,
        } => format!("[verify] helper confirmed in {bundle_name}"),
        InstallEvent::RestoreVerified {
            bundle_name,
            confirmed: false,
        } => format!("[verify] could not confirm helper in {bundle_name}; proceeding"),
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

/// Resolve the current `AppSource` from the settings string (empty = fallback).
#[must_use]
pub fn app_source_for(app: Option<&str>) -> AppSource {
    match app {
        Some(s) if !s.trim().is_empty() => AppSource::Explicit(s.to_string()),
        _ => AppSource::DefaultWithFallback,
    }
}

/// Probe helper presence for `udid` using `app` as the target vector. Emits
/// `ProbeStarted` immediately so the UI can flip the badge, then
/// `ProbeComplete` with the resolved status.
pub fn spawn_probe(
    handle: &tokio::runtime::Handle,
    notifier: Notifier,
    udid: String,
    app: AppSource,
) -> JoinHandle<()> {
    notifier.emit(UiEvent::ProbeStarted { udid: udid.clone() });
    handle.spawn(async move {
        let status = probe_helper(&udid, app).await;
        notifier.emit(UiEvent::ProbeComplete { udid, status });
    })
}

async fn probe_helper(udid: &str, app: AppSource) -> ProbeStatus {
    match probe_helper_inner(udid, app).await {
        Ok(true) => ProbeStatus::Installed,
        Ok(false) => ProbeStatus::NotInstalled,
        Err(e) => ProbeStatus::Error(short_error(&e.to_string())),
    }
}

async fn probe_helper_inner(udid: &str, app: AppSource) -> Result<bool, Error> {
    let h = usbmux::connect(udid).await?;
    let apps = installation_proxy::list_system_apps(&h).await?;
    let target = installation_proxy::resolve_target(&apps, app)?;
    probe::probe_installed(&h, target).await
}

/// Trim an error message for the badge: single line, drop everything past
/// the first colon's clause when it gets long. Keeps UI tidy without hiding
/// the kind of failure.
fn short_error(msg: &str) -> String {
    let first_line = msg.lines().next().unwrap_or(msg).trim();
    if first_line.len() > 80 {
        format!("{}…", &first_line[..79])
    } else {
        first_line.to_owned()
    }
}

/// Spawn a batch of `install_one` jobs bounded by `concurrency`. Emits
/// `BatchStarted`, one `BatchItemDone` per device, then `BatchFinished`.
pub fn spawn_batch_install(
    handle: &tokio::runtime::Handle,
    notifier: Notifier,
    udids: Vec<String>,
    app: Option<String>,
    reinstall: bool,
    reboot: bool,
    concurrency: u8,
) -> JoinHandle<()> {
    let kind = if reinstall {
        BatchKind::Reinstall
    } else {
        BatchKind::Install
    };
    let total = udids.len();
    notifier.emit(UiEvent::BatchStarted { total });
    let sem = Arc::new(Semaphore::new(concurrency.max(1) as usize));
    handle.spawn(async move {
        let mut joins: Vec<JoinHandle<()>> = Vec::with_capacity(total);
        for udid in udids {
            let notifier = notifier.clone();
            let sem = Arc::clone(&sem);
            let opts = InstallOptions {
                app: app_source_for(app.as_deref()),
                reboot,
                reinstall,
                helper: None,
                helper_unverified: false,
            };
            joins.push(tokio::spawn(async move {
                let _permit = match sem.acquire_owned().await {
                    Ok(p) => p,
                    Err(_) => return,
                };
                run_batch_install_one(&notifier, udid, opts, kind).await;
            }));
        }
        for j in joins {
            let _ = j.await;
        }
        notifier.emit(UiEvent::BatchFinished);
    })
}

async fn run_batch_install_one(
    notifier: &Notifier,
    udid: String,
    opts: InstallOptions,
    kind: BatchKind,
) {
    let started = Instant::now();
    // Per-device batch events are summarized; no per-line log forwarding
    // so a 20-device run does not drown the UI.
    let on_event = |_ev: InstallEvent| {};
    let outcome = install::install_one(&udid, &opts, &on_event).await;
    let elapsed = started.elapsed();
    let (message, success) = match outcome {
        Ok(PipelineOutcome::Installed) => ("Installed".to_string(), true),
        Ok(PipelineOutcome::Skipped) => ("Skipped (helper already present)".to_string(), true),
        Ok(PipelineOutcome::Unsupported) => ("Unsupported iOS build".to_string(), false),
        Err(e) => (short_error(&e.to_string()), false),
    };
    notifier.emit(UiEvent::BatchItemDone(BatchResult {
        udid,
        kind,
        message,
        success,
        elapsed,
    }));
}

/// Spawn a batch of uninstall checks (same semantics as the single-device
/// uninstall: probe + manual-step guidance).
pub fn spawn_batch_uninstall(
    handle: &tokio::runtime::Handle,
    notifier: Notifier,
    udids: Vec<String>,
    concurrency: u8,
) -> JoinHandle<()> {
    let total = udids.len();
    notifier.emit(UiEvent::BatchStarted { total });
    let sem = Arc::new(Semaphore::new(concurrency.max(1) as usize));
    handle.spawn(async move {
        let mut joins: Vec<JoinHandle<()>> = Vec::with_capacity(total);
        for udid in udids {
            let notifier = notifier.clone();
            let sem = Arc::clone(&sem);
            joins.push(tokio::spawn(async move {
                let _permit = match sem.acquire_owned().await {
                    Ok(p) => p,
                    Err(_) => return,
                };
                run_batch_uninstall_one(&notifier, udid).await;
            }));
        }
        for j in joins {
            let _ = j.await;
        }
        notifier.emit(UiEvent::BatchFinished);
    })
}

async fn run_batch_uninstall_one(notifier: &Notifier, udid: String) {
    let started = Instant::now();
    let outcome: Result<(bool, &'static str), Error> = async {
        let h = usbmux::connect(&udid).await?;
        let apps = installation_proxy::list_system_apps(&h).await?;
        let present = apps.iter().any(|a| {
            a.bundle_identifier
                .as_deref()
                .is_some_and(|id| HELPER_SENTINEL_BUNDLE_IDS.contains(&id))
        });
        if present {
            Ok((false, "Still present (follow manual steps)"))
        } else {
            Ok((true, "Absent (no helper detected)"))
        }
    }
    .await;
    let elapsed = started.elapsed();
    let (message, success) = match outcome {
        Ok((ok, msg)) => (msg.to_string(), ok),
        Err(e) => (short_error(&e.to_string()), false),
    };
    notifier.emit(UiEvent::BatchItemDone(BatchResult {
        udid,
        kind: BatchKind::Uninstall,
        message,
        success,
        elapsed,
    }));
}

/// Run the full Doctor suite on the Tokio runtime and emit a single
/// [`UiEvent::DoctorResults`] when it completes. Emits
/// [`UiEvent::DoctorStarted`] synchronously so the UI can show a spinner.
pub fn spawn_doctor(handle: &tokio::runtime::Handle, notifier: Notifier) -> JoinHandle<()> {
    notifier.emit(UiEvent::DoctorStarted);
    handle.spawn(async move {
        let mut records = doctor::run_checks().await;
        records.extend(supervise_records().await);
        notifier.emit(UiEvent::DoctorResults(records));
    })
}

/// Phase 5 supervise preflight for each attached device (advisory rows).
async fn supervise_records() -> Vec<doctor::CheckRecord> {
    use trolldeploy_core::transport::usbmux;
    let Ok(devices) = usbmux::list().await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for d in devices {
        let tag: String = d.udid.chars().take(8).collect();
        match trolldeploy_provision::doctor::live_preflight(&d.udid, "your organization").await {
            Ok(report) => out.extend(report.records.into_iter().map(|mut r| {
                r.name = format!("supervise [{tag}] {}", r.name);
                r
            })),
            Err(e) => out.push(doctor::CheckRecord {
                name: format!("supervise [{tag}] preflight"),
                status: doctor::CheckStatus::Skip,
                hint: Some(e.to_string()),
            }),
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
enum UninstallVerdict {
    Absent,
    StillPresent,
    Unsupported,
}
