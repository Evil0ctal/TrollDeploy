// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Pure application state and the UI-event protocol.
//!
//! All mutation goes through [`AppState::apply`], which is deliberately
//! free of egui and tokio so the state machine stays unit testable.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use trolldeploy_core::doctor::CheckRecord;
use trolldeploy_core::transport::usbmux::{ConnectionType, DeviceInfo};
use trolldeploy_provision::types::SetupGate;

use crate::provision_panel::{
    apply_event as apply_provision_event, ProvisionEvent, ProvisionState,
};

/// Per-run status of the right pane's install/uninstall flow.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum RunState {
    #[default]
    Idle,
    Running,
    Done {
        message: String,
        elapsed: Duration,
    },
}

/// A device entry rendered in the left pane.
///
/// Values we cannot read yet (version/class/support) stay `None` so the UI
/// can show "—" without extra sentinels.
#[derive(Debug, Clone)]
pub struct DeviceRow {
    pub udid: String,
    pub connection: ConnectionType,
    pub device_class: Option<String>,
    pub product_version: Option<String>,
    pub build_version: Option<String>,
    /// `Some(true)` when inside the supported build window;
    /// `Some(false)` when not; `None` before the detail probe runs.
    pub supported: Option<bool>,
    /// Timestamp of the most recent values update, for debug.
    pub last_updated: Option<Instant>,
}

impl DeviceRow {
    #[must_use]
    pub fn from_info(info: &DeviceInfo) -> Self {
        Self {
            udid: info.udid.clone(),
            connection: info.connection_type,
            device_class: None,
            product_version: None,
            build_version: None,
            supported: None,
            last_updated: None,
        }
    }

    /// Short 7-char UDID prefix for compact rows.
    #[must_use]
    pub fn short_udid(&self) -> String {
        self.udid.chars().take(7).collect()
    }
}

/// Values pulled from lockdownd, pushed back by a background worker.
#[derive(Debug, Clone)]
pub struct DeviceDetails {
    pub udid: String,
    pub device_class: String,
    pub product_version: String,
    pub build_version: String,
    pub supported: bool,
}

/// Helper-presence status the UI shows as a badge beside the selected device.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ProbeStatus {
    /// No probe has ever been attempted (or the entry is fresh).
    #[default]
    Unknown,
    /// A probe task is in flight.
    Probing,
    /// Probe succeeded and the helper is present.
    Installed,
    /// Probe succeeded and the helper is not present.
    NotInstalled,
    /// Probe failed; message is user-friendly, no sensitive data.
    Error(String),
}

/// Cached per-device probe outcome with the moment it was recorded.
#[derive(Debug, Clone)]
pub struct ProbeEntry {
    pub status: ProbeStatus,
    pub updated: Instant,
}

impl ProbeEntry {
    #[must_use]
    pub fn new(status: ProbeStatus) -> Self {
        Self {
            status,
            updated: Instant::now(),
        }
    }
}

/// Which batch action the user pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchKind {
    Install,
    Reinstall,
    Uninstall,
}

/// A terminal per-device outcome rendered in the batch log.
#[derive(Debug, Clone)]
pub struct BatchResult {
    pub udid: String,
    pub kind: BatchKind,
    pub message: String,
    pub success: bool,
    pub elapsed: Duration,
}

/// Running counters for the active or last batch run.
#[derive(Debug, Clone, Default)]
pub struct BatchSummary {
    pub total: usize,
    pub installed: usize,
    pub skipped: usize,
    pub failed: usize,
}

/// Messages the UI thread consumes in `update()`.
#[derive(Debug, Clone)]
pub enum UiEvent {
    /// Fresh device roster from the poller.
    DevicesRefreshed(Vec<DeviceInfo>),
    /// Lockdownd values for one device.
    DeviceDetails(DeviceDetails),
    /// Appending log line for the currently-running job.
    Log(String),
    /// Install/uninstall finished.
    JobFinished {
        udid: String,
        result: Result<String, String>,
        elapsed: Duration,
    },
    /// Doctor run kicked off; UI should clear old results and show spinner.
    DoctorStarted,
    /// Doctor run finished with a full set of check records.
    DoctorResults(Vec<CheckRecord>),
    /// Helper probe for `udid` has begun; UI should flip the badge to Probing.
    ProbeStarted { udid: String },
    /// Helper probe for `udid` has resolved.
    ProbeComplete { udid: String, status: ProbeStatus },
    /// A batch of per-device jobs has begun; `total` is the dispatched size.
    BatchStarted { total: usize },
    /// One device finished its batch job.
    BatchItemDone(BatchResult),
    /// The batch finished all its work (success or partial).
    BatchFinished,
    /// Provision-flow event (emitted by the provision worker).
    Provision(ProvisionEvent),
    /// Setup-Buddy gate + iOS support probe for `udid` resolved.
    SetupGate {
        udid: String,
        gate: SetupGate,
        ios_ok: bool,
    },
}

/// Shown when the selected device is outside the supported iOS window.
pub const UNSUPPORTED_IOS_MESSAGE: &str =
    "This iOS version is not supported. Provisioning works on iOS 15.2 through 17.0.x.";

/// Upper bound on the log buffer per device, in lines.
///
/// Prevents a long-running session from eating unbounded memory.
pub const LOG_CAP: usize = 5000;
/// When capped, drop this many lines from the front at a time.
pub const LOG_DRAIN_CHUNK: usize = 1000;

/// Append `line` to `log`, trimming from the front once `LOG_CAP` is hit.
pub fn push_log(log: &mut Vec<String>, line: String) {
    log.push(line);
    if log.len() > LOG_CAP {
        log.drain(..LOG_DRAIN_CHUNK);
    }
}

/// Freshness window for cached probe results; past this we re-probe.
pub const PROBE_STALE_AFTER: Duration = Duration::from_secs(60);
/// Upper bound on the batch log so a huge run cannot balloon memory.
pub const BATCH_LOG_CAP: usize = 500;

/// Core, egui-free application state.
#[derive(Debug, Default)]
pub struct AppState {
    pub devices: Vec<DeviceRow>,
    pub selected: Option<String>,
    pub log: Vec<String>,
    pub run: RunState,
    /// UDID the current running job belongs to.
    pub running_for: Option<String>,
    /// Whether a Doctor run is in flight.
    pub doctor_running: bool,
    /// Latest Doctor results, in the order `run_checks` emits them.
    pub doctor_results: Vec<CheckRecord>,
    /// Checked UDIDs for batch operations. Row focus is separate; a
    /// checkbox click toggles membership here without changing `selected`.
    pub checked: HashSet<String>,
    /// Latest probe outcome per device, keyed by UDID.
    pub probe_status: HashMap<String, ProbeEntry>,
    /// True while a batch run is in flight.
    pub batch_running: bool,
    /// Counters for the active or most-recent batch.
    pub batch_summary: BatchSummary,
    /// Terminal outcomes for the current or most-recent batch, in arrival
    /// order; the UI may sort by UDID at render time.
    pub batch_log: Vec<BatchResult>,
    /// Provision panel flow state.
    pub provision: ProvisionState,
    /// Device the current provision flow is bound to. Scopes the flow so a
    /// terminal `Done`/`Failed` for one device never strands another, and so a
    /// resume dispatches to the device Stage A supervised, not the live
    /// selection. `None` until a device is first selected.
    pub provision_udid: Option<String>,
    /// Saved Wi-Fi networks (metadata only; secrets stay in the keychain).
    pub saved_wifi: Vec<crate::wifi_store::SavedWifiMeta>,
    /// Last Wi-Fi load/add/remove error, shown in the Provision panel. Never
    /// carries a password (the secret only ever reaches the keychain).
    pub wifi_error: Option<String>,
}

impl AppState {
    /// Apply one UI event to the state. Pure — no I/O, no egui.
    pub fn apply(&mut self, ev: UiEvent) {
        match ev {
            UiEvent::DevicesRefreshed(infos) => self.reconcile_devices(&infos),
            UiEvent::DeviceDetails(details) => self.merge_details(details),
            UiEvent::Log(line) => push_log(&mut self.log, line),
            UiEvent::JobFinished {
                udid,
                result,
                elapsed,
            } => {
                let only_for_current = self
                    .running_for
                    .as_deref()
                    .is_none_or(|r| r == udid.as_str());
                if only_for_current {
                    let message = match &result {
                        Ok(msg) => format!("Last: {msg}"),
                        Err(err) => format!("Last: Failed: {err}"),
                    };
                    push_log(
                        &mut self.log,
                        match &result {
                            Ok(msg) => format!("[done] {msg}"),
                            Err(err) => format!("[error] {err}"),
                        },
                    );
                    self.run = RunState::Done { message, elapsed };
                    self.running_for = None;
                }
            }
            UiEvent::DoctorStarted => {
                self.doctor_running = true;
                self.doctor_results.clear();
            }
            UiEvent::DoctorResults(records) => {
                self.doctor_running = false;
                self.doctor_results = records;
            }
            UiEvent::ProbeStarted { udid } => {
                self.probe_status
                    .insert(udid, ProbeEntry::new(ProbeStatus::Probing));
            }
            UiEvent::ProbeComplete { udid, status } => {
                self.probe_status.insert(udid, ProbeEntry::new(status));
            }
            UiEvent::BatchStarted { total } => {
                self.batch_running = true;
                self.batch_summary = BatchSummary {
                    total,
                    ..BatchSummary::default()
                };
                self.batch_log.clear();
            }
            UiEvent::BatchItemDone(result) => {
                if result.success {
                    if result.message.to_lowercase().contains("skip") {
                        self.batch_summary.skipped += 1;
                    } else {
                        self.batch_summary.installed += 1;
                    }
                } else {
                    self.batch_summary.failed += 1;
                }
                if self.batch_log.len() >= BATCH_LOG_CAP {
                    self.batch_log.remove(0);
                }
                // Refresh the per-device probe entry so the badge updates
                // after a batch Install/Reinstall/Uninstall without a
                // separate selection-change probe.
                if result.success {
                    let status = match result.kind {
                        BatchKind::Install | BatchKind::Reinstall => ProbeStatus::Installed,
                        BatchKind::Uninstall => ProbeStatus::NotInstalled,
                    };
                    self.probe_status
                        .insert(result.udid.clone(), ProbeEntry::new(status));
                }
                self.batch_log.push(result);
            }
            UiEvent::BatchFinished => {
                self.batch_running = false;
            }
            UiEvent::Provision(ev) => apply_provision_event(&mut self.provision, ev),
            UiEvent::SetupGate { udid, gate, ios_ok } => {
                // Stale probe for a device that is no longer selected, or a probe
                // landing mid-flow, must not touch the panel.
                if self.selected.as_deref() != Some(udid.as_str()) || self.provision.is_busy() {
                    return;
                }
                let ev = if ios_ok {
                    ProvisionEvent::GateProbed(gate)
                } else {
                    ProvisionEvent::Failed(UNSUPPORTED_IOS_MESSAGE.to_owned())
                };
                apply_provision_event(&mut self.provision, ev);
            }
        }
    }

    /// True when the cached probe for `udid` is older than
    /// [`PROBE_STALE_AFTER`] or missing. Probing entries are never stale.
    #[must_use]
    pub fn needs_probe(&self, udid: &str) -> bool {
        match self.probe_status.get(udid) {
            None => true,
            Some(entry) => {
                !matches!(entry.status, ProbeStatus::Probing)
                    && entry.updated.elapsed() >= PROBE_STALE_AFTER
            }
        }
    }

    /// Toggle checkbox membership for `udid`.
    pub fn toggle_checked(&mut self, udid: &str) {
        if self.checked.contains(udid) {
            self.checked.remove(udid);
        } else {
            self.checked.insert(udid.to_owned());
        }
    }

    /// Replace `checked` with all currently attached UDIDs.
    pub fn check_all(&mut self) {
        self.checked = self.devices.iter().map(|d| d.udid.clone()).collect();
    }

    /// Clear every checkbox.
    pub fn uncheck_all(&mut self) {
        self.checked.clear();
    }

    /// Invert checkbox membership over the attached device list.
    pub fn invert_checked(&mut self) {
        let mut next: HashSet<String> = HashSet::with_capacity(self.devices.len());
        for row in &self.devices {
            if !self.checked.contains(&row.udid) {
                next.insert(row.udid.clone());
            }
        }
        self.checked = next;
    }

    /// Replace the device list while preserving per-row detail we already
    /// know. New USB devices slot in at the end in usbmuxd order.
    fn reconcile_devices(&mut self, infos: &[DeviceInfo]) {
        let mut next: Vec<DeviceRow> = Vec::with_capacity(infos.len());
        for info in infos {
            if let Some(existing) = self.devices.iter().find(|d| d.udid == info.udid) {
                let mut row = existing.clone();
                row.connection = info.connection_type;
                next.push(row);
            } else {
                next.push(DeviceRow::from_info(info));
            }
        }
        // If the selection has disappeared, drop it so the right pane goes
        // blank rather than referring to a ghost.
        if let Some(sel) = &self.selected {
            if !next.iter().any(|d| &d.udid == sel) {
                self.selected = None;
            }
        }
        let present: HashSet<&str> = next.iter().map(|d| d.udid.as_str()).collect();
        self.checked.retain(|u| present.contains(u.as_str()));
        self.probe_status
            .retain(|u, _| present.contains(u.as_str()));
        // Drop a provision binding whose device unplugged, unless a flow is
        // mid-run (then its worker surfaces the failure); otherwise the panel
        // would keep showing a ghost device's flow.
        if let Some(pu) = self.provision_udid.clone() {
            if !present.contains(pu.as_str()) && !self.provision.is_busy() {
                self.provision_udid = None;
                self.provision = ProvisionState::default();
            }
        }
        self.devices = next;
    }

    fn merge_details(&mut self, details: DeviceDetails) {
        if let Some(row) = self.devices.iter_mut().find(|d| d.udid == details.udid) {
            row.device_class = Some(details.device_class);
            row.product_version = Some(details.product_version);
            row.build_version = Some(details.build_version);
            row.supported = Some(details.supported);
            row.last_updated = Some(Instant::now());
        }
    }

    /// The currently-selected device row, if any.
    #[must_use]
    pub fn selected_row(&self) -> Option<&DeviceRow> {
        let sel = self.selected.as_deref()?;
        self.devices.iter().find(|d| d.udid == sel)
    }

    /// Bind the provision flow to `udid` when no flow is in progress.
    ///
    /// Returns `true` when it (re)bound to a different device and reset the
    /// flow, so the caller can refresh that device's Setup-Buddy gate. A flow
    /// that is mid-run (`is_busy`) is left untouched: it stays locked to its own
    /// device, so switching the list selection can neither strand a fresh device
    /// nor hijack an in-flight flow (resume still targets the bound device).
    pub fn rebind_provision(&mut self, udid: &str) -> bool {
        if self.provision.is_busy() || self.provision_udid.as_deref() == Some(udid) {
            return false;
        }
        self.provision = ProvisionState::default();
        self.provision_udid = Some(udid.to_owned());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb(udid: &str) -> DeviceInfo {
        DeviceInfo {
            udid: udid.to_string(),
            connection_type: ConnectionType::Usb,
        }
    }

    #[test]
    fn setup_gate_event_blocks_activated_selected_device_only() {
        use crate::provision_panel::ProvisionState;
        let gate = || SetupGate::AlreadyActivated("Activated".into());
        let mut s = AppState {
            selected: Some("A".into()),
            ..Default::default()
        };
        s.apply(UiEvent::SetupGate {
            udid: "B".into(),
            gate: gate(),
            ios_ok: true,
        });
        assert_eq!(s.provision, ProvisionState::AwaitingConsent);
        s.apply(UiEvent::SetupGate {
            udid: "A".into(),
            gate: gate(),
            ios_ok: true,
        });
        assert!(matches!(s.provision, ProvisionState::GateBlocked { .. }));
    }

    #[test]
    fn done_device_then_fresh_device_is_not_stranded() {
        use crate::provision_panel::{ProvisionEvent, ProvisionState};
        // Device A has been provisioned to completion.
        let mut s = AppState {
            selected: Some("A".into()),
            provision_udid: Some("A".into()),
            provision: ProvisionState::Done {
                summary: "A's summary".into(),
            },
            ..Default::default()
        };
        // Operator selects a different, freshly-erased device B. The app rebinds
        // the flow to B (it is not busy), resetting the stale Done state.
        s.selected = Some("B".into());
        assert!(s.rebind_provision("B"));
        assert_eq!(s.provision_udid.as_deref(), Some("B"));
        assert_eq!(s.provision, ProvisionState::default());
        // B's gate probe then lands: a fresh device must be usable, not stranded.
        s.apply(UiEvent::SetupGate {
            udid: "B".into(),
            gate: SetupGate::FreshUnactivated,
            ios_ok: true,
        });
        assert_eq!(s.provision, ProvisionState::AwaitingConsent);
        // And consent moves it to a provisionable state (no app restart needed).
        apply_provision_event(&mut s.provision, ProvisionEvent::ConsentChanged(true));
        assert_eq!(s.provision, ProvisionState::Idle);
    }

    #[test]
    fn rebind_leaves_busy_flow_locked_to_its_device() {
        use crate::provision_panel::ProvisionState;
        let mut s = AppState {
            selected: Some("A".into()),
            provision_udid: Some("A".into()),
            provision: ProvisionState::AwaitingResume {
                instruction: "tap".into(),
            },
            ..Default::default()
        };
        // Selecting B mid-flow must not rebind or reset: A's resume still targets A.
        assert!(!s.rebind_provision("B"));
        assert_eq!(s.provision_udid.as_deref(), Some("A"));
        assert!(matches!(s.provision, ProvisionState::AwaitingResume { .. }));
    }

    #[test]
    fn setup_gate_event_unsupported_ios_fails() {
        use crate::provision_panel::ProvisionState;
        let mut s = AppState {
            selected: Some("A".into()),
            ..Default::default()
        };
        s.apply(UiEvent::SetupGate {
            udid: "A".into(),
            gate: SetupGate::FreshUnactivated,
            ios_ok: false,
        });
        assert!(matches!(s.provision, ProvisionState::Failed { .. }));
    }

    #[test]
    fn push_log_caps_length() {
        let mut v: Vec<String> = Vec::new();
        for i in 0..(LOG_CAP + LOG_DRAIN_CHUNK + 5) {
            push_log(&mut v, format!("{i}"));
        }
        assert!(v.len() <= LOG_CAP);
    }

    #[test]
    fn apply_log_appends() {
        let mut s = AppState::default();
        s.apply(UiEvent::Log("hello".into()));
        assert_eq!(s.log, vec!["hello".to_string()]);
    }

    #[test]
    fn apply_devices_preserves_detail() {
        let mut s = AppState::default();
        s.apply(UiEvent::DevicesRefreshed(vec![usb("A")]));
        s.apply(UiEvent::DeviceDetails(DeviceDetails {
            udid: "A".into(),
            device_class: "iPhone".into(),
            product_version: "17.0".into(),
            build_version: "21A329".into(),
            supported: true,
        }));
        s.apply(UiEvent::DevicesRefreshed(vec![usb("A"), usb("B")]));
        let a = s.devices.iter().find(|d| d.udid == "A").unwrap();
        assert_eq!(a.product_version.as_deref(), Some("17.0"));
    }

    #[test]
    fn apply_devices_drops_stale_selection() {
        let mut s = AppState::default();
        s.apply(UiEvent::DevicesRefreshed(vec![usb("A")]));
        s.selected = Some("A".into());
        s.apply(UiEvent::DevicesRefreshed(vec![usb("B")]));
        assert!(s.selected.is_none());
    }

    #[test]
    fn apply_job_finished_marks_done() {
        let mut s = AppState {
            running_for: Some("A".into()),
            run: RunState::Running,
            ..Default::default()
        };
        s.apply(UiEvent::JobFinished {
            udid: "A".into(),
            result: Ok("Installed".into()),
            elapsed: Duration::from_millis(1200),
        });
        match &s.run {
            RunState::Done { message, .. } => assert!(message.contains("Installed")),
            other => panic!("expected Done, got {other:?}"),
        }
        assert!(s.running_for.is_none());
    }

    #[test]
    fn job_finished_for_other_udid_is_ignored() {
        let mut s = AppState {
            running_for: Some("A".into()),
            run: RunState::Running,
            ..Default::default()
        };
        s.apply(UiEvent::JobFinished {
            udid: "B".into(),
            result: Ok("ignored".into()),
            elapsed: Duration::from_millis(1),
        });
        assert_eq!(s.run, RunState::Running);
        assert_eq!(s.running_for.as_deref(), Some("A"));
    }

    #[test]
    fn device_row_short_udid_truncates() {
        let row = DeviceRow::from_info(&usb("abcdefghij"));
        assert_eq!(row.short_udid(), "abcdefg");
    }

    #[test]
    fn probe_status_defaults_to_unknown_absent() {
        let s = AppState::default();
        assert!(!s.probe_status.contains_key("A"));
        // needs_probe should be true for an unknown device so the UI kicks one.
        assert!(s.needs_probe("A"));
    }

    #[test]
    fn toggling_checkbox_adds_then_removes() {
        let mut s = AppState::default();
        s.apply(UiEvent::DevicesRefreshed(vec![usb("A"), usb("B")]));
        s.toggle_checked("A");
        assert!(s.checked.contains("A"));
        assert_eq!(s.checked.len(), 1);
        s.toggle_checked("A");
        assert!(!s.checked.contains("A"));
    }

    #[test]
    fn invert_selection_flips_membership() {
        let mut s = AppState::default();
        s.apply(UiEvent::DevicesRefreshed(vec![
            usb("A"),
            usb("B"),
            usb("C"),
        ]));
        s.toggle_checked("A");
        s.invert_checked();
        assert!(!s.checked.contains("A"));
        assert!(s.checked.contains("B"));
        assert!(s.checked.contains("C"));
    }

    #[test]
    fn reconcile_drops_checks_for_gone_devices() {
        let mut s = AppState::default();
        s.apply(UiEvent::DevicesRefreshed(vec![usb("A"), usb("B")]));
        s.toggle_checked("A");
        s.toggle_checked("B");
        s.apply(UiEvent::DevicesRefreshed(vec![usb("A")]));
        assert!(s.checked.contains("A"));
        assert!(!s.checked.contains("B"));
    }

    #[test]
    fn probe_complete_records_status() {
        let mut s = AppState::default();
        s.apply(UiEvent::DevicesRefreshed(vec![usb("A")]));
        s.apply(UiEvent::ProbeStarted { udid: "A".into() });
        assert!(matches!(
            s.probe_status.get("A").map(|e| &e.status),
            Some(ProbeStatus::Probing)
        ));
        s.apply(UiEvent::ProbeComplete {
            udid: "A".into(),
            status: ProbeStatus::Installed,
        });
        assert!(matches!(
            s.probe_status.get("A").map(|e| &e.status),
            Some(ProbeStatus::Installed)
        ));
        // Not stale immediately after recording.
        assert!(!s.needs_probe("A"));
    }

    #[test]
    fn batch_summary_counts_results() {
        let mut s = AppState::default();
        s.apply(UiEvent::BatchStarted { total: 3 });
        s.apply(UiEvent::BatchItemDone(BatchResult {
            udid: "A".into(),
            kind: BatchKind::Install,
            message: "Installed".into(),
            success: true,
            elapsed: Duration::from_millis(100),
        }));
        s.apply(UiEvent::BatchItemDone(BatchResult {
            udid: "B".into(),
            kind: BatchKind::Install,
            message: "Skipped (helper already present)".into(),
            success: true,
            elapsed: Duration::from_millis(50),
        }));
        s.apply(UiEvent::BatchItemDone(BatchResult {
            udid: "C".into(),
            kind: BatchKind::Install,
            message: "Boom".into(),
            success: false,
            elapsed: Duration::from_millis(10),
        }));
        s.apply(UiEvent::BatchFinished);
        assert_eq!(s.batch_summary.installed, 1);
        assert_eq!(s.batch_summary.skipped, 1);
        assert_eq!(s.batch_summary.failed, 1);
        assert_eq!(s.batch_log.len(), 3);
        assert!(!s.batch_running);
    }
}
