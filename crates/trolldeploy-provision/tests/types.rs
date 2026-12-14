#![cfg(feature = "test-support")]
use trolldeploy_provision::types::*;

#[test]
fn keychain_account_for_ssid_roundtrip() {
    assert_eq!(keychain_account_for_ssid("Home Net"), "wifi:Home Net");
    assert_ne!(
        keychain_account_for_ssid("a"),
        keychain_account_for_ssid("b")
    );
    assert_eq!(WifiEncryption::Wpa2.ios_string(), "WPA");
    assert_eq!(WifiEncryption::None.ios_string(), "None");
}

#[test]
fn memory_secret_store_roundtrip() {
    let s = MemoryStore::new();
    let acct = keychain_account_for_ssid("x");
    assert_eq!(s.get(&acct).unwrap(), None);
    s.set(&acct, "pw").unwrap();
    assert_eq!(s.get(&acct).unwrap().as_deref(), Some("pw"));
    s.delete(&acct).unwrap();
    assert_eq!(s.get(&acct).unwrap(), None);
}
