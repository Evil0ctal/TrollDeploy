//! Shape tests for the global --verbose/--quiet/--log-file flags.

use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_trolldeploy"))
}

#[test]
fn verbose_and_quiet_conflict() {
    let out = bin().args(["-v", "-q", "doctor"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot be used with"));
}

#[test]
fn log_file_is_created() {
    let dir = std::env::temp_dir().join(format!("td-logflag-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.log");
    let out = bin()
        .args([
            "--log-file",
            path.to_str().unwrap(),
            "completions",
            "--shell",
            "bash",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(path.exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn log_file_unwritable_warns_but_runs() {
    let out = bin()
        .args([
            "--log-file",
            "/nonexistent-dir/x.log",
            "completions",
            "--shell",
            "bash",
        ])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("failed to initialize logging"));
}
