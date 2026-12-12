// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Right pane: selected-device detail, Install/Reinstall/Uninstall buttons,
//! and a scrolling event log for the current (or last) job.

use eframe::egui;

use crate::state::{AppState, DeviceRow, RunState};

/// Buttons the user may have pressed this frame.
#[derive(Debug, Default, Clone, Copy)]
pub struct ActionPressed {
    pub install: bool,
    pub reinstall: bool,
    pub uninstall: bool,
}

/// Render the right pane for the current selection. Returns which button
/// (if any) was pressed. No action is dispatched here — the caller spawns
/// the work.
pub fn show(ui: &mut egui::Ui, state: &AppState) -> ActionPressed {
    let mut pressed = ActionPressed::default();

    let Some(row) = state.selected_row() else {
        render_empty(ui, state.devices.is_empty());
        return pressed;
    };

    render_header(ui, row);
    ui.separator();

    let idle = !matches!(state.run, RunState::Running);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(idle, egui::Button::new("安装 Install"))
            .on_hover_text("Install the TrollStore helper on the selected device")
            .clicked()
        {
            pressed.install = true;
        }
        if ui
            .add_enabled(idle, egui::Button::new("强制重装 Reinstall"))
            .on_hover_text("Force a reinstall even if the helper is already present")
            .clicked()
        {
            pressed.reinstall = true;
        }
        if ui
            .add_enabled(idle, egui::Button::new("卸载 Uninstall"))
            .on_hover_text("Check for the helper and print the manual uninstall steps")
            .clicked()
        {
            pressed.uninstall = true;
        }
    });

    ui.add_space(8.0);
    render_status(ui, &state.run);
    ui.separator();

    ui.label(egui::RichText::new("Event log / 事件日志").strong().small());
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
                ui.colored_label(
                    egui::Color32::from_rgb(0x22, 0x8b, 0x22),
                    "Supported / 支持",
                );
            } else {
                ui.colored_label(
                    egui::Color32::from_rgb(0xb2, 0x22, 0x22),
                    "Unsupported / 不支持",
                );
            }
        }
    });
}

fn render_status(ui: &mut egui::Ui, run: &RunState) {
    match run {
        RunState::Idle => {
            ui.label(egui::RichText::new("Idle / 空闲").weak());
        }
        RunState::Running => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Running… / 进行中…");
            });
        }
        RunState::Done { message, elapsed } => {
            let text = format!("{message}  ({:.1}s)", elapsed.as_secs_f32());
            ui.label(text);
        }
    }
}
