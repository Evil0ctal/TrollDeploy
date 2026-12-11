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
