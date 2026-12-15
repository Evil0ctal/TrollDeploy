use trolldeploy_provision::mobileconfig::sanitize_identifier;
use trolldeploy_provision::restrictions::build_update_deferral_profile;
use trolldeploy_provision::types::{SavedWifiNetwork, WifiEncryption};
use trolldeploy_provision::wifi::{build_wifi_profile, profile_uuid};

fn net(enc: WifiEncryption, pw: Option<&str>) -> SavedWifiNetwork {
    SavedWifiNetwork {
        ssid: "Home WiFi!".into(),
        encryption: enc,
        password: pw.map(String::from),
    }
}

fn payload(bytes: &[u8]) -> plist::Dictionary {
    let v: plist::Value = plist::from_bytes(bytes).unwrap();
    let top = v.into_dictionary().unwrap();
    top.get("PayloadContent").unwrap().as_array().unwrap()[0]
        .as_dictionary()
        .unwrap()
        .clone()
}

#[test]
fn sanitize_trims_and_collapses() {
    assert_eq!(sanitize_identifier("  Home WiFi!! "), "Home-WiFi");
}

#[test]
fn wifi_profile_uuid_deterministic_truncated_sha1() {
    let a = profile_uuid("x");
    assert_eq!(a, profile_uuid("x"));
    assert_ne!(a, profile_uuid("y"));
    let parts: Vec<&str> = a.split('-').collect();
    assert_eq!(
        parts.iter().map(|p| p.len()).collect::<Vec<_>>(),
        [8, 4, 4, 4, 12]
    );
    assert!(a
        .chars()
        .all(|c| c == '-' || c.is_ascii_digit() || ('A'..='F').contains(&c)));
    // SHA1("go-ios.wifi.x") truncated to 16 bytes.
    use sha1::{Digest, Sha1};
    let d = Sha1::digest(b"go-ios.wifi.x");
    assert!(a
        .replace('-', "")
        .eq_ignore_ascii_case(&hex::encode(&d[..16])));
}

#[test]
fn wifi_profile_golden() {
    let p = build_wifi_profile(&net(WifiEncryption::Wpa2, Some("hunter2")), "TrollDeploy");
    assert_eq!(p.identifier(), "com.apple.wifi.managed.Home-WiFi");
    let got = p.to_plist_bytes().unwrap();
    let want = include_bytes!("../fixtures/wifi_profile_golden.plist");
    assert_eq!(String::from_utf8_lossy(&got), String::from_utf8_lossy(want));
}

#[test]
fn open_network_omits_password() {
    let p = build_wifi_profile(&net(WifiEncryption::None, Some("ignored")), "O");
    let inner = payload(&p.to_plist_bytes().unwrap());
    assert!(!inner.contains_key("Password"));
    assert_eq!(
        inner.get("EncryptionType").and_then(|v| v.as_string()),
        Some("None")
    );
}

#[test]
fn update_deferral_clamps_to_90_and_sets_both_keys() {
    let p = build_update_deferral_profile(500, "O");
    let inner = payload(&p.to_plist_bytes().unwrap());
    assert_eq!(
        inner
            .get("forceDelayedSoftwareUpdates")
            .and_then(|v| v.as_boolean()),
        Some(true)
    );
    assert_eq!(
        inner
            .get("enforcedSoftwareUpdateDelay")
            .and_then(|v| v.as_signed_integer()),
        Some(90)
    );
    assert_eq!(
        inner.get("PayloadType").and_then(|v| v.as_string()),
        Some("com.apple.applicationaccess")
    );
}

#[test]
fn update_deferral_clamps_zero_to_one() {
    let p = build_update_deferral_profile(0, "O");
    let inner = payload(&p.to_plist_bytes().unwrap());
    assert_eq!(
        inner
            .get("enforcedSoftwareUpdateDelay")
            .and_then(|v| v.as_signed_integer()),
        Some(1)
    );
}

#[test]
fn wifi_and_restrictions_identifiers_differ() {
    let w = build_wifi_profile(&net(WifiEncryption::Wpa2, Some("p")), "O");
    let r = build_update_deferral_profile(30, "O");
    assert_ne!(w.identifier(), r.identifier());
    assert_ne!(w.payload_uuid, r.payload_uuid);
}
