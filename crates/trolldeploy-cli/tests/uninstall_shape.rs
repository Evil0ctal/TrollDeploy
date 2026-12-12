// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

use assert_cmd::Command;

#[test]
fn uninstall_requires_udid_all_or_config() {
    let mut cmd = Command::cargo_bin("trolldeploy").unwrap();
    cmd.arg("uninstall").assert().failure().code(2);
}

#[test]
fn uninstall_rejects_conflicting_source_flags() {
    let mut cmd = Command::cargo_bin("trolldeploy").unwrap();
    cmd.args(["uninstall", "--all", "--udid", "deadbeef"])
        .assert()
        .failure()
        .code(2);
}

#[test]
fn uninstall_help_lists_flags() {
    let mut cmd = Command::cargo_bin("trolldeploy").unwrap();
    let assert = cmd.args(["uninstall", "--help"]).assert().success();
    let assert = ["--udid", "--all", "--config", "--concurrency"]
        .iter()
        .fold(assert, |a, flag| a.stdout(predicates::str::contains(*flag)));
    drop(assert);
}

#[test]
fn top_level_help_lists_uninstall() {
    let mut cmd = Command::cargo_bin("trolldeploy").unwrap();
    cmd.arg("--help")
        .assert()
        .success()
        .stdout(predicates::str::contains("uninstall"));
}
