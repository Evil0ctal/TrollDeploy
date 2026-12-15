use plist::Value;
use trolldeploy_provision::cloudconfig::build_cloud_configuration;
use trolldeploy_provision::skipkeys::SKIP_SETUP_IOS15_17;

#[test]
fn skip_setup_has_61_keys_no_ios18plus() {
    let k = SKIP_SETUP_IOS15_17;
    assert_eq!(k.len(), 61);
    for absent in [
        "CameraButton",
        "Intelligence",
        "Multitasking",
        "EnableLockdownMode",
        "DeviceFeaturesTour",
    ] {
        assert!(!k.contains(&absent), "{absent}");
    }
    for present in [
        "ActionButton",
        "DisplayTone",
        "HomeButtonSensitivity",
        "OnBoarding",
        "Zoom",
    ] {
        assert!(k.contains(&present), "{present}");
    }
    let mut u = k.to_vec();
    u.sort();
    u.dedup();
    assert_eq!(u.len(), 61, "duplicates");
}

#[test]
fn cloud_config_supervising_has_exactly_seven_keys() {
    let cert = Value::Array(vec![Value::Data(vec![1, 2, 3])]);
    let d = build_cloud_configuration(SKIP_SETUP_IOS15_17, Some(cert.clone()), "Org");
    let mut keys: Vec<&str> = d.keys().map(|s| s.as_str()).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "AllowPairing",
            "IsMultiUser",
            "IsSupervised",
            "OrganizationMagic",
            "OrganizationName",
            "SkipSetup",
            "SupervisorHostCertificates"
        ]
    );
    assert_eq!(d.get("SupervisorHostCertificates"), Some(&cert));
    assert_eq!(
        d.get("OrganizationName").and_then(|v| v.as_string()),
        Some("Org")
    );
    assert_eq!(
        d.get("IsSupervised").and_then(|v| v.as_boolean()),
        Some(true)
    );
    assert_eq!(
        d.get("IsMultiUser").and_then(|v| v.as_boolean()),
        Some(false)
    );
    assert_eq!(
        d.get("SkipSetup")
            .and_then(|v| v.as_array())
            .map(|a| a.len()),
        Some(61)
    );
    let magic = d
        .get("OrganizationMagic")
        .and_then(|v| v.as_string())
        .unwrap();
    assert!(uuid::Uuid::parse_str(magic).is_ok());
}

#[test]
fn cloud_config_without_cert_has_two_keys() {
    let d = build_cloud_configuration(SKIP_SETUP_IOS15_17, None, "Org");
    assert_eq!(d.len(), 2);
    assert!(d.contains_key("AllowPairing") && d.contains_key("SkipSetup"));
}
