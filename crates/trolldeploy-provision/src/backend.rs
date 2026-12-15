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
use crate::oplog::{run_op, secs, ACTIVATION_INFO_TIMEOUT_SECS, DEFAULT_OP_TIMEOUT_SECS};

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

/// Resolve `udid` through usbmuxd into a provider that a [`RealBackend`] can borrow.
///
/// Every call yields an independent provider, so Stage B builds a fresh one after
/// the Stage A reboot (the old connection does not survive it).
pub async fn connect_provider(
    udid: &str,
) -> Result<idevice::provider::UsbmuxdProvider, ProvisionError> {
    let addr = UsbmuxdAddr::from_env_var()
        .map_err(|e| ProvisionError::Idevice(format!("invalid USBMUXD_SOCKET_ADDRESS: {e}")))?;
    let mut conn = addr
        .connect(0)
        .await
        .map_err(|e| ProvisionError::Idevice(format!("cannot reach usbmuxd: {e}")))?;
    let dev = conn
        .get_device(udid)
        .await
        .map_err(|e| ProvisionError::Idevice(format!("device {udid} not found: {e}")))?;
    Ok(dev.to_provider(addr, "trolldeploy-provision"))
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
        run_op(
            "lockdown.ensure_session",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async {
                let pairing = run_op("lockdown.get_pairing_file", None, async {
                    self.provider.get_pairing_file().await.map_err(dev)
                })
                .await?;
                run_op("lockdown.start_session", None, async {
                    self.client()
                        .await?
                        .start_session(&pairing)
                        .await
                        .map_err(dev)
                })
                .await?;
                self.session_started = true;
                Ok(())
            },
        )
        .await
    }

    /// Lazily connects (no session) so pre-pairing reads still work.
    async fn client(&mut self) -> Result<&mut LockdownClient, ProvisionError> {
        if self.client.is_none() {
            let c = run_op("lockdown.connect", secs(DEFAULT_OP_TIMEOUT_SECS), async {
                LockdownClient::connect(self.provider).await.map_err(dev)
            })
            .await?;
            self.client = Some(c);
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
        let step = format!("lockdown.get_value({}/{key})", domain.unwrap_or("-"));
        run_op(&step, secs(DEFAULT_OP_TIMEOUT_SECS), async {
            match self.client().await?.get_value(Some(key), domain).await {
                Ok(v) => Ok(Some(v)),
                // lockdown answers an absent key with no `Value` entry.
                Err(IdeviceError::UnexpectedResponse(m)) if m.contains("missing Value") => Ok(None),
                Err(e) => Err(dev(e)),
            }
        })
        .await
    }

    async fn set_value(&mut self, key: &str, value: plist::Value) -> Result<(), ProvisionError> {
        self.ensure_session().await?;
        let step = format!("lockdown.set_value({key})");
        run_op(&step, secs(DEFAULT_OP_TIMEOUT_SECS), async {
            self.client()
                .await?
                .set_value(key, value, None)
                .await
                .map_err(dev)
        })
        .await
    }

    async fn set_value_for_domain(
        &mut self,
        key: &str,
        domain: &str,
        value: plist::Value,
    ) -> Result<(), ProvisionError> {
        self.ensure_session().await?;
        let step = format!("lockdown.set_value_for_domain({domain}/{key})");
        run_op(&step, secs(DEFAULT_OP_TIMEOUT_SECS), async {
            self.client()
                .await?
                .set_value(key, value, Some(domain))
                .await
                .map_err(dev)
        })
        .await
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
        run_op(
            "activation.create_session_info",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async { self.client.create_session_info().await.map_err(dev) },
        )
        .await
    }

    async fn create_tunnel1_activation_info(
        &mut self,
        handshake: &[u8],
        baseband_wait_count: Option<u32>,
    ) -> Result<plist::Value, ProvisionError> {
        run_op(
            "activation.create_tunnel1_activation_info",
            secs(ACTIVATION_INFO_TIMEOUT_SECS),
            async {
                self.client
                    .create_tunnel1_activation_info(handshake, baseband_wait_count)
                    .await
                    .map_err(dev)
            },
        )
        .await
    }

    async fn handle_activation_info_with_session(
        &mut self,
        record_xml: &[u8],
        headers: plist::Dictionary,
    ) -> Result<(), ProvisionError> {
        run_op(
            "activation.handle_activation_info_with_session",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async {
                self.client
                    .handle_activation_info_with_session(record_xml, headers)
                    .await
                    .map_err(dev)
            },
        )
        .await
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
        let provider = self.provider;
        let client = run_op(
            "mcinstall.open(connect)",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async {
                MCInstallClient::connect(provider)
                    .await
                    .map_err(|e| ProvisionError::McInstallUnavailableAtSetupBuddy(e.to_string()))
            },
        )
        .await?;
        self.client = Some(client);
        Ok(())
    }

    async fn flush(&mut self) -> Result<(), ProvisionError> {
        run_op("mcinstall.flush", secs(DEFAULT_OP_TIMEOUT_SECS), async {
            self.c()?.flush_config().await.map_err(mc)
        })
        .await
    }

    async fn hello_host(&mut self) -> Result<(), ProvisionError> {
        run_op(
            "mcinstall.hello_host",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async { self.c()?.hello_host().await.map_err(mc) },
        )
        .await
    }

    async fn get_cloud_configuration(&mut self) -> Result<plist::Dictionary, ProvisionError> {
        run_op(
            "mcinstall.get_cloud_configuration",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async { self.c()?.get_cloud_configuration().await.map_err(mc) },
        )
        .await
    }

    async fn set_cloud_configuration(
        &mut self,
        cfg: plist::Dictionary,
    ) -> Result<(), ProvisionError> {
        run_op(
            "mcinstall.set_cloud_configuration",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async { self.c()?.set_cloud_configuration(cfg).await.map_err(mc) },
        )
        .await
    }

    async fn escalate_unsupervised(&mut self) -> Result<(), ProvisionError> {
        run_op(
            "mcinstall.escalate_unsupervised",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async { self.c()?.escalate_unsupervised().await.map_err(mc) },
        )
        .await
    }

    async fn escalate_with_cert(&mut self, cert_der: &[u8]) -> Result<Vec<u8>, ProvisionError> {
        run_op(
            "mcinstall.escalate_with_cert",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async { self.c()?.escalate_with_cert(cert_der).await.map_err(mc) },
        )
        .await
    }

    async fn escalate_response(&mut self, signed_der: &[u8]) -> Result<(), ProvisionError> {
        run_op(
            "mcinstall.escalate_response",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async { self.c()?.escalate_response(signed_der).await.map_err(mc) },
        )
        .await
    }

    async fn proceed_with_keybag_migration(&mut self) -> Result<(), ProvisionError> {
        run_op(
            "mcinstall.proceed_with_keybag_migration",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async { self.c()?.proceed_with_keybag_migration().await.map_err(mc) },
        )
        .await
    }

    async fn add_profile(&mut self, bytes: &[u8]) -> Result<(), ProvisionError> {
        run_op("mcinstall.add_profile", None, async {
            self.c()?.add_profile(bytes).await.map_err(mc)
        })
        .await
    }

    async fn add_profile_silent(&mut self, bytes: &[u8]) -> Result<(), ProvisionError> {
        run_op("mcinstall.add_profile_silent", None, async {
            self.c()?.add_profile_silent(bytes).await.map_err(mc)
        })
        .await
    }

    async fn get_profile_list(&mut self) -> Result<Vec<InstalledProfile>, ProvisionError> {
        run_op(
            "mcinstall.get_profile_list",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async { self.c()?.get_profile_list().await.map_err(mc) },
        )
        .await
    }

    async fn remove_profile(&mut self, identifier: &str) -> Result<(), ProvisionError> {
        run_op(
            "mcinstall.remove_profile",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async { self.c()?.remove_profile(identifier).await.map_err(mc) },
        )
        .await
    }

    async fn is_supervised(&mut self) -> Result<bool, ProvisionError> {
        run_op(
            "mcinstall.is_supervised",
            secs(DEFAULT_OP_TIMEOUT_SECS),
            async { self.c()?.is_supervised().await.map_err(mc) },
        )
        .await
    }
}

#[cfg(feature = "test-support")]
pub use crate::mock::MockBackend;
