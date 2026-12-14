use std::path::PathBuf;
use trolldeploy_core::helper::probe::{classify, ProbeVerdict, HELPER_SENTINEL_BUNDLE_IDS};
use trolldeploy_core::transport::installation_proxy::SystemApp;

const U: &str = "11111111-1111-1111-1111-111111111111";

fn mk(uuid: &str, name: &str, bundle_id: &str) -> SystemApp {
    SystemApp {
        bundle_name: format!("{name}.app"),
        path: PathBuf::from(format!(
            "/private/var/containers/Bundle/Application/{uuid}/{name}.app"
        )),
        container_uuid: uuid.into(),
        bundle_identifier: Some(bundle_id.into()),
    }
}

#[test]
fn classify_apple_tips_as_not_installed() {
    let apps = vec![mk(U, "Tips", "com.apple.tips")];
    assert_eq!(classify(&apps, U), ProbeVerdict::NotInstalled);
}

#[test]
fn classify_orphan_sentinel_alone_is_not_installed() {
    // Regression: a stale MBHelperApp orphan must not flip a stock Tips slot.
    assert!(!HELPER_SENTINEL_BUNDLE_IDS.is_empty());
    let apps = vec![
        mk(U, "Tips", "com.apple.tips"),
        mk("Applications", "MBHelperApp", HELPER_SENTINEL_BUNDLE_IDS[0]),
    ];
    assert_eq!(classify(&apps, U), ProbeVerdict::NotInstalled);
}

#[test]
fn classify_helper_in_container_is_installed() {
    let apps = vec![mk(U, "Tips", "com.opa334.trollstorepersistencehelper")];
    assert_eq!(classify(&apps, U), ProbeVerdict::AlreadyInstalled);
}

#[test]
fn classify_stock_tips_is_not_installed() {
    let apps = vec![mk(U, "Tips", "com.apple.tips")];
    assert_eq!(classify(&apps, U), ProbeVerdict::NotInstalled);
}

#[test]
fn classify_empty_browse_is_ambiguous() {
    assert_eq!(classify(&[], U), ProbeVerdict::Ambiguous);
}

#[test]
fn classify_missing_container_as_ambiguous() {
    assert_eq!(classify(&[], U), ProbeVerdict::Ambiguous);
}

#[test]
fn classify_unknown_slot_name_as_ambiguous() {
    let apps = vec![mk(U, "SomethingElse", "com.example.unknown")];
    assert_eq!(classify(&apps, U), ProbeVerdict::Ambiguous);
}

#[test]
fn classify_missing_bundle_id_as_ambiguous() {
    let mut a = mk(U, "Tips", "x");
    a.bundle_identifier = None;
    assert_eq!(classify(&[a], U), ProbeVerdict::Ambiguous);
}
