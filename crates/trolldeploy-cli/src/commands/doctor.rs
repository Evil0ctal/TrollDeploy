// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! `trolldeploy doctor`: diagnose the host environment and attached devices.

use std::io::IsTerminal;
use trolldeploy_core::doctor::{has_failures, run_checks, CheckRecord, CheckStatus};
use trolldeploy_core::transport::usbmux;
use trolldeploy_provision::doctor::live_preflight;

const ANSI_BOLD: &str = "\x1b[1m";
const ANSI_RESET: &str = "\x1b[0m";

fn status_ansi(status: CheckStatus) -> &'static str {
    match status {
        CheckStatus::Pass => "\x1b[32m",
        CheckStatus::Fail => "\x1b[31m",
        CheckStatus::Skip => "\x1b[33m",
    }
}

/// Run `trolldeploy doctor`; returns the process exit code.
pub async fn run(json: bool) -> i32 {
    let mut checks = run_checks().await;
    // Exit code reflects the base checks only: the supervise preflight is advisory here
    // (an already-activated device legitimately fails the Setup-Buddy gate).
    let exit = i32::from(has_failures(&checks));
    checks.extend(supervise_records().await);
    if json {
        println!("{}", serde_json::json!({ "checks": checks }));
    } else {
        print_table(&checks, std::io::stdout().is_terminal());
    }
    exit
}

/// Phase 5 supervise preflight for each attached device; empty when none is attached.
async fn supervise_records() -> Vec<CheckRecord> {
    let Ok(devices) = usbmux::list().await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for d in devices {
        let tag: String = d.udid.chars().take(8).collect();
        match live_preflight(&d.udid, "your organization").await {
            Ok(report) => out.extend(report.records.into_iter().map(|mut r| {
                r.name = format!("supervise [{tag}] {}", r.name);
                r
            })),
            Err(e) => out.push(CheckRecord {
                name: format!("supervise [{tag}] preflight"),
                status: CheckStatus::Skip,
                hint: Some(e.to_string()),
            }),
        }
    }
    out
}

fn print_table(checks: &[CheckRecord], color: bool) {
    let width = checks
        .iter()
        .map(|c| c.name.len())
        .max()
        .unwrap_or(5)
        .max(5);
    println!("{}", header_line(width, color));
    for c in checks {
        println!("{}", row_line(c, width, color));
    }
}

fn header_line(width: usize, color: bool) -> String {
    let line = format!("{:<width$}  {:<6}  HINT", "CHECK", "STATUS");
    if color {
        format!("{ANSI_BOLD}{line}{ANSI_RESET}")
    } else {
        line
    }
}

fn row_line(c: &CheckRecord, width: usize, color: bool) -> String {
    // Pad before colorizing so escape codes do not break column alignment.
    let status = format!("{:<6}", c.status.label());
    let status = if color {
        format!("{}{status}{ANSI_RESET}", status_ansi(c.status))
    } else {
        status
    };
    format!(
        "{:<width$}  {status}  {}",
        c.name,
        c.hint.as_deref().unwrap_or("")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(name: &str, status: CheckStatus) -> CheckRecord {
        CheckRecord {
            name: name.to_owned(),
            status,
            hint: None,
        }
    }

    #[test]
    fn color_only_when_requested() {
        let c = rec("x", CheckStatus::Pass);
        assert!(row_line(&c, 5, true).contains("\x1b[32mpass  \x1b[0m"));
        assert!(!row_line(&c, 5, false).contains('\x1b'));
        assert!(!header_line(5, false).contains('\x1b'));
    }

    #[test]
    fn exit_code_mapping() {
        assert_eq!(i32::from(has_failures(&[rec("a", CheckStatus::Pass)])), 0);
        assert_eq!(i32::from(has_failures(&[rec("a", CheckStatus::Fail)])), 1);
    }
}
