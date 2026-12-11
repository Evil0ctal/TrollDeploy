use trolldeploy_core::error::Error;
use trolldeploy_core::helper;

#[tokio::test]
async fn explicit_path_with_wrong_sha_rejected() {
    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"not the helper").unwrap();
    let err = helper::resolve(Some(tmp.path()), false).await.unwrap_err();
    assert!(matches!(err, Error::HelperMismatch { .. }));
}

#[tokio::test]
async fn explicit_path_unverified_accepts_anything() {
    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"arbitrary").unwrap();
    let bytes = helper::resolve(Some(tmp.path()), true).await.unwrap();
    assert_eq!(bytes.0, b"arbitrary");
}
