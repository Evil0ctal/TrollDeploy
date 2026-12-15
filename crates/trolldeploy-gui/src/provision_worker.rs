// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Provision worker: thin shims over `provision_stage_a` / `provision_stage_b`.
//!
//! All orchestration lives in `trolldeploy_provision::supervise`; this module only
//! builds the device session, forwards stage progress to the UI as
//! [`ProvisionEvent`]s, and maps the terminal result. The Wi-Fi password is
//! resolved from the keychain into the config and is never logged.

use tokio::task::JoinHandle;

use trolldeploy_core::transport::{lockdown, usbmux};
use trolldeploy_provision::activation::read_setup_gate;
use trolldeploy_provision::albert::AlbertEndpoints;
use trolldeploy_provision::backend::{connect_provider, DeviceSession, RealBackend};
use trolldeploy_provision::supervise::{
    provision_stage_a, provision_stage_b, ProvisionConfig, ProvisionEnv, ProvisionStage,
};
use trolldeploy_provision::supervision::SigAlg;
use trolldeploy_provision::types::{KeyringStore, SavedWifiNetwork, SupervisionIdentity};
use trolldeploy_provision::ProvisionError;

use crate::provision_panel::{ProvisionEvent, ProvisionWorker};
use crate::state::UiEvent;
use crate::wifi_store::WifiStore;
use crate::workers::Notifier;

/// Update-deferral window the GUI always requests (matches the consent copy).
const DEFER_UPDATES_DAYS: u32 = 90;

/// Event sink the shims report to.
type Emit<'a> = &'a (dyn Fn(ProvisionEvent) + Send + Sync);

/// Forward a stage to the UI. `Done` is withheld: the terminal `Done(report)`
/// carries the summary, and an early `Stage(Done)` would pre-empt it.
fn forward_stage(emit: Emit<'_>, stage: ProvisionStage) {
    if stage != ProvisionStage::Done {
        emit(ProvisionEvent::Stage(stage));
    }
}

/// Render a provision failure for the UI. The error Display already carries any
/// recovery instruction (e.g. the one-tap Setup Assistant hint), so the UI shows
/// it once with a single consistent phrasing. No secrets: error text never
/// carries them.
fn failure_message(e: &ProvisionError) -> String {
    e.to_string()
}

/// Stage A shim: supervise + reboot; ends with `StageAComplete` or `Failed`.
pub async fn run_stage_a(
    session: &mut DeviceSession<'_>,
    identity: &SupervisionIdentity,
    config: ProvisionConfig,
    env: ProvisionEnv,
    emit: Emit<'_>,
) {
    let result =
        provision_stage_a(session, identity, config, env, |s| forward_stage(emit, s)).await;
    emit(match result {
        Ok(report) => ProvisionEvent::StageAComplete(report),
        Err(e) => ProvisionEvent::Failed(failure_message(&e)),
    });
}

/// Stage B shim: helper install on a fresh session; ends with `Done` or `Failed`.
pub async fn run_stage_b(
    session: &mut DeviceSession<'_>,
    config: ProvisionConfig,
    env: ProvisionEnv,
    emit: Emit<'_>,
) {
    let result = provision_stage_b(session, config, env, |s| forward_stage(emit, s)).await;
    emit(match result {
        Ok(report) => ProvisionEvent::Done(report),
        Err(e) => ProvisionEvent::Failed(failure_message(&e)),
    });
}

/// Build the config both stages share. `wifi_ssid` is resolved through the
/// keychain-backed store; consent comes from the caller.
fn build_config(
    udid: &str,
    wifi_ssid: Option<&str>,
    defer_updates_days: Option<u32>,
    signed_escalate: bool,
    consent: bool,
) -> Result<ProvisionConfig, String> {
    let wifi: Option<SavedWifiNetwork> = match wifi_ssid {
        Some(ssid) => Some(
            WifiStore::new()
                .and_then(|store| store.resolve(ssid))
                .map_err(|e| e.to_string())?,
        ),
        None => None,
    };
    let albert = AlbertEndpoints::from_env_and_config()
        .and_then(|a| a.with_validated_overrides(None, None, false))
        .map_err(|e| e.to_string())?;
    Ok(ProvisionConfig {
        udid: udid.to_owned(),
        wifi,
        defer_updates_days,
        signed_escalate,
        albert,
        consent,
        ..ProvisionConfig::default()
    })
}

/// Probe the Setup-Buddy gate and the iOS support window; emits `SetupGate`.
pub fn spawn_probe_setup_gate(
    handle: &tokio::runtime::Handle,
    notifier: Notifier,
    udid: String,
) -> JoinHandle<()> {
    handle.spawn(async move {
        let probed = async {
            let ios_ok = {
                let h = usbmux::connect(&udid).await.map_err(|e| e.to_string())?;
                let values = lockdown::device_values(&h)
                    .await
                    .map_err(|e| e.to_string())?;
                lockdown::is_supported(&values).is_ok()
            };
            let provider = connect_provider(&udid).await.map_err(|e| e.to_string())?;
            let mut backend = RealBackend::new(&provider);
            let mut session = backend.session(&udid);
            let gate = read_setup_gate(&mut session)
                .await
                .map_err(|e| e.to_string())?;
            Ok::<_, String>((gate, ios_ok))
        }
        .await;
        match probed {
            Ok((gate, ios_ok)) => notifier.emit(UiEvent::SetupGate { udid, gate, ios_ok }),
            Err(e) => tracing::debug!(udid = %udid, error = %e, "setup-gate probe failed"),
        }
    })
}

/// `ProvisionDevice`: resolve Wi-Fi, load identity, run Stage A on a real session.
pub fn spawn_provision_device(
    handle: &tokio::runtime::Handle,
    notifier: Notifier,
    udid: String,
    wifi_ssid: Option<String>,
    defer_updates_days: Option<u32>,
    signed_escalate: bool,
    consent: bool,
) -> JoinHandle<()> {
    handle.spawn(async move {
        let emit = |ev: ProvisionEvent| notifier.emit(UiEvent::Provision(ev));
        let config = match build_config(
            &udid,
            wifi_ssid.as_deref(),
            defer_updates_days,
            signed_escalate,
            consent,
        ) {
            Ok(c) => c,
            Err(m) => return emit(ProvisionEvent::Failed(m)),
        };
        let identity = match SupervisionIdentity::load_or_create(
            &mut KeyringStore,
            &config.organization,
            SigAlg::default(),
        ) {
            Ok(i) => i,
            Err(e) => return emit(ProvisionEvent::Failed(failure_message(&e))),
        };
        let provider = match connect_provider(&udid).await {
            Ok(p) => p,
            Err(e) => return emit(ProvisionEvent::Failed(failure_message(&e))),
        };
        let mut backend = RealBackend::new(&provider);
        let mut session = backend.session(&udid);
        run_stage_a(
            &mut session,
            &identity,
            config,
            ProvisionEnv::production(),
            &emit,
        )
        .await;
    })
}

/// `ResumeProvision`: Stage B on a FRESH session (the Stage A one died in the reboot).
pub fn spawn_resume_provision(
    handle: &tokio::runtime::Handle,
    notifier: Notifier,
    udid: String,
    wifi_ssid: Option<String>,
) -> JoinHandle<()> {
    handle.spawn(async move {
        let emit = |ev: ProvisionEvent| notifier.emit(UiEvent::Provision(ev));
        // The saved network only feeds Stage B's postflight profile check.
        // `signed_escalate = false` matches Stage A (`start`): Stage B never reads
        // the flag (escalation is Stage-A only), so the baseline default is correct.
        let config = match build_config(
            &udid,
            wifi_ssid.as_deref(),
            Some(DEFER_UPDATES_DAYS),
            false,
            true,
        ) {
            Ok(c) => c,
            Err(m) => return emit(ProvisionEvent::Failed(m)),
        };
        let provider = match connect_provider(&udid).await {
            Ok(p) => p,
            Err(e) => return emit(ProvisionEvent::Failed(failure_message(&e))),
        };
        let mut backend = RealBackend::new(&provider);
        let mut session = backend.session(&udid);
        run_stage_b(&mut session, config, ProvisionEnv::production(), &emit).await;
    })
}

/// The panel's worker: dispatches button presses onto the Tokio runtime.
pub struct RealProvisionWorker {
    handle: tokio::runtime::Handle,
    notifier: Notifier,
}

impl RealProvisionWorker {
    #[must_use]
    pub fn new(handle: tokio::runtime::Handle, notifier: Notifier) -> Self {
        Self { handle, notifier }
    }
}

impl ProvisionWorker for RealProvisionWorker {
    fn start(&self, udid: &str, ssid: Option<&str>, consent: bool) {
        spawn_provision_device(
            &self.handle,
            self.notifier.clone(),
            udid.to_owned(),
            ssid.map(str::to_owned),
            Some(DEFER_UPDATES_DAYS),
            // Baseline (unsigned) Escalate only: the GUI has no signed-escalate toggle.
            false,
            consent,
        );
    }

    fn resume(&self, udid: &str, ssid: Option<&str>) {
        spawn_resume_provision(
            &self.handle,
            self.notifier.clone(),
            udid.to_owned(),
            ssid.map(str::to_owned),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use trolldeploy_provision::albert::AlbertEndpoints;
    use trolldeploy_provision::mock::{noop_env, MockBackend};
    use trolldeploy_provision::supervise::{ProvisionConfig, ProvisionStage};
    use trolldeploy_provision::types::SupervisionIdentity;

    use super::{run_stage_a, run_stage_b};
    use crate::provision_panel::ProvisionEvent;

    /// Answers every request with `200 OK`; returns its base URL.
    fn ok_server() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let _ = s.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        url
    }

    fn config(url: &str) -> ProvisionConfig {
        ProvisionConfig {
            udid: "UDID-1".into(),
            consent: true,
            signed_escalate: false,
            wifi: None,
            albert: AlbertEndpoints {
                drm_handshake: url.to_owned(),
                device_activation: url.to_owned(),
            },
            ..ProvisionConfig::default()
        }
    }

    fn identity() -> SupervisionIdentity {
        SupervisionIdentity {
            cert_der: vec![1, 2, 3],
            key_pkcs8_der: vec![4, 5, 6],
            organization: "cn".into(),
        }
    }

    fn collector() -> (
        Arc<Mutex<Vec<ProvisionEvent>>>,
        impl Fn(ProvisionEvent) + Send + Sync,
    ) {
        let sink = Arc::new(Mutex::new(Vec::new()));
        let s = sink.clone();
        (sink, move |e| s.lock().unwrap().push(e))
    }

    #[tokio::test]
    async fn provision_worker_stage_a_emits_through_rebooting_then_stage_a_complete() {
        let url = ok_server();
        let m = MockBackend::resumable_device();
        let (events, emit) = collector();
        let (mut l, mut a, mut mc) = (m.lockdown(), m.activation(), m.mcinstall());
        let mut session = MockBackend::session("UDID-1", &mut l, &mut a, &mut mc);
        let env = noop_env(PathBuf::from("/nonexistent-pair-dir"), url.clone());
        run_stage_a(&mut session, &identity(), config(&url), env, &emit).await;

        let ev = events.lock().unwrap().clone();
        let stages: Vec<ProvisionStage> = ev
            .iter()
            .filter_map(|e| match e {
                ProvisionEvent::Stage(s) => Some(*s),
                _ => None,
            })
            .collect();
        let pos = |s| stages.iter().position(|x| *x == s).unwrap();
        assert!(pos(ProvisionStage::Activating) < pos(ProvisionStage::Rebooting));
        assert_eq!(stages.last(), Some(&ProvisionStage::Rebooting));
        match ev.last() {
            Some(ProvisionEvent::StageAComplete(r)) => assert!(!r.helper_installed),
            other => panic!("expected StageAComplete last, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn resume_worker_emits_installing_then_done() {
        let url = ok_server();
        let m = MockBackend::resumable_device();
        m.state().supervised = true;
        let (events, emit) = collector();
        let (mut l, mut a, mut mc) = (m.lockdown(), m.activation(), m.mcinstall());
        let mut session = MockBackend::session("UDID-1", &mut l, &mut a, &mut mc);
        let env = noop_env(PathBuf::from("/nonexistent-pair-dir"), url.clone());
        run_stage_b(&mut session, config(&url), env, &emit).await;

        let ev = events.lock().unwrap().clone();
        assert!(matches!(
            ev.first(),
            Some(ProvisionEvent::Stage(ProvisionStage::InstallingHelper))
        ));
        assert!(
            !ev.iter()
                .any(|e| matches!(e, ProvisionEvent::Stage(ProvisionStage::Done))),
            "Done must arrive as Done(report), not Stage(Done)"
        );
        assert!(matches!(ev.last(), Some(ProvisionEvent::Done(_))));
    }
}
