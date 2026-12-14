// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

mod cli;
mod commands;

use clap::Parser;
use trolldeploy_core::error::Error;

use cli::{Cli, Command};

/// Map a core [`Error`] to an exit code per Design §5.4.
///
/// This is used for failures that happen outside `install`'s per-device
/// bookkeeping (e.g. `list` failing to reach usbmuxd at all). `Unsupported`
/// maps to the "all devices unsupported" code since, outside of a batch
/// context, a single unsupported device *is* "all" of them; everything
/// else is treated as a generic (partial) failure.
fn error_exit_code(e: &Error) -> i32 {
    match e {
        // Reserved for future callers that dispatch Unsupported through this
        // helper (e.g. Phase 3's config-driven install summary).
        Error::Unsupported { .. } => 3,
        _ => 1,
    }
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    // `provision` is long-running and hands-off, so it logs step progress at info by default
    // (RUST_LOG still overrides; --quiet still wins).
    let verbose = if matches!(cli.command, Command::Provision(_)) {
        cli.verbose.max(1)
    } else {
        cli.verbose
    };
    if let Err(e) =
        trolldeploy_core::telemetry::init(cli.json, verbose, cli.quiet, cli.log_file.clone())
    {
        eprintln!("warning: failed to initialize logging: {e}");
    }

    let exit_code = match cli.command {
        Command::List => match commands::list::run().await {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("error: {e}");
                error_exit_code(&e)
            }
        },
        Command::Install(args) => commands::install::run(&args, cli.json).await,
        Command::Watch(args) => commands::watch::run(&args, cli.json).await,
        Command::Uninstall(args) => commands::uninstall::run(&args, cli.json).await,
        Command::Doctor => commands::doctor::run(cli.json).await,
        Command::Provision(args) => commands::provision::run(&args).await,
        Command::Completions(args) => commands::completions::run(&args),
    };

    std::process::exit(exit_code);
}
