#![cfg(feature = "test-support")]
use plist::Value;
use trolldeploy_provision::activation::{activate, read_setup_gate, ActivationOutcome};
use trolldeploy_provision::albert::{AlbertClient, AlbertEndpoints};
use trolldeploy_provision::mock::MockBackend;
use trolldeploy_provision::types::SetupGate;
use trolldeploy_provision::ProvisionError;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn s(v: &str) -> Value {
    Value::String(v.into())
}

fn mock_with_state(state: Option<&str>) -> MockBackend {
    let m = MockBackend::new();
    if let Some(st) = state {
        m.set_value(None, "ActivationState", s(st));
    }
    m
}

async fn gate(m: &MockBackend) -> SetupGate {
    let (mut l, mut a, mut c) = (m.lockdown(), m.activation(), m.mcinstall());
    let mut sess = MockBackend::session("udid", &mut l, &mut a, &mut c);
    read_setup_gate(&mut sess).await.unwrap()
}

async fn albert_server(ct: &str, body: &str) -> (MockServer, AlbertClient) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/drmHandshake"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("<plist>hs</plist>", "text/xml"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/deviceActivation"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("X-Apple-Foo", "bar")
                .set_body_raw(body.to_owned(), ct),
        )
        .mount(&server)
        .await;
    let client = AlbertClient::with_endpoints(AlbertEndpoints {
        drm_handshake: format!("{}/drmHandshake", server.uri()),
        device_activation: format!("{}/deviceActivation", server.uri()),
    });
    (server, client)
}

async fn run(m: &MockBackend, albert: &AlbertClient) -> Result<ActivationOutcome, ProvisionError> {
    let (mut l, mut a, mut c) = (m.lockdown(), m.activation(), m.mcinstall());
    let mut sess = MockBackend::session("udid", &mut l, &mut a, &mut c);
    activate(&mut sess, albert).await
}

#[tokio::test]
async fn read_gate_fresh_on_unactivated() {
    assert_eq!(
        gate(&mock_with_state(Some("Unactivated"))).await,
        SetupGate::FreshUnactivated
    );
}

#[tokio::test]
async fn read_gate_already_on_activated_supervised() {
    let m = mock_with_state(Some("Activated"));
    m.state()
        .cloud_config
        .insert("IsSupervised".into(), Value::Boolean(true));
    assert_eq!(
        gate(&m).await,
        SetupGate::AlreadyActivated("Activated".into())
    );
}

#[tokio::test]
async fn read_gate_resumable_when_activated_unsupervised_not_setupdone() {
    let m = mock_with_state(Some("Activated"));
    m.state()
        .cloud_config
        .insert("IsSupervised".into(), Value::Boolean(false));
    assert_eq!(gate(&m).await, SetupGate::Resumable("Activated".into()));
    // SetupDone == true blocks Resumable.
    m.set_value(
        Some("com.apple.purplebuddy"),
        "SetupDone",
        Value::Boolean(true),
    );
    assert_eq!(
        gate(&m).await,
        SetupGate::AlreadyActivated("Activated".into())
    );
}

#[tokio::test]
async fn read_gate_unknown_on_missing() {
    assert_eq!(gate(&mock_with_state(None)).await, SetupGate::Unknown);
}

#[tokio::test]
async fn activate_short_circuits_when_already_activated() {
    let m = mock_with_state(Some("Activated"));
    m.state()
        .cloud_config
        .insert("IsSupervised".into(), Value::Boolean(true));
    let (server, albert) = albert_server("text/xml", "<plist/>").await;
    assert_eq!(
        run(&m, &albert).await.unwrap(),
        ActivationOutcome::AlreadyActivated
    );
    assert!(server.received_requests().await.unwrap().is_empty());
    assert!(m.state().set_values.is_empty());
}

#[tokio::test]
async fn activate_aborts_on_activation_lock() {
    let m = mock_with_state(Some("Unactivated"));
    let (_s, albert) = albert_server(
        "application/x-buddyml",
        &fixture("activation_record_buddyml_lock.xml"),
    )
    .await;
    let err = run(&m, &albert).await.unwrap_err();
    assert!(
        matches!(err, ProvisionError::ActivationLockDetected),
        "{err:?}"
    );
    assert_eq!(
        m.count_calls("activation.handle_activation_info_with_session"),
        0
    );
}

#[tokio::test]
async fn activate_maps_carrier_buddyml_to_buddymldetected() {
    let m = mock_with_state(Some("Unactivated"));
    let (_s, albert) = albert_server(
        "application/x-buddyml",
        &fixture("activation_record_buddyml_carrier.xml"),
    )
    .await;
    let err = run(&m, &albert).await.unwrap_err();
    assert!(matches!(err, ProvisionError::BuddyMLDetected(_)), "{err:?}");
    assert_eq!(
        m.count_calls("activation.handle_activation_info_with_session"),
        0
    );
}

#[tokio::test]
async fn activate_omits_baseband_on_wifi_only() {
    let m = mock_with_state(Some("Unactivated"));
    m.set_value(None, "TelephonyCapability", Value::Boolean(false));
    let (_s, albert) = albert_server("text/xml", &fixture("activation_record_normal.xml")).await;
    run(&m, &albert).await.unwrap();
    assert_eq!(m.state().tunnel1_args[0].1, None);
}

#[tokio::test]
async fn activate_includes_baseband_on_cellular() {
    let m = mock_with_state(Some("Unactivated"));
    m.set_value(None, "TelephonyCapability", Value::Boolean(true));
    let (_s, albert) = albert_server("text/xml", &fixture("activation_record_normal.xml")).await;
    run(&m, &albert).await.unwrap();
    let st = m.state();
    assert_eq!(st.tunnel1_args[0].1, Some(90));
    assert_eq!(st.tunnel1_args[0].0, b"<plist>hs</plist>".to_vec());
}

#[tokio::test]
async fn activate_acknowledges_state() {
    let m = mock_with_state(Some("Unactivated"));
    let body = fixture("activation_record_normal.xml");
    let (_s, albert) = albert_server("text/xml", &body).await;
    assert_eq!(
        run(&m, &albert).await.unwrap(),
        ActivationOutcome::Activated
    );
    let st = m.state();
    assert_eq!(st.handled.len(), 1);
    assert_eq!(st.handled[0].0, body.as_bytes());
    assert!(st.handled[0].1.contains_key("x-apple-foo"));
    let last = st.set_values.last().unwrap();
    assert_eq!(
        (last.0.clone(), last.1.as_str(), last.2.clone()),
        (None, "ActivationStateAcknowledged", Value::Boolean(true))
    );
}

#[tokio::test]
async fn activation_reconnects_per_rpc() {
    let m = mock_with_state(Some("Unactivated"));
    let (_s, albert) = albert_server("text/xml", &fixture("activation_record_normal.xml")).await;
    run(&m, &albert).await.unwrap();
    // session_info, tunnel1_activation_info, handle_activation_info: one connection each.
    assert_eq!(m.connection_count(), 3);
}
