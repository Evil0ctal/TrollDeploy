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

#[test]
fn uninstall_json_stdout_is_ndjson_only() {
    let mut cmd = Command::cargo_bin("trolldeploy").unwrap();
    let out = cmd
        .args(["--json", "uninstall", "--udid", "0123456789abcdef"])
        .env("USBMUXD_SOCKET_ADDRESS", "127.0.0.1:1")
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        !stdout.trim().is_empty(),
        "expected NDJSON events on stdout"
    );
    for line in stdout.lines() {
        let v: serde_json::Value =
            serde_json::from_str(line).unwrap_or_else(|e| panic!("non-JSON stdout {line:?}: {e}"));
        assert_eq!(v["schema_version"], 1);
    }
    assert!(stdout.lines().last().unwrap().contains("\"summary\""));
}
