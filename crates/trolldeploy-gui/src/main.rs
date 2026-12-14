// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Entry point for the TrollDeploy desktop GUI.
//!
//! Owns the Tokio runtime so background workers can `spawn` onto it, then
//! hands control to eframe which runs the event loop on the main thread.

// Keep a console window from opening on Windows release builds; on macOS
// the double-click path still needs a .app bundle to avoid Terminal.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod action_panel;
mod app;
mod device_panel;
mod doctor_panel;
mod fonts;
mod provision_panel;
mod provision_worker;
mod settings;
mod state;
mod wifi_store;
mod workers;

use eframe::egui;

use crate::app::App;

/// Initial window dimensions.
const INITIAL_WIDTH: f32 = 960.0;
const INITIAL_HEIGHT: f32 = 640.0;
const MIN_WIDTH: f32 = 720.0;
const MIN_HEIGHT: f32 = 480.0;

fn main() -> eframe::Result<()> {
    // Honor RUST_LOG; fall back to warn so stdout stays quiet on release builds.
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    // Build the Tokio runtime BEFORE run_native; eframe's loop is sync and
    // takes the main thread, so a #[tokio::main] wrapper would be wrong.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("failed to build Tokio runtime");
    let handle = runtime.handle().clone();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TrollDeploy")
            .with_inner_size([INITIAL_WIDTH, INITIAL_HEIGHT])
            .with_min_inner_size([MIN_WIDTH, MIN_HEIGHT]),
        ..Default::default()
    };

    let result = eframe::run_native(
        "TrollDeploy",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, handle.clone())))),
    );

    // Give in-flight tasks a short window to drain before exiting.
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
    result
}
