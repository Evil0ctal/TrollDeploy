// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Shared install pipeline used by both the CLI and the GUI.
//!
//! The per-device sequence (pair check, iOS support window, app resolve,
//! probe, helper fetch, sparse restore, optional reboot) lives here so no
//! caller duplicates it. Callers receive progress via a sink callback and
//! translate the semantic [`pipeline::InstallEvent`] variants into their
//! own presentation layer (NDJSON for the CLI, log lines for the GUI).

pub mod pipeline;

pub use pipeline::{install_one, InstallEvent, InstallOptions, PipelineOutcome};
