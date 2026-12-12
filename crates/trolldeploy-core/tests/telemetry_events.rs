use std::io::Write;
use std::sync::{Arc, Mutex};

use trolldeploy_core::error::Error;
use trolldeploy_core::telemetry::events::{classify_error, Emitter, Event, SummaryCounts};

#[derive(Clone, Default)]
struct SharedBuf(Arc<Mutex<Vec<u8>>>);

impl Write for SharedBuf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl SharedBuf {
    fn lines(&self) -> Vec<serde_json::Value> {
        let bytes = self.0.lock().unwrap().clone();
        std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
}

const UDID: &str = "6618c3a75e68948f3cf4dd651a0573e7ca8397d3";

#[test]
fn emit_pair_check_shape() {
    let buf = SharedBuf::default();
    let em = Emitter::into_writer(buf.clone());
    em.emit(UDID, Event::PairCheck { status: "paired" });
    let raw = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(
        raw.starts_with("{\"schema_version\":1,"),
        "schema_version must be first field; got: {raw}"
    );
    let v = &buf.lines()[0];
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["event"], "pair_check");
    assert_eq!(v["status"], "paired");
    assert_eq!(v["udid"], "6618c3a");
    assert!(v["ts"].as_str().unwrap().contains('T'));
    assert!(v["ts"].as_str().unwrap().ends_with('Z'));
}

#[test]
fn disabled_emitter_writes_nothing() {
    let em = Emitter::disabled();
    em.emit("...", Event::RestoreStart);
    em.summary(SummaryCounts {
        total: 1,
        installed: 1,
        skipped: 0,
        failed: 0,
        unsupported: 0,
    });
    assert!(!em.is_enabled());
}

#[test]
fn short_udid_is_defensive() {
    let buf = SharedBuf::default();
    let em = Emitter::into_writer(buf.clone());
    em.emit("abc", Event::RestoreStart);
    assert_eq!(buf.lines()[0]["udid"], "abc");
}

#[test]
fn summary_event_shape() {
    let buf = SharedBuf::default();
    let em = Emitter::into_writer(buf.clone());
    em.summary(SummaryCounts {
        total: 5,
        installed: 3,
        skipped: 1,
        failed: 1,
        unsupported: 0,
    });
    let v = &buf.lines()[0];
    assert_eq!(v["event"], "summary");
    assert_eq!(v["total"], 5);
    assert_eq!(v["installed"], 3);
    assert_eq!(v["skipped"], 1);
    assert_eq!(v["failed"], 1);
    assert_eq!(v["unsupported"], 0);
    assert!(v.get("udid").is_none());
}

#[test]
fn variant_payloads() {
    let buf = SharedBuf::default();
    let em = Emitter::into_writer(buf.clone());
    em.emit(
        UDID,
        Event::ProbeResult {
            already_installed: true,
        },
    );
    em.emit(UDID, Event::SkippedAlreadyInstalled { app: "Tips" });
    em.emit(
        UDID,
        Event::AppResolved {
            app: "Tips",
            via: "default",
        },
    );
    em.emit(UDID, Event::RestoreComplete);
    em.emit(UDID, Event::Installed { elapsed_ms: 42 });
    em.emit(
        UDID,
        Event::Failed {
            error: "boom",
            classified: "io",
        },
    );
    let l = buf.lines();
    assert_eq!(l[0]["already_installed"], true);
    assert_eq!(l[1]["event"], "skipped_already_installed");
    assert_eq!(l[1]["app"], "Tips");
    assert_eq!(l[2]["via"], "default");
    assert_eq!(l[3]["event"], "restore_complete");
    assert_eq!(l[4]["elapsed_ms"], 42);
    assert_eq!(l[5]["classified"], "io");
}

#[test]
fn classify_error_maps_classes() {
    assert_eq!(classify_error(&Error::Transport("x".into())), "transport");
    assert_eq!(
        classify_error(&Error::Unpaired { udid: "u".into() }),
        "unpaired"
    );
    assert_eq!(
        classify_error(&Error::BlockedApp { name: "n".into() }),
        "app"
    );
    assert_eq!(classify_error(&Error::Http("x".into())), "http");
    assert_eq!(classify_error(&Error::FindMyEnabled), "other");
}
