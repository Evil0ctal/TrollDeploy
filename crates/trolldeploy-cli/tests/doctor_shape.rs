// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

use assert_cmd::Command;
use predicates::prelude::*;
use predicates::str::contains;

const BAD_SOCK: &str = "/tmp/nonexistent-usbmuxd.sock";

#[test]
fn doctor_runs_without_device() {
    Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(["doctor"])
        .env("USBMUXD_SOCKET_ADDRESS", BAD_SOCK)
        .assert()
        .failure()
        .code(1)
        .stdout(
            contains("usbmuxd")
                .and(contains("fail"))
                .and(contains("\x1b[").not()),
        );
}

#[test]
fn doctor_json_emits_checks_array() {
    let out = Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(["doctor", "--json"])
        .env("USBMUXD_SOCKET_ADDRESS", BAD_SOCK)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let checks = v["checks"].as_array().unwrap();
    assert!(checks.len() >= 6);
    assert_eq!(checks[0]["status"], "fail");
}
