use trolldeploy_core::doctor::{check_ios_version_str, CheckStatus};

#[test]
fn ios_str_passes_17_0() {
    assert_eq!(check_ios_version_str("17.0").status, CheckStatus::Pass);
}
#[test]
fn ios_str_passes_15_3_1() {
    assert_eq!(check_ios_version_str("15.3.1").status, CheckStatus::Pass);
}
#[test]
fn ios_str_fails_17_0_1_outside_window() {
    assert_eq!(check_ios_version_str("17.0.1").status, CheckStatus::Fail);
}
#[test]
fn ios_str_fails_18() {
    let r = check_ios_version_str("18.0");
    assert_eq!(r.status, CheckStatus::Fail);
    assert!(r.hint.unwrap().contains("18"));
}
#[test]
fn ios_str_fails_unparseable() {
    assert_eq!(check_ios_version_str("banana").status, CheckStatus::Fail);
}
