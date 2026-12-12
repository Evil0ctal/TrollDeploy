use std::path::PathBuf;
use trolldeploy_core::helper::probe::{classify, ProbeVerdict, HELPER_BUNDLE_IDS};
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
fn classify_helper_bundle_id_as_installed() {
    assert!(!HELPER_BUNDLE_IDS.is_empty());
    let apps = vec![mk(U, "Tips", HELPER_BUNDLE_IDS[0])];
    assert_eq!(classify(&apps, U), ProbeVerdict::AlreadyInstalled);
}

#[test]
fn classify_missing_container_as_ambiguous() {
    assert_eq!(classify(&[], U), ProbeVerdict::Ambiguous);
}

#[test]
fn classify_unknown_bundle_id_as_ambiguous() {
    let apps = vec![mk(U, "Tips", "com.example.unknown")];
    assert_eq!(classify(&apps, U), ProbeVerdict::Ambiguous);
}

#[test]
fn classify_missing_bundle_id_as_ambiguous() {
    let mut a = mk(U, "Tips", "x");
    a.bundle_identifier = None;
    assert_eq!(classify(&[a], U), ProbeVerdict::Ambiguous);
}
