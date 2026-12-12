// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! `trolldeploy watch`: install the `TrollStore` helper on devices as they
//! are plugged in, gated by an allowlist, `--trust-all`, or an interactive
//! prompt.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, BufReader};
use trolldeploy_core::telemetry::events::Emitter;
use trolldeploy_core::transport::installation_proxy::AppSource;
use trolldeploy_core::udid::{is_valid_udid, EXPECTED_SHAPES};
use trolldeploy_core::watch::{self, WatchConfig};

use super::install::{install_for_watch, WatchInstall};
use crate::cli::WatchArgs;

/// Exit code: at least one install failed.
const EXIT_FAILURE: i32 = 1;
/// Exit code: config / fatal error (per Design §5.4).
const EXIT_CONFIG_FATAL: i32 = 2;
const CONCURRENT_MIN: u8 = 1;
const CONCURRENT_MAX: u8 = 8;

/// Run `trolldeploy watch`. Returns the process exit code.
pub async fn run(args: &WatchArgs, json: bool) -> i32 {
    if !(CONCURRENT_MIN..=CONCURRENT_MAX).contains(&args.max_concurrent) {
        eprintln!(
            "error: --max-concurrent must be in 1..=8, got {}",
            args.max_concurrent
        );
        return EXIT_CONFIG_FATAL;
    }
    if json && args.allowlist.is_empty() && args.allowlist_file.is_none() && !args.trust_all {
        eprintln!(
            "error: --json requires --allowlist, --allowlist-file, or --trust-all \
             (no interactive prompt is possible with NDJSON output)"
        );
        return EXIT_CONFIG_FATAL;
    }

    let allowlist = match build_allowlist(args) {
        Ok(set) => set,
        Err(msg) => {
            eprintln!("error: {msg}");
            return EXIT_CONFIG_FATAL;
        }
    };

    let cfg = WatchConfig {
        allowlist,
        trust_all: args.trust_all,
        max_concurrent: args.max_concurrent,
        app: args.app.clone().unwrap_or_default(),
        reboot: !args.no_reboot,
        reinstall: args.reinstall,
        json,
    };

    let emitter = Arc::new(if json {
        Emitter::stdout_json()
    } else {
        Emitter::disabled()
    });
    let opts = WatchInstall {
        app: args
            .app
            .as_deref()
            .map_or(AppSource::DefaultWithFallback, |n| {
                AppSource::Explicit(n.to_owned())
            }),
        reboot: !args.no_reboot,
        reinstall: args.reinstall,
        json,
    };
    let install_fn = move |udid: String| {
        let opts = opts.clone();
        let emitter = Arc::clone(&emitter);
        async move { install_for_watch(udid, opts, emitter).await }
    };

    // Prompt cancellation on shutdown: `watch::run` races each prompt against
    // its shutdown signal and drops the prompt future, but tokio's stdin read
    // lives on a blocking thread that cannot be cancelled. That is harmless
    // here because `main` terminates via `std::process::exit`, which does not
    // wait for blocking threads, so a pending read never holds the process.
    let prompt_fn = |udid: String, device_class: String| async move {
        eprintln!("new device {udid} ({device_class}); install TrollStore helper? [y/N]");
        let mut line = String::new();
        let mut stdin = BufReader::new(tokio::io::stdin());
        if stdin.read_line(&mut line).await.is_err() {
            return false;
        }
        line.trim().eq_ignore_ascii_case("y")
    };

    match watch::run(cfg, install_fn, prompt_fn).await {
        Ok(summary) => {
            if !json {
                eprintln!(
                    "summary: {} installed, {} skipped, {} failed, {} unsupported, {} cancelled",
                    summary.installed,
                    summary.skipped,
                    summary.failed,
                    summary.unsupported,
                    summary.cancelled
                );
            }
            // SIGINT is the normal way to stop, so cancelled work is clean.
            if summary.failed > 0 {
                EXIT_FAILURE
            } else {
                0
            }
        }
        Err(e) => {
            eprintln!("error: {}", e.with_hint());
            EXIT_FAILURE
        }
    }
}

/// Merge `--allowlist` and `--allowlist-file` into one set.
fn build_allowlist(args: &WatchArgs) -> Result<HashSet<String>, String> {
    let mut set = HashSet::new();
    for raw in &args.allowlist {
        let udid = raw.trim();
        if !is_valid_udid(udid) {
            return Err(format!(
                "invalid UDID in --allowlist: {raw} (expected {EXPECTED_SHAPES})"
            ));
        }
        set.insert(udid.to_owned());
    }
    if let Some(path) = &args.allowlist_file {
        set.extend(read_allowlist_file(path)?);
    }
    Ok(set)
}

fn read_allowlist_file(path: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read allowlist file {}: {e}", path.display()))?;
    parse_allowlist(&text, path)
}

fn parse_allowlist(text: &str, path: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !is_valid_udid(line) {
            return Err(format!(
                "invalid UDID in allowlist file {}:{}: {raw}",
                path.display(),
                idx + 1
            ));
        }
        out.push(line.to_owned());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const U1: &str = "6618c3a75e68948f3cf4dd651a0573e7ca8397d3";

    #[test]
    fn parse_skips_blanks_and_comments() {
        let text = format!("# c\n\n{U1}\n  \n");
        let got = parse_allowlist(&text, Path::new("f")).unwrap();
        assert_eq!(got, vec![U1.to_owned()]);
    }

    #[test]
    fn parse_reports_line_number() {
        let text = format!("{U1}\nnope\n");
        let err = parse_allowlist(&text, Path::new("f")).unwrap_err();
        assert!(err.contains("f:2: nope"), "{err}");
    }

    #[test]
    fn udid_validation() {
        assert!(is_valid_udid(U1));
        assert!(is_valid_udid("00008110-001A2B3C4D5E6F78"));
        assert!(!is_valid_udid("abc"));
        assert!(!is_valid_udid(&"z".repeat(40)));
    }

    #[test]
    fn parse_accepts_modern_udid() {
        let text = format!("{U1}\n00008110-001A2B3C4D5E6F78\n");
        let set = parse_allowlist(&text, Path::new("f")).unwrap();
        assert_eq!(set.len(), 2);
    }
}
