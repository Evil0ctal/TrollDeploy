// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Right pane "Provision" tab: Setup-Buddy gate, mandatory banner consent,
//! and the two-stage (supervise + reboot, one tap, install helper) flow.

use eframe::egui;
use trolldeploy_provision::supervise::{ProvisionReport, ProvisionStage};
use trolldeploy_provision::types::SetupGate;

use crate::state::AppState;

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

/// UI-only panel state (the flow state lives in `AppState::provision`).
#[derive(Debug, Default)]
pub struct ProvisionPanel {
    consent: bool,
    ssid: Option<String>,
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
        let Some(udid) = state.selected.clone() else {
            ui.label(
                egui::RichText::new("Select a device on the left.")
                    .italics()
                    .weak(),
            );
            return;
        };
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

    fn render_wifi(&mut self, ui: &mut egui::Ui, state: &AppState) {
        ui.strong("Wi-Fi network");
        if state.saved_wifi.is_empty() {
            ui.label(egui::RichText::new("No saved networks.").italics().weak());
            return;
        }
        let current = self.ssid.clone().unwrap_or_else(|| "(none)".to_owned());
        egui::ComboBox::from_id_salt("provision-wifi")
            .selected_text(current)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.ssid, None, "(none)");
                for net in &state.saved_wifi {
                    ui.selectable_value(&mut self.ssid, Some(net.ssid.clone()), &net.ssid);
                }
            });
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
