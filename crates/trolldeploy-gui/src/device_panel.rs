// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Left pane: device roster with a manual refresh button, per-row
//! checkboxes for batch operations, and a helper-status badge.

use std::collections::{HashMap, HashSet};

use eframe::egui;

use trolldeploy_core::transport::usbmux::ConnectionType;

use crate::state::{DeviceRow, ProbeEntry, ProbeStatus};

/// Returned from [`show`] so the parent can act on the user's intent.
#[derive(Default)]
pub struct DeviceAction {
    /// Newly focused UDID, if the click was on a row body.
    pub selected: Option<String>,
    /// User pressed the refresh button.
    pub refresh_now: bool,
    /// Checkbox was toggled for this UDID.
    pub toggled: Option<String>,
    /// Bulk-selection intents from the toolbar.
    pub select_all: bool,
    pub select_none: bool,
    pub invert: bool,
}

/// Render the device list side panel. Returns the user's intent for this frame.
pub fn show(
    ui: &mut egui::Ui,
    devices: &[DeviceRow],
    current: Option<&str>,
    checked: &HashSet<String>,
    probes: &HashMap<String, ProbeEntry>,
) -> DeviceAction {
    let mut action = DeviceAction::default();

    ui.horizontal(|ui| {
        ui.heading("Devices");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Refresh").clicked() {
                action.refresh_now = true;
            }
        });
    });

    ui.horizontal_wrapped(|ui| {
        if ui.small_button("Select all").clicked() {
            action.select_all = true;
        }
        if ui.small_button("Select none").clicked() {
            action.select_none = true;
        }
        if ui.small_button("Invert").clicked() {
            action.invert = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(format!("{} / {} selected", checked.len(), devices.len()))
                    .weak()
                    .small(),
            );
        });
    });
    ui.separator();

    if devices.is_empty() {
        ui.label(egui::RichText::new("No devices attached").italics().weak());
        ui.label(
            egui::RichText::new("Plug in a USB device and trust this computer")
                .italics()
                .weak()
                .small(),
        );
        return action;
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for row in devices {
                let selected = current.is_some_and(|u| u == row.udid);
                let is_checked = checked.contains(&row.udid);
                let probe = probes.get(&row.udid).map(|e| &e.status);
                let row_action = render_row(ui, row, selected, is_checked, probe);
                if row_action.clicked_body {
                    action.selected = Some(row.udid.clone());
                }
                if row_action.toggled {
                    action.toggled = Some(row.udid.clone());
                }
            }
        });
    action
}

struct RowAction {
    clicked_body: bool,
    toggled: bool,
}

fn render_row(
    ui: &mut egui::Ui,
    row: &DeviceRow,
    selected: bool,
    checked: bool,
    probe: Option<&ProbeStatus>,
) -> RowAction {
    let fill = if selected {
        Some(ui.visuals().selection.bg_fill)
    } else {
        None
    };
    let frame = egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(8));
    let frame = if let Some(fill) = fill {
        frame.fill(fill)
    } else {
        frame
    };

    let mut toggled = false;
    let body_resp = frame
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let mut c = checked;
                if ui.checkbox(&mut c, "").changed() {
                    toggled = true;
                }
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.strong(row.short_udid());
                        ui.label("·");
                        ui.label(connection_label(row.connection));
                        if let Some(sup) = row.supported {
                            ui.label("·");
                            if sup {
                                ui.colored_label(egui::Color32::from_rgb(0x22, 0x8b, 0x22), "OK");
                            } else {
                                ui.colored_label(
                                    egui::Color32::from_rgb(0xb2, 0x22, 0x22),
                                    "Unsupported",
                                );
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(status) = probe {
                                render_badge_icon(ui, status);
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.monospace(row.device_class.as_deref().unwrap_or("—"));
                        ui.label("·");
                        ui.monospace(row.product_version.as_deref().unwrap_or("—"));
                        ui.label(
                            egui::RichText::new(format!(
                                "({})",
                                row.build_version.as_deref().unwrap_or("—")
                            ))
                            .weak()
                            .small(),
                        );
                    });
                });
            });
        })
        .response;
    // Treat clicks anywhere in the frame (outside the checkbox hit) as a
    // row focus. egui's checkbox swallows its own click, so this does not
    // double-fire.
    let clicked_body = body_resp.interact(egui::Sense::click()).clicked() && !toggled;
    RowAction {
        clicked_body,
        toggled,
    }
}

fn render_badge_icon(ui: &mut egui::Ui, status: &ProbeStatus) {
    match status {
        ProbeStatus::Unknown => {
            ui.label(egui::RichText::new("·").weak());
        }
        ProbeStatus::Probing => {
            ui.label(
                egui::RichText::new("…")
                    .color(egui::Color32::from_rgb(0xcc, 0xa0, 0x00))
                    .small(),
            );
        }
        ProbeStatus::Installed => {
            ui.label(
                egui::RichText::new("[OK]")
                    .color(egui::Color32::from_rgb(0x22, 0x8b, 0x22))
                    .small()
                    .strong(),
            );
        }
        ProbeStatus::NotInstalled => {
            ui.label(egui::RichText::new("-").weak().small());
        }
        ProbeStatus::Error(_) => {
            ui.label(
                egui::RichText::new("[X]")
                    .color(egui::Color32::from_rgb(0xb2, 0x22, 0x22))
                    .small()
                    .strong(),
            );
        }
    }
}

fn connection_label(c: ConnectionType) -> &'static str {
    match c {
        ConnectionType::Usb => "USB",
        ConnectionType::Wifi => "Wi-Fi",
    }
}
