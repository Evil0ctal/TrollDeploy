#![cfg(feature = "test-support")]
use trolldeploy_provision::backend::InstalledProfile;
use trolldeploy_provision::mcinstall_wire as w;
use trolldeploy_provision::mock::MockBackend;
use trolldeploy_provision::ProvisionError;

fn prof(id: &str, uuid: &str) -> InstalledProfile {
    InstalledProfile {
        identifier: id.into(),
        uuid: Some(uuid.into()),
        payload_type: None,
    }
}

#[tokio::test]
async fn open_maps_start_failure_to_setup_buddy_error() {
    let b = MockBackend::new();
    b.state().mcinstall_open_error = Some("InvalidService".into());
    let mut mc = b.mcinstall();
    let err = w::open(&mut mc).await.unwrap_err();
    assert!(
        matches!(err, ProvisionError::McInstallUnavailableAtSetupBuddy(r) if r.contains("InvalidService"))
    );
}

#[tokio::test]
async fn install_profile_maps_error_status() {
    let b = MockBackend::new();
    b.state().mcinstall_add_profile_error = Some("ProfileInstallFailure".into());
    let mut mc = b.mcinstall();
    let err = w::install_profile(&mut mc, b"x").await.unwrap_err();
    assert!(matches!(err, ProvisionError::McInstallFailed(r) if r == "ProfileInstallFailure"));
}

#[tokio::test]
async fn is_profile_installed_matches_on_identifier() {
    let b = MockBackend::new();
    b.state().profiles = vec![prof("com.example.a", "UUID-1")];
    let mut mc = b.mcinstall();
    assert!(w::is_profile_installed(&mut mc, "com.example.a")
        .await
        .unwrap());
    assert!(!w::is_profile_installed(&mut mc, "UUID-1").await.unwrap());
    assert!(!w::is_profile_installed(&mut mc, "com.example.b")
        .await
        .unwrap());
}

#[tokio::test]
async fn list_profiles_passthrough() {
    let b = MockBackend::new();
    b.state().profiles = vec![prof("a", "1"), prof("b", "2")];
    let mut mc = b.mcinstall();
    assert_eq!(w::list_profiles(&mut mc).await.unwrap().len(), 2);
}
