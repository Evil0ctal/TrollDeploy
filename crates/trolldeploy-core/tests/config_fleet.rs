use std::io::Write;
use tempfile::NamedTempFile;
use trolldeploy_core::config::fleet::{parse, FleetConfig};
use trolldeploy_core::error::Error;

fn write(contents: &str) -> NamedTempFile {
    let mut f = NamedTempFile::new().unwrap();
    f.write_all(contents.as_bytes()).unwrap();
    f
}

#[test]
fn parse_minimal() {
    let f = write(
        r#"
[[devices]]
udid = "6618c3a75e68948f3cf4dd651a0573e7ca8397d3"
"#,
    );
    let cfg: FleetConfig = parse(f.path()).unwrap();
    assert_eq!(cfg.devices.len(), 1);
    assert_eq!(
        cfg.devices[0].udid,
        "6618c3a75e68948f3cf4dd651a0573e7ca8397d3"
    );
    assert_eq!(cfg.defaults.concurrency, None);
}

#[test]
fn parse_with_defaults_and_overrides() {
    let f = write(
        r#"
[defaults]
app = "Tips"
concurrency = 6
retry_failed = 3
reboot = true

[[devices]]
udid = "6618c3a75e68948f3cf4dd651a0573e7ca8397d3"

[[devices]]
udid = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
app = "GarageBand"
reboot = false
"#,
    );
    let cfg: FleetConfig = parse(f.path()).unwrap();
    assert_eq!(cfg.defaults.app.as_deref(), Some("Tips"));
    assert_eq!(cfg.defaults.concurrency, Some(6));
    assert_eq!(cfg.devices[1].app.as_deref(), Some("GarageBand"));
    assert_eq!(cfg.devices[1].reboot, Some(false));
}

#[test]
fn reject_duplicate_udid() {
    let f = write(
        r#"
[[devices]]
udid = "6618c3a75e68948f3cf4dd651a0573e7ca8397d3"
[[devices]]
udid = "6618c3a75e68948f3cf4dd651a0573e7ca8397d3"
"#,
    );
    let err = parse(f.path()).unwrap_err();
    match err {
        Error::ConfigParse { reason, .. } => assert!(reason.contains("duplicate")),
        other => panic!("expected ConfigParse, got {other:?}"),
    }
}

#[test]
fn reject_empty_devices() {
    let f = write("[defaults]\napp = \"Tips\"\n");
    let err = parse(f.path()).unwrap_err();
    assert!(matches!(err, Error::ConfigParse { .. }));
}

#[test]
fn reject_bad_udid_shape() {
    let f = write(
        r#"
[[devices]]
udid = "not-a-udid"
"#,
    );
    let err = parse(f.path()).unwrap_err();
    assert!(matches!(err, Error::ConfigParse { .. }));
}

#[test]
fn reject_unknown_field_in_defaults() {
    let f = write(
        r#"
[defaults]
nonsense = 1
[[devices]]
udid = "6618c3a75e68948f3cf4dd651a0573e7ca8397d3"
"#,
    );
    let err = parse(f.path()).unwrap_err();
    assert!(matches!(err, Error::ConfigParse { .. }));
}

#[test]
fn reject_concurrency_out_of_range() {
    let f = write(
        r#"
[defaults]
concurrency = 100

[[devices]]
udid = "6618c3a75e68948f3cf4dd651a0573e7ca8397d3"
"#,
    );
    let err = parse(f.path()).unwrap_err();
    match err {
        Error::ConfigParse { reason, .. } => assert!(reason.contains("1..=8")),
        other => panic!("expected ConfigParse, got {other:?}"),
    }
}

#[test]
fn parse_modern_and_mixed_udids() {
    let f = write(
        r#"
[[devices]]
udid = "00008110-001A2B3C4D5E6F78"
[[devices]]
udid = "6618c3a75e68948f3cf4dd651a0573e7ca8397d3"
"#,
    );
    let cfg: FleetConfig = parse(f.path()).unwrap();
    assert_eq!(cfg.devices.len(), 2);
}

#[test]
fn reject_malformed_modern_udid() {
    let f = write(
        r#"
[[devices]]
udid = "0000811-0001A2B3C4D5E6F78"
"#,
    );
    assert!(parse(f.path()).is_err());
}
