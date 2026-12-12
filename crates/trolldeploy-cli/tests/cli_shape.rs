// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

use assert_cmd::Command;

#[test]
fn list_prints_header() {
    let mut cmd = Command::cargo_bin("trolldeploy").unwrap();
    cmd.arg("list")
        .assert()
        .success()
        .stdout(predicates::str::contains("UDID"));
}

#[test]
fn install_requires_udid_or_config() {
    let mut cmd = Command::cargo_bin("trolldeploy").unwrap();
    cmd.arg("install").assert().failure().code(2);
}

fn help_of(args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(args)
        .assert()
        .success()
}

#[test]
fn top_level_help_lists_all_subcommands() {
    let assert = help_of(&["--help"]);
    let assert = ["list", "install", "watch", "doctor"]
        .iter()
        .fold(assert, |a, name| a.stdout(predicates::str::contains(*name)));
    drop(assert);
}

#[test]
fn install_help_lists_phase2_flags() {
    let mut assert = help_of(&["install", "--help"]);
    for flag in [
        "--all",
        "--config",
        "--concurrency",
        "--retry-failed",
        "--reinstall",
    ] {
        assert = assert.stdout(predicates::str::contains(flag));
    }
    drop(assert);
}

#[test]
fn watch_help_lists_flags() {
    let mut assert = help_of(&["watch", "--help"]);
    for flag in [
        "--allowlist",
        "--allowlist-file",
        "--trust-all",
        "--max-concurrent",
        "--reinstall",
    ] {
        assert = assert.stdout(predicates::str::contains(flag));
    }
    drop(assert);
}

#[test]
fn doctor_help_renders() {
    help_of(&["doctor", "--help"]).stdout(predicates::str::contains("doctor"));
}
