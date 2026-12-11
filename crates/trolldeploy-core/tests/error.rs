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
