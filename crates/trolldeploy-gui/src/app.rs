// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Top-level eframe `App`: owns the Tokio runtime handle, the UI state and
//! the event-bus receiver. Keeps panel rendering in sibling modules so
//! this file stays close to the plumbing.

use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use tokio::sync::mpsc::UnboundedReceiver;

use trolldeploy_core::transport::installation_proxy::FALLBACK_CHAIN;

use crate::action_panel::{self, ActionPressed};
use crate::device_panel;
use crate::doctor_panel;
use crate::fonts;
use crate::provision_panel::ProvisionPanel;
use crate::provision_worker::{self, RealProvisionWorker};
use crate::settings::{self, GuiSettings, CONCURRENCY_MAX, CONCURRENCY_MIN};
use crate::state::{AppState, BatchKind, RunState, UiEvent};
use crate::workers::{self, JobGate, Notifier};

/// Which right-pane tab is active.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum CentralTab {
    #[default]
    Actions,
    Doctor,
    Provision,
}

const POLL_INTERVAL_MS: u64 = 2000;
/// Repaint cadence while a job is running; the push model already wakes
/// us on each log line, this is purely a safety net.
const RUNNING_REPAINT_MS: u64 = 250;
/// Width of the device list side panel.
const SIDE_PANEL_WIDTH: f32 = 320.0;

/// Top-level app state.
pub struct App {
    rt_handle: tokio::runtime::Handle,
    rx: UnboundedReceiver<UiEvent>,
    notifier: Notifier,
    gate: Arc<JobGate>,
    state: AppState,
    settings: GuiSettings,
    settings_open: bool,
    central_tab: CentralTab,
    provision_panel: ProvisionPanel,
    provision_worker: RealProvisionWorker,
    /// UDIDs whose lockdownd detail we have already requested in this
    /// session; keeps us from spamming lockdownd every 2-second poll.
    probed_udids: std::collections::HashSet<String>,
}

impl App {
    /// Construct from an eframe creation context. Loads fonts and settings,
    /// spawns the device-list poller.
    pub fn new(cc: &eframe::CreationContext<'_>, rt_handle: tokio::runtime::Handle) -> Self {
        fonts::install_cjk_fallback(&cc.egui_ctx);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<UiEvent>();
        let notifier = Notifier::new(tx, cc.egui_ctx.clone());
        workers::spawn_device_poller(
            rt_handle.clone(),
            notifier.clone(),
            Duration::from_millis(POLL_INTERVAL_MS),
        );
        // Load the saved Wi-Fi networks once at start (another process, e.g. the
        // CLI, may have created some). Failure is non-fatal: the panel shows the
        // recorded message and the flow runs without a Wi-Fi profile.
        let mut state = AppState::default();
        crate::wifi_store::refresh_into(&mut state.saved_wifi, &mut state.wifi_error);
        Self {
            provision_worker: RealProvisionWorker::new(rt_handle.clone(), notifier.clone()),
            rt_handle,
            rx,
            notifier,
            gate: JobGate::new(),
            state,
            settings: settings::load(),
            settings_open: false,
            central_tab: CentralTab::default(),
            provision_panel: ProvisionPanel::default(),
            probed_udids: std::collections::HashSet::new(),
        }
    }

    /// Keep the Provision panel bound to the selected device while no flow is in
    /// progress, probing the newly-bound device's Setup-Buddy gate. A busy flow
    /// stays locked to its own device (see [`AppState::rebind_provision`]).
    fn sync_provision_binding(&mut self) {
        let Some(sel) = self.state.selected.clone() else {
            return;
        };
        if self.state.rebind_provision(&sel) {
            provision_worker::spawn_probe_setup_gate(&self.rt_handle, self.notifier.clone(), sel);
        }
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            self.state.apply(ev);
        }
        // Kick off a lockdownd probe for any device we have not inspected yet.
        let new_udids: Vec<String> = self
            .state
            .devices
            .iter()
            .filter(|d| !self.probed_udids.contains(&d.udid))
            .map(|d| d.udid.clone())
            .collect();
        for udid in new_udids {
            self.probed_udids.insert(udid.clone());
            workers::spawn_detail_probe(&self.rt_handle, self.notifier.clone(), udid);
        }
    }

    fn start_install(&mut self, udid: String, force_reinstall: bool) {
        if matches!(self.state.run, RunState::Running) {
            return;
        }
        self.state.log.clear();
        self.state.run = RunState::Running;
        self.state.running_for = Some(udid.clone());
        let app = Some(self.settings.app.clone()).filter(|s| !s.trim().is_empty());
        let reinstall = force_reinstall || self.settings.reinstall_default;
        let reboot = self.settings.reboot;
        workers::spawn_install(
            &self.rt_handle,
            self.notifier.clone(),
            Arc::clone(&self.gate),
            udid,
            app,
            reinstall,
            reboot,
        );
    }

    fn start_uninstall(&mut self, udid: String) {
        if matches!(self.state.run, RunState::Running) {
            return;
        }
        self.state.log.clear();
        self.state.run = RunState::Running;
        self.state.running_for = Some(udid.clone());
        workers::spawn_uninstall_check(
            &self.rt_handle,
            self.notifier.clone(),
            Arc::clone(&self.gate),
            udid,
        );
    }

    fn handle_action(&mut self, pressed: ActionPressed) {
        if let Some(kind) = pressed.batch {
            self.start_batch(kind);
            return;
        }
        let Some(udid) = self.state.selected.clone() else {
            return;
        };
        if pressed.install {
            self.start_install(udid.clone(), false);
        } else if pressed.reinstall {
            self.start_install(udid.clone(), true);
        } else if pressed.uninstall {
            self.start_uninstall(udid);
        }
    }

    fn start_batch(&mut self, kind: BatchKind) {
        if self.state.batch_running || matches!(self.state.run, RunState::Running) {
            return;
        }
        let udids: Vec<String> = self.state.checked.iter().cloned().collect();
        if udids.len() < 2 {
            return;
        }
        let app = Some(self.settings.app.clone()).filter(|s| !s.trim().is_empty());
        let reboot = self.settings.reboot;
        let concurrency = self.settings.concurrency;
        match kind {
            BatchKind::Install => workers::spawn_batch_install(
                &self.rt_handle,
                self.notifier.clone(),
                udids,
                app,
                self.settings.reinstall_default,
                reboot,
                concurrency,
            ),
            BatchKind::Reinstall => workers::spawn_batch_install(
                &self.rt_handle,
                self.notifier.clone(),
                udids,
                app,
                true,
                reboot,
                concurrency,
            ),
            BatchKind::Uninstall => workers::spawn_batch_uninstall(
                &self.rt_handle,
                self.notifier.clone(),
                udids,
                concurrency,
            ),
        };
    }

    /// Kick a helper probe for `udid` if the cached entry is stale or missing.
    fn maybe_probe(&mut self, udid: &str) {
        if !self.state.needs_probe(udid) {
            return;
        }
        let app = workers::app_source_for(
            Some(self.settings.app.as_str()).filter(|s| !s.trim().is_empty()),
        );
        workers::spawn_probe(&self.rt_handle, self.notifier.clone(), udid.to_owned(), app);
    }

    fn render_bottom_bar(&mut self, ui: &mut egui::Ui) {
        let total = self.state.devices.len();
        ui.horizontal(|ui| {
            ui.label(format!("{total} device(s) attached"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Settings").clicked() {
                    self.settings_open = true;
                }
                ui.label(
                    egui::RichText::new(format!("v{}", trolldeploy_core::VERSION))
                        .weak()
                        .small(),
                );
            });
        });
    }

    fn render_settings_modal(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut open = self.settings_open;
        let mut save_now = false;
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Install vector app:");
                    let current = if self.settings.app.trim().is_empty() {
                        "Default (fallback chain)".to_string()
                    } else {
                        self.settings.app.clone()
                    };
                    egui::ComboBox::from_id_salt("settings-app-picker")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.settings.app,
                                String::new(),
                                "Default (fallback chain)",
                            );
                            for candidate in FALLBACK_CHAIN {
                                ui.selectable_value(
                                    &mut self.settings.app,
                                    (*candidate).to_owned(),
                                    *candidate,
                                );
                            }
                        });
                });
                ui.label(
                    egui::RichText::new(
                        "Default walks the built-in fallback chain (Tips, GarageBand, …).",
                    )
                    .weak()
                    .small(),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Slider::new(
                        &mut self.settings.concurrency,
                        CONCURRENCY_MIN..=CONCURRENCY_MAX,
                    )
                    .text("Concurrency"),
                );
                ui.checkbox(
                    &mut self.settings.reinstall_default,
                    "Default to --reinstall",
                );
                ui.checkbox(&mut self.settings.reboot, "Reboot after restore");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        save_now = true;
                    }
                });
            });
        if save_now {
            self.settings = std::mem::take(&mut self.settings).normalized();
            settings::save(&self.settings);
            open = false;
        }
        self.settings_open = open;
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events();

        egui::SidePanel::left("device-list")
            .resizable(false)
            .exact_width(SIDE_PANEL_WIDTH)
            .show(ctx, |ui| {
                let action = device_panel::show(
                    ui,
                    &self.state.devices,
                    self.state.selected.as_deref(),
                    &self.state.checked,
                    &self.state.probe_status,
                );
                if let Some(udid) = action.selected {
                    let changed = self.state.selected.as_deref() != Some(udid.as_str());
                    self.state.selected = Some(udid.clone());
                    if changed {
                        self.state.log.clear();
                        self.state.run = RunState::Idle;
                        // Refresh saved Wi-Fi: another process may have changed it.
                        crate::wifi_store::refresh_into(
                            &mut self.state.saved_wifi,
                            &mut self.state.wifi_error,
                        );
                    }
                    self.maybe_probe(&udid);
                }
                if let Some(udid) = action.toggled {
                    self.state.toggle_checked(&udid);
                }
                if action.select_all {
                    self.state.check_all();
                }
                if action.select_none {
                    self.state.uncheck_all();
                }
                if action.invert {
                    self.state.invert_checked();
                }
                if action.refresh_now {
                    workers::trigger_refresh(&self.rt_handle, self.notifier.clone());
                }
            });

        // After the selection is settled this frame, keep the provision flow
        // bound to it (unless a flow is mid-run). This also catches the case
        // where an in-flight flow has just finished and the operator had
        // already selected another device, so no device is ever stranded.
        self.sync_provision_binding();

        egui::TopBottomPanel::bottom("bottom-bar").show(ctx, |ui| {
            self.render_bottom_bar(ui);
        });

        egui::TopBottomPanel::top("central-tabs").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.central_tab, CentralTab::Actions, "Actions");
                ui.selectable_value(&mut self.central_tab, CentralTab::Doctor, "Doctor");
                ui.selectable_value(&mut self.central_tab, CentralTab::Provision, "Provision");
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| match self.central_tab {
            CentralTab::Actions => {
                let pressed = action_panel::show(ui, &self.state);
                self.handle_action(pressed);
            }
            CentralTab::Provision => {
                self.provision_panel
                    .render(ui, &mut self.state, &self.provision_worker);
            }
            CentralTab::Doctor => {
                let pressed =
                    doctor_panel::show(ui, self.state.doctor_running, &self.state.doctor_results);
                if pressed.run && !self.state.doctor_running {
                    workers::spawn_doctor(&self.rt_handle, self.notifier.clone());
                }
            }
        });

        self.render_settings_modal(ctx);

        if matches!(self.state.run, RunState::Running) {
            ctx.request_repaint_after(Duration::from_millis(RUNNING_REPAINT_MS));
        }
    }
}
