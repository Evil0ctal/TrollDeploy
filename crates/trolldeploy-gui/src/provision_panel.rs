// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Right pane "Provision" tab: Setup-Buddy gate, mandatory banner consent,
//! and the two-stage (supervise + reboot, one tap, install helper) flow.

use eframe::egui;
use trolldeploy_provision::supervise::{ProvisionReport, ProvisionStage};
use trolldeploy_provision::types::{SetupGate, WifiEncryption};

use crate::state::AppState;
use crate::wifi_store::{add_saved, refresh_into, remove_saved, SavedWifiMeta};

/// One-tap instruction shown while waiting for the operator.
pub const ONE_TAP_INSTRUCTION: &str = "On the device, press Next (or Continue) once on the \
Wi-Fi screen. When the device reaches the Home screen, press Continue below.";

/// Progress of the two-stage provisioning flow.
///
/// `AwaitingConsent` means the banner consent has not been given;
/// `Idle` means consent is given and Provision may start.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ProvisionState {
    Idle,
    GateBlocked {
        reason: String,
        consented: bool,
    },
    #[default]
    AwaitingConsent,
    Activating,
    Supervising,
    PushingProfiles,
    Rebooting,
    AwaitingResume {
        instruction: String,
    },
    InstallingHelper,
    Done {
        summary: String,
    },
    /// `consented`: whether consent stood at failure, so retry can't skip the gate.
    Failed {
        message: String,
        consented: bool,
    },
}

/// Events shared between the panel and the worker.
#[derive(Debug, Clone)]
pub enum ProvisionEvent {
    GateProbed(SetupGate),
    ConsentChanged(bool),
    Start,
    Stage(ProvisionStage),
    StageAComplete(ProvisionReport),
    Resume,
    Done(ProvisionReport),
    Failed(String),
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

fn summarize(report: &ProvisionReport) -> String {
    let yn = yes_no;
    format!(
        "Activated: {}; supervised: {}; Wi-Fi profile: {}; update deferral: {}; helper installed: {}",
        yn(report.activated),
        yn(report.supervised),
        yn(report.wifi_installed),
        yn(report.deferral_installed),
        yn(report.helper_installed),
    )
}

impl ProvisionState {
    /// True while a flow is running or awaiting the operator's tap, so a fresh
    /// gate probe must not disturb it (post-Stage-A the device reads "activated").
    #[must_use]
    pub fn is_busy(&self) -> bool {
        is_active(self) || matches!(self, Self::AwaitingResume { .. })
    }
}

/// Whether banner consent stands in `state`.
fn consented(state: &ProvisionState) -> bool {
    match state {
        ProvisionState::AwaitingConsent => false,
        ProvisionState::GateBlocked { consented, .. }
        | ProvisionState::Failed { consented, .. } => *consented,
        _ => true,
    }
}

/// True for the states that are actively provisioning the device.
fn is_active(state: &ProvisionState) -> bool {
    use ProvisionState as S;
    matches!(
        state,
        S::Activating | S::Supervising | S::PushingProfiles | S::Rebooting | S::InstallingHelper
    )
}

/// Pure state transition for the Provision panel.
///
/// This reducer is the source of truth for consent: no event can move an
/// unconsented state into an active/provisioning state.
pub fn apply_event(state: &mut ProvisionState, event: ProvisionEvent) {
    use ProvisionState as S;
    let has_consent = consented(state);
    let next = match (&*state, event) {
        (_, ProvisionEvent::Failed(message)) => Some(S::Failed {
            message,
            consented: has_consent,
        }),
        (_, ProvisionEvent::GateProbed(SetupGate::AlreadyActivated(reason))) => {
            Some(S::GateBlocked {
                reason,
                consented: has_consent,
            })
        }
        (S::GateBlocked { consented, .. }, ProvisionEvent::GateProbed(_)) => Some(if *consented {
            S::Idle
        } else {
            S::AwaitingConsent
        }),
        // Defense in depth: a fresh/resumable gate probe reaching a terminal
        // state must never strand the panel (the pre-fix dead-end). Return to
        // AwaitingConsent — consent is re-confirmed per device. The AppState
        // device-scoping reset is the primary path; this guarantees no dead-end
        // regardless of how the probe is delivered.
        (
            S::Done { .. } | S::Failed { .. },
            ProvisionEvent::GateProbed(SetupGate::FreshUnactivated | SetupGate::Resumable(_)),
        ) => Some(S::AwaitingConsent),
        (S::AwaitingConsent, ProvisionEvent::ConsentChanged(true)) => Some(S::Idle),
        (S::Idle, ProvisionEvent::ConsentChanged(false)) => Some(S::AwaitingConsent),
        (S::Failed { message, .. }, ProvisionEvent::ConsentChanged(c)) => Some(S::Failed {
            message: message.clone(),
            consented: c,
        }),
        (S::GateBlocked { reason, .. }, ProvisionEvent::ConsentChanged(c)) => {
            Some(S::GateBlocked {
                reason: reason.clone(),
                consented: c,
            })
        }
        (
            S::Idle
            | S::Failed {
                consented: true, ..
            },
            ProvisionEvent::Start,
        ) => Some(S::Activating),
        (
            S::Failed {
                consented: false, ..
            },
            ProvisionEvent::Start,
        ) => Some(S::AwaitingConsent),
        (S::AwaitingConsent, ProvisionEvent::Start) => Some(S::AwaitingConsent),
        (cur, ProvisionEvent::Stage(stage)) if is_active(cur) => match stage {
            ProvisionStage::Preflight | ProvisionStage::Activating => Some(S::Activating),
            ProvisionStage::Supervising => Some(S::Supervising),
            ProvisionStage::PushingProfiles => Some(S::PushingProfiles),
            ProvisionStage::Rebooting => Some(S::Rebooting),
            ProvisionStage::InstallingHelper | ProvisionStage::Postflight => {
                Some(S::InstallingHelper)
            }
            ProvisionStage::Done => Some(S::Done {
                summary: "Provisioning finished.".to_owned(),
            }),
        },
        (cur, ProvisionEvent::StageAComplete(report)) if is_active(cur) => {
            Some(S::AwaitingResume {
                instruction: format!(
                    "Supervised: {}; Wi-Fi profile: {}. {ONE_TAP_INSTRUCTION}",
                    yes_no(report.supervised),
                    yes_no(report.wifi_installed),
                ),
            })
        }
        (S::AwaitingResume { .. }, ProvisionEvent::Resume) => Some(S::InstallingHelper),
        (cur, ProvisionEvent::Done(report)) if is_active(cur) => Some(S::Done {
            summary: summarize(&report),
        }),
        _ => None,
    };
    if let Some(next) = next {
        *state = next;
    }
}

/// Worker boundary; implemented over Stage A / Stage B by the provision worker.
pub trait ProvisionWorker {
    /// Stage A: supervise + reboot, optionally pushing the named saved Wi-Fi.
    fn start(&self, udid: &str, ssid: Option<&str>, consent: bool);
    /// Stage B (`--resume`): install the helper after the one device tap.
    fn resume(&self, udid: &str, ssid: Option<&str>);
}

/// Device a flow action (Stage A start, resume) targets: the flow's bound
/// device (`provision_udid`), never the live list selection. This is what keeps
/// a resume aimed at the device Stage A supervised even if the operator clicks
/// another device mid-flow (finding F1).
#[must_use]
pub fn flow_target(state: &AppState) -> Option<String> {
    state.provision_udid.clone()
}

/// Encryption choices offered in the add-network form, in UI order.
const WIFI_ENCRYPTIONS: [WifiEncryption; 6] = [
    WifiEncryption::Wpa2,
    WifiEncryption::Wpa3,
    WifiEncryption::Wpa,
    WifiEncryption::Wep,
    WifiEncryption::None,
    WifiEncryption::Any,
];

fn encryption_label(e: WifiEncryption) -> &'static str {
    match e {
        WifiEncryption::None => "Open (no password)",
        WifiEncryption::Wep => "WEP",
        WifiEncryption::Wpa => "WPA",
        WifiEncryption::Wpa2 => "WPA2",
        WifiEncryption::Wpa3 => "WPA3",
        WifiEncryption::Any => "Any",
    }
}

/// UI-only panel state (the flow state lives in `AppState::provision`).
#[derive(Debug)]
pub struct ProvisionPanel {
    /// Banner-consent checkbox; reset per bound device so each device confirms.
    consent: bool,
    /// Saved network selected to pre-join (by SSID), or `None` for no Wi-Fi.
    ssid: Option<String>,
    /// The device `consent`/`ssid` were last synced to; detects a device change.
    bound_udid: Option<String>,
    /// Add-network form: SSID being entered.
    new_ssid: String,
    /// Add-network form: password being entered (masked; keychain-only).
    new_password: String,
    /// Add-network form: chosen encryption.
    new_encryption: WifiEncryption,
}

impl Default for ProvisionPanel {
    fn default() -> Self {
        Self {
            consent: false,
            ssid: None,
            bound_udid: None,
            new_ssid: String::new(),
            new_password: String::new(),
            new_encryption: WifiEncryption::Wpa2,
        }
    }
}

impl ProvisionPanel {
    /// Render the panel; button presses go to `worker`.
    pub fn render(
        &mut self,
        ui: &mut egui::Ui,
        state: &mut AppState,
        worker: &dyn ProvisionWorker,
    ) {
        ui.heading("Provision");
        // Operate on the flow's bound device, not the live selection, so a
        // resume cannot be misdirected if the operator clicks another device
        // mid-flow (F1). When no flow is busy, `provision_udid` tracks the
        // selection (kept in sync by the app each frame).
        let Some(udid) = flow_target(state) else {
            ui.label(
                egui::RichText::new("Select a device on the left.")
                    .italics()
                    .weak(),
            );
            return;
        };
        // A change of bound device resets the per-device UI: each device must
        // re-confirm the supervision banner consent.
        if self.bound_udid.as_deref() != Some(udid.as_str()) {
            self.bound_udid = Some(udid.clone());
            self.consent = false;
        }
        ui.label(format!(
            "Device: {}",
            udid.chars().take(7).collect::<String>()
        ));
        ui.add_space(6.0);

        if let ProvisionState::GateBlocked { reason, .. } = &state.provision {
            ui.colored_label(
                egui::Color32::from_rgb(0xb2, 0x22, 0x22),
                format!(
                    "This device is already set up ({reason}). Provisioning only works on a \
                     freshly erased device at the Setup Assistant."
                ),
            );
            return;
        }

        self.render_wifi(ui, state);
        ui.add_space(6.0);
        self.render_consent(ui, state);
        ui.add_space(6.0);
        self.render_progress(ui, state, &udid, worker);
    }

    fn render_wifi(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.strong("Wi-Fi network");
        if let Some(err) = &state.wifi_error {
            ui.colored_label(egui::Color32::from_rgb(0xb2, 0x22, 0x22), err);
        }

        // Defer the mutating actions until after the read-only combo closure so
        // they do not fight the borrow of `state.saved_wifi`.
        let mut remove_ssid: Option<String> = None;
        let mut do_add = false;

        if state.saved_wifi.is_empty() {
            ui.label(
                egui::RichText::new("No saved networks. Add one below (or via the CLI).")
                    .italics()
                    .weak(),
            );
        } else {
            let current = self.ssid.clone().unwrap_or_else(|| "(none)".to_owned());
            egui::ComboBox::from_id_salt("provision-wifi")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.ssid, None, "(none)");
                    for net in &state.saved_wifi {
                        ui.selectable_value(&mut self.ssid, Some(net.ssid.clone()), &net.ssid);
                    }
                });
            if let Some(sel) = self.ssid.clone() {
                if ui.button(format!("Remove \"{sel}\"")).clicked() {
                    remove_ssid = Some(sel);
                }
            }
        }

        ui.collapsing("Add a network", |ui| {
            ui.horizontal(|ui| {
                ui.label("SSID");
                ui.text_edit_singleline(&mut self.new_ssid);
            });
            ui.horizontal(|ui| {
                ui.label("Password");
                // Masked: the cleartext is only ever handed to the keychain,
                // never logged, shown, or written to the TOML metadata.
                ui.add(egui::TextEdit::singleline(&mut self.new_password).password(true));
            });
            egui::ComboBox::from_id_salt("provision-wifi-add-enc")
                .selected_text(encryption_label(self.new_encryption))
                .show_ui(ui, |ui| {
                    for enc in WIFI_ENCRYPTIONS {
                        ui.selectable_value(&mut self.new_encryption, enc, encryption_label(enc));
                    }
                });
            let can_add = !self.new_ssid.trim().is_empty();
            if ui
                .add_enabled(can_add, egui::Button::new("Add network"))
                .clicked()
            {
                do_add = true;
            }
            ui.label(
                egui::RichText::new("Passwords are stored in your OS keychain, never on disk.")
                    .weak()
                    .small(),
            );
        });

        if do_add {
            let meta = SavedWifiMeta {
                ssid: self.new_ssid.trim().to_owned(),
                encryption: self.new_encryption,
            };
            match add_saved(meta, &self.new_password) {
                Ok(()) => {
                    // Wipe the secret from the field as soon as it reaches the keychain.
                    self.new_password.clear();
                    self.new_ssid.clear();
                    refresh_into(&mut state.saved_wifi, &mut state.wifi_error);
                }
                Err(e) => state.wifi_error = Some(e),
            }
        }
        if let Some(ssid) = remove_ssid {
            match remove_saved(&ssid) {
                Ok(()) => {
                    if self.ssid.as_deref() == Some(ssid.as_str()) {
                        self.ssid = None;
                    }
                    refresh_into(&mut state.saved_wifi, &mut state.wifi_error);
                }
                Err(e) => state.wifi_error = Some(e),
            }
        }
    }

    fn render_consent(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        let editable = matches!(
            state.provision,
            ProvisionState::Idle | ProvisionState::AwaitingConsent | ProvisionState::Failed { .. }
        );
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.colored_label(
                egui::Color32::from_rgb(0xb8, 0x86, 0x0b),
                egui::RichText::new(CONSENT_TITLE).strong(),
            );
            for line in CONSENT_LINES {
                ui.label(*line);
            }
            let before = self.consent;
            ui.add_enabled(
                editable,
                egui::Checkbox::new(&mut self.consent, CONSENT_CHECKBOX),
            );
            if before != self.consent {
                apply_event(
                    &mut state.provision,
                    ProvisionEvent::ConsentChanged(self.consent),
                );
            }
        });
    }

    fn render_progress(
        &mut self,
        ui: &mut egui::Ui,
        state: &mut AppState,
        udid: &str,
        worker: &dyn ProvisionWorker,
    ) {
        match state.provision.clone() {
            ProvisionState::Idle
            | ProvisionState::AwaitingConsent
            | ProvisionState::Failed { .. } => {
                if let ProvisionState::Failed { message, .. } = &state.provision {
                    ui.colored_label(
                        egui::Color32::from_rgb(0xb2, 0x22, 0x22),
                        format!("Failed: {message}"),
                    );
                }
                let ready = self.consent
                    && matches!(
                        state.provision,
                        ProvisionState::Idle | ProvisionState::Failed { .. }
                    );
                if ui
                    .add_enabled(ready, egui::Button::new("Provision"))
                    .clicked()
                {
                    apply_event(&mut state.provision, ProvisionEvent::Start);
                    // The reducer is the consent authority: dispatch only if it
                    // actually moved into the provisioning state.
                    if state.provision == ProvisionState::Activating {
                        worker.start(udid, self.ssid.as_deref(), self.consent);
                    }
                }
                if !self.consent {
                    ui.label(
                        egui::RichText::new("Tick the consent box to enable Provision.")
                            .weak()
                            .small(),
                    );
                }
            }
            ProvisionState::AwaitingResume { instruction } => {
                ui.strong("One tap needed");
                ui.label(instruction);
                if ui.button("Continue").clicked() {
                    apply_event(&mut state.provision, ProvisionEvent::Resume);
                    worker.resume(udid, self.ssid.as_deref());
                }
            }
            ProvisionState::Done { summary } => {
                ui.colored_label(
                    egui::Color32::from_rgb(0x22, 0x8b, 0x22),
                    format!("Done. {summary}"),
                );
            }
            ProvisionState::GateBlocked { .. } => {}
            other => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(progress_label(&other));
                });
            }
        }
    }
}

const CONSENT_TITLE: &str = "Before you provision";
const CONSENT_LINES: &[&str] = &[
    "Supervising this device shows a permanent \"Supervised by your organization\" banner. \
     It can only be removed by a factory erase, which also wipes the helper.",
    "The flow needs one tap: press Next (or Continue) once on the device's Wi-Fi screen.",
    "Software updates are deferred for up to 90 days, not turned off.",
];
const CONSENT_CHECKBOX: &str = "I understand the device will show a permanent supervision banner";

fn progress_label(state: &ProvisionState) -> &'static str {
    match state {
        ProvisionState::Activating => "Activating the device...",
        ProvisionState::Supervising => "Supervising the device...",
        ProvisionState::PushingProfiles => "Pushing Wi-Fi and update-deferral profiles...",
        ProvisionState::Rebooting => "Rebooting the device...",
        ProvisionState::InstallingHelper => "Installing the helper...",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ProvisionState as S;

    fn report(helper: bool) -> ProvisionReport {
        ProvisionReport {
            activated: true,
            supervised: true,
            wifi_installed: true,
            deferral_installed: true,
            helper_installed: helper,
            autolock_never_honored: None,
            tap_count_observed: None,
            records: vec![],
        }
    }

    fn ready() -> S {
        let mut s = S::AwaitingConsent;
        apply_event(&mut s, ProvisionEvent::ConsentChanged(true));
        s
    }

    #[test]
    fn idle_to_activating_on_start_with_consent() {
        let mut s = ready();
        apply_event(&mut s, ProvisionEvent::Start);
        assert_eq!(s, S::Activating);
    }

    #[test]
    fn start_without_consent_goes_awaiting() {
        let mut s = S::Idle;
        apply_event(&mut s, ProvisionEvent::ConsentChanged(false));
        apply_event(&mut s, ProvisionEvent::Start);
        assert_eq!(s, S::AwaitingConsent);
        let mut d = S::default();
        apply_event(&mut d, ProvisionEvent::Start);
        assert_eq!(d, S::AwaitingConsent);
    }

    #[test]
    fn gate_probed_activated_blocks() {
        let mut s = ready();
        apply_event(
            &mut s,
            ProvisionEvent::GateProbed(SetupGate::AlreadyActivated("Activated".into())),
        );
        assert_eq!(
            s,
            S::GateBlocked {
                reason: "Activated".into(),
                consented: true
            }
        );
    }

    #[test]
    fn supervising_to_pushing() {
        let mut s = S::Supervising;
        apply_event(
            &mut s,
            ProvisionEvent::Stage(ProvisionStage::PushingProfiles),
        );
        assert_eq!(s, S::PushingProfiles);
    }

    #[test]
    fn pushing_to_rebooting() {
        let mut s = S::PushingProfiles;
        apply_event(&mut s, ProvisionEvent::Stage(ProvisionStage::Rebooting));
        assert_eq!(s, S::Rebooting);
    }

    #[test]
    fn stage_a_complete_awaits_resume() {
        let mut s = S::Rebooting;
        apply_event(&mut s, ProvisionEvent::StageAComplete(report(false)));
        let S::AwaitingResume { instruction } = s else {
            panic!("not awaiting")
        };
        assert!(instruction.contains("once"));
    }

    #[test]
    fn resume_moves_to_installing() {
        let mut s = S::AwaitingResume {
            instruction: "tap".into(),
        };
        apply_event(&mut s, ProvisionEvent::Resume);
        assert_eq!(s, S::InstallingHelper);
    }

    #[test]
    fn resume_ignored_unless_awaiting() {
        for start in [S::Idle, S::Rebooting, S::Supervising, S::AwaitingConsent] {
            let mut s = start.clone();
            apply_event(&mut s, ProvisionEvent::Resume);
            assert_eq!(s, start);
        }
    }

    #[test]
    fn stage_mapping_covers_all_stages() {
        let cases = [
            (ProvisionStage::Preflight, S::Activating),
            (ProvisionStage::Activating, S::Activating),
            (ProvisionStage::Supervising, S::Supervising),
            (ProvisionStage::InstallingHelper, S::InstallingHelper),
            (ProvisionStage::Postflight, S::InstallingHelper),
        ];
        for (stage, want) in cases {
            let mut s = S::Activating;
            apply_event(&mut s, ProvisionEvent::Stage(stage));
            assert_eq!(s, want);
        }
        let mut s = S::InstallingHelper;
        apply_event(&mut s, ProvisionEvent::Stage(ProvisionStage::Done));
        assert!(matches!(s, S::Done { .. }));
    }

    #[test]
    fn any_to_failed() {
        for start in [
            S::Idle,
            S::Rebooting,
            S::AwaitingResume {
                instruction: "x".into(),
            },
        ] {
            let mut s = start;
            apply_event(&mut s, ProvisionEvent::Failed("boom".into()));
            assert_eq!(
                s,
                S::Failed {
                    message: "boom".into(),
                    consented: true
                }
            );
        }
    }

    #[test]
    fn done_summary_names_outcomes() {
        let mut s = S::InstallingHelper;
        apply_event(&mut s, ProvisionEvent::Done(report(true)));
        let S::Done { summary } = s else {
            panic!("not done")
        };
        assert!(summary.contains("supervised: yes"));
        assert!(summary.contains("helper installed: yes"));
    }

    #[test]
    fn start_from_failed_without_consent_does_not_activate() {
        let mut s = S::AwaitingConsent;
        apply_event(&mut s, ProvisionEvent::Failed("probe".into()));
        apply_event(&mut s, ProvisionEvent::Start);
        assert_eq!(s, S::AwaitingConsent);
    }

    #[test]
    fn start_from_failed_after_consent_reactivates() {
        let mut s = ready();
        apply_event(&mut s, ProvisionEvent::Failed("x".into()));
        apply_event(&mut s, ProvisionEvent::Start);
        assert_eq!(s, S::Activating);
        let mut t = S::AwaitingConsent;
        apply_event(&mut t, ProvisionEvent::Failed("x".into()));
        apply_event(&mut t, ProvisionEvent::ConsentChanged(true));
        apply_event(&mut t, ProvisionEvent::Start);
        assert_eq!(t, S::Activating);
    }

    #[test]
    fn stray_stage_from_awaiting_consent_is_ignored() {
        let blocked = S::GateBlocked {
            reason: "r".into(),
            consented: false,
        };
        for start in [S::AwaitingConsent, blocked, S::Idle] {
            for stage in [
                ProvisionStage::Activating,
                ProvisionStage::Supervising,
                ProvisionStage::Rebooting,
            ] {
                let mut s = start.clone();
                apply_event(&mut s, ProvisionEvent::Stage(stage));
                assert_eq!(s, start);
            }
        }
    }

    #[test]
    fn flow_target_is_the_bound_device_not_the_live_selection() {
        use crate::state::AppState;
        // A resume is pending for device A, but the operator clicked device B.
        let state = AppState {
            selected: Some("device-B".into()),
            provision_udid: Some("device-A".into()),
            provision: S::AwaitingResume {
                instruction: "tap".into(),
            },
            ..Default::default()
        };
        // The flow — and therefore the resume dispatch — must target A, not B.
        assert_eq!(flow_target(&state).as_deref(), Some("device-A"));
        assert_ne!(flow_target(&state), state.selected);
    }

    #[test]
    fn terminal_state_unblocked_by_fresh_or_resumable_probe() {
        for terminal in [
            S::Done {
                summary: "done".into(),
            },
            S::Failed {
                message: "boom".into(),
                consented: true,
            },
        ] {
            for gate in [
                SetupGate::FreshUnactivated,
                SetupGate::Resumable("Activated".into()),
            ] {
                let mut s = terminal.clone();
                apply_event(&mut s, ProvisionEvent::GateProbed(gate));
                assert_eq!(
                    s,
                    S::AwaitingConsent,
                    "terminal state was stranded on a fresh/resumable probe"
                );
            }
        }
    }

    #[test]
    fn gate_unblock_preserves_consent() {
        let mut s = ready();
        apply_event(
            &mut s,
            ProvisionEvent::GateProbed(SetupGate::AlreadyActivated("a".into())),
        );
        apply_event(
            &mut s,
            ProvisionEvent::GateProbed(SetupGate::FreshUnactivated),
        );
        assert_eq!(s, S::Idle);
        let mut t = S::AwaitingConsent;
        apply_event(
            &mut t,
            ProvisionEvent::GateProbed(SetupGate::AlreadyActivated("a".into())),
        );
        apply_event(
            &mut t,
            ProvisionEvent::GateProbed(SetupGate::FreshUnactivated),
        );
        assert_eq!(t, S::AwaitingConsent);
    }
}
