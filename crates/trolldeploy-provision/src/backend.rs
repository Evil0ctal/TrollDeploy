//! Device-I/O seam. Provisioning logic talks to these traits only, so it is testable
//! without a device (see `mock` under the `test-support` feature).

use async_trait::async_trait;
use idevice::provider::IdeviceProvider;
use idevice::services::lockdown::LockdownClient;
use idevice::services::mcinstall::MCInstallClient;
use idevice::services::mobileactivationd::MobileActivationdClient;
use idevice::{IdeviceError, IdeviceService};

pub use idevice::services::mcinstall::InstalledProfile;
pub use idevice::usbmuxd::UsbmuxdAddr;

use crate::error::ProvisionError;

#[async_trait]
pub trait LockdownLike: Send {
    /// `Ok(None)` when the device has no such value.
    async fn get_value(
        &mut self,
        domain: Option<&str>,
        key: &str,
    ) -> Result<Option<plist::Value>, ProvisionError>;
    async fn set_value(&mut self, key: &str, value: plist::Value) -> Result<(), ProvisionError>;
    async fn set_value_for_domain(
        &mut self,
        key: &str,
        domain: &str,
        value: plist::Value,
    ) -> Result<(), ProvisionError>;
    async fn start_session(&mut self) -> Result<(), ProvisionError>;
}

#[async_trait]
pub trait ActivationLike: Send {
    async fn create_session_info(&mut self) -> Result<plist::Value, ProvisionError>;
    async fn create_tunnel1_activation_info(
        &mut self,
        handshake: &[u8],
        baseband_wait_count: Option<u32>,
    ) -> Result<plist::Value, ProvisionError>;
    async fn handle_activation_info_with_session(
        &mut self,
        record_xml: &[u8],
        headers: plist::Dictionary,
    ) -> Result<(), ProvisionError>;
}

#[async_trait]
pub trait McInstallLike: Send {
    async fn open(&mut self) -> Result<(), ProvisionError>;
    async fn flush(&mut self) -> Result<(), ProvisionError>;
    async fn hello_host(&mut self) -> Result<(), ProvisionError>;
    async fn get_cloud_configuration(&mut self) -> Result<plist::Dictionary, ProvisionError>;
    async fn set_cloud_configuration(
        &mut self,
        cfg: plist::Dictionary,
    ) -> Result<(), ProvisionError>;
    async fn escalate_unsupervised(&mut self) -> Result<(), ProvisionError>;
    async fn escalate_with_cert(&mut self, cert_der: &[u8]) -> Result<Vec<u8>, ProvisionError>;
    async fn escalate_response(&mut self, signed_der: &[u8]) -> Result<(), ProvisionError>;
    async fn proceed_with_keybag_migration(&mut self) -> Result<(), ProvisionError>;
    async fn add_profile(&mut self, bytes: &[u8]) -> Result<(), ProvisionError>;
    async fn add_profile_silent(&mut self, bytes: &[u8]) -> Result<(), ProvisionError>;
    async fn get_profile_list(&mut self) -> Result<Vec<InstalledProfile>, ProvisionError>;
    async fn remove_profile(&mut self, identifier: &str) -> Result<(), ProvisionError>;
    async fn is_supervised(&mut self) -> Result<bool, ProvisionError>;
}

/// Three distinct handles (they cannot alias one `&mut` backend).
pub struct DeviceSession<'a> {
    pub udid: &'a str,
    pub lockdown: &'a mut dyn LockdownLike,
    pub activation: &'a mut dyn ActivationLike,
    pub mcinstall: &'a mut dyn McInstallLike,
}

fn dev(e: IdeviceError) -> ProvisionError {
    ProvisionError::Idevice(e.to_string())
}

fn mc(e: IdeviceError) -> ProvisionError {
    ProvisionError::McInstallFailed(e.to_string())
}

/// idevice-backed implementation of the three seams.
pub struct RealBackend<'p> {
    pub lockdown: RealLockdown<'p>,
    pub activation: RealActivation<'p>,
    pub mcinstall: RealMcInstall<'p>,
}

impl<'p> RealBackend<'p> {
    pub fn new(provider: &'p dyn IdeviceProvider) -> Self {
        Self {
            lockdown: RealLockdown::new(provider),
            activation: RealActivation::new(provider),
            mcinstall: RealMcInstall::new(provider),
        }
    }

    pub fn session<'a>(&'a mut self, udid: &'a str) -> DeviceSession<'a> {
        DeviceSession {
            udid,
            lockdown: &mut self.lockdown,
            activation: &mut self.activation,
            mcinstall: &mut self.mcinstall,
        }
    }
}

pub struct RealLockdown<'p> {
    provider: &'p dyn IdeviceProvider,
    /// One persistent lockdown connection for the wrapper's lifetime (the session lives on it).
    client: Option<LockdownClient>,
    session_started: bool,
}

impl<'p> RealLockdown<'p> {
    pub fn new(provider: &'p dyn IdeviceProvider) -> Self {
        Self {
            provider,
            client: None,
            session_started: false,
        }
    }

    /// Starts the lockdown session once, on the persistent client. Protected keys
    /// (e.g. `ActivationState`) are refused ("prohibited") without a session.
    async fn ensure_session(&mut self) -> Result<(), ProvisionError> {
        if self.session_started {
            return Ok(());
        }
        let pairing = self.provider.get_pairing_file().await.map_err(dev)?;
        self.client()
            .await?
            .start_session(&pairing)
            .await
            .map_err(dev)?;
        self.session_started = true;
        Ok(())
    }

    /// Lazily connects (no session) so pre-pairing reads still work.
    async fn client(&mut self) -> Result<&mut LockdownClient, ProvisionError> {
        if self.client.is_none() {
            self.client = Some(LockdownClient::connect(self.provider).await.map_err(dev)?);
        }
        Ok(self.client.as_mut().expect("just set"))
    }
}

#[async_trait]
impl LockdownLike for RealLockdown<'_> {
    async fn get_value(
        &mut self,
        domain: Option<&str>,
        key: &str,
    ) -> Result<Option<plist::Value>, ProvisionError> {
        self.ensure_session().await?;
        match self.client().await?.get_value(Some(key), domain).await {
            Ok(v) => Ok(Some(v)),
            // lockdown answers an absent key with no `Value` entry.
            Err(IdeviceError::UnexpectedResponse(m)) if m.contains("missing Value") => Ok(None),
            Err(e) => Err(dev(e)),
        }
    }

    async fn set_value(&mut self, key: &str, value: plist::Value) -> Result<(), ProvisionError> {
        self.ensure_session().await?;
        self.client()
            .await?
            .set_value(key, value, None)
            .await
            .map_err(dev)
    }

    async fn set_value_for_domain(
        &mut self,
        key: &str,
        domain: &str,
        value: plist::Value,
    ) -> Result<(), ProvisionError> {
        self.ensure_session().await?;
        self.client()
            .await?
            .set_value(key, value, Some(domain))
            .await
            .map_err(dev)
    }

    async fn start_session(&mut self) -> Result<(), ProvisionError> {
        self.ensure_session().await
    }
}

/// mobileactivationd reconnects internally for every RPC.
pub struct RealActivation<'p> {
    client: MobileActivationdClient<'p>,
}

impl<'p> RealActivation<'p> {
    pub fn new(provider: &'p dyn IdeviceProvider) -> Self {
        Self {
            client: MobileActivationdClient::new(provider),
        }
    }
}

#[async_trait]
impl ActivationLike for RealActivation<'_> {
    async fn create_session_info(&mut self) -> Result<plist::Value, ProvisionError> {
        self.client.create_session_info().await.map_err(dev)
    }

    async fn create_tunnel1_activation_info(
        &mut self,
        handshake: &[u8],
        baseband_wait_count: Option<u32>,
    ) -> Result<plist::Value, ProvisionError> {
        self.client
            .create_tunnel1_activation_info(handshake, baseband_wait_count)
            .await
            .map_err(dev)
    }

    async fn handle_activation_info_with_session(
        &mut self,
        record_xml: &[u8],
        headers: plist::Dictionary,
    ) -> Result<(), ProvisionError> {
        self.client
            .handle_activation_info_with_session(record_xml, headers)
            .await
            .map_err(dev)
    }
}

pub struct RealMcInstall<'p> {
    provider: &'p dyn IdeviceProvider,
    client: Option<MCInstallClient>,
}

impl<'p> RealMcInstall<'p> {
    pub fn new(provider: &'p dyn IdeviceProvider) -> Self {
        Self {
            provider,
            client: None,
        }
    }

    fn c(&mut self) -> Result<&mut MCInstallClient, ProvisionError> {
        self.client
            .as_mut()
            .ok_or_else(|| ProvisionError::McInstallFailed("MCInstall not opened".into()))
    }
}

#[async_trait]
impl McInstallLike for RealMcInstall<'_> {
    /// A `start_service` failure here is the Setup-Buddy signal (service refused pre-"Set Up Manually").
    async fn open(&mut self) -> Result<(), ProvisionError> {
        let client = MCInstallClient::connect(self.provider)
            .await
            .map_err(|e| ProvisionError::McInstallUnavailableAtSetupBuddy(e.to_string()))?;
        self.client = Some(client);
        Ok(())
    }

    async fn flush(&mut self) -> Result<(), ProvisionError> {
        self.c()?.flush_config().await.map_err(mc)
    }

    async fn hello_host(&mut self) -> Result<(), ProvisionError> {
        self.c()?.hello_host().await.map_err(mc)
    }

    async fn get_cloud_configuration(&mut self) -> Result<plist::Dictionary, ProvisionError> {
        self.c()?.get_cloud_configuration().await.map_err(mc)
    }

    async fn set_cloud_configuration(
        &mut self,
        cfg: plist::Dictionary,
    ) -> Result<(), ProvisionError> {
        self.c()?.set_cloud_configuration(cfg).await.map_err(mc)
    }

    async fn escalate_unsupervised(&mut self) -> Result<(), ProvisionError> {
        self.c()?.escalate_unsupervised().await.map_err(mc)
    }

    async fn escalate_with_cert(&mut self, cert_der: &[u8]) -> Result<Vec<u8>, ProvisionError> {
        self.c()?.escalate_with_cert(cert_der).await.map_err(mc)
    }

    async fn escalate_response(&mut self, signed_der: &[u8]) -> Result<(), ProvisionError> {
        self.c()?.escalate_response(signed_der).await.map_err(mc)
    }

    async fn proceed_with_keybag_migration(&mut self) -> Result<(), ProvisionError> {
        self.c()?.proceed_with_keybag_migration().await.map_err(mc)
    }

    async fn add_profile(&mut self, bytes: &[u8]) -> Result<(), ProvisionError> {
        self.c()?.add_profile(bytes).await.map_err(mc)
    }

    async fn add_profile_silent(&mut self, bytes: &[u8]) -> Result<(), ProvisionError> {
        self.c()?.add_profile_silent(bytes).await.map_err(mc)
    }

    async fn get_profile_list(&mut self) -> Result<Vec<InstalledProfile>, ProvisionError> {
        self.c()?.get_profile_list().await.map_err(mc)
    }

    async fn remove_profile(&mut self, identifier: &str) -> Result<(), ProvisionError> {
        self.c()?.remove_profile(identifier).await.map_err(mc)
    }

    async fn is_supervised(&mut self) -> Result<bool, ProvisionError> {
        self.c()?.is_supervised().await.map_err(mc)
    }
}

#[cfg(feature = "test-support")]
pub use crate::mock::MockBackend;
