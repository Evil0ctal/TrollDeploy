// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

use assert_cmd::Command;
use predicates::prelude::*;
use predicates::str::contains;

#[test]
fn watch_json_without_trust_is_rejected() {
    Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(["--json", "watch"])
        .assert()
        .failure()
        .code(2)
        .stderr(contains("--allowlist").or(contains("--trust-all")));
}

#[test]
fn watch_json_with_trust_all_is_accepted_at_parse() {
    // Fails later (usbmuxd unreachable) but must not be a config error (2).
    Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(["--json", "watch", "--trust-all"])
        .env("USBMUXD_SOCKET_ADDRESS", "/tmp/nonexistent-usbmuxd.sock")
        .timeout(std::time::Duration::from_secs(5))
        .assert()
        .code(predicate::ne(2));
}

#[test]
fn watch_rejects_unreadable_allowlist_file() {
    Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(["watch", "--allowlist-file", "/nonexistent/path/allow.txt"])
        .assert()
        .failure()
        .code(2)
        .stderr(contains("/nonexistent/path/allow.txt"));
}
