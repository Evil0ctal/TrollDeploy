use trolldeploy_core::error::Error;

#[test]
fn unpaired_error_carries_udid() {
    let e = Error::Unpaired {
        udid: "0000-1111".into(),
    };
    assert!(format!("{e}").contains("0000-1111"));
}
