// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! `trolldeploy install`: install the `TrollStore` persistence helper on one
//! or more devices.
//!
//! Phase 2 flow:
//! 1. Validate `--concurrency` (always 1..=8).
//! 2. Resolve the device plan from exactly one source — `--udid`, `--all`
//!    (every USB device from usbmuxd) or `--config` (a fleet TOML).
//! 3. Drive the plan through a `tokio::task::JoinSet` whose depth equals the
//!    effective concurrency, with one retry curve per device, SIGINT-aware
//!    shutdown, and a probe-skip pre-flight.
//!
//! `install_one` owns its own retry loop: on `Error::Transport` with retries
//! remaining, it sleeps `[500 ms, 1 s, 2 s]` and re-runs from the top. Every
//! other error class (unpaired, blocked app, etc.) exits the loop immediately.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::task::JoinSet;
use trolldeploy_core::config::fleet::{self, FleetConfig};
use trolldeploy_core::error::{Error, Result};
use trolldeploy_core::install::{self, InstallEvent, InstallOptions, PipelineOutcome};
use trolldeploy_core::telemetry::events::{classify_error, Emitter, Event, SummaryCounts};
use trolldeploy_core::transport::installation_proxy::{is_blocked, AppSource};
use trolldeploy_core::transport::usbmux::{self, ConnectionType};
use trolldeploy_core::watch::InstallOutcome;

use indicatif::ProgressBar;

use super::install_progress::Progress;
use crate::cli::InstallArgs;

/// Exit code: config / fatal error (per Design §5.4).
const EXIT_CONFIG_FATAL: i32 = 2;
/// Exit code: every requested device was unsupported.
const EXIT_ALL_UNSUPPORTED: i32 = 3;
/// Exit code: at least one device failed, but not all were unsupported.
const EXIT_PARTIAL_FAILURE: i32 = 1;
/// Exit code: every requested device installed or was already present.
const EXIT_SUCCESS: i32 = 0;

/// Valid range for `--concurrency` / `defaults.concurrency`.
const CONCURRENCY_MIN: u8 = 1;
const CONCURRENCY_MAX: u8 = 8;

/// Compile-time default used when neither the CLI nor the config supplies one.
const CONCURRENCY_DEFAULT: u8 = 4;
/// Compile-time retry budget used when neither the CLI nor the config supplies one.
const RETRY_FAILED_DEFAULT: u32 = 2;

/// Retry backoff, indexed by retries already used (clamped to the last).
const RETRY_BACKOFF_MS: [u64; 3] = [500, 1000, 2000];

/// Number of hex characters to prefix device log lines with in batch mode.
const SHORT_UDID_LEN: usize = 7;

/// Outcome of attempting a single device.
#[derive(Debug, Clone, Copy)]
enum DeviceOutcome {
    /// Install completed (restore + optional reboot).
    Installed,
    /// Device is outside the supported iOS build window.
    Unsupported,
    /// Probe reported the helper is already present and `--reinstall` wasn't set.
    Skipped,
}

/// One device's worth of work, fully resolved from CLI + config.
#[derive(Debug, Clone)]
struct PerDevice {
    udid: String,
    app: AppSource,
    reboot: bool,
    reinstall: bool,
    retry_failed: u32,
    helper: Option<PathBuf>,
    helper_unverified: bool,
}

/// Shared per-run output context: the NDJSON emitter plus whether plain-text
/// terminal lines are suppressed (JSON mode keeps stdout NDJSON-only).
#[derive(Debug, Clone)]
struct Ctx {
    emitter: Arc<Emitter>,
    json: bool,
    /// Shared spinner set (disabled outside batch TTY runs).
    progress: Progress,
    /// This device's spinner, when spinners are active.
    bar: Option<ProgressBar>,
}

/// Run `trolldeploy install`. Returns the process exit code.
///
/// `json` is the global `--json` flag: stdout becomes NDJSON events only.
pub async fn run(args: &InstallArgs, json: bool) -> i32 {
    // Give the user a fast error on an explicit out-of-range `--concurrency`
    // before we touch config or usbmuxd. The merged value is re-validated
    // after `[defaults]` is layered in.
    if let Some(n) = args.concurrency {
        if let Err(code) = validate_concurrency(n) {
            return code;
        }
    }

    // Blocklisted `--app` is a config error (exit 2), not a per-device failure.
    if let Some(name) = args.app.as_deref() {
        if is_blocked(name) {
            eprintln!("error: {name} is in the blocklist; refusing to use as install vector");
            return EXIT_CONFIG_FATAL;
        }
    }

    let (plan, concurrency) = match resolve_sources(args).await {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return EXIT_CONFIG_FATAL;
        }
    };
    if plan.is_empty() {
        eprintln!("error: no devices selected for install");
        return EXIT_CONFIG_FATAL;
    }
    // Config-supplied apps (device.app / defaults.app) get the same check.
    if let Some((udid, name)) = blocked_in_plan(&plan) {
        eprintln!("error: {udid}: {name} is in the blocklist; refusing to use as install vector");
        return EXIT_CONFIG_FATAL;
    }

    let emitter = if json {
        Emitter::stdout_json()
    } else {
        Emitter::disabled()
    };
    let ctx = Ctx {
        emitter: Arc::new(emitter),
        json,
        progress: Progress::detect(json, plan.len() > 1),
        bar: None,
    };
    run_batch(plan, concurrency, ctx).await
}

/// First `(udid, app)` in the plan whose explicit app is blocklisted.
fn blocked_in_plan(plan: &[PerDevice]) -> Option<(&str, &str)> {
    plan.iter().find_map(|d| match &d.app {
        AppSource::Explicit(name) if is_blocked(name) => Some((d.udid.as_str(), name.as_str())),
        _ => None,
    })
}

/// Validate that `n` is inside `1..=8`; otherwise print and return exit 2.
fn validate_concurrency(n: u8) -> std::result::Result<(), i32> {
    if (CONCURRENCY_MIN..=CONCURRENCY_MAX).contains(&n) {
        Ok(())
    } else {
        eprintln!("error: --concurrency must be in 1..=8, got {n}");
        Err(EXIT_CONFIG_FATAL)
    }
}

/// Layered precedence: CLI explicit > config defaults > compile-time default.
fn effective_concurrency(cli: Option<u8>, cfg_default: Option<u8>) -> u8 {
    cli.or(cfg_default).unwrap_or(CONCURRENCY_DEFAULT)
}

/// Layered precedence: CLI explicit > config defaults > compile-time default.
fn effective_retry_failed(cli: Option<u32>, cfg_default: Option<u32>) -> u32 {
    cli.or(cfg_default).unwrap_or(RETRY_FAILED_DEFAULT)
}

/// Map the CLI `--app` option (absent vs. explicit) to an [`AppSource`].
fn cli_app_source(app: Option<&str>) -> AppSource {
    match app {
        None => AppSource::DefaultWithFallback,
        Some(name) => AppSource::Explicit(name.to_owned()),
    }
}

/// Derive the effective device plan plus the batch's concurrency.
///
/// Exactly one of `args.udid`, `args.all`, `args.config` is set (clap enforces
/// this), so the three branches are mutually exclusive.
async fn resolve_sources(args: &InstallArgs) -> Result<(Vec<PerDevice>, u8)> {
    if !args.udid.is_empty() {
        let app = cli_app_source(args.app.as_deref());
        let retry_failed = effective_retry_failed(args.retry_failed, None);
        let plan = args
            .udid
            .iter()
            .map(|udid| PerDevice {
                udid: udid.clone(),
                app: app.clone(),
                reboot: !args.no_reboot,
                reinstall: args.reinstall,
                retry_failed,
                helper: args.helper.clone(),
                helper_unverified: args.helper_unverified,
            })
            .collect();
        return Ok((plan, effective_concurrency(args.concurrency, None)));
    }

    if args.all {
        let devices = usbmux::list().await?;
        let app = cli_app_source(args.app.as_deref());
        let retry_failed = effective_retry_failed(args.retry_failed, None);
        let mut plan = Vec::with_capacity(devices.len());
        for d in devices {
            match d.connection_type {
                ConnectionType::Usb => plan.push(PerDevice {
                    udid: d.udid,
                    app: app.clone(),
                    reboot: !args.no_reboot,
                    reinstall: args.reinstall,
                    retry_failed,
                    helper: args.helper.clone(),
                    helper_unverified: args.helper_unverified,
                }),
                ConnectionType::Wifi => {
                    // TODO(Task 2.6): JSON mode should emit a `warning` event
                    // via the Emitter instead of writing to stderr directly.
                    eprintln!("warning: skipping Wi-Fi device {}", d.udid);
                }
            }
        }
        return Ok((plan, effective_concurrency(args.concurrency, None)));
    }

    // --config branch (clap guarantees this is the remaining possibility).
    let path = args
        .config
        .as_deref()
        .expect("clap ArgGroup guarantees one of --udid/--all/--config is set");
    let cfg = fleet::parse(path)?;
    let concurrency = merged_concurrency(path, &cfg, args.concurrency)?;
    let plan = plan_from_config(&cfg, args);
    Ok((plan, concurrency))
}

/// Resolve the batch concurrency when driven by a fleet config.
///
/// Precedence: `args.concurrency` (CLI explicit) > `defaults.concurrency`
/// (config file) > `CONCURRENCY_DEFAULT` (compile-time). Both inputs are
/// individually validated already, but we re-check the merged value
/// defensively per the Phase 2 brief.
fn merged_concurrency(
    path: &std::path::Path,
    cfg: &FleetConfig,
    cli: Option<u8>,
) -> std::result::Result<u8, Error> {
    let merged = effective_concurrency(cli, cfg.defaults.concurrency);
    if (CONCURRENCY_MIN..=CONCURRENCY_MAX).contains(&merged) {
        Ok(merged)
    } else {
        Err(Error::ConfigParse {
            path: path.to_path_buf(),
            reason: format!("--concurrency must be in 1..=8, got {merged}"),
        })
    }
}

/// Layer compile-time defaults ← `[defaults]` ← per-`[[devices]]` entry, with
/// CLI overrides taking precedence over both file layers.
fn plan_from_config(cfg: &FleetConfig, args: &InstallArgs) -> Vec<PerDevice> {
    let cli_app = args.app.as_deref();
    let cli_force_no_reboot = args.no_reboot;
    let retry_failed = effective_retry_failed(args.retry_failed, cfg.defaults.retry_failed);

    cfg.devices
        .iter()
        .map(|d| {
            // app precedence: CLI --app > device.app > defaults.app > fallback.
            let app = if let Some(name) = cli_app {
                AppSource::Explicit(name.to_owned())
            } else if let Some(name) = d.app.as_deref() {
                AppSource::Explicit(name.to_owned())
            } else if let Some(name) = cfg.defaults.app.as_deref() {
                AppSource::Explicit(name.to_owned())
            } else {
                AppSource::DefaultWithFallback
            };

            // reboot precedence: --no-reboot forces false; else device.reboot;
            // else defaults.reboot; else true.
            let reboot = if cli_force_no_reboot {
                false
            } else {
                d.reboot.or(cfg.defaults.reboot).unwrap_or(true)
            };

            PerDevice {
                udid: d.udid.clone(),
                app,
                reboot,
                reinstall: args.reinstall,
                retry_failed,
                helper: args.helper.clone(),
                helper_unverified: args.helper_unverified,
            }
        })
        .collect()
}

/// Drive the plan through a bounded pool of concurrent installs.
///
/// SIGINT stops refilling the pool; in-flight tasks are allowed to finish.
/// Exit code is derived from the final counters.
async fn run_batch(plan: Vec<PerDevice>, concurrency: u8, ctx: Ctx) -> i32 {
    let total = plan.len();
    let batch_mode = total > 1;
    let mut queue: VecDeque<PerDevice> = plan.into();
    let mut set: JoinSet<(String, Result<DeviceOutcome>)> = JoinSet::new();

    // Pin once: a fresh `ctrl_c()` per iteration could miss a SIGINT that
    // lands between dropping the old future and polling the new one.
    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);

    let mut shutdown = false;
    let mut installed: usize = 0;
    let mut skipped: usize = 0;
    let mut failed: usize = 0;
    let mut unsupported: usize = 0;

    let concurrency_usize = usize::from(concurrency);
    loop {
        // Top up the pool whenever we have capacity and are not shutting down.
        while !shutdown && !queue.is_empty() && set.len() < concurrency_usize {
            let Some(pd) = queue.pop_front() else {
                break;
            };
            spawn_one(&mut set, pd, batch_mode, &ctx);
        }
        if set.is_empty() {
            break;
        }

        tokio::select! {
            biased;
            res = set.join_next() => {
                // We only entered the select with `!set.is_empty()`, so `res`
                // is always `Some(...)` here.
                let Some(joined) = res else { break; };
                match joined {
                    Ok((udid, Ok(DeviceOutcome::Installed))) => {
                        installed += 1;
                        if !ctx.json {
                            ctx.progress.println_stdout(&format!("OK {udid}"));
                        }
                    }
                    Ok((udid, Ok(DeviceOutcome::Skipped))) => {
                        skipped += 1;
                        if !ctx.json {
                            ctx.progress.println_stdout(&format!("SKIP {udid}"));
                        }
                    }
                    Ok((_udid, Ok(DeviceOutcome::Unsupported))) => {
                        unsupported += 1;
                    }
                    Ok((udid, Err(e))) => {
                        failed += 1;
                        if !ctx.json {
                            ctx.progress
                                .eprintln(&format!("error: {udid}: {}", e.with_hint()));
                        }
                    }
                    Err(e) => {
                        failed += 1;
                        ctx.progress.eprintln(&format!(
                            "error: install task panicked or was cancelled: {e}"
                        ));
                    }
                }
            }
            _ = &mut ctrl_c, if !shutdown => {
                shutdown = true;
                let remaining = queue.len();
                queue.clear();
                if !ctx.json {
                    ctx.progress.eprintln(&format!(
                        "received SIGINT; stopped spawning ({remaining} queued dropped), \
                         waiting for in-flight installs to finish"
                    ));
                }
            }
        }
    }

    ctx.progress.clear();
    ctx.emitter.summary(SummaryCounts {
        total: saturating_u32(total),
        installed: saturating_u32(installed),
        skipped: saturating_u32(skipped),
        failed: saturating_u32(failed),
        unsupported: saturating_u32(unsupported),
    });

    if batch_mode && !ctx.json {
        eprintln!(
            "summary: {installed} installed, {skipped} skipped, {failed} failed, \
             {unsupported} unsupported"
        );
    }

    classify_exit(installed, skipped, failed, unsupported, total)
}

/// Saturating `usize` -> `u32` for counters.
fn saturating_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Spawn one device's install onto the `JoinSet`.
///
/// Emits the terminal `installed` / `failed` event once `install_one` returns.
fn spawn_one(
    set: &mut JoinSet<(String, Result<DeviceOutcome>)>,
    pd: PerDevice,
    batch_mode: bool,
    ctx: &Ctx,
) {
    let mut ctx = ctx.clone();
    ctx.bar = ctx.progress.add_device(&short_udid(&pd.udid));
    set.spawn(async move {
        let udid = pd.udid.clone();
        let started = Instant::now();
        let outcome = install_one(pd, batch_mode, &ctx).await;
        // Finish the spinner exactly once; the main loop prints the final line.
        if let Some(bar) = ctx.bar.take() {
            bar.finish_and_clear();
        }
        match &outcome {
            Ok(DeviceOutcome::Installed) => {
                let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                ctx.emitter.emit(&udid, Event::Installed { elapsed_ms });
            }
            Err(e) => {
                let error = e.to_string();
                ctx.emitter.emit(
                    &udid,
                    Event::Failed {
                        error: &error,
                        classified: classify_error(e),
                    },
                );
            }
            // `skipped_already_installed` and unsupported `failed` events are
            // emitted inside `try_install`, where the context is available.
            Ok(DeviceOutcome::Skipped | DeviceOutcome::Unsupported) => {}
        }
        (udid, outcome)
    });
}

/// Per-device settings for a watch-mode install.
#[derive(Debug, Clone)]
pub(crate) struct WatchInstall {
    pub app: AppSource,
    pub reboot: bool,
    pub reinstall: bool,
    pub json: bool,
}

/// Watch-mode entry point: run the full per-device pipeline (with the retry
/// curve) for one UDID, emit terminal events, and map to a core outcome.
///
/// Retry budget is fixed at [`RETRY_FAILED_DEFAULT`]; watch is not designed
/// for retry-heavy flows. Uses the bundled helper (no `--helper` override).
pub(crate) async fn install_for_watch(
    udid: String,
    opts: WatchInstall,
    emitter: Arc<Emitter>,
) -> Result<InstallOutcome> {
    let ctx = Ctx {
        emitter,
        json: opts.json,
        progress: Progress::disabled(),
        bar: None,
    };
    let pd = PerDevice {
        udid,
        app: opts.app,
        reboot: opts.reboot,
        reinstall: opts.reinstall,
        retry_failed: RETRY_FAILED_DEFAULT,
        helper: None,
        helper_unverified: false,
    };
    let udid = pd.udid.clone();
    let started = Instant::now();
    // Always batch-style output: watch handles many devices over its lifetime.
    let outcome = install_one(pd, true, &ctx).await;
    match &outcome {
        Ok(DeviceOutcome::Installed) => {
            let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            ctx.emitter.emit(&udid, Event::Installed { elapsed_ms });
            if !ctx.json {
                println!("OK {udid}");
            }
        }
        Ok(DeviceOutcome::Skipped) => {
            if !ctx.json {
                println!("SKIP {udid}");
            }
        }
        Ok(DeviceOutcome::Unsupported) => {}
        Err(e) => {
            let error = e.to_string();
            ctx.emitter.emit(
                &udid,
                Event::Failed {
                    error: &error,
                    classified: classify_error(e),
                },
            );
            if !ctx.json {
                eprintln!("error: {udid}: {}", e.with_hint());
            }
        }
    }
    outcome.map(|o| match o {
        DeviceOutcome::Installed => InstallOutcome::Installed,
        DeviceOutcome::Skipped => InstallOutcome::Skipped,
        DeviceOutcome::Unsupported => InstallOutcome::Unsupported,
    })
}

/// Translate final counters into a process exit code.
fn classify_exit(
    installed: usize,
    skipped: usize,
    failed: usize,
    unsupported: usize,
    total: usize,
) -> i32 {
    if total == 0 {
        // Defensive — `run` already short-circuits on an empty plan.
        return EXIT_CONFIG_FATAL;
    }
    if unsupported == total {
        return EXIT_ALL_UNSUPPORTED;
    }
    if failed == 0 && unsupported == 0 && installed + skipped == total {
        return EXIT_SUCCESS;
    }
    EXIT_PARTIAL_FAILURE
}

/// Carry one device through the install pipeline, including its own
/// transport-retry curve. See module docs for the retry contract.
async fn install_one(pd: PerDevice, batch_mode: bool, ctx: &Ctx) -> Result<DeviceOutcome> {
    let mut attempts_used: u32 = 0;
    loop {
        match try_install(&pd, batch_mode, ctx).await {
            Ok(outcome) => return Ok(outcome),
            Err(Error::Transport(msg)) if attempts_used < pd.retry_failed => {
                let idx = usize::try_from(attempts_used).unwrap_or(RETRY_BACKOFF_MS.len() - 1);
                let backoff = RETRY_BACKOFF_MS[idx.min(RETRY_BACKOFF_MS.len() - 1)];
                if ctx.json {
                    // NDJSON mode: the terminal `failed` event carries the outcome.
                } else if let Some(bar) = &ctx.bar {
                    bar.set_message(format!("retry in {backoff}ms: {msg}"));
                } else if batch_mode {
                    eprintln!(
                        "[{}] retry: transport error ({msg}); retrying in {backoff}ms",
                        short_udid(&pd.udid)
                    );
                } else {
                    eprintln!("retry: transport error ({msg}); retrying in {backoff}ms");
                }
                tokio::time::sleep(Duration::from_millis(backoff)).await;
                attempts_used += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

/// First `SHORT_UDID_LEN` characters of a UDID, for batch-mode log prefixing.
fn short_udid(udid: &str) -> String {
    udid.chars().take(SHORT_UDID_LEN).collect()
}

/// Single install attempt — no retry; `install_one` wraps the retry loop.
///
/// Thin wrapper around [`trolldeploy_core::install::install_one`] that
/// translates the shared semantic events into the CLI's NDJSON + stderr
/// presentation. The per-device sequence itself lives in the core crate so
/// the GUI can share it verbatim.
async fn try_install(pd: &PerDevice, batch_mode: bool, ctx: &Ctx) -> Result<DeviceOutcome> {
    let udid = pd.udid.as_str();
    let opts = InstallOptions {
        app: pd.app.clone(),
        reboot: pd.reboot,
        reinstall: pd.reinstall,
        helper: pd.helper.clone(),
        helper_unverified: pd.helper_unverified,
    };

    let sink = InstallSink {
        udid,
        batch_mode,
        ctx,
    };
    let on_event = |ev: InstallEvent| sink.handle(ev);

    match install::install_one(udid, &opts, &on_event).await? {
        PipelineOutcome::Installed => Ok(DeviceOutcome::Installed),
        PipelineOutcome::Skipped => Ok(DeviceOutcome::Skipped),
        PipelineOutcome::Unsupported => Ok(DeviceOutcome::Unsupported),
    }
}

/// Adapter that maps semantic [`InstallEvent`]s onto the CLI's NDJSON
/// emitter and plain-text stderr logging.
struct InstallSink<'a> {
    udid: &'a str,
    batch_mode: bool,
    ctx: &'a Ctx,
}

impl InstallSink<'_> {
    /// Update this device's spinner stage (no-op without spinners).
    fn stage(&self, msg: &str) {
        if let Some(bar) = &self.ctx.bar {
            bar.set_message(msg.to_owned());
        }
    }

    fn handle(&self, ev: InstallEvent) {
        let em = self.ctx.emitter.as_ref();
        // Single source of truth for the probe-phase log line: the match arms
        // below never log it themselves.
        if let Some(line) = probe_phase_log_line(&ev) {
            log_plain(self.ctx, self.batch_mode, self.udid, line);
        }
        match ev {
            InstallEvent::PairCheck { paired } => {
                self.stage("checking pairing");
                em.emit(
                    self.udid,
                    Event::PairCheck {
                        status: if paired { "paired" } else { "unpaired" },
                    },
                );
            }
            InstallEvent::AppResolved { bundle_name, via } => {
                self.stage(&format!("resolved {bundle_name}"));
                em.emit(
                    self.udid,
                    Event::AppResolved {
                        app: &bundle_name,
                        via,
                    },
                );
            }
            InstallEvent::ProbeResult { already_installed } => {
                self.stage("probing helper");
                em.emit(self.udid, Event::ProbeResult { already_installed });
            }
            InstallEvent::ReinstallProceeding => {
                // Log line comes from `probe_phase_log_line` above.
                self.stage("reinstalling helper");
            }
            InstallEvent::ProbeFailed { message } => {
                // Fail-open per Design §7.2a.
                log_plain(
                    self.ctx,
                    self.batch_mode,
                    self.udid,
                    &format!("probe failed, proceeding: {message}"),
                );
            }
            InstallEvent::SkippedAlreadyInstalled { bundle_name } => {
                em.emit(
                    self.udid,
                    Event::SkippedAlreadyInstalled { app: &bundle_name },
                );
                log_plain(
                    self.ctx,
                    self.batch_mode,
                    self.udid,
                    "skipped: helper already installed (use --reinstall to override)",
                );
            }
            InstallEvent::Unsupported { message } => {
                em.emit(
                    self.udid,
                    Event::Failed {
                        error: &message,
                        classified: "unsupported",
                    },
                );
                log_persistent(self.ctx, self.batch_mode, self.udid, &message);
            }
            InstallEvent::RestoreStart => {
                self.stage("restoring backup");
                em.emit(self.udid, Event::RestoreStart);
            }
            InstallEvent::RestoreComplete => {
                self.stage("restored");
                em.emit(self.udid, Event::RestoreComplete);
            }
            InstallEvent::Rebooting => {
                // No NDJSON event for the reboot hop today; keep the CLI
                // output surface stable.
                self.stage("rebooting device");
            }
            InstallEvent::RestoreVerified {
                bundle_name,
                confirmed,
            } => {
                // Machine-readable signal for `--json` consumers so an
                // unverified install is distinguishable from a confirmed one
                // (no-op outside JSON mode).
                em.emit(self.udid, Event::RestoreVerified { confirmed });
                if confirmed {
                    self.stage("verified helper landed");
                    log_plain(
                        self.ctx,
                        self.batch_mode,
                        self.udid,
                        &format!("verified: helper is present in {bundle_name}"),
                    );
                } else {
                    log_persistent(
                        self.ctx,
                        self.batch_mode,
                        self.udid,
                        &format!(
                            "warning: could not confirm the helper landed in {bundle_name}; proceeding"
                        ),
                    );
                }
            }
        }
    }
}

/// Log line for `--reinstall` bypassing the install probe. Emitted only from
/// [`InstallEvent::ReinstallProceeding`], never from a probe result.
const REINSTALL_PROCEEDING_MSG: &str = "proceeding under --reinstall (probe bypassed)";

/// Plain-log line a probe-phase event produces, if any. Called by
/// [`InstallSink::handle`] for every event, so this is the real dispatch path.
fn probe_phase_log_line(ev: &InstallEvent) -> Option<&'static str> {
    match ev {
        InstallEvent::ReinstallProceeding => Some(REINSTALL_PROCEEDING_MSG),
        _ => None,
    }
}

/// Emit a plain stderr line (suppressed in JSON mode), prefixed with the
/// short UDID when the batch holds more than one device.
///
/// With an active spinner the text becomes the spinner message instead.
fn log_plain(ctx: &Ctx, batch_mode: bool, udid: &str, msg: &str) {
    if ctx.json {
        return;
    }
    if let Some(bar) = &ctx.bar {
        bar.set_message(msg.to_owned());
        return;
    }
    if batch_mode {
        eprintln!("[{}] {msg}", short_udid(udid));
    } else {
        eprintln!("{msg}");
    }
}

/// Like [`log_plain`], but the line must outlive the spinner: it is printed
/// above the spinner rows when they are active.
fn log_persistent(ctx: &Ctx, batch_mode: bool, udid: &str, msg: &str) {
    if ctx.json {
        return;
    }
    if ctx.progress.is_enabled() {
        ctx.progress
            .eprintln(&format!("[{}] {msg}", short_udid(udid)));
    } else {
        log_plain(ctx, batch_mode, udid, msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_run_does_not_log_proceeding_under_reinstall() {
        // A plain already-installed run emits ProbeResult then Skipped; neither
        // may produce the "proceeding under --reinstall" line.
        for ev in [
            InstallEvent::ProbeResult {
                already_installed: true,
            },
            InstallEvent::SkippedAlreadyInstalled {
                bundle_name: "Tips.app".into(),
            },
        ] {
            assert_eq!(probe_phase_log_line(&ev), None);
        }
        let line = probe_phase_log_line(&InstallEvent::ReinstallProceeding).unwrap();
        assert!(line.contains("proceeding under --reinstall"));
    }

    #[test]
    fn short_udid_truncates_to_seven() {
        assert_eq!(
            short_udid("6618c3a75e68948f3cf4dd651a0573e7ca8397d3"),
            "6618c3a"
        );
    }

    #[test]
    fn short_udid_handles_short_input() {
        assert_eq!(short_udid("abc"), "abc");
    }

    #[test]
    fn cli_app_source_none_is_default_with_fallback() {
        assert!(matches!(
            cli_app_source(None),
            AppSource::DefaultWithFallback
        ));
    }

    #[test]
    fn cli_app_source_some_is_explicit() {
        match cli_app_source(Some("Pages")) {
            AppSource::Explicit(name) => assert_eq!(name, "Pages"),
            AppSource::DefaultWithFallback => panic!("expected Explicit"),
        }
    }

    #[test]
    fn classify_exit_all_installed_is_zero() {
        assert_eq!(classify_exit(3, 0, 0, 0, 3), EXIT_SUCCESS);
    }

    #[test]
    fn classify_exit_installed_and_skipped_is_zero() {
        assert_eq!(classify_exit(2, 1, 0, 0, 3), EXIT_SUCCESS);
    }

    #[test]
    fn classify_exit_all_unsupported_is_three() {
        assert_eq!(classify_exit(0, 0, 0, 3, 3), EXIT_ALL_UNSUPPORTED);
    }

    #[test]
    fn classify_exit_mixed_unsupported_is_partial() {
        assert_eq!(classify_exit(1, 0, 0, 2, 3), EXIT_PARTIAL_FAILURE);
    }

    #[test]
    fn classify_exit_any_failure_is_partial() {
        assert_eq!(classify_exit(2, 0, 1, 0, 3), EXIT_PARTIAL_FAILURE);
    }

    #[test]
    fn classify_exit_empty_is_config_fatal() {
        assert_eq!(classify_exit(0, 0, 0, 0, 0), EXIT_CONFIG_FATAL);
    }

    #[test]
    fn validate_concurrency_accepts_boundary() {
        assert!(validate_concurrency(1).is_ok());
        assert!(validate_concurrency(8).is_ok());
    }

    #[test]
    fn validate_concurrency_rejects_zero_and_nine() {
        assert_eq!(validate_concurrency(0), Err(EXIT_CONFIG_FATAL));
        assert_eq!(validate_concurrency(9), Err(EXIT_CONFIG_FATAL));
    }

    #[test]
    fn cli_concurrency_beats_defaults() {
        // CLI explicit > config defaults > compile-time default.
        assert_eq!(effective_concurrency(Some(6), Some(2)), 6);
        // Config defaults used only when CLI is None.
        assert_eq!(effective_concurrency(None, Some(2)), 2);
        // Compile-time default used when both are None.
        assert_eq!(effective_concurrency(None, None), CONCURRENCY_DEFAULT);
    }

    #[test]
    fn cli_retry_failed_beats_defaults() {
        // CLI explicit > config defaults > compile-time default.
        assert_eq!(effective_retry_failed(Some(7), Some(1)), 7);
        // Config defaults used only when CLI is None.
        assert_eq!(effective_retry_failed(None, Some(1)), 1);
        // Compile-time default used when both are None.
        assert_eq!(effective_retry_failed(None, None), RETRY_FAILED_DEFAULT);
    }
}
