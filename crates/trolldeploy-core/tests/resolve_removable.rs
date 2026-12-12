#![allow(deprecated)] // legacy resolve_removable tests kept until it is removed

use std::path::PathBuf;
use trolldeploy_core::error::Error;
use trolldeploy_core::transport::installation_proxy::{
    is_removable, resolve_removable, resolve_target, AppSource, SystemApp,
};

fn app(uuid: &str, name: &str) -> SystemApp {
    SystemApp {
        bundle_name: format!("{name}.app"),
        path: PathBuf::from(format!(
            "/private/var/containers/Bundle/Application/{uuid}/{name}.app"
        )),
        container_uuid: uuid.into(),
        bundle_identifier: None,
    }
}

const U1: &str = "11111111-1111-1111-1111-111111111111";
const U2: &str = "22222222-2222-2222-2222-222222222222";
const GOOD: &str =
    "/private/var/containers/Bundle/Application/12345678-1234-1234-1234-1234567890AB";

#[test]
fn is_removable_accepts_canonical_segments() {
    assert!(is_removable(&PathBuf::from(format!("{GOOD}/Tips.app"))));
}

#[test]
fn is_removable_rejects_parent_traversal() {
    assert!(!is_removable(&PathBuf::from(format!(
        "{GOOD}/../Settings.app"
    ))));
}

#[test]
fn is_removable_rejects_wrong_depth() {
    assert!(!is_removable(&PathBuf::from(format!(
        "{GOOD}/Tips.app/Sub"
    ))));
}

#[test]
fn is_removable_rejects_bad_uuid() {
    assert!(!is_removable(&PathBuf::from(
        "/private/var/containers/Bundle/Application/NOT-A-UUID/Tips.app"
    )));
}

#[test]
fn is_removable_rejects_non_app_suffix() {
    assert!(!is_removable(&PathBuf::from(format!("{GOOD}/Tips"))));
}

#[test]
fn resolve_target_default_picks_tips_when_present() {
    let apps = vec![app(U1, "GarageBand"), app(U2, "Tips")];
    let chosen = resolve_target(&apps, AppSource::DefaultWithFallback).unwrap();
    assert_eq!(chosen.bundle_name, "Tips.app");
}

#[test]
fn resolve_target_default_falls_back_past_missing_tips() {
    let apps = vec![app(U1, "GarageBand")];
    let chosen = resolve_target(&apps, AppSource::DefaultWithFallback).unwrap();
    assert_eq!(chosen.bundle_name, "GarageBand.app");
}

#[test]
fn resolve_target_default_reports_no_suitable_when_chain_empty() {
    let apps = vec![app(U1, "Settings")];
    let err = resolve_target(&apps, AppSource::DefaultWithFallback).unwrap_err();
    match err {
        Error::NoSuitableApp { tried, available } => {
            assert_eq!(tried.len(), 10);
            assert!(
                available.is_empty(),
                "Settings is blocked so available must be empty"
            );
        }
        other => panic!("expected NoSuitableApp, got {other:?}"),
    }
}

#[test]
fn resolve_target_explicit_blocked_rejects() {
    let apps = vec![app(U1, "Settings")];
    let err = resolve_target(&apps, AppSource::Explicit("Settings".into())).unwrap_err();
    assert!(matches!(err, Error::BlockedApp { .. }));
}

#[test]
fn resolve_target_explicit_missing_lists_available() {
    let apps = vec![app(U1, "Tips")];
    let err = resolve_target(&apps, AppSource::Explicit("News".into())).unwrap_err();
    match err {
        Error::AppNotFound { name, available } => {
            assert_eq!(name, "News");
            assert_eq!(available, vec!["Tips".to_string()]);
        }
        other => panic!("expected AppNotFound, got {other:?}"),
    }
}

// ---- legacy resolve_removable ----

fn legacy_removable(name: &str, uuid: &str) -> SystemApp {
    SystemApp {
        bundle_name: format!("{name}.app"),
        path: PathBuf::from(format!(
            "/private/var/containers/Bundle/Application/{uuid}/{name}.app"
        )),
        container_uuid: uuid.into(),
        bundle_identifier: None,
    }
}

fn builtin(name: &str) -> SystemApp {
    SystemApp {
        bundle_name: format!("{name}.app"),
        path: PathBuf::from(format!("/Applications/{name}.app")),
        container_uuid: String::new(),
        bundle_identifier: None,
    }
}

#[test]
fn finds_removable_case_insensitive() {
    let apps = vec![legacy_removable("Tips", "AAAA-BBBB")];
    let a = resolve_removable(&apps, "tips").unwrap();
    assert_eq!(a.container_uuid, "AAAA-BBBB");
}

#[test]
fn accepts_dot_app_suffix() {
    let apps = vec![legacy_removable("Tips", "AAAA-BBBB")];
    assert!(resolve_removable(&apps, "Tips.app").is_ok());
}

#[test]
fn rejects_non_removable() {
    let apps = vec![builtin("MobileMail")];
    assert!(matches!(
        resolve_removable(&apps, "MobileMail"),
        Err(Error::AppNotRemovable { .. })
    ));
}

#[test]
fn rejects_missing() {
    let apps = vec![legacy_removable("Tips", "U")];
    assert!(matches!(
        resolve_removable(&apps, "Nope"),
        Err(Error::AppNotFound { .. })
    ));
}
