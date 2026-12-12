// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Right pane: selected-device detail, Install/Reinstall/Uninstall buttons,
//! a scrolling event log for the current (or last) single-device job, and
//! a batch-operation section visible when 2+ devices are checked.

use eframe::egui;

use crate::state::{AppState, BatchKind, DeviceRow, ProbeStatus, RunState};

/// Buttons the user may have pressed this frame.
#[derive(Debug, Default, Clone, Copy)]
pub struct ActionPressed {
    pub install: bool,
    pub reinstall: bool,
    pub uninstall: bool,
    pub batch: Option<BatchKind>,
}

/// Render the right pane for the current selection. Returns which button
/// (if any) was pressed. No action is dispatched here — the caller spawns
/// the work.
pub fn show(ui: &mut egui::Ui, state: &AppState) -> ActionPressed {
    let mut pressed = ActionPressed::default();

    // Batch section is always rendered first when at least 2 devices are
    // checked, so it is visible even without a focused device selection.
    if state.checked.len() >= 2 {
        if let Some(kind) = render_batch_section(ui, state) {
            pressed.batch = Some(kind);
        }
        ui.separator();
    }

    let Some(row) = state.selected_row() else {
        render_empty(ui, state.devices.is_empty());
        return pressed;
    };

    render_header(ui, row);
    render_probe_badge(ui, state, &row.udid);
    ui.separator();

    let idle = !matches!(state.run, RunState::Running) && !state.batch_running;
    ui.horizontal(|ui| {
        if ui
            .add_enabled(idle, egui::Button::new("Install"))
            .on_hover_text("Install the helper on the focused device")
            .clicked()
        {
            pressed.install = true;
        }
        if ui
            .add_enabled(idle, egui::Button::new("Reinstall"))
            .on_hover_text("Force a reinstall even if the helper is already present")
            .clicked()
        {
            pressed.reinstall = true;
        }
        if ui
            .add_enabled(idle, egui::Button::new("Uninstall"))
            .on_hover_text("Check for the helper and print the manual uninstall steps")
            .clicked()
        {
            pressed.uninstall = true;
        }
    });

    ui.add_space(8.0);
    render_status(ui, &state.run);
    ui.separator();

    ui.label(egui::RichText::new("Event log").strong().small());
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            if state.log.is_empty() {
                ui.label(egui::RichText::new("(no events yet)").italics().weak());
            } else {
                for line in &state.log {
                    ui.monospace(line);
                }
            }
        });

    pressed
}

fn render_empty(ui: &mut egui::Ui, no_devices: bool) {
    ui.heading("TrollDeploy GUI");
    ui.add_space(8.0);
    if no_devices {
        ui.label("Plug in a USB device and trust this computer to begin.");
    } else {
        ui.label("Select a device on the left to view its details and run actions.");
    }
}

fn render_header(ui: &mut egui::Ui, row: &DeviceRow) {
    ui.heading(format!(
        "{} · {}",
        row.device_class.as_deref().unwrap_or("Device"),
        row.product_version.as_deref().unwrap_or("iOS ?")
    ));
    ui.monospace(&row.udid);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Build").weak().small());
        ui.monospace(row.build_version.as_deref().unwrap_or("—"));
        if let Some(sup) = row.supported {
            ui.label("·");
            if sup {
                ui.colored_label(egui::Color32::from_rgb(0x22, 0x8b, 0x22), "Supported");
            } else {
                ui.colored_label(egui::Color32::from_rgb(0xb2, 0x22, 0x22), "Unsupported");
            }
        }
    });
}

fn render_probe_badge(ui: &mut egui::Ui, state: &AppState, udid: &str) {
    let entry = state.probe_status.get(udid);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Helper:").weak().small());
        match entry.map(|e| &e.status) {
            None | Some(ProbeStatus::Unknown) => {
                ui.label(egui::RichText::new("unknown").weak());
            }
            Some(ProbeStatus::Probing) => {
                ui.spinner();
                ui.label(
                    egui::RichText::new("Probing…")
                        .color(egui::Color32::from_rgb(0xcc, 0xa0, 0x00)),
                );
            }
            Some(ProbeStatus::Installed) => {
                ui.colored_label(
                    egui::Color32::from_rgb(0x22, 0x8b, 0x22),
                    "[OK] Helper installed",
                );
            }
            Some(ProbeStatus::NotInstalled) => {
                ui.label(egui::RichText::new("- Not installed").weak());
            }
            Some(ProbeStatus::Error(msg)) => {
                ui.colored_label(
                    egui::Color32::from_rgb(0xb2, 0x22, 0x22),
                    format!("[X] Error: {msg}"),
                );
            }
        }
    });
    if matches!(entry.map(|e| &e.status), Some(ProbeStatus::Installed)) {
        ui.label(
            egui::RichText::new("Install will skip. Click Reinstall to overwrite.")
                .italics()
                .small()
                .weak(),
        );
    }
}

fn render_batch_section(ui: &mut egui::Ui, state: &AppState) -> Option<BatchKind> {
    let count = state.checked.len();
    let idle = !state.batch_running && !matches!(state.run, RunState::Running);
    let mut pressed: Option<BatchKind> = None;

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("Batch: {count} selected"))
                .strong()
                .small(),
        );
        if state.batch_running {
            ui.spinner();
            ui.label(
                egui::RichText::new(format!(
                    "{}/{} done",
                    state.batch_summary.installed
                        + state.batch_summary.skipped
                        + state.batch_summary.failed,
                    state.batch_summary.total
                ))
                .small(),
            );
        }
    });
    ui.horizontal(|ui| {
        if ui
            .add_enabled(idle, egui::Button::new(format!("Install {count}")))
            .on_hover_text("Install the helper on every checked device")
            .clicked()
        {
            pressed = Some(BatchKind::Install);
        }
        if ui
            .add_enabled(idle, egui::Button::new(format!("Reinstall {count}")))
            .on_hover_text("Reinstall the helper on every checked device")
            .clicked()
        {
            pressed = Some(BatchKind::Reinstall);
        }
        if ui
            .add_enabled(idle, egui::Button::new(format!("Uninstall {count}")))
            .on_hover_text("Check for the helper on every checked device")
            .clicked()
        {
            pressed = Some(BatchKind::Uninstall);
        }
    });
    if !state.batch_log.is_empty() || state.batch_running {
        render_batch_log(ui, state);
    }
    pressed
}

fn render_batch_log(ui: &mut egui::Ui, state: &AppState) {
    ui.add_space(4.0);
    let s = &state.batch_summary;
    ui.label(
        egui::RichText::new(format!(
            "Installed {} · Skipped {} · Failed {} (of {})",
            s.installed, s.skipped, s.failed, s.total
        ))
        .small()
        .weak(),
    );
    // Sort by UDID at render time so the view is stable as results arrive
    // in whatever order the semaphore releases them.
    let mut entries: Vec<_> = state.batch_log.iter().collect();
    entries.sort_by(|a, b| a.udid.cmp(&b.udid));
    egui::ScrollArea::vertical()
        .id_salt("batch-log")
        .max_height(160.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for r in entries {
                let short: String = r.udid.chars().take(7).collect();
                let tag = if r.success {
                    egui::RichText::new("ok ")
                        .color(egui::Color32::from_rgb(0x22, 0x8b, 0x22))
                        .monospace()
                } else {
                    egui::RichText::new("err")
                        .color(egui::Color32::from_rgb(0xb2, 0x22, 0x22))
                        .monospace()
                };
                ui.horizontal(|ui| {
                    ui.label(tag);
                    ui.monospace(short);
                    ui.label("·");
                    ui.label(&r.message);
                    ui.label(
                        egui::RichText::new(format!("({:.1}s)", r.elapsed.as_secs_f32()))
                            .weak()
                            .small(),
                    );
                });
            }
        });
}

fn render_status(ui: &mut egui::Ui, run: &RunState) {
    match run {
        RunState::Idle => {
            ui.label(egui::RichText::new("Idle").weak());
        }
        RunState::Running => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Running…");
            });
        }
        RunState::Done { message, elapsed } => {
            let text = format!("{message}  ({:.1}s)", elapsed.as_secs_f32());
            ui.label(text);
        }
    }
}
