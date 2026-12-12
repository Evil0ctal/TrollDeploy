// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Help text sanity checks. Intentionally loose — clap reformats help text between minor versions.

use assert_cmd::Command;
use predicates::str::contains;

fn help_stdout(args: &[&str]) -> String {
    let out = Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} exited {:?}", out.status);
    String::from_utf8(out.stdout).unwrap()
}

fn assert_contains_all(args: &[&str], needles: &[&str]) {
    let text = help_stdout(args);
    for n in needles {
        assert!(text.contains(n), "{args:?} help missing {n:?}:\n{text}");
    }
}

#[test]
fn top_level_help_snapshot() {
    assert_contains_all(
        &["--help"],
        &["list", "install", "watch", "doctor", "--json"],
    );
}

#[test]
fn install_help_snapshot() {
    assert_contains_all(
        &["install", "--help"],
        &[
            "--udid",
            "--all",
            "--config",
            "--app",
            "--concurrency",
            "--retry-failed",
            "--reinstall",
            "--helper",
            "--helper-unverified",
            "--no-reboot",
            "1..=8",
        ],
    );
}

#[test]
fn watch_help_snapshot() {
    assert_contains_all(
        &["watch", "--help"],
        &[
            "--allowlist",
            "--allowlist-file",
            "--trust-all",
            "--max-concurrent",
            "--reinstall",
            "--no-reboot",
            "[default: 4]",
        ],
    );
}

#[test]
fn doctor_help_snapshot() {
    Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(["doctor", "--help"])
        .assert()
        .success()
        .stdout(contains("Usage"));
}
