// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! R5: SIGINT delivered mid-batch must drain gracefully, print the summary,
//! and exit with a documented code (never a raw 130 signal death).
//!
//! The child is pointed at a usbmuxd socket that cannot exist, so every
//! per-device attempt fails fast without hardware.

#![cfg(unix)]

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

const EXIT_DEADLINE: Duration = Duration::from_secs(5);

fn spawn(json: bool) -> Child {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_trolldeploy"));
    if json {
        cmd.arg("--json");
    }
    cmd.args([
        "install",
        "--udid",
        "0000000000000000000000000000000000000001",
        "--udid",
        "0000000000000000000000000000000000000002",
        "--udid",
        "0000000000000000000000000000000000000003",
        "--concurrency",
        "2",
    ])
    .env("USBMUXD_SOCKET_ADDRESS", "/tmp/no-such-usbmuxd.sock")
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    cmd.spawn().expect("spawn trolldeploy")
}

/// Drain a pipe on a thread; notify `first` when the first chunk arrives.
fn drain<R: Read + Send + 'static>(
    mut pipe: R,
    first: Option<mpsc::Sender<()>>,
) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = pipe.read(&mut buf) {
            if n == 0 {
                break;
            }
            if out.is_empty() {
                if let Some(tx) = &first {
                    let _ = tx.send(());
                }
            }
            out.extend_from_slice(&buf[..n]);
        }
        String::from_utf8_lossy(&out).into_owned()
    })
}

/// Send SIGINT mid-batch, wait for exit, and return `(exit_code, stdout, stderr)`.
fn run_with_sigint(json: bool) -> (i32, String, String) {
    let mut child = spawn(json);
    let (tx, rx) = mpsc::channel();
    let out = drain(child.stdout.take().expect("piped stdout"), None);
    let err = drain(child.stderr.take().expect("piped stderr"), Some(tx));

    // The first stderr chunk (a transport retry notice) proves the batch is
    // running and its SIGINT handler is polled; the extra 100 ms puts us
    // squarely mid-batch (retries back off for ~1.5 s).
    let _ = rx.recv_timeout(Duration::from_secs(3));
    sleep(Duration::from_millis(100));
    // SAFETY: plain `kill(2)` on our own child's pid; no memory is touched.
    // If the child already exited, ESRCH is returned and ignored.
    let _ = unsafe {
        libc::kill(
            i32::try_from(child.id()).expect("pid fits i32"),
            libc::SIGINT,
        )
    };

    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().expect("try_wait") {
            break s;
        }
        if start.elapsed() > EXIT_DEADLINE {
            let _ = child.kill();
            panic!("child did not exit within {EXIT_DEADLINE:?} of SIGINT");
        }
        sleep(Duration::from_millis(20));
    };
    let code = status
        .code()
        .unwrap_or_else(|| panic!("child killed by signal (not handled): {status:?}"));
    (
        code,
        out.join().expect("stdout"),
        err.join().expect("stderr"),
    )
}

#[test]
fn sigint_mid_batch_prints_summary_text() {
    let (code, stdout, stderr) = run_with_sigint(false);
    assert!(matches!(code, 0..=2), "unexpected exit code {code}");
    // Text-mode summary goes to stderr; accept either stream.
    assert!(
        stdout.contains("summary:") || stderr.contains("summary:"),
        "no summary line; stdout={stdout:?} stderr={stderr:?}"
    );
}

#[test]
fn sigint_mid_batch_emits_summary_event_json() {
    let (code, stdout, _) = run_with_sigint(true);
    assert!(matches!(code, 0..=2), "unexpected exit code {code}");
    let found = stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .any(|v| v.to_string().contains("\"summary\""));
    assert!(found, "no summary event in: {stdout}");
}
