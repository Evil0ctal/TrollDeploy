use trolldeploy_core::error::Error;
use trolldeploy_core::transport::lockdown::{is_supported, DeviceValues};

fn v(ver: &str, build: &str) -> DeviceValues {
    DeviceValues {
        device_class: "iPhone".into(),
        product_version: ver.into(),
        build_version: build.into(),
    }
}

#[test]
fn ios_17_0_21a329_is_supported() {
    assert!(is_supported(&v("17.0", "21A329")).is_ok());
}

#[test]
fn ios_16_7_rc_20h18_is_supported() {
    assert!(is_supported(&v("16.7", "20H18")).is_ok());
}

#[test]
fn ios_16_7_release_is_rejected() {
    // Any 16.7 build != 20H18 must be rejected
    assert!(matches!(
        is_supported(&v("16.7", "20H19")),
        Err(Error::Unsupported { .. })
    ));
}

#[test]
fn ios_18_0_is_rejected() {
    assert!(matches!(
        is_supported(&v("18.0", "22A3354")),
        Err(Error::Unsupported { .. })
    ));
}

#[test]
fn ios_15_1_1_is_rejected() {
    // Plan non-goal: 15.0-15.1.1 not supported
    assert!(matches!(
        is_supported(&v("15.1.1", "19B81")),
        Err(Error::Unsupported { .. })
    ));
}
