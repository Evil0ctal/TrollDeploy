// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Pure application state and the UI-event protocol.
//!
//! All mutation goes through [`AppState::apply`], which is deliberately
//! free of egui and tokio so the state machine stays unit testable.

use std::time::{Duration, Instant};

use trolldeploy_core::doctor::CheckRecord;
use trolldeploy_core::transport::usbmux::{ConnectionType, DeviceInfo};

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
}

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
        }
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
}
