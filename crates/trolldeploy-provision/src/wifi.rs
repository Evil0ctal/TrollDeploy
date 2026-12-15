//! Wi-Fi configuration profile builder (Addendum §C).

use crate::mobileconfig::{sanitize_identifier, Profile};
use crate::types::{SavedWifiNetwork, WifiEncryption};
use plist::Dictionary;
use sha1::{Digest, Sha1};

/// go-ios deterministic UUID: truncated SHA-1 (NOT RFC 4122), uppercase `8-4-4-4-12`.
pub fn profile_uuid(seed: &str) -> String {
    let d = Sha1::digest(format!("go-ios.wifi.{seed}").as_bytes());
    let hx = |b: &[u8]| b.iter().map(|x| format!("{x:02X}")).collect::<String>();
    format!(
        "{}-{}-{}-{}-{}",
        hx(&d[0..4]),
        hx(&d[4..6]),
        hx(&d[6..8]),
        hx(&d[8..10]),
        hx(&d[10..16])
    )
}

pub fn build_wifi_profile(net: &SavedWifiNetwork, organization: &str) -> Profile {
    let identifier = format!("com.apple.wifi.managed.{}", sanitize_identifier(&net.ssid));
    let mut p = Dictionary::new();
    p.insert("AutoJoin".into(), true.into());
    p.insert("EncryptionType".into(), net.encryption.ios_string().into());
    p.insert("HIDDEN_NETWORK".into(), false.into());
    p.insert("SSID_STR".into(), net.ssid.clone().into());
    if net.encryption != WifiEncryption::None {
        if let Some(pw) = &net.password {
            p.insert("Password".into(), pw.clone().into());
        }
    }
    p.insert("PayloadDisplayName".into(), "Wi-Fi".into());
    p.insert("PayloadIdentifier".into(), identifier.clone().into());
    p.insert("PayloadType".into(), "com.apple.wifi.managed".into());
    p.insert(
        "PayloadUUID".into(),
        profile_uuid(&format!("{}.payload", net.ssid)).into(),
    );
    p.insert("PayloadVersion".into(), 1i64.into());
    Profile::new(
        identifier,
        profile_uuid(&net.ssid),
        format!("Wi-Fi ({})", net.ssid),
        organization.to_string(),
        p,
    )
}
