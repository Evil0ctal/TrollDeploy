//! Hot-plug watch loop: poll usbmuxd, decide trust per new device, run the
//! injected install work with bounded concurrency, drain on SIGINT.
//!
//! The install pipeline lives in the CLI crate, so [`run`] receives it (and
//! the interactive prompt) as callbacks.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::sync::{watch, Mutex, Semaphore};
use tokio::task::JoinSet;

use crate::error::Result;
use crate::transport::lockdown;
use crate::transport::usbmux::{self, ConnectionType};

const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Watch-mode configuration.
#[allow(clippy::struct_excessive_bools)] // flat CLI-derived flags
#[derive(Debug, Clone)]
pub struct WatchConfig {
    pub allowlist: HashSet<String>,
    pub trust_all: bool,
    pub max_concurrent: u8,
    pub app: String,
    pub reboot: bool,
    pub reinstall: bool,
    pub json: bool,
}

/// Outcome of one install attempt, reported by the injected install callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    Installed,
    Skipped,
    Unsupported,
    Failed(String),
}

/// Counters returned when the watch loop ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WatchSummary {
    pub installed: u32,
    pub skipped: u32,
    pub failed: u32,
    pub unsupported: u32,
    pub cancelled: u32,
}

/// What to do with a newly attached device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustDecision {
    Allow,
    Prompt,
    Dedupe(String),
}

/// Devices already handled during this session.
#[derive(Debug, Default, Clone)]
pub struct SessionDedupe {
    installed: HashSet<String>,
    rejected: HashSet<String>,
    already_helpered: HashSet<String>,
}

impl SessionDedupe {
    pub fn mark_installed(&mut self, udid: &str) {
        self.installed.insert(udid.to_owned());
    }

    pub fn mark_rejected(&mut self, udid: &str) {
        self.rejected.insert(udid.to_owned());
    }

    pub fn mark_already_helpered(&mut self, udid: &str) {
        self.already_helpered.insert(udid.to_owned());
    }

    /// Reason this UDID is deduplicated, if any.
    #[must_use]
    pub fn contains_any(&self, udid: &str) -> Option<&'static str> {
        if self.installed.contains(udid) {
            Some("already installed")
        } else if self.rejected.contains(udid) {
            Some("rejected")
        } else if self.already_helpered.contains(udid) {
            Some("already helpered")
        } else {
            None
        }
    }
}

/// Pure trust decision for a UDID.
#[must_use]
pub fn decide_trust(cfg: &WatchConfig, udid: &str, dedupe: &SessionDedupe) -> TrustDecision {
    if let Some(reason) = dedupe.contains_any(udid) {
        TrustDecision::Dedupe(reason.to_owned())
    } else if cfg.trust_all || cfg.allowlist.contains(udid) {
        TrustDecision::Allow
    } else {
        TrustDecision::Prompt
    }
}

enum TaskResult {
    Done(InstallOutcome),
    Cancelled,
}

struct Shared<F, P> {
    cfg: WatchConfig,
    dedupe: StdMutex<SessionDedupe>,
    permits: Semaphore,
    prompt_lock: Mutex<()>,
    install_fn: F,
    prompt_fn: P,
}

/// Run the watch loop until SIGINT, then drain in-flight installs.
///
/// `install_fn(udid)` performs one install. `prompt_fn(udid, device_class)`
/// asks the operator whether to trust an unknown device (`true` = yes); at most
/// one prompt is live at a time.
///
/// # Errors
/// Propagates the initial `usbmux::list` failure. Later polling errors are
/// logged and retried.
pub async fn run<F, Fut, P, PFut>(
    cfg: WatchConfig,
    install_fn: F,
    prompt_fn: P,
) -> Result<WatchSummary>
where
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<InstallOutcome>> + Send + 'static,
    P: Fn(String, String) -> PFut + Send + Sync + 'static,
    PFut: Future<Output = bool> + Send + 'static,
{
    let mut known: HashSet<String> = usbmux::list().await?.into_iter().map(|d| d.udid).collect();
    let shared = Arc::new(Shared {
        permits: Semaphore::new(usize::from(cfg.max_concurrent.max(1))),
        cfg,
        dedupe: StdMutex::new(SessionDedupe::default()),
        prompt_lock: Mutex::new(()),
        install_fn,
        prompt_fn,
    });
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut tasks: JoinSet<TaskResult> = JoinSet::new();
    let mut summary = WatchSummary::default();
    let mut ticker = tokio::time::interval(POLL_INTERVAL);

    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);
    loop {
        tokio::select! {
            biased;
            _ = &mut ctrl_c => break,
            _ = ticker.tick() => {}
        }
        match usbmux::list().await {
            Ok(devices) => {
                let present: HashSet<String> = devices.iter().map(|d| d.udid.clone()).collect();
                known.retain(|u| present.contains(u));
                for dev in devices {
                    if known.contains(&dev.udid) {
                        continue;
                    }
                    if dev.connection_type == ConnectionType::Wifi {
                        tracing::warn!(udid = %dev.udid, "ignoring Wi-Fi device; connect over USB");
                        // Remember it so we warn once per attach, not every poll.
                        known.insert(dev.udid.clone());
                        continue;
                    }
                    known.insert(dev.udid.clone());
                    tasks.spawn(handle_device(
                        Arc::clone(&shared),
                        dev.udid,
                        shutdown_rx.clone(),
                    ));
                }
            }
            Err(e) => tracing::warn!(error = %e, "usbmux poll failed"),
        }
        while let Some(joined) = tasks.try_join_next() {
            tally(&mut summary, joined);
        }
    }

    drop(ticker);
    let _ = shutdown_tx.send(true);
    while let Some(joined) = tasks.join_next().await {
        tally(&mut summary, joined);
    }
    Ok(summary)
}

fn tally(
    summary: &mut WatchSummary,
    joined: std::result::Result<TaskResult, tokio::task::JoinError>,
) {
    match joined {
        Ok(TaskResult::Done(InstallOutcome::Installed)) => summary.installed += 1,
        Ok(TaskResult::Done(InstallOutcome::Skipped)) => summary.skipped += 1,
        Ok(TaskResult::Done(InstallOutcome::Unsupported)) => summary.unsupported += 1,
        Ok(TaskResult::Done(InstallOutcome::Failed(_))) => summary.failed += 1,
        Ok(TaskResult::Cancelled) => summary.cancelled += 1,
        Err(e) => {
            tracing::error!(error = %e, "watch task panicked");
            summary.failed += 1;
        }
    }
}

async fn handle_device<F, Fut, P, PFut>(
    shared: Arc<Shared<F, P>>,
    udid: String,
    mut shutdown: watch::Receiver<bool>,
) -> TaskResult
where
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<InstallOutcome>> + Send + 'static,
    P: Fn(String, String) -> PFut + Send + Sync + 'static,
    PFut: Future<Output = bool> + Send + 'static,
{
    let decision = {
        let d = shared.dedupe.lock().expect("dedupe lock poisoned");
        decide_trust(&shared.cfg, &udid, &d)
    };
    match decision {
        TrustDecision::Dedupe(reason) => {
            tracing::info!(%udid, %reason, "skipping device");
            return TaskResult::Done(InstallOutcome::Skipped);
        }
        TrustDecision::Allow => {}
        TrustDecision::Prompt => {
            let trusted = tokio::select! {
                biased;
                _ = shutdown.wait_for(|s| *s) => return TaskResult::Cancelled,
                t = ask(&shared, &udid) => t,
            };
            if !trusted {
                shared
                    .dedupe
                    .lock()
                    .expect("dedupe lock poisoned")
                    .mark_rejected(&udid);
                return TaskResult::Done(InstallOutcome::Skipped);
            }
        }
    }

    let Ok(_permit) = shared.permits.acquire().await else {
        return TaskResult::Cancelled;
    };
    // Queued installs must not start new work once shutdown was requested.
    if *shutdown.borrow() {
        return TaskResult::Cancelled;
    }
    let outcome = match (shared.install_fn)(udid.clone()).await {
        Ok(o) => o,
        Err(e) => InstallOutcome::Failed(e.to_string()),
    };
    {
        let mut d = shared.dedupe.lock().expect("dedupe lock poisoned");
        match outcome {
            InstallOutcome::Installed => d.mark_installed(&udid),
            InstallOutcome::Skipped => d.mark_already_helpered(&udid),
            _ => {}
        }
    }
    TaskResult::Done(outcome)
}

/// Serialized operator prompt; at most one is live at a time.
async fn ask<F, P, PFut>(shared: &Shared<F, P>, udid: &str) -> bool
where
    P: Fn(String, String) -> PFut,
    PFut: Future<Output = bool>,
{
    let _guard = shared.prompt_lock.lock().await;
    let class = match usbmux::connect(udid).await {
        Ok(h) => lockdown::device_values(&h)
            .await
            .map_or_else(|_| "unknown".to_owned(), |v| v.device_class),
        Err(_) => "unknown".to_owned(),
    };
    (shared.prompt_fn)(udid.to_owned(), class).await
}
