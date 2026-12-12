// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Left pane: device roster with a manual refresh button.

use eframe::egui;

use trolldeploy_core::transport::usbmux::ConnectionType;

use crate::state::DeviceRow;

/// Returned from [`show`] so the parent can act on the user's intent.
pub struct DeviceAction {
    /// Newly selected UDID, if the click was a row.
    pub selected: Option<String>,
    /// User pressed the refresh button.
    pub refresh_now: bool,
}

/// Render the device list side panel. Returns the user's intent for this frame.
pub fn show(ui: &mut egui::Ui, devices: &[DeviceRow], current: Option<&str>) -> DeviceAction {
    let mut action = DeviceAction {
        selected: None,
        refresh_now: false,
    };

    ui.horizontal(|ui| {
        ui.heading("Devices / 设备");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Refresh / 刷新").clicked() {
                action.refresh_now = true;
            }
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
                let response = render_row(ui, row, selected);
                if response.clicked() {
                    action.selected = Some(row.udid.clone());
                }
            }
        });
    action
}

fn render_row(ui: &mut egui::Ui, row: &DeviceRow, selected: bool) -> egui::Response {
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
    frame
        .show(ui, |ui| {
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
        })
        .response
        .interact(egui::Sense::click())
}

fn connection_label(c: ConnectionType) -> &'static str {
    match c {
        ConnectionType::Usb => "USB",
        ConnectionType::Wifi => "Wi-Fi",
    }
}
