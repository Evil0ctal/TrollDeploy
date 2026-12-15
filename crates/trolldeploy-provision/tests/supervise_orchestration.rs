#![cfg(feature = "test-support")]
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use plist::Value;
use trolldeploy_core::install::pipeline::{InstallEvent, InstallOptions};
use trolldeploy_core::transport::installation_proxy::AppSource;
use trolldeploy_provision::albert::AlbertEndpoints;
use trolldeploy_provision::mock::MockBackend;
use trolldeploy_provision::supervise::{
    provision_stage_a, provision_stage_b, DeviceRebooter, HelperInstaller, HomeReadiness,
    ProvisionConfig, ProvisionEnv, ProvisionReport, ProvisionStage,
};
use trolldeploy_provision::supervision::SigAlg;
use trolldeploy_provision::types::{SavedWifiNetwork, SupervisionIdentity, WifiEncryption};
use trolldeploy_provision::ProvisionError;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn s(v: &str) -> Value {
    Value::String(v.into())
}

/// `.0` counts install attempts; `.1` makes `install` fail (simulating the real
/// `install_one` -> `RestoreNotApplied` -> `ProvisionError` the pipeline seam maps).
#[derive(Clone, Default)]
struct FakeHelper(Arc<AtomicUsize>, bool);

#[async_trait]
impl HelperInstaller for FakeHelper {
    async fn install(
        &self,
        _udid: &str,
        _opts: &InstallOptions,
        _on_event: &(dyn Fn(InstallEvent) + Send + Sync),
    ) -> Result<(), ProvisionError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        if self.1 {
            return Err(ProvisionError::Idevice(
                "helper install failed: sparse restore completed but Tips.app still holds the stock app; the helper did not land".into(),
            ));
        }
        Ok(())
    }
}

/// Counts Stage A reboots (the mock has no reboot model).
#[derive(Clone, Default)]
struct FakeReboot(Arc<AtomicUsize>);

#[async_trait]
impl DeviceRebooter for FakeReboot {
    async fn reboot(&self, _udid: &str) -> Result<(), ProvisionError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// Stage B readiness wait: records calls and, when `not_at_home`, fails as the
/// ceiling-exhausted wait would (device still in Setup Assistant).
#[derive(Clone)]
struct FakeReadiness {
    calls: Arc<AtomicUsize>,
    not_at_home: bool,
}

impl FakeReadiness {
    fn ready() -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            not_at_home: false,
        }
    }
    fn not_at_home() -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            not_at_home: true,
        }
    }
}

#[async_trait]
impl HomeReadiness for FakeReadiness {
    async fn wait_until_home(&self, _udid: &str, _app: &AppSource) -> Result<(), ProvisionError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.not_at_home {
            Err(ProvisionError::DeviceNotAtHome(
                "no install vector within the readiness ceiling".into(),
            ))
        } else {
            Ok(())
        }
    }
}

struct Rig {
    mock: MockBackend,
    helper: FakeHelper,
    reboot: FakeReboot,
    readiness: FakeReadiness,
    server: MockServer,
}

impl Rig {
    async fn new() -> Self {
        let server = MockServer::start().await;
        Mock::given(method("HEAD"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        let mock = MockBackend::new();
        // Resumable device: activated-but-unsupervised, still in Setup Assistant. Keeps the
        // run offline of albert POSTs (activate() short-circuits with AlreadyActivated).
        mock.set_value(None, "ActivationState", s("Activated"));
        mock.set_value(None, "ProductVersion", s("15.3.1"));
        mock.set_value(None, "BuildVersion", s("19D52"));
        mock.state()
            .cloud_config
            .insert("IsSupervised".into(), Value::Boolean(false));
        Self {
            mock,
            helper: FakeHelper::default(),
            reboot: FakeReboot::default(),
            readiness: FakeReadiness::ready(),
            server,
        }
    }

    fn config(&self) -> ProvisionConfig {
        let uri = self.server.uri();
        ProvisionConfig {
            udid: "UDID-1".into(),
            consent: true,
            signed_escalate: false,
            organization: "Test Org".into(),
            albert: AlbertEndpoints {
                drm_handshake: uri.clone(),
                device_activation: uri,
            },
            wifi: Some(SavedWifiNetwork {
                ssid: "Lab".into(),
                encryption: WifiEncryption::Wpa2,
                password: Some("pw".into()),
            }),
            ..ProvisionConfig::default()
        }
    }

    fn env(&self) -> ProvisionEnv {
        ProvisionEnv {
            pair_dir: PathBuf::from("/nonexistent-pair-dir"),
            internet_url: self.server.uri(),
            helper: Box::new(self.helper.clone()),
            rebooter: Box::new(self.reboot.clone()),
            readiness: Box::new(self.readiness.clone()),
        }
    }

    /// Drive Stage A against the shared mock session; returns (result, stages).
    async fn run_a(
        &self,
        identity: &SupervisionIdentity,
        config: ProvisionConfig,
    ) -> (Result<ProvisionReport, ProvisionError>, Vec<ProvisionStage>) {
        let stages = Arc::new(Mutex::new(Vec::new()));
        let st = stages.clone();
        let (mut l, mut a, mut m) = (
            self.mock.lockdown(),
            self.mock.activation(),
            self.mock.mcinstall(),
        );
        let mut sess = MockBackend::session("UDID-1", &mut l, &mut a, &mut m);
        let r = provision_stage_a(&mut sess, identity, config, self.env(), move |p| {
            st.lock().unwrap().push(p)
        })
        .await;
        let v = stages.lock().unwrap().clone();
        (r, v)
    }

    /// Drive Stage B against a fresh view of the shared mock session.
    async fn run_b(
        &self,
        config: ProvisionConfig,
    ) -> (Result<ProvisionReport, ProvisionError>, Vec<ProvisionStage>) {
        let stages = Arc::new(Mutex::new(Vec::new()));
        let st = stages.clone();
        let (mut l, mut a, mut m) = (
            self.mock.lockdown(),
            self.mock.activation(),
            self.mock.mcinstall(),
        );
        let mut sess = MockBackend::session("UDID-1", &mut l, &mut a, &mut m);
        let r = provision_stage_b(&mut sess, config, self.env(), move |p| {
            st.lock().unwrap().push(p)
        })
        .await;
        let v = stages.lock().unwrap().clone();
        (r, v)
    }
}

fn dummy_identity() -> SupervisionIdentity {
    SupervisionIdentity {
        cert_der: vec![1, 2, 3],
        key_pkcs8_der: vec![4, 5, 6],
        organization: "cn".into(),
    }
}

// ---- Stage A ----

#[tokio::test]
async fn provision_refuses_without_consent() {
    let rig = Rig::new().await;
    let mut cfg = rig.config();
    cfg.consent = false;
    let (r, stages) = rig.run_a(&dummy_identity(), cfg).await;
    assert!(matches!(r, Err(ProvisionError::ConsentRequired)));
    assert!(stages.is_empty());
    assert!(
        rig.mock.calls().is_empty(),
        "no device I/O: {:?}",
        rig.mock.calls()
    );
    assert_eq!(rig.reboot.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn provision_aborts_when_gate_fails() {
    let rig = Rig::new().await;
    // Supervised + activated -> NotAtSetupBuddy.
    rig.mock
        .state()
        .cloud_config
        .insert("IsSupervised".into(), Value::Boolean(true));
    let (r, _) = rig.run_a(&dummy_identity(), rig.config()).await;
    assert!(
        matches!(r, Err(ProvisionError::NotAtSetupBuddy(_))),
        "{r:?}"
    );
    assert_eq!(rig.mock.count_calls("mcinstall.set_cloud_configuration"), 0);
    assert_eq!(rig.reboot.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn provision_maps_mcinstall_open_failure_to_setup_buddy_error() {
    let rig = Rig::new().await;
    // Fresh device so the gate passes without needing MCInstall, then open fails.
    rig.mock
        .set_value(None, "ActivationState", s("Unactivated"));
    rig.mock.state().mcinstall_open_error = Some("refused".into());
    // Unactivated would call albert POSTs; use SuperviseThenActivate so supervise fails first.
    let mut cfg = rig.config();
    cfg.order = trolldeploy_provision::types::ProvisionOrder::SuperviseThenActivate;
    let (r, _) = rig.run_a(&dummy_identity(), cfg).await;
    assert!(
        matches!(r, Err(ProvisionError::McInstallUnavailableAtSetupBuddy(_))),
        "{r:?}"
    );
}

#[tokio::test]
async fn stage_a_supervises_pushes_profiles_and_reboots() {
    let rig = Rig::new().await;
    let (r, _) = rig.run_a(&dummy_identity(), rig.config()).await;
    let report = r.unwrap();
    assert_eq!(rig.mock.count_calls("mcinstall.escalate_unsupervised"), 1);
    assert_eq!(rig.mock.count_calls("mcinstall.escalate_with_cert"), 0);
    assert_eq!(rig.mock.count_calls("mcinstall.add_profile"), 2); // wifi + deferral
    assert_eq!(rig.mock.count_calls("mcinstall.add_profile_silent"), 0);
    // Partial report: profiles pushed, helper deliberately untouched until Stage B.
    assert!(report.wifi_installed && report.deferral_installed);
    assert!(!report.helper_installed);
    // Stage A reboots; it never installs the helper.
    assert_eq!(rig.reboot.0.load(Ordering::SeqCst), 1);
    assert_eq!(rig.helper.0.load(Ordering::SeqCst), 0);
    // Addendum C order: hello_host follows each profile install.
    let calls = rig.mock.calls();
    for (i, c) in calls.iter().enumerate() {
        if c == "mcinstall.add_profile" {
            assert_eq!(calls[i + 1], "mcinstall.hello_host");
        }
    }
}

#[cfg(feature = "signed-escalate")]
#[tokio::test]
async fn provision_signed_path_uses_cms_and_install_silent() {
    let rig = Rig::new().await;
    let id = SupervisionIdentity::generate("cn", "org", SigAlg::Sha256).unwrap();
    let mut cfg = rig.config();
    cfg.signed_escalate = true;
    let (r, _) = rig.run_a(&id, cfg).await;
    r.unwrap();
    for c in [
        "mcinstall.escalate_with_cert",
        "mcinstall.escalate_response",
        "mcinstall.proceed_with_keybag_migration",
    ] {
        assert_eq!(rig.mock.count_calls(c), 1, "{c}");
    }
    assert_eq!(rig.mock.count_calls("mcinstall.escalate_unsupervised"), 0);
    assert_eq!(rig.mock.count_calls("mcinstall.add_profile_silent"), 2);
    assert_eq!(rig.mock.count_calls("mcinstall.add_profile"), 0);
}

#[cfg(not(feature = "signed-escalate"))]
#[tokio::test]
async fn provision_signed_requested_without_feature_errors() {
    let rig = Rig::new().await;
    let _ = SigAlg::Sha256;
    let mut cfg = rig.config();
    cfg.signed_escalate = true;
    let (r, _) = rig.run_a(&dummy_identity(), cfg).await;
    assert!(
        matches!(r, Err(ProvisionError::SignedEscalateUnavailable)),
        "{r:?}"
    );
}

#[tokio::test]
async fn provision_times_out_on_unconfirmed_install() {
    let rig = Rig::new().await;
    rig.mock.state().mcinstall_add_profile_hang = true;
    let mut cfg = rig.config();
    cfg.approval_timeout_secs = 0;
    let (r, _) = rig.run_a(&dummy_identity(), cfg).await;
    assert!(
        matches!(r, Err(ProvisionError::ProfileApprovalTimeout(0))),
        "{r:?}"
    );
    // A profile timeout aborts Stage A before the reboot and never reaches the helper.
    assert_eq!(rig.reboot.0.load(Ordering::SeqCst), 0);
    assert_eq!(rig.helper.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn stage_a_emits_stages_in_order() {
    let rig = Rig::new().await;
    let (r, stages) = rig.run_a(&dummy_identity(), rig.config()).await;
    r.unwrap();
    assert_eq!(
        stages,
        vec![
            ProvisionStage::Preflight,
            ProvisionStage::Activating,
            ProvisionStage::Supervising,
            ProvisionStage::PushingProfiles,
            ProvisionStage::Rebooting,
        ]
    );
}

#[tokio::test]
async fn provision_sets_four_domain_values() {
    let rig = Rig::new().await;
    let (r, _) = rig.run_a(&dummy_identity(), rig.config()).await;
    r.unwrap();
    let sv = rig.mock.state().set_values.clone();
    let get = |dom: &str, key: &str| {
        sv.iter()
            .find(|(d, k, _)| d.as_deref() == Some(dom) && k == key)
            .map(|t| t.2.clone())
    };
    assert_eq!(get("com.apple.international", "Locale"), Some(s("en_US")));
    assert_eq!(get("com.apple.international", "Language"), Some(s("en")));
    assert!(matches!(get("", "TimeIntervalSince1970"), Some(Value::Real(t)) if t > 1.7e9));
    assert!(matches!(get("", "TimeZone"), Some(Value::String(z)) if !z.is_empty()));
}

#[tokio::test]
async fn provision_report_autolock_and_taps_are_none_from_code() {
    let rig = Rig::new().await;
    let (r, _) = rig.run_a(&dummy_identity(), rig.config()).await;
    let rep = r.unwrap();
    assert_eq!(rep.autolock_never_honored, None);
    assert_eq!(rep.tap_count_observed, None);
    assert!(rep.activated);
    assert!(!rep.records.is_empty());
    let json = serde_json::to_value(&rep).unwrap();
    assert!(json["records"][0]["status"].is_string());
}

#[tokio::test]
async fn provision_stalled_device_op_errors_with_step_name() {
    let rig = Rig::new().await;
    rig.mock.state().mcinstall_hello_host_hang = true;
    let mut cfg = rig.config();
    cfg.op_timeout_secs = 1;
    let (r, _) = rig.run_a(&dummy_identity(), cfg).await;
    match r {
        Err(ProvisionError::DeviceOpTimeout { step, secs }) => {
            assert_eq!(step, "supervise.hello_host#1");
            assert_eq!(secs, 1);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(rig.mock.count_calls("mcinstall.set_cloud_configuration"), 0);
}

// ---- Stage B ----

#[tokio::test]
async fn stage_b_emits_stages_in_order_and_installs_helper() {
    let rig = Rig::new().await;
    rig.mock.state().supervised = true;
    let (r, stages) = rig.run_b(rig.config()).await;
    r.unwrap();
    assert_eq!(
        stages,
        vec![
            ProvisionStage::InstallingHelper,
            ProvisionStage::Postflight,
            ProvisionStage::Done,
        ]
    );
    // The helper install seam ran exactly once, after the readiness wait.
    assert_eq!(rig.helper.0.load(Ordering::SeqCst), 1);
    assert_eq!(rig.readiness.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn stage_b_fails_fast_when_not_at_home() {
    let mut rig = Rig::new().await;
    rig.readiness = FakeReadiness::not_at_home();
    rig.mock.state().supervised = true;
    let (r, stages) = rig.run_b(rig.config()).await;
    assert!(
        matches!(r, Err(ProvisionError::DeviceNotAtHome(_))),
        "{r:?}"
    );
    // Fails before the install; no stage progress and the helper is never touched.
    assert!(stages.is_empty());
    assert_eq!(rig.helper.0.load(Ordering::SeqCst), 0);
    assert_eq!(rig.readiness.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn stage_b_propagates_helper_install_failure() {
    let mut rig = Rig::new().await;
    rig.mock.state().supervised = true;
    // The helper install fails the way install_one does when the restore did not
    // land (RestoreNotApplied, surfaced as ProvisionError by the pipeline seam).
    rig.helper = FakeHelper(Arc::new(AtomicUsize::new(0)), true);
    let (r, stages) = rig.run_b(rig.config()).await;
    // The failure propagates straight out of Stage B.
    assert!(matches!(r, Err(ProvisionError::Idevice(_))), "{r:?}");
    // The install was attempted (and failed), then aborted before success:
    // InstallingHelper was emitted, but postflight and Done never ran.
    assert_eq!(rig.helper.0.load(Ordering::SeqCst), 1);
    assert!(stages.contains(&ProvisionStage::InstallingHelper));
    assert!(!stages.contains(&ProvisionStage::Postflight));
    assert!(!stages.contains(&ProvisionStage::Done));
}

#[tokio::test]
async fn resume_requires_supervised() {
    let rig = Rig::new().await;
    // Device not supervised (default) -> --resume must refuse before any work.
    let (r, stages) = rig.run_b(rig.config()).await;
    assert!(
        matches!(r, Err(ProvisionError::ResumeNotSupervised)),
        "{r:?}"
    );
    assert!(stages.is_empty());
    assert_eq!(rig.helper.0.load(Ordering::SeqCst), 0);
    // The supervised precondition gates before the readiness wait.
    assert_eq!(rig.readiness.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn provision_config_defaults_to_baseline_escalate_and_no_autolock() {
    let d = ProvisionConfig::default();
    assert!(
        !d.signed_escalate,
        "shipped default is the baseline escalate path"
    );
    assert!(
        !d.try_autolock_never,
        "auto-lock-never is never on by default"
    );
}
