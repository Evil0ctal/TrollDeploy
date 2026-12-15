//! Scriptable, recording mock of the device seam (`test-support` only).
//!
//! `DeviceSession` needs three distinct `&mut dyn` handles, so `MockBackend` hands out
//! three small structs that share one `Arc<Mutex<MockState>>`; the state stays
//! inspectable after the code under test returns.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;

use crate::backend::{
    ActivationLike, DeviceSession, InstalledProfile, LockdownLike, McInstallLike,
};
use crate::error::ProvisionError;

#[derive(Default)]
pub struct MockState {
    /// Scripted lockdown values keyed by (domain, key).
    pub values: HashMap<(Option<String>, String), plist::Value>,
    /// Every `set_value` / `set_value_for_domain`: (domain, key, value).
    pub set_values: Vec<(Option<String>, String, plist::Value)>,
    /// Ordered log of every call, e.g. "lockdown.get_value", "activation.create_session_info".
    pub calls: Vec<String>,
    /// Number of (re)connections: one per activation RPC plus one per `mcinstall.open`.
    pub connection_count: usize,
    pub session_info: Option<plist::Value>,
    pub tunnel1_result: Option<plist::Value>,
    /// Recorded `create_tunnel1_activation_info` arguments.
    pub tunnel1_args: Vec<(Vec<u8>, Option<u32>)>,
    /// Recorded `handle_activation_info_with_session` arguments.
    pub handled: Vec<(Vec<u8>, plist::Dictionary)>,
    pub cloud_config: plist::Dictionary,
    pub supervised: bool,
    pub profiles: Vec<InstalledProfile>,
    /// When set, `mcinstall.open` fails with this message.
    pub mcinstall_open_error: Option<String>,
    /// When set, `mcinstall.add_profile` / `add_profile_silent` fail with `McInstallFailed(msg)`.
    pub mcinstall_add_profile_error: Option<String>,
    /// When set, `add_profile` / `add_profile_silent` never resolve (an unconfirmed on-device
    /// install), so callers' timeouts can be exercised.
    pub mcinstall_add_profile_hang: bool,
    /// When set, `mcinstall.hello_host` never resolves (stalled device op).
    pub mcinstall_hello_host_hang: bool,
}

#[derive(Clone, Default)]
pub struct MockBackend {
    state: Arc<Mutex<MockState>>,
}

impl MockBackend {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lock the shared state to script returns or inspect recordings.
    pub fn state(&self) -> MutexGuard<'_, MockState> {
        self.state.lock().unwrap()
    }

    pub fn set_value(&self, domain: Option<&str>, key: &str, v: plist::Value) {
        self.state()
            .values
            .insert((domain.map(str::to_owned), key.to_owned()), v);
    }

    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }

    pub fn count_calls(&self, name: &str) -> usize {
        self.state().calls.iter().filter(|c| *c == name).count()
    }

    pub fn connection_count(&self) -> usize {
        self.state().connection_count
    }

    pub fn lockdown(&self) -> MockLockdown {
        MockLockdown(self.state.clone())
    }
    pub fn activation(&self) -> MockActivation {
        MockActivation(self.state.clone())
    }
    pub fn mcinstall(&self) -> MockMcInstall {
        MockMcInstall(self.state.clone())
    }

    /// Build a session from the three handles (owned by the caller so they outlive it).
    pub fn session<'a>(
        udid: &'a str,
        lockdown: &'a mut MockLockdown,
        activation: &'a mut MockActivation,
        mcinstall: &'a mut MockMcInstall,
    ) -> DeviceSession<'a> {
        DeviceSession {
            udid,
            lockdown,
            activation,
            mcinstall,
        }
    }
}

pub struct MockLockdown(Arc<Mutex<MockState>>);
pub struct MockActivation(Arc<Mutex<MockState>>);
pub struct MockMcInstall(Arc<Mutex<MockState>>);

macro_rules! st {
    ($s:expr, $name:expr) => {{
        let mut g = $s.0.lock().unwrap();
        g.calls.push($name.to_owned());
        g
    }};
}

#[async_trait]
impl LockdownLike for MockLockdown {
    async fn get_value(
        &mut self,
        domain: Option<&str>,
        key: &str,
    ) -> Result<Option<plist::Value>, ProvisionError> {
        let g = st!(self, "lockdown.get_value");
        Ok(g.values
            .get(&(domain.map(str::to_owned), key.to_owned()))
            .cloned())
    }
    async fn set_value(&mut self, key: &str, value: plist::Value) -> Result<(), ProvisionError> {
        let mut g = st!(self, "lockdown.set_value");
        g.set_values.push((None, key.to_owned(), value));
        Ok(())
    }
    async fn set_value_for_domain(
        &mut self,
        key: &str,
        domain: &str,
        value: plist::Value,
    ) -> Result<(), ProvisionError> {
        let mut g = st!(self, "lockdown.set_value_for_domain");
        g.set_values
            .push((Some(domain.to_owned()), key.to_owned(), value));
        Ok(())
    }
    async fn start_session(&mut self) -> Result<(), ProvisionError> {
        let _g = st!(self, "lockdown.start_session");
        Ok(())
    }
}

#[async_trait]
impl ActivationLike for MockActivation {
    async fn create_session_info(&mut self) -> Result<plist::Value, ProvisionError> {
        let mut g = st!(self, "activation.create_session_info");
        g.connection_count += 1;
        Ok(g.session_info
            .clone()
            .unwrap_or_else(|| plist::Value::Data(b"session-info".to_vec())))
    }
    async fn create_tunnel1_activation_info(
        &mut self,
        handshake: &[u8],
        baseband_wait_count: Option<u32>,
    ) -> Result<plist::Value, ProvisionError> {
        let mut g = st!(self, "activation.create_tunnel1_activation_info");
        g.connection_count += 1;
        g.tunnel1_args
            .push((handshake.to_vec(), baseband_wait_count));
        Ok(g.tunnel1_result
            .clone()
            .unwrap_or_else(|| plist::Value::Data(b"activation-info".to_vec())))
    }
    async fn handle_activation_info_with_session(
        &mut self,
        record_xml: &[u8],
        headers: plist::Dictionary,
    ) -> Result<(), ProvisionError> {
        let mut g = st!(self, "activation.handle_activation_info_with_session");
        g.connection_count += 1;
        g.handled.push((record_xml.to_vec(), headers));
        Ok(())
    }
}

impl MockMcInstall {
    /// A successfully added profile shows up in `get_profile_list` (best-effort parse).
    fn record_profile(&self, bytes: &[u8]) {
        let Ok(plist::Value::Dictionary(d)) =
            plist::Value::from_reader(std::io::Cursor::new(bytes))
        else {
            return;
        };
        let text = |k: &str| d.get(k).and_then(|v| v.as_string()).map(str::to_owned);
        if let Some(identifier) = text("PayloadIdentifier") {
            self.0.lock().unwrap().profiles.push(InstalledProfile {
                identifier,
                uuid: text("PayloadUUID"),
                payload_type: None,
            });
        }
    }
}

#[async_trait]
impl McInstallLike for MockMcInstall {
    async fn open(&mut self) -> Result<(), ProvisionError> {
        let mut g = st!(self, "mcinstall.open");
        if let Some(e) = g.mcinstall_open_error.clone() {
            return Err(ProvisionError::McInstallUnavailableAtSetupBuddy(e));
        }
        g.connection_count += 1;
        Ok(())
    }
    async fn flush(&mut self) -> Result<(), ProvisionError> {
        let _g = st!(self, "mcinstall.flush");
        Ok(())
    }
    async fn hello_host(&mut self) -> Result<(), ProvisionError> {
        let hang = {
            let g = st!(self, "mcinstall.hello_host");
            g.mcinstall_hello_host_hang
        };
        if hang {
            std::future::pending::<()>().await;
        }
        Ok(())
    }
    async fn get_cloud_configuration(&mut self) -> Result<plist::Dictionary, ProvisionError> {
        let g = st!(self, "mcinstall.get_cloud_configuration");
        Ok(g.cloud_config.clone())
    }
    async fn set_cloud_configuration(
        &mut self,
        cfg: plist::Dictionary,
    ) -> Result<(), ProvisionError> {
        let mut g = st!(self, "mcinstall.set_cloud_configuration");
        g.cloud_config = cfg;
        Ok(())
    }
    async fn escalate_unsupervised(&mut self) -> Result<(), ProvisionError> {
        let _g = st!(self, "mcinstall.escalate_unsupervised");
        Ok(())
    }
    async fn escalate_with_cert(&mut self, _cert_der: &[u8]) -> Result<Vec<u8>, ProvisionError> {
        let _g = st!(self, "mcinstall.escalate_with_cert");
        Ok(b"challenge".to_vec())
    }
    async fn escalate_response(&mut self, _signed_der: &[u8]) -> Result<(), ProvisionError> {
        let _g = st!(self, "mcinstall.escalate_response");
        Ok(())
    }
    async fn proceed_with_keybag_migration(&mut self) -> Result<(), ProvisionError> {
        let _g = st!(self, "mcinstall.proceed_with_keybag_migration");
        Ok(())
    }
    async fn add_profile(&mut self, bytes: &[u8]) -> Result<(), ProvisionError> {
        let (hang, err) = {
            let g = st!(self, "mcinstall.add_profile");
            (
                g.mcinstall_add_profile_hang,
                g.mcinstall_add_profile_error.clone(),
            )
        };
        if hang {
            std::future::pending::<()>().await;
        }
        match err {
            Some(e) => Err(ProvisionError::McInstallFailed(e)),
            None => {
                self.record_profile(bytes);
                Ok(())
            }
        }
    }
    async fn add_profile_silent(&mut self, bytes: &[u8]) -> Result<(), ProvisionError> {
        let (hang, err) = {
            let g = st!(self, "mcinstall.add_profile_silent");
            (
                g.mcinstall_add_profile_hang,
                g.mcinstall_add_profile_error.clone(),
            )
        };
        if hang {
            std::future::pending::<()>().await;
        }
        match err {
            Some(e) => Err(ProvisionError::McInstallFailed(e)),
            None => {
                self.record_profile(bytes);
                Ok(())
            }
        }
    }
    async fn get_profile_list(&mut self) -> Result<Vec<InstalledProfile>, ProvisionError> {
        let g = st!(self, "mcinstall.get_profile_list");
        Ok(g.profiles.clone())
    }
    async fn remove_profile(&mut self, _identifier: &str) -> Result<(), ProvisionError> {
        let _g = st!(self, "mcinstall.remove_profile");
        Ok(())
    }
    async fn is_supervised(&mut self) -> Result<bool, ProvisionError> {
        let g = st!(self, "mcinstall.is_supervised");
        Ok(g.supervised)
    }
}

/// Always-succeeding stand-ins for the three host-side orchestration seams, so a
/// downstream crate's tests can build a [`ProvisionEnv`] without a device.
struct NoopHelper;
struct NoopRebooter;
struct NoopReadiness;

#[async_trait]
impl crate::supervise::HelperInstaller for NoopHelper {
    async fn install(
        &self,
        _udid: &str,
        _opts: &trolldeploy_core::install::pipeline::InstallOptions,
        _on_event: &(dyn Fn(trolldeploy_core::install::pipeline::InstallEvent) + Send + Sync),
    ) -> Result<(), ProvisionError> {
        Ok(())
    }
}

#[async_trait]
impl crate::supervise::DeviceRebooter for NoopRebooter {
    async fn reboot(&self, _udid: &str) -> Result<(), ProvisionError> {
        Ok(())
    }
}

#[async_trait]
impl crate::supervise::HomeReadiness for NoopReadiness {
    async fn wait_until_home(
        &self,
        _udid: &str,
        _app: &trolldeploy_core::transport::installation_proxy::AppSource,
    ) -> Result<(), ProvisionError> {
        Ok(())
    }
}

/// A [`ProvisionEnv`](crate::supervise::ProvisionEnv) whose helper install, reboot and
/// home-readiness wait all succeed immediately.
#[must_use]
pub fn noop_env(
    pair_dir: std::path::PathBuf,
    internet_url: String,
) -> crate::supervise::ProvisionEnv {
    crate::supervise::ProvisionEnv {
        pair_dir,
        internet_url,
        helper: Box::new(NoopHelper),
        rebooter: Box::new(NoopRebooter),
        readiness: Box::new(NoopReadiness),
    }
}

impl MockBackend {
    /// An activated-but-unsupervised iOS 15.3.1 device still in Setup Assistant
    /// (the "resumable" gate; keeps a provision run offline of albert POSTs).
    #[must_use]
    pub fn resumable_device() -> Self {
        let m = Self::new();
        m.set_value(
            None,
            "ActivationState",
            plist::Value::String("Activated".into()),
        );
        m.set_value(
            None,
            "ProductVersion",
            plist::Value::String("15.3.1".into()),
        );
        m.set_value(None, "BuildVersion", plist::Value::String("19D52".into()));
        m.state()
            .cloud_config
            .insert("IsSupervised".into(), plist::Value::Boolean(false));
        m
    }
}
