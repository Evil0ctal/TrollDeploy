// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Right pane "Doctor" tab: runs the shared `trolldeploy_core::doctor`
//! checks and renders a colored results grid.

use eframe::egui;

use trolldeploy_core::doctor::{CheckRecord, CheckStatus};

/// Did the user press "Run Doctor" this frame?
#[derive(Debug, Default, Clone, Copy)]
pub struct DoctorPressed {
    pub run: bool,
}

/// Render the Doctor pane. The caller spawns the actual work.
pub fn show(ui: &mut egui::Ui, running: bool, records: &[CheckRecord]) -> DoctorPressed {
    let mut pressed = DoctorPressed::default();

    ui.heading("Doctor");
    ui.label(
        egui::RichText::new(
            "Checks usbmuxd, platform drivers, GitHub release reachability, \
             helper cache, attached devices, and disk space.",
        )
        .weak()
        .small(),
    );
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        if ui
            .add_enabled(!running, egui::Button::new("Run Doctor"))
            .clicked()
        {
            pressed.run = true;
        }
        if running {
            ui.spinner();
            ui.label("Running checks…");
        }
    });

    ui.add_space(8.0);
    ui.separator();

    if records.is_empty() && !running {
        ui.label(
            egui::RichText::new("(no results yet — press Run Doctor)")
                .italics()
                .weak(),
        );
        return pressed;
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Supervision-banner disclosure is shown prominently, above the grid.
            for rec in records.iter().filter(|r| is_banner_notice(r)) {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.colored_label(
                        egui::Color32::from_rgb(0xb8, 0x86, 0x0b),
                        egui::RichText::new(format!(
                            "Notice: {}",
                            rec.hint.as_deref().unwrap_or_default()
                        ))
                        .strong(),
                    );
                });
                ui.add_space(6.0);
            }
            egui::Grid::new("doctor-grid")
                .num_columns(3)
                .striped(true)
                .spacing([16.0, 6.0])
                .show(ui, |ui| {
                    ui.strong("Check");
                    ui.strong("Status");
                    ui.strong("Detail");
                    ui.end_row();
                    for rec in records.iter().filter(|r| !is_banner_notice(r)) {
                        ui.label(&rec.name);
                        render_badge(ui, rec.status);
                        ui.label(rec.hint.as_deref().unwrap_or("—"));
                        ui.end_row();
                    }
                });
        });

    pressed
}

fn is_banner_notice(rec: &CheckRecord) -> bool {
    rec.name.ends_with("supervision banner")
}

fn render_badge(ui: &mut egui::Ui, status: CheckStatus) {
    let (color, label) = match status {
        CheckStatus::Pass => (egui::Color32::from_rgb(0x22, 0x8b, 0x22), "pass"),
        CheckStatus::Fail => (egui::Color32::from_rgb(0xb2, 0x22, 0x22), "fail"),
        CheckStatus::Skip => (egui::Color32::from_rgb(0xb8, 0x86, 0x0b), "skip"),
    };
    ui.colored_label(color, label);
}
