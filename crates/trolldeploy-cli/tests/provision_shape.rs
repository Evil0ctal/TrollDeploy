// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

use assert_cmd::Command;
use predicates::prelude::*;
use predicates::str::contains;

fn bin() -> Command {
    let mut c = Command::cargo_bin("trolldeploy").unwrap();
    c.env("USBMUXD_SOCKET_ADDRESS", "127.0.0.1:1");
    c
}

#[test]
fn provision_help_lists_flags() {
    let a = bin().args(["provision", "--help"]).assert().success();
    let flags = [
        "--wifi-ssid",
        "--wifi-password-file",
        "--no-wifi",
        "--defer-updates-days",
        "--order",
        "--signed-escalate",
        "--no-signed-escalate",
        "--i-understand-supervise-banner",
        "--organization",
        "--albert-drm-url",
        "--albert-activation-url",
    ];
    let out = String::from_utf8(a.get_output().stdout.clone()).unwrap();
    for f in flags {
        assert!(out.contains(f), "missing {f} in help:\n{out}");
    }
}

#[test]
fn provision_refuses_without_consent_flag() {
    bin()
        .args(["provision", "0123456789abcdef"])
        .assert()
        .failure()
        .code(1)
        .stderr(contains("Supervised").and(contains("permanent")));
}

#[test]
fn provision_wifi_ssid_without_password_source_errors() {
    bin()
        .args([
            "provision",
            "0123456789abcdef",
            "--i-understand-supervise-banner",
            "--wifi-ssid",
            "td-test-ssid-no-such-network-7731",
        ])
        .assert()
        .failure()
        .code(10)
        .stderr(contains("no password source"));
}

#[test]
fn provision_rejects_non_apple_albert_url() {
    bin()
        .args([
            "provision",
            "0123456789abcdef",
            "--i-understand-supervise-banner",
            "--no-wifi",
            "--albert-drm-url",
            "https://evil.example.com/drm",
        ])
        .assert()
        .failure()
        .code(10)
        .stderr(contains("apple.com"));
}

#[test]
fn provision_spike_report_flags_present() {
    let a = bin().args(["provision", "--help"]).assert().success();
    // Hidden flags must not appear in help but must still parse.
    a.stdout(contains("--spike-report").not());
    bin()
        .args([
            "provision",
            "--spike-report",
            "/tmp/x.json",
            "--observed-taps",
            "3",
        ])
        .assert()
        .failure()
        .code(1); // parsed fine; stops at the consent gate
}
