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

#[test]
fn hints_for_user_actionable_variants() {
    use std::path::PathBuf;
    let cases: Vec<(Error, &str)> = vec![
        (Error::Unpaired { udid: "u".into() }, "Open Finder/iTunes"),
        (
            Error::Unsupported {
                os: "iOS".into(),
                version: "1".into(),
                build: "b".into(),
            },
            "This iOS build",
        ),
        (Error::FindMyEnabled, "Settings"),
        (
            Error::AppNotFound {
                name: "x".into(),
                available: vec![],
            },
            "Pass --app",
        ),
        (
            Error::NoSuitableApp {
                tried: vec![],
                available: vec![],
            },
            "No removable system app",
        ),
        (
            Error::AppNotRemovable { name: "x".into() },
            "Only apps under",
        ),
        (
            Error::BlockedApp { name: "x".into() },
            "This app is reserved",
        ),
        (
            Error::HelperMismatch {
                expected_sha256: "a".into(),
                got_sha256: "b".into(),
            },
            "The helper binary",
        ),
        (
            Error::ConfigParse {
                path: PathBuf::from("devices.toml"),
                reason: "r".into(),
            },
            "Open your devices.toml",
        ),
    ];
    for (e, prefix) in cases {
        let h = e.hint().unwrap_or_else(|| panic!("no hint for {e}"));
        assert!(h.starts_with(prefix), "{h}");
        assert!(e.with_hint().contains("\n  hint: "));
    }
    assert!(Error::Transport("t".into()).hint().is_none());
    assert!(Error::WatchCancelled.hint().is_none());
    assert_eq!(Error::Http("h".into()).with_hint(), "HTTP error: h");
}
