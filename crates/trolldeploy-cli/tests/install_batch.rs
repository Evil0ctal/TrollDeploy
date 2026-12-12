// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! CLI-shape tests for the Phase 2 batched `install` command.
//!
//! These exercise argument parsing and early validation only; they must not
//! need a live device, pair record, or reachable usbmuxd. Each test points
//! `USBMUXD_SOCKET_ADDRESS` at a path that cannot exist so any accidental
//! transport attempt fails fast with [`Error::Transport`].

use assert_cmd::Command;
use predicates::str::contains;

#[test]
fn install_requires_one_source() {
    // clap `ArgGroup` enforces this at parse time; no --udid/--all/--config
    // means a parse error, which clap reports with exit code 2.
    Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(["install"])
        .assert()
        .failure()
        .code(2);
}

#[test]
fn install_rejects_both_udid_and_all() {
    // `ArgGroup(multiple=false)` makes --udid + --all a conflict at parse
    // time; clap exits with 2.
    Command::cargo_bin("trolldeploy")
        .unwrap()
        .args([
            "install",
            "--udid",
            "6618c3a75e68948f3cf4dd651a0573e7ca8397d3",
            "--all",
        ])
        .assert()
        .failure()
        .code(2);
}

#[test]
fn install_rejects_concurrency_out_of_range() {
    // Out-of-range concurrency fails our own check (not clap's), which maps
    // to exit code 2 and a message mentioning the valid range.
    Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(["install", "--all", "--concurrency", "100"])
        .assert()
        .failure()
        .code(2)
        .stderr(contains("1..=8"));
}

#[test]
fn install_all_with_zero_devices_exits_two() {
    // Unreachable usbmuxd → usbmux::list() → Error::Transport propagates out
    // of resolve_sources, and `run` reports it as a config-fatal (exit 2).
    Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(["install", "--all"])
        .env("USBMUXD_SOCKET_ADDRESS", "/tmp/nonexistent-usbmuxd.sock")
        .assert()
        .failure()
        .code(2);
}
