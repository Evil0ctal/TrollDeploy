// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! `trolldeploy completions`: print shell completion scripts to stdout.

use clap::CommandFactory;

use crate::cli::{Cli, CompletionsArgs};

/// Write the completion script for the requested shell to stdout and return
/// the process exit code.
pub fn run(args: &CompletionsArgs) -> i32 {
    clap_complete::generate(
        args.shell,
        &mut Cli::command(),
        "trolldeploy",
        &mut std::io::stdout(),
    );
    0
}
