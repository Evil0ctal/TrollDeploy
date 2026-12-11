// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Clap derive types for the `trolldeploy` CLI.

use std::path::PathBuf;

use clap::{ArgAction, Parser, Subcommand};

/// `TrollDeploy`: a Rust-native successor to `TrollRestore`.
#[derive(Debug, Parser)]
#[command(name = "trolldeploy", version, about)]
pub struct Cli {
    /// Emit logs as JSON instead of compact text.
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Command,
}

/// Top-level subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// List devices known to usbmuxd.
    List,
    /// Install the `TrollStore` persistence helper on one or more devices.
    Install(InstallArgs),
    /// Watch for device connections (not yet implemented).
    Watch,
    /// Diagnose the local environment (not yet implemented).
    Doctor,
}

/// Arguments for `trolldeploy install`.
#[derive(Debug, Parser)]
pub struct InstallArgs {
    /// UDID of a device to install on. Repeatable.
    #[arg(long, action = ArgAction::Append)]
    pub udid: Vec<String>,

    /// Path to a config file listing devices (Phase 3; not yet implemented).
    #[arg(long)]
    pub config: Option<PathBuf>,

    /// Name of the removable system app to use as the install vector.
    #[arg(long, default_value = "Tips")]
    pub app: String,

    /// Explicit path to the `TrollStore` persistence helper binary.
    #[arg(long)]
    pub helper: Option<PathBuf>,

    /// Skip SHA-256 verification of an explicit `--helper` path.
    #[arg(long)]
    pub helper_unverified: bool,

    /// Number of times to retry a failed install (Phase 3; currently unused).
    #[arg(long, default_value_t = 2)]
    pub retry_failed: u32,

    /// Do not reboot the device after a successful install.
    #[arg(long)]
    pub no_reboot: bool,
}
