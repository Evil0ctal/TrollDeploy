// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Clap derive types for the `trolldeploy` CLI.

use std::path::PathBuf;

use clap::{ArgAction, ArgGroup, Parser, Subcommand};

/// `TrollDeploy`: a Rust-native successor to `TrollRestore`.
#[derive(Debug, Parser)]
#[command(name = "trolldeploy", version, about)]
pub struct Cli {
    /// Emit logs as JSON instead of compact text.
    #[arg(long, global = true)]
    pub json: bool,

    /// Increase log verbosity (-v info, -vv debug, -vvv trace).
    #[arg(short, long, global = true, action = ArgAction::Count, conflicts_with = "quiet")]
    pub verbose: u8,

    /// Suppress all log output except errors.
    #[arg(short, long, global = true)]
    pub quiet: bool,

    /// Also write log output to this file (appended).
    #[arg(long, global = true, value_name = "PATH")]
    pub log_file: Option<PathBuf>,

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
    /// Watch for device connections and install the helper on arrival.
    Watch(WatchArgs),
    /// Guide removal of the `TrollStore` helper from one or more devices.
    Uninstall(UninstallArgs),
    /// Diagnose the local environment and attached devices.
    Doctor,
    /// Activate, supervise and configure a fresh iPhone at Setup Buddy, then install the helper.
    Provision(crate::commands::provision::ProvisionArgs),
    /// Print shell completions to stdout.
    Completions(CompletionsArgs),
}

/// Arguments for `trolldeploy completions`.
#[derive(Debug, Parser)]
pub struct CompletionsArgs {
    /// Shell to generate completions for.
    #[arg(long)]
    pub shell: clap_complete::Shell,
}

/// Arguments for `trolldeploy install`.
///
/// Exactly one of `--udid`, `--all`, or `--config` selects the device source;
/// clap's `ArgGroup` enforces that at parse time.
///
/// The four `bool`s are independent CLI switches that clap derives from
/// `#[arg]`; collapsing them into an enum would require giving up the derive
/// macro and hand-rolling parsing, so the pedantic lint is allowed here.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Parser)]
#[command(group(
    ArgGroup::new("source")
        .required(true)
        .multiple(false)
        .args(["udid", "all", "config"])
))]
pub struct InstallArgs {
    /// UDID of a device to install on. Repeatable.
    #[arg(long, action = ArgAction::Append)]
    pub udid: Vec<String>,

    /// Target every USB device reported by usbmuxd. Wi-Fi devices are skipped.
    #[arg(long)]
    pub all: bool,

    /// Path to a fleet TOML listing devices and per-device overrides.
    #[arg(long)]
    pub config: Option<PathBuf>,

    /// Name of the removable system app to use as the install vector.
    ///
    /// Unset means "walk the fallback chain"; any explicit value pins the
    /// target to exactly that app and disables the fallback.
    #[arg(long)]
    pub app: Option<String>,

    /// Maximum number of devices to install on at once. Must be in `1..=8`.
    ///
    /// Unset means "use the config file's `defaults.concurrency` when
    /// present, otherwise the compile-time default of 4". An explicit value
    /// outranks the config so the user can override from the command line.
    #[arg(long)]
    pub concurrency: Option<u8>,

    /// Number of times to retry a device install after a transport failure.
    ///
    /// Unset means "use the config file's `defaults.retry_failed` when
    /// present, otherwise the compile-time default of 2". An explicit value
    /// outranks the config so the user can override from the command line.
    #[arg(long)]
    pub retry_failed: Option<u32>,

    /// Install even when the probe reports the helper is already present.
    #[arg(long)]
    pub reinstall: bool,

    /// Explicit path to the `TrollStore` persistence helper binary.
    #[arg(long)]
    pub helper: Option<PathBuf>,

    /// Skip SHA-256 verification of an explicit `--helper` path.
    #[arg(long)]
    pub helper_unverified: bool,

    /// Do not reboot the device after a successful install.
    #[arg(long)]
    pub no_reboot: bool,
}

/// Arguments for `trolldeploy uninstall`.
///
/// Exactly one of `--udid`, `--all`, or `--config` selects the device source,
/// mirroring [`InstallArgs`]. This subcommand cannot remove the helper
/// on-device by itself (see the `uninstall` module docs); it probes for the
/// helper and prints manual recovery steps when found.
#[derive(Debug, Parser)]
#[command(group(
    ArgGroup::new("uninstall_source")
        .required(true)
        .multiple(false)
        .args(["udid", "all", "config"])
))]
pub struct UninstallArgs {
    /// UDID of a device to check/uninstall on. Repeatable.
    #[arg(long, action = ArgAction::Append)]
    pub udid: Vec<String>,

    /// Target every USB device reported by usbmuxd. Wi-Fi devices are skipped.
    #[arg(long)]
    pub all: bool,

    /// Path to a fleet TOML listing devices to check.
    #[arg(long)]
    pub config: Option<PathBuf>,

    /// Maximum number of devices to check at once. Must be in `1..=8`.
    #[arg(long)]
    pub concurrency: Option<u8>,
}

/// Arguments for `trolldeploy watch`.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Parser)]
pub struct WatchArgs {
    /// Comma-separated UDIDs trusted for automatic install.
    #[arg(long, value_delimiter = ',')]
    pub allowlist: Vec<String>,

    /// File of trusted UDIDs, one per line (`#` comments and blanks ignored).
    #[arg(long)]
    pub allowlist_file: Option<PathBuf>,

    /// Install on every newly attached device without prompting.
    #[arg(long)]
    pub trust_all: bool,

    /// Maximum number of simultaneous installs. Must be in `1..=8`.
    #[arg(long, default_value_t = 4)]
    pub max_concurrent: u8,

    /// Name of the removable system app to use as the install vector.
    ///
    /// Unset means "walk the fallback chain"; an explicit value pins it.
    #[arg(long)]
    pub app: Option<String>,

    /// Install even when the helper is already present.
    #[arg(long)]
    pub reinstall: bool,

    /// Do not reboot the device after a successful install.
    #[arg(long)]
    pub no_reboot: bool,
}
