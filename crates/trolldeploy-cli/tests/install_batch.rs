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

/// Serve one `ListDevices` reply on a Unix socket, reporting a single
/// network (Wi-Fi) device, then return the socket path.
#[cfg(unix)]
fn fake_usbmuxd_with_wifi_device(dir: &std::path::Path) -> std::path::PathBuf {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;

    let path = dir.join("usbmuxd.sock");
    let listener = UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>DeviceList</key><array><dict>
<key>DeviceID</key><integer>7</integer>
<key>MessageType</key><string>Attached</string>
<key>Properties</key><dict>
<key>ConnectionType</key><string>Network</string>
<key>DeviceID</key><integer>7</integer>
<key>SerialNumber</key><string>00008030-000A1B2C3D4E5F60</string>
<key>EscapedFullServiceName</key><string>x._apple-mobdev2._tcp.local.</string>
<key>NetworkAddress</key><data>AhAAAMCoAQEAAAAAAAAAAA==</data>
</dict></dict></array></dict></plist>"#;
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { return };
            let mut hdr = [0u8; 16];
            if s.read_exact(&mut hdr).is_err() {
                continue;
            }
            let len = u32::from_le_bytes(hdr[0..4].try_into().unwrap()) as usize;
            let mut rest = vec![0u8; len - 16];
            let _ = s.read_exact(&mut rest);
            let total = u32::try_from(16 + body.len()).unwrap();
            let mut reply = Vec::new();
            reply.extend_from_slice(&total.to_le_bytes());
            reply.extend_from_slice(&1u32.to_le_bytes());
            reply.extend_from_slice(&8u32.to_le_bytes());
            reply.extend_from_slice(&hdr[12..16]);
            reply.extend_from_slice(body.as_bytes());
            let _ = s.write_all(&reply);
        }
    });
    path
}

#[cfg(unix)]
#[test]
fn install_all_skips_wifi_devices_with_warning() {
    // R1: a Wi-Fi-only fleet yields an empty plan and a stderr warning that
    // names the skipped device.
    let dir = std::env::temp_dir().join(format!("td-fake-mux-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sock = fake_usbmuxd_with_wifi_device(&dir);
    let out = Command::cargo_bin("trolldeploy")
        .unwrap()
        .args(["install", "--all"])
        .env("USBMUXD_SOCKET_ADDRESS", &sock)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(2), "stderr: {stderr}");
    assert!(
        !stdout.contains("OK ") && !stdout.contains("installed"),
        "no install should be attempted; stdout: {stdout}"
    );
    assert!(
        stderr.contains("skipping Wi-Fi device 00008030-000A1B2C3D4E5F60"),
        "stderr: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn install_blocked_app_exits_two() {
    // Spec 7.9: a blocklisted `--app` is a config error (exit 2), caught
    // before any device work.
    Command::cargo_bin("trolldeploy")
        .unwrap()
        .env("USBMUXD_SOCKET_ADDRESS", "/nonexistent/usbmuxd.sock")
        .args(["install", "--udid", "X", "--app", "Settings"])
        .assert()
        .failure()
        .code(2)
        .stderr(contains("is in the blocklist"));
}
