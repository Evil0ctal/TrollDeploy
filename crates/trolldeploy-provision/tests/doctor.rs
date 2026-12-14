#![cfg(feature = "test-support")]
use trolldeploy_core::doctor::CheckStatus;
use trolldeploy_provision::albert::{AlbertClient, AlbertEndpoints};
use trolldeploy_provision::backend::InstalledProfile;
use trolldeploy_provision::doctor as d;
use trolldeploy_provision::mock::MockBackend;
use trolldeploy_provision::ProvisionError;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn s(v: &str) -> plist::Value {
    plist::Value::String(v.into())
}

fn prof(id: &str) -> InstalledProfile {
    InstalledProfile {
        identifier: id.into(),
        uuid: Some("u".into()),
        payload_type: None,
    }
}

fn albert_at(url: &str) -> AlbertClient {
    AlbertClient::with_endpoints(AlbertEndpoints {
        drm_handshake: url.into(),
        device_activation: url.into(),
    })
}

async fn live_server() -> MockServer {
    let srv = MockServer::start().await;
    Mock::given(method("HEAD"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&srv)
        .await;
    srv
}

fn fresh(b: &MockBackend, ios: &str, build: &str) {
    b.set_value(None, "ActivationState", s("Unactivated"));
    b.set_value(None, "ProductVersion", s(ios));
    b.set_value(None, "BuildVersion", s(build));
}

// ---- gate ----
#[tokio::test]
async fn gate_fail_when_activated() {
    let b = MockBackend::new();
    b.set_value(None, "ActivationState", s("Activated"));
    b.state().supervised = true;
    let (mut l, mut a, mut m) = (b.lockdown(), b.activation(), b.mcinstall());
    let mut sess = MockBackend::session("U", &mut l, &mut a, &mut m);
    let r = d::check_setup_buddy_gate(&mut sess).await;
    assert_eq!(r.status, CheckStatus::Fail);
}

#[tokio::test]
async fn gate_pass_when_fresh() {
    let b = MockBackend::new();
    b.set_value(None, "ActivationState", s("Unactivated"));
    let (mut l, mut a, mut m) = (b.lockdown(), b.activation(), b.mcinstall());
    let mut sess = MockBackend::session("U", &mut l, &mut a, &mut m);
    assert_eq!(
        d::check_setup_buddy_gate(&mut sess).await.status,
        CheckStatus::Pass
    );
}

#[tokio::test]
async fn gate_pass_when_resumable() {
    let b = MockBackend::new();
    b.set_value(None, "ActivationState", s("Activated"));
    b.state()
        .cloud_config
        .insert("IsSupervised".into(), plist::Value::Boolean(false));
    let (mut l, mut a, mut m) = (b.lockdown(), b.activation(), b.mcinstall());
    let mut sess = MockBackend::session("U", &mut l, &mut a, &mut m);
    assert_eq!(
        d::check_setup_buddy_gate(&mut sess).await.status,
        CheckStatus::Pass
    );
}

// ---- albert ----
#[tokio::test]
async fn albert_ok() {
    let srv = live_server().await;
    let r = d::check_albert_reachability(&albert_at(&srv.uri())).await;
    assert_eq!(r.status, CheckStatus::Pass);
}

#[tokio::test]
async fn albert_unreachable() {
    let r = d::check_albert_reachability(&albert_at("http://127.0.0.1:1/")).await;
    assert_eq!(r.status, CheckStatus::Fail);
}

// ---- mdm ----
#[tokio::test]
async fn mdm_skip_when_unopenable() {
    let b = MockBackend::new();
    b.state().mcinstall_open_error = Some("InvalidService".into());
    let mut m = b.mcinstall();
    let r = d::check_no_existing_mdm_profile(&mut m).await;
    assert_eq!(r.status, CheckStatus::Skip);
    assert!(r.hint.unwrap().contains("deferred"));
}

#[tokio::test]
async fn mdm_fail_when_present() {
    for id in [
        "com.apple.mdm",
        "com.apple.configuration-profile-mdm",
        "com.apple.mdm.foo",
    ] {
        let b = MockBackend::new();
        b.state().profiles = vec![prof(id)];
        let mut m = b.mcinstall();
        assert_eq!(
            d::check_no_existing_mdm_profile(&mut m).await.status,
            CheckStatus::Fail,
            "{id}"
        );
    }
}

#[tokio::test]
async fn mdm_ok_user_only() {
    let b = MockBackend::new();
    b.state().profiles = vec![prof("com.example.wifi"), prof("com.apple.mdmish")];
    let mut m = b.mcinstall();
    assert_eq!(
        d::check_no_existing_mdm_profile(&mut m).await.status,
        CheckStatus::Pass
    );
}

// ---- pair / internet / banner ----
#[test]
fn pair_missing() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        d::check_pair_record_present("ABC", dir.path()).status,
        CheckStatus::Fail
    );
}

#[test]
fn pair_present() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("ABC.plist"), b"x").unwrap();
    assert_eq!(
        d::check_pair_record_present("ABC", dir.path()).status,
        CheckStatus::Pass
    );
    assert_eq!(
        d::check_pair_record_present("../ABC", dir.path()).status,
        CheckStatus::Fail
    );
}

#[tokio::test]
async fn internet_fail_offline() {
    let r = d::check_internet_reachable("http://127.0.0.1:1/").await;
    assert_eq!(r.status, CheckStatus::Fail);
}

#[tokio::test]
async fn internet_pass_online() {
    let srv = live_server().await;
    assert_eq!(
        d::check_internet_reachable(&srv.uri()).await.status,
        CheckStatus::Pass
    );
}

#[test]
fn banner_is_pass_with_disclosure() {
    let r = d::supervised_banner_notice("Acme");
    assert_eq!(r.status, CheckStatus::Pass);
    assert!(r.hint.unwrap().contains("Supervised by Acme"));
}

// ---- preflight ----
#[tokio::test]
async fn preflight_first_blocking_is_ios_when_outside_window() {
    let b = MockBackend::new();
    fresh(&b, "18.0", "22A100");
    let srv = live_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (mut l, mut a, mut m) = (b.lockdown(), b.activation(), b.mcinstall());
    let mut sess = MockBackend::session("U", &mut l, &mut a, &mut m);
    let rep = d::preflight(
        &mut sess,
        &albert_at(&srv.uri()),
        dir.path(),
        &srv.uri(),
        "Acme",
    )
    .await;
    assert!(
        matches!(rep.first_blocking, Some(ProvisionError::UnsupportedIOSVersion(v)) if v == "18.0")
    );
}

#[tokio::test]
async fn preflight_reports_all_records() {
    let b = MockBackend::new();
    fresh(&b, "15.3.1", "19D52");
    let srv = live_server().await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("U.plist"), b"x").unwrap();
    let (mut l, mut a, mut m) = (b.lockdown(), b.activation(), b.mcinstall());
    let mut sess = MockBackend::session("U", &mut l, &mut a, &mut m);
    let rep = d::preflight(
        &mut sess,
        &albert_at(&srv.uri()),
        dir.path(),
        &srv.uri(),
        "Acme",
    )
    .await;
    assert_eq!(rep.records.len(), 7);
    assert!(rep.first_blocking.is_none(), "{:?}", rep.records);
    // Failing early must not short-circuit the rest.
    let b2 = MockBackend::new();
    fresh(&b2, "18.0", "x");
    let (mut l, mut a, mut m) = (b2.lockdown(), b2.activation(), b2.mcinstall());
    let mut sess = MockBackend::session("U", &mut l, &mut a, &mut m);
    let rep = d::preflight(
        &mut sess,
        &albert_at(&srv.uri()),
        dir.path(),
        &srv.uri(),
        "Acme",
    )
    .await;
    assert_eq!(rep.records.len(), 7);
}

// ---- postflight ----
#[tokio::test]
async fn postflight_fails_when_helper_absent() {
    let b = MockBackend::new();
    b.set_value(None, "ActivationState", s("Activated"));
    b.state().supervised = true;
    b.state().profiles = vec![prof("wifi.id"), prof("defer.id")];
    // No device is attached in the test environment, so the helper cannot be found.
    let (mut l, mut a, mut m) = (b.lockdown(), b.activation(), b.mcinstall());
    let mut sess = MockBackend::session("NO-SUCH-UDID", &mut l, &mut a, &mut m);
    let recs = d::postflight(
        &mut sess,
        Some("wifi.id"),
        Some("defer.id"),
        "NO-SUCH-UDID",
        trolldeploy_core::transport::installation_proxy::AppSource::DefaultWithFallback,
    )
    .await;
    let by = |n: &str| recs.iter().find(|r| r.name == n).unwrap().status;
    assert_eq!(by("activated"), CheckStatus::Pass);
    assert_eq!(by("supervised"), CheckStatus::Pass);
    assert_eq!(by("wi-fi profile"), CheckStatus::Pass);
    assert_eq!(by("update-deferral profile"), CheckStatus::Pass);
    assert_eq!(by("helper installed"), CheckStatus::Fail);
    assert!(!recs.iter().any(|r| r.name.contains("lock")));
}

// ---- first_blocking payloads ----
async fn run_preflight(b: &MockBackend, with_pair: bool) -> d::PreflightReport {
    let srv = live_server().await;
    let dir = tempfile::tempdir().unwrap();
    if with_pair {
        std::fs::write(dir.path().join("U.plist"), b"x").unwrap();
    }
    let (mut l, mut a, mut m) = (b.lockdown(), b.activation(), b.mcinstall());
    let mut sess = MockBackend::session("U", &mut l, &mut a, &mut m);
    d::preflight(
        &mut sess,
        &albert_at(&srv.uri()),
        dir.path(),
        &srv.uri(),
        "Acme",
    )
    .await
}

#[tokio::test]
async fn first_blocking_gate_carries_raw_state_not_doubled() {
    let b = MockBackend::new();
    fresh(&b, "15.3.1", "19D52");
    b.set_value(None, "ActivationState", s("Activated"));
    b.state().supervised = true;
    let rep = run_preflight(&b, true).await;
    let e = rep.first_blocking.expect("blocking");
    assert!(
        matches!(&e, ProvisionError::NotAtSetupBuddy(st) if st == "Activated"),
        "{e:?}"
    );
    assert_eq!(
        e.to_string()
            .matches("not a fresh device at Setup Buddy")
            .count(),
        1
    );
}

#[tokio::test]
async fn first_blocking_mdm_carries_bare_identifier() {
    let b = MockBackend::new();
    fresh(&b, "15.3.1", "19D52");
    b.state().profiles = vec![prof("com.apple.mdm.acme")];
    let rep = run_preflight(&b, true).await;
    let e = rep.first_blocking.expect("blocking");
    assert!(
        matches!(&e, ProvisionError::ExistingMDMEnrollment(id) if id == "com.apple.mdm.acme"),
        "{e:?}"
    );
    assert_eq!(e.to_string().matches("already enrolled in MDM").count(), 1);
}

// ---- pair record vs working session ----
#[tokio::test]
async fn preflight_pair_skips_when_session_proves_pairing() {
    let b = MockBackend::new();
    fresh(&b, "15.3.1", "19D52");
    let rep = run_preflight(&b, false).await;
    let pair = rep
        .records
        .iter()
        .find(|r| r.name == "pair record")
        .unwrap();
    assert_eq!(pair.status, CheckStatus::Skip);
    assert!(rep.first_blocking.is_none(), "{:?}", rep.first_blocking);
}

#[tokio::test]
async fn preflight_pair_fails_without_session_evidence() {
    let b = MockBackend::new(); // no ProductVersion readable
    b.set_value(None, "ActivationState", s("Unactivated"));
    let rep = run_preflight(&b, false).await;
    let pair = rep
        .records
        .iter()
        .find(|r| r.name == "pair record")
        .unwrap();
    assert_eq!(pair.status, CheckStatus::Fail);
}
