use std::path::PathBuf;
use trolldeploy_core::error::Error;
use trolldeploy_core::transport::installation_proxy::{resolve_removable, SystemApp};

fn removable(name: &str, uuid: &str) -> SystemApp {
    SystemApp {
        bundle_name: format!("{name}.app"),
        path: PathBuf::from(format!(
            "/private/var/containers/Bundle/Application/{uuid}/{name}.app"
        )),
        container_uuid: uuid.into(),
    }
}

fn builtin(name: &str) -> SystemApp {
    SystemApp {
        bundle_name: format!("{name}.app"),
        path: PathBuf::from(format!("/Applications/{name}.app")),
        container_uuid: String::new(),
    }
}

#[test]
fn finds_removable_case_insensitive() {
    let apps = vec![removable("Tips", "AAAA-BBBB")];
    let a = resolve_removable(&apps, "tips").unwrap();
    assert_eq!(a.container_uuid, "AAAA-BBBB");
}

#[test]
fn accepts_dot_app_suffix() {
    let apps = vec![removable("Tips", "AAAA-BBBB")];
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
    let apps = vec![removable("Tips", "U")];
    assert!(matches!(
        resolve_removable(&apps, "Nope"),
        Err(Error::AppNotFound { .. })
    ));
}
