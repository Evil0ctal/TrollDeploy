// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! NDJSON event emitter for `--json` mode.
//!
//! Every line is a single JSON object:
//! `{"schema_version":1,"ts":"<RFC3339 ms>","udid":"<7hex>","event":"<name>", ...}`.
//! The summary event carries no `udid`.

use std::io::Write;
use std::sync::Mutex;

use chrono::{SecondsFormat, Utc};
use serde_json::{json, Map, Value};

use crate::error::Error;

/// Wire schema version stamped on every line.
pub const SCHEMA_VERSION: u32 = 1;

/// Number of UDID characters kept in the short form.
const SHORT_UDID_LEN: usize = 7;

/// A per-device pipeline event. Open set: new variants may be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event<'a> {
    PairCheck {
        status: &'a str,
    },
    ProbeResult {
        already_installed: bool,
    },
    SkippedAlreadyInstalled {
        app: &'a str,
    },
    AppResolved {
        app: &'a str,
        via: &'a str,
    },
    RestoreStart,
    RestoreComplete,
    /// Post-restore verification result. `confirmed` is true only when the
    /// target container positively holds the helper; false means the install
    /// proceeded but could not be positively confirmed (unverified).
    RestoreVerified {
        confirmed: bool,
    },
    Installed {
        elapsed_ms: u64,
    },
    Failed {
        error: &'a str,
        classified: &'a str,
    },
    /// Outcome of an `uninstall` device check (`clean`, `needs_appstore_redownload`, `unsupported`).
    UninstallCheck {
        outcome: &'a str,
    },
}

/// Final batch counters, emitted as the `summary` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SummaryCounts {
    pub total: u32,
    pub installed: u32,
    pub skipped: u32,
    pub failed: u32,
    pub unsupported: u32,
}

/// Final `uninstall` counters, emitted as the `summary` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UninstallSummaryCounts {
    pub total: u32,
    pub clean: u32,
    pub needs_appstore_redownload: u32,
    pub failed: u32,
    pub unsupported: u32,
}

/// Thread-safe NDJSON writer, or a no-op when disabled.
pub struct Emitter {
    sink: Option<Mutex<Box<dyn Write + Send>>>,
}

impl std::fmt::Debug for Emitter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Emitter")
            .field("enabled", &self.sink.is_some())
            .finish()
    }
}

impl Emitter {
    /// Emit NDJSON lines to stdout.
    #[must_use]
    pub fn stdout_json() -> Self {
        Self::into_writer(std::io::stdout())
    }

    /// An emitter whose calls are all no-ops.
    #[must_use]
    pub fn disabled() -> Self {
        Self { sink: None }
    }

    /// Emit NDJSON lines to an arbitrary writer (used by tests).
    #[must_use]
    pub fn into_writer<W: Write + Send + 'static>(w: W) -> Self {
        Self {
            sink: Some(Mutex::new(Box::new(w))),
        }
    }

    /// Whether this emitter writes anything.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.sink.is_some()
    }

    /// Emit one per-device event.
    pub fn emit(&self, udid: &str, event: Event<'_>) {
        if self.sink.is_none() {
            return;
        }
        let (kind, payload) = event_kind_and_payload(&event);
        let short = udid.get(..SHORT_UDID_LEN).unwrap_or(udid);
        self.write_line(&build_line(Some(short), kind, payload));
    }

    /// Emit the batch summary event.
    pub fn summary(&self, counts: SummaryCounts) {
        if self.sink.is_none() {
            return;
        }
        let payload = json!({
            "total": counts.total,
            "installed": counts.installed,
            "skipped": counts.skipped,
            "failed": counts.failed,
            "unsupported": counts.unsupported,
        });
        self.write_line(&build_line(None, "summary", payload));
    }

    /// Emit the `uninstall` batch summary event.
    pub fn uninstall_summary(&self, counts: UninstallSummaryCounts) {
        if self.sink.is_none() {
            return;
        }
        let payload = json!({
            "total": counts.total,
            "clean": counts.clean,
            "needs_appstore_redownload": counts.needs_appstore_redownload,
            "failed": counts.failed,
            "unsupported": counts.unsupported,
        });
        self.write_line(&build_line(None, "summary", payload));
    }

    fn write_line(&self, line: &Value) {
        let Some(sink) = &self.sink else { return };
        // A poisoned lock only means another writer panicked mid-line; keep going.
        let mut w = sink
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Telemetry must never abort an install; a broken pipe is dropped.
        if writeln!(w, "{line}").is_ok() {
            let _ = w.flush();
        }
    }
}

/// Assemble the envelope with the payload's fields merged in.
fn build_line(udid: Option<&str>, kind: &str, payload: Value) -> Value {
    let mut obj = Map::new();
    obj.insert("schema_version".into(), json!(SCHEMA_VERSION));
    obj.insert(
        "ts".into(),
        json!(Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)),
    );
    if let Some(u) = udid {
        obj.insert("udid".into(), json!(u));
    }
    obj.insert("event".into(), json!(kind));
    if let Value::Object(extra) = payload {
        for (k, v) in extra {
            obj.insert(k, v);
        }
    }
    Value::Object(obj)
}

/// Discriminant string plus the variant's extra fields.
fn event_kind_and_payload(event: &Event<'_>) -> (&'static str, Value) {
    match *event {
        Event::PairCheck { status } => ("pair_check", json!({ "status": status })),
        Event::ProbeResult { already_installed } => (
            "probe_result",
            json!({ "already_installed": already_installed }),
        ),
        Event::SkippedAlreadyInstalled { app } => {
            ("skipped_already_installed", json!({ "app": app }))
        }
        Event::AppResolved { app, via } => ("app_resolved", json!({ "app": app, "via": via })),
        Event::RestoreStart => ("restore_start", json!({})),
        Event::RestoreComplete => ("restore_complete", json!({})),
        Event::RestoreVerified { confirmed } => {
            ("restore_verified", json!({ "confirmed": confirmed }))
        }
        Event::Installed { elapsed_ms } => ("installed", json!({ "elapsed_ms": elapsed_ms })),
        Event::Failed { error, classified } => (
            "failed",
            json!({ "error": error, "classified": classified }),
        ),
        Event::UninstallCheck { outcome } => ("uninstall_check", json!({ "outcome": outcome })),
    }
}

/// Coarse error class for the `failed` event.
#[must_use]
pub fn classify_error(e: &Error) -> &'static str {
    match e {
        Error::Transport(_) => "transport",
        Error::Lockdown(_) => "lockdown",
        Error::Unsupported { .. } => "unsupported",
        Error::Unpaired { .. } => "unpaired",
        Error::AppNotFound { .. }
        | Error::BlockedApp { .. }
        | Error::NoSuitableApp { .. }
        | Error::AppNotRemovable { .. }
        | Error::AppListUnavailable => "app",
        Error::HelperMismatch { .. } => "helper",
        Error::RestoreNotApplied { .. } => "restore",
        Error::Io(_) => "io",
        Error::Http(_) => "http",
        Error::Plist(_) => "plist",
        Error::ConfigParse { .. } => "config",
        Error::WatchCancelled | Error::FindMyEnabled => "other",
    }
}
