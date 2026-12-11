use trolldeploy_core::error::Error;
use trolldeploy_core::transport::backup2::classify_error;

#[test]
fn find_my_mapped() {
    assert!(matches!(
        classify_error("Find My must be disabled"),
        Err(Error::FindMyEnabled)
    ));
}

#[test]
fn crash_on_purpose_is_ok() {
    assert!(classify_error("something crash_on_purpose happened").is_ok());
}

#[test]
fn unknown_bubbles_as_transport() {
    assert!(matches!(
        classify_error("ENOENT"),
        Err(Error::Transport(_))
    ));
}
