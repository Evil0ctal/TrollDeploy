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

use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use crate::backup::bundle::Backup;
use crate::error::{Error, Result};
use crate::helper;
use crate::helper::probe::{self, ProbeVerdict};
use crate::transport::installation_proxy::{self, AppSource, SystemApp};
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
    /// `--reinstall` set: the install probe is bypassed and a restore is
    /// always attempted (then verified).
    ReinstallProceeding,
    /// Device outside the supported build window; no restore is sent.
    Unsupported { message: String },
    /// About to send the sparse restore.
    RestoreStart,
    /// Restore confirmed by the device.
    RestoreComplete,
    /// About to request a reboot via `diagnostics_relay`.
    Rebooting,
    /// Post-restore verification result for the target container.
    ///
    /// `confirmed` is true only when the container positively holds the helper
    /// (a non-stock bundle id). When false the restore could not be positively
    /// confirmed — an unclassifiable slot, or (on a no-reboot run) a stock
    /// reading that pre-reboot `installd` timing makes non-authoritative — but
    /// the pipeline did not fail. A confirmed-stock reading after a reboot does
    /// not reach here; it surfaces as [`Error::RestoreNotApplied`].
    RestoreVerified {
        bundle_name: String,
        confirmed: bool,
    },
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

    let decision = preflight(opts.reinstall, &app.bundle_name, on_event, || {
        probe::probe_installed(&handle, app)
    })
    .await;
    if decision == Preflight::Skip {
        return Ok(PipelineOutcome::Skipped);
    }

    let helper = helper::resolve(opts.helper.as_deref(), opts.helper_unverified).await?;

    let backup = Backup::trollstore_helper(&helper.0, &app.bundle_name, &app.container_uuid);
    on_event(InstallEvent::RestoreStart);
    backup2::restore_sparse(&handle, &backup).await?;
    on_event(InstallEvent::RestoreComplete);

    // Resolved-slot identity, captured before the (possible) reboot tears
    // down `handle`.
    let container_uuid = app.container_uuid.clone();
    let bundle_name = app.bundle_name.clone();

    // The `crash_on_purpose` canary that makes `restore_sparse` return `Ok`
    // proves only that the backup service tore down — NOT that the helper
    // landed. Re-enumerate the target container and confirm the overwrite.
    // The only path to `RestoreNotApplied` is a successful re-enumeration that
    // reads the stock app still in place after a reboot; a failed
    // re-enumeration propagates as its own transport error, never a false
    // "stock".
    let outcome = if opts.reboot {
        on_event(InstallEvent::Rebooting);
        diagnostics::restart(&handle).await?;
        // The reboot killed `handle`. Reconnect from the udid (the same path
        // this function opened originally), tolerate the device being briefly
        // offline, then wait for the install vector to reappear before
        // re-classifying. Reconnect + readiness wait run once.
        //
        // P5 seam: Stage B also reconnects post-reboot and runs this readiness
        // wait. When P5 lands, this reconnect+wait block should share Stage B's
        // reconnect rather than duplicate it; `verify_restore_landed` stays the
        // stable verification unit regardless of how the list is fetched.
        let fresh = reconnect(udid, VERIFY_RECONNECT_ATTEMPTS, VERIFY_RECONNECT_DELAY).await?;
        installation_proxy::wait_for_candidate(
            &fresh,
            Some(bundle_name.clone()),
            VERIFY_READY_CEILING,
        )
        .await?;
        // `wait_for_candidate` only gates on the slot resolving *by name*, not
        // on its `CFBundleIdentifier` having flipped to the helper. Immediately
        // post-reboot, `installd` can briefly serve a genuinely-installed slot
        // with a stale STOCK id. Poll (re-list + re-classify) until the id
        // flips to the helper (`Verified`) or the ceiling elapses; only a slot
        // still confirmedly stock after the ceiling is `RestoreNotApplied`.
        verify_restore_landed(
            &container_uuid,
            true,
            VERIFY_POLL_ATTEMPTS,
            VERIFY_POLL_DELAY,
            || installation_proxy::list_system_apps(&fresh),
        )
        .await?
    } else {
        // No reboot: single-shot verify on the still-live handle. Pre-reboot
        // `installd` timing is validated on-device in P6, so a stock reading
        // here is reported as unverified, never a hard `RestoreNotApplied`.
        verify_restore_landed(&container_uuid, false, 1, Duration::ZERO, || {
            installation_proxy::list_system_apps(&handle)
        })
        .await?
    };

    on_event(InstallEvent::RestoreVerified {
        bundle_name: bundle_name.clone(),
        confirmed: outcome == VerifyOutcome::Verified,
    });
    verify_result(outcome, &bundle_name)
}

/// What the pre-install step decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Preflight {
    /// Helper already present and not reinstalling; do not restore.
    Skip,
    /// Go on to resolve the helper and restore.
    Proceed,
}

/// Pre-install step. Under `--reinstall` the probe is never invoked (neither
/// a stale sentinel nor a transient empty browse may influence the forced
/// restore); otherwise probe and skip when the helper is already present
/// (fail-open on probe error).
async fn preflight<F, P, Fut>(
    reinstall: bool,
    bundle_name: &str,
    on_event: &F,
    probe: P,
) -> Preflight
where
    F: Fn(InstallEvent) + Send + Sync + ?Sized,
    P: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<bool>>,
{
    if reinstall {
        on_event(InstallEvent::ReinstallProceeding);
        return Preflight::Proceed;
    }
    match probe().await {
        Ok(true) => {
            on_event(InstallEvent::ProbeResult {
                already_installed: true,
            });
            on_event(InstallEvent::SkippedAlreadyInstalled {
                bundle_name: bundle_name.to_string(),
            });
            Preflight::Skip
        }
        Ok(false) => {
            on_event(InstallEvent::ProbeResult {
                already_installed: false,
            });
            Preflight::Proceed
        }
        Err(e) => {
            on_event(InstallEvent::ProbeFailed {
                message: e.to_string(),
            });
            Preflight::Proceed
        }
    }
}

/// How many times the post-reboot usbmux reconnect is retried.
const VERIFY_RECONNECT_ATTEMPTS: u32 = 30;
/// Backoff between post-reboot reconnect attempts.
const VERIFY_RECONNECT_DELAY: Duration = Duration::from_secs(2);
/// Readiness-wait ceiling for the install vector to reappear post-reboot.
const VERIFY_READY_CEILING: u32 = 60;
/// How many times the authoritative (post-reboot) verify re-enumerates while
/// the slot still reads stock, tolerating a brief stale-`CFBundleIdentifier`
/// window before `installd` reflects the helper's id.
const VERIFY_POLL_ATTEMPTS: u32 = 10;
/// Backoff between authoritative verify polls.
const VERIFY_POLL_DELAY: Duration = Duration::from_secs(1);

/// Result of the post-restore verification step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VerifyOutcome {
    /// The target container positively holds the helper (a non-stock id).
    Verified,
    /// Could not positively confirm, but not a confirmed regression — proceed.
    Unverified,
    /// The target container confirmedly still holds the stock app.
    NotApplied,
}

/// Map a container verdict to a verify outcome.
///
/// `authoritative` is true only when the reading can be trusted as final —
/// i.e. after a reboot, where `installd` reflects the sparse-restore
/// overwrite. A pre-reboot (no-reboot) reading is *not* authoritative — the
/// timing is validated on-device in P6 — so a stock reading there is reported
/// as [`VerifyOutcome::Unverified`] rather than a hard failure, to avoid
/// false-negativing an install that simply is not reflected yet.
///
/// Only a confirmed-stock reading *after a reboot* is a hard
/// [`VerifyOutcome::NotApplied`]. An ambiguous slot (missing container, no
/// bundle id, or a slot outside the known stock table — e.g. an explicit
/// `--app`) is never a hard failure, so a genuinely-working install over an
/// unrecognised slot is not regressed.
fn verify_outcome(verdict: ProbeVerdict, authoritative: bool) -> VerifyOutcome {
    match verdict {
        ProbeVerdict::AlreadyInstalled => VerifyOutcome::Verified,
        // Only a stock reading *after a reboot* is authoritative enough to
        // hard-fail; pre-reboot timing is validated on-device in P6.
        ProbeVerdict::NotInstalled if authoritative => VerifyOutcome::NotApplied,
        // Stock pre-reboot, or an unclassifiable slot (missing container, no
        // bundle id, or a slot outside the known stock table — e.g. an
        // explicit `--app`): never a hard failure, so a genuinely-working
        // install is not regressed.
        ProbeVerdict::NotInstalled | ProbeVerdict::Ambiguous => VerifyOutcome::Unverified,
    }
}

/// Translate a [`VerifyOutcome`] into the pipeline's terminal result.
fn verify_result(outcome: VerifyOutcome, bundle_name: &str) -> Result<PipelineOutcome> {
    match outcome {
        VerifyOutcome::Verified | VerifyOutcome::Unverified => Ok(PipelineOutcome::Installed),
        VerifyOutcome::NotApplied => Err(Error::RestoreNotApplied {
            bundle_name: bundle_name.to_owned(),
        }),
    }
}

/// Re-enumerate the device and decide whether the helper landed in
/// `container_uuid`, polling up to `attempts` times with `delay` between
/// re-enumerations.
///
/// `reenumerate` is the injection seam: in production it lists apps on the
/// (reconnected, for the reboot path) handle; tests feed canned lists with no
/// device and no sleep (`Duration::ZERO`). It is a `Fn` so the loop can call it
/// repeatedly.
///
/// The loop short-circuits to [`VerifyOutcome::Verified`] the moment the slot
/// reads as the helper. It keeps polling while the reading is stock or
/// ambiguous — this tolerates a brief post-reboot window where `installd`
/// serves a genuinely-installed slot with a stale STOCK `CFBundleIdentifier`,
/// so a successful install is not false-negatived by a timing race. Only a
/// reading that is *still confirmedly stock after the final attempt* becomes
/// [`VerifyOutcome::NotApplied`] (and only when `authoritative`).
///
/// A failure *inside* `reenumerate` (e.g. the device never came back)
/// propagates as that error — it is never silently read as "stock", so the
/// only path to [`VerifyOutcome::NotApplied`] is a successful enumeration that
/// confirms the stock app is still in place.
async fn verify_restore_landed<F, Fut>(
    container_uuid: &str,
    authoritative: bool,
    attempts: u32,
    delay: Duration,
    reenumerate: F,
) -> Result<VerifyOutcome>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<Vec<SystemApp>>>,
{
    debug_assert!(attempts >= 1, "attempts must be at least 1");
    let mut last = VerifyOutcome::Unverified;
    for attempt in 1..=attempts {
        let apps = reenumerate().await?;
        match verify_outcome(probe::classify(&apps, container_uuid), authoritative) {
            VerifyOutcome::Verified => return Ok(VerifyOutcome::Verified),
            other => {
                last = other;
                if attempt < attempts {
                    tokio::time::sleep(delay).await;
                }
            }
        }
    }
    Ok(last)
}

/// Reopen a usbmux session, tolerating the device being briefly unavailable
/// (e.g. mid-reboot). Bounded by `attempts`, with `delay` between tries.
///
/// # Errors
/// The last connect error once `attempts` are exhausted.
async fn reconnect(udid: &str, attempts: u32, delay: Duration) -> Result<DeviceHandle> {
    debug_assert!(attempts >= 1, "attempts must be at least 1");
    let mut last = Error::Transport("reconnect: no attempts made".to_owned());
    for attempt in 1..=attempts {
        match usbmux::connect(udid).await {
            Ok(h) => return Ok(h),
            Err(e) => {
                last = e;
                if attempt < attempts {
                    tokio::time::sleep(delay).await;
                }
            }
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::PathBuf;
    use std::time::Duration;

    use super::{
        preflight, verify_outcome, verify_restore_landed, verify_result, InstallEvent,
        PipelineOutcome, Preflight, ProbeVerdict, SystemApp, VerifyOutcome,
    };
    use crate::error::Error;

    const U: &str = "11111111-1111-1111-1111-111111111111";
    const HELPER_ID: &str = "com.opa334.trollstorepersistencehelper";

    fn app(uuid: &str, name: &str, bundle_id: &str) -> SystemApp {
        SystemApp {
            bundle_name: format!("{name}.app"),
            path: PathBuf::from(format!(
                "/private/var/containers/Bundle/Application/{uuid}/{name}.app"
            )),
            container_uuid: uuid.into(),
            bundle_identifier: Some(bundle_id.into()),
        }
    }

    /// The target container still holds stock Tips (a canary "success" that
    /// never overwrote the slot).
    fn stock_tips() -> Vec<SystemApp> {
        vec![app(U, "Tips", "com.apple.tips")]
    }

    /// The target container now holds the helper (a restore that landed).
    fn helper_tips() -> Vec<SystemApp> {
        vec![app(U, "Tips", HELPER_ID)]
    }

    // --- pure outcome table -------------------------------------------------

    #[test]
    fn helper_present_is_verified_regardless_of_reboot() {
        assert_eq!(
            verify_outcome(ProbeVerdict::AlreadyInstalled, true),
            VerifyOutcome::Verified
        );
        assert_eq!(
            verify_outcome(ProbeVerdict::AlreadyInstalled, false),
            VerifyOutcome::Verified
        );
    }

    #[test]
    fn stock_after_reboot_is_not_applied() {
        assert_eq!(
            verify_outcome(ProbeVerdict::NotInstalled, true),
            VerifyOutcome::NotApplied
        );
    }

    #[test]
    fn stock_without_reboot_is_unverified_not_failure() {
        // Pre-reboot installd timing is unknown (validated on-device in P6);
        // a stock reading must not hard-fail a possibly-working install.
        assert_eq!(
            verify_outcome(ProbeVerdict::NotInstalled, false),
            VerifyOutcome::Unverified
        );
    }

    #[test]
    fn ambiguous_is_unverified_either_way() {
        assert_eq!(
            verify_outcome(ProbeVerdict::Ambiguous, true),
            VerifyOutcome::Unverified
        );
        assert_eq!(
            verify_outcome(ProbeVerdict::Ambiguous, false),
            VerifyOutcome::Unverified
        );
    }

    // --- re-enumeration seam (the install_one verify branch) ----------------

    #[tokio::test]
    async fn canary_ok_but_container_stock_after_reboot_is_restore_not_applied() {
        // Mirrors install_one's reboot path: restore "succeeded" (canary) yet
        // the slot is still stock → RestoreNotApplied, not Installed.
        let outcome =
            verify_restore_landed(U, true, 1, Duration::ZERO, || async { Ok(stock_tips()) })
                .await
                .expect("verification itself must not error on a readable list");
        assert_eq!(outcome, VerifyOutcome::NotApplied);
        assert!(matches!(
            verify_result(outcome, "Tips.app"),
            Err(Error::RestoreNotApplied { .. })
        ));
    }

    #[tokio::test]
    async fn restore_that_lands_after_reboot_is_installed() {
        let outcome =
            verify_restore_landed(U, true, 1, Duration::ZERO, || async { Ok(helper_tips()) })
                .await
                .unwrap();
        assert_eq!(outcome, VerifyOutcome::Verified);
        assert!(matches!(
            verify_result(outcome, "Tips.app"),
            Ok(PipelineOutcome::Installed)
        ));
    }

    #[tokio::test]
    async fn no_reboot_stock_container_does_not_hard_fail() {
        let outcome =
            verify_restore_landed(U, false, 1, Duration::ZERO, || async { Ok(stock_tips()) })
                .await
                .unwrap();
        assert_eq!(outcome, VerifyOutcome::Unverified);
        assert!(matches!(
            verify_result(outcome, "Tips.app"),
            Ok(PipelineOutcome::Installed)
        ));
    }

    #[tokio::test]
    async fn reenumeration_error_propagates_and_is_not_misread_as_stock() {
        // A failed post-restore browse (e.g. the device never came back) must
        // surface as its own error, never as a false RestoreNotApplied.
        let res = verify_restore_landed(U, true, 3, Duration::ZERO, || async {
            Err(Error::AppListUnavailable)
        })
        .await;
        assert!(matches!(res, Err(Error::AppListUnavailable)));
    }

    // --- authoritative poll: tolerate a post-reboot stale-id window (#2) -----

    #[tokio::test]
    async fn reboot_poll_tolerates_stale_stock_id_then_helper_is_installed() {
        // installd serves the (genuinely-installed) slot with a stale STOCK id
        // for the first two reads, then the helper id. The poll must NOT
        // false-negative: it verifies once the id flips.
        let seq = [stock_tips(), stock_tips(), helper_tips()];
        let calls = Cell::new(0usize);
        let outcome = verify_restore_landed(U, true, seq.len() as u32, Duration::ZERO, || {
            let n = calls.get();
            calls.set(n + 1);
            let apps = seq[n].clone();
            async move { Ok(apps) }
        })
        .await
        .unwrap();
        assert_eq!(outcome, VerifyOutcome::Verified);
        assert_eq!(
            calls.get(),
            3,
            "should stop polling as soon as the id flips"
        );
        assert!(matches!(
            verify_result(outcome, "Tips.app"),
            Ok(PipelineOutcome::Installed)
        ));
    }

    #[tokio::test]
    async fn reboot_poll_stock_for_whole_ceiling_is_restore_not_applied() {
        // A genuine failure: the slot stays stock across every poll → the
        // ceiling elapses → RestoreNotApplied (the critical safety property).
        let calls = Cell::new(0usize);
        let outcome = verify_restore_landed(U, true, 3, Duration::ZERO, || {
            calls.set(calls.get() + 1);
            async { Ok(stock_tips()) }
        })
        .await
        .unwrap();
        assert_eq!(outcome, VerifyOutcome::NotApplied);
        assert_eq!(calls.get(), 3, "must exhaust the ceiling before failing");
        assert!(matches!(
            verify_result(outcome, "Tips.app"),
            Err(Error::RestoreNotApplied { .. })
        ));
    }

    // --- preflight (probe bypass under --reinstall) -------------------------

    fn run_preflight(
        reinstall: bool,
        probe_result: crate::error::Result<bool>,
    ) -> (Preflight, u32, Vec<String>) {
        let calls = Cell::new(0u32);
        let events = std::sync::Mutex::new(Vec::new());
        let on_event = |e: InstallEvent| events.lock().unwrap().push(format!("{e:?}"));
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let d = rt.block_on(preflight(reinstall, "Tips.app", &on_event, || {
            calls.set(calls.get() + 1);
            std::future::ready(probe_result)
        }));
        (d, calls.get(), events.into_inner().unwrap())
    }

    #[test]
    fn reinstall_skips_probe_and_always_restores() {
        // Even a probe that would say "already installed" must not be consulted.
        let (d, calls, events) = run_preflight(true, Ok(true));
        assert_eq!(
            calls, 0,
            "probe_installed must not be called under --reinstall"
        );
        assert_eq!(d, Preflight::Proceed);
        assert_eq!(events, vec!["ReinstallProceeding".to_string()]);
    }

    #[test]
    fn plain_run_already_installed_skips_without_reinstall_event() {
        let (d, calls, events) = run_preflight(false, Ok(true));
        assert_eq!(calls, 1);
        assert_eq!(d, Preflight::Skip);
        assert!(events
            .iter()
            .any(|e| e.starts_with("SkippedAlreadyInstalled")));
        assert!(!events.iter().any(|e| e.contains("ReinstallProceeding")));
    }

    #[test]
    fn plain_run_probe_error_fails_open() {
        let (d, _, events) = run_preflight(false, Err(Error::Transport("x".into())));
        assert_eq!(d, Preflight::Proceed);
        assert!(events.iter().any(|e| e.starts_with("ProbeFailed")));
    }
}
