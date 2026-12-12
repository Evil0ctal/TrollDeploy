use trolldeploy_core::error::Error;

#[test]
fn unsupported_displays_version_and_build() {
    let e = Error::Unsupported {
        os: "iOS".into(),
        version: "18.0".into(),
        build: "22A3354".into(),
    };
    let s = format!("{e}");
    assert!(s.contains("iOS 18.0"));
    assert!(s.contains("22A3354"));
}

#[test]
fn display_phase2_variants() {
    assert_eq!(
        Error::BlockedApp {
            name: "Settings".into()
        }
        .to_string(),
        "app is blocked from use as an install vector: Settings",
    );
    assert_eq!(
        Error::NoSuitableApp {
            tried: vec!["Tips".into(), "GarageBand".into()],
            available: vec!["News".into()],
        }
        .to_string(),
        "no suitable target app found; tried [Tips, GarageBand]; available: [News]",
    );
    assert_eq!(
        Error::ConfigParse {
            path: "/x/devices.toml".into(),
            reason: "unknown field `foo` at line 3".into(),
        }
        .to_string(),
        "config error in /x/devices.toml: unknown field `foo` at line 3",
    );
    assert_eq!(
        Error::WatchCancelled.to_string(),
        "watch cancelled by SIGINT",
    );
    assert_eq!(
        Error::AppNotFound {
            name: "Tips".into(),
            available: vec!["Books".into()],
        }
        .to_string(),
        "app not found: Tips; available: [Books]",
    );
}
