//! Shared provisioning types and helpers.

use std::path::PathBuf;

/// TrollDeploy config directory: `TROLLDEPLOY_CONFIG_DIR` if set, else `<config_dir>/trolldeploy`
/// (same directory the GUI uses).
pub fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("TROLLDEPLOY_CONFIG_DIR") {
        Some(p) => Some(PathBuf::from(p)),
        None => dirs::config_dir().map(|d| d.join("trolldeploy")),
    }
}

use crate::error::ProvisionError;

/// `ActivationState` value reported by lockdown on a device that has not been activated.
pub const ACTIVATION_STATE_UNACTIVATED: &str = "Unactivated";
pub const ACTIVATION_STATE_ACTIVATED: &str = "Activated";
/// Keychain service name for all TrollDeploy provisioning secrets.
pub const KEYCHAIN_SERVICE: &str = "TrollDeploy";
/// Keychain account holding the supervision identity.
pub const SUPERVISION_KEYCHAIN_ACCOUNT: &str = "supervision-identity";

/// Keychain account name under which a Wi-Fi password for `ssid` is stored.
pub fn keychain_account_for_ssid(ssid: &str) -> String {
    format!("wifi:{ssid}")
}

/// Wi-Fi security type, mapped to the iOS `EncryptionType` payload strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiEncryption {
    None,
    Wep,
    Wpa,
    Wpa2,
    Wpa3,
    Any,
}

impl WifiEncryption {
    pub fn ios_string(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Wep => "WEP",
            Self::Wpa | Self::Wpa2 | Self::Wpa3 => "WPA",
            Self::Any => "Any",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct SavedWifiNetwork {
    pub ssid: String,
    pub encryption: WifiEncryption,
    pub password: Option<String>,
}

impl std::fmt::Debug for SavedWifiNetwork {
    /// Redacts the Wi-Fi password: prints only whether one is set, never the
    /// cleartext, so a stray `{:?}` (here or via a struct that holds this one,
    /// e.g. `ProvisionConfig`) cannot leak it to logs or events.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedWifiNetwork")
            .field("ssid", &self.ssid)
            .field("encryption", &self.encryption)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Self-signed supervision identity (generation/storage live in `supervision.rs`).
#[derive(Clone, PartialEq, Eq)]
pub struct SupervisionIdentity {
    pub cert_der: Vec<u8>,
    pub key_pkcs8_der: Vec<u8>,
    pub organization: String,
}

impl std::fmt::Debug for SupervisionIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SupervisionIdentity")
            .field("cert_der_len", &self.cert_der.len())
            .field("key_pkcs8_der", &"<redacted>")
            .field("organization", &self.organization)
            .finish()
    }
}

/// Result of the Setup-Buddy gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupGate {
    FreshUnactivated,
    AlreadyActivated(String),
    Resumable(String),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvisionOrder {
    ActivateThenSupervise,
    SuperviseThenActivate,
}

/// Secret storage seam (OS keychain in production, in-memory in tests).
pub trait SecretStore: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, ProvisionError>;
    fn set(&self, account: &str, secret: &str) -> Result<(), ProvisionError>;
    fn delete(&self, account: &str) -> Result<(), ProvisionError>;
}

/// OS keychain-backed store.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeyringStore;

impl KeyringStore {
    fn entry(account: &str) -> Result<keyring::Entry, ProvisionError> {
        keyring::Entry::new(KEYCHAIN_SERVICE, account)
            .map_err(|e| ProvisionError::KeychainDenied(e.to_string()))
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, account: &str) -> Result<Option<String>, ProvisionError> {
        match Self::entry(account)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(ProvisionError::KeychainDenied(e.to_string())),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), ProvisionError> {
        Self::entry(account)?
            .set_password(secret)
            .map_err(|e| ProvisionError::KeychainDenied(e.to_string()))
    }

    fn delete(&self, account: &str) -> Result<(), ProvisionError> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(ProvisionError::KeychainDenied(e.to_string())),
        }
    }
}

/// In-memory store for tests.
#[cfg(feature = "test-support")]
#[derive(Debug, Default)]
pub struct MemoryStore {
    map: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

#[cfg(feature = "test-support")]
impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }
}

#[cfg(feature = "test-support")]
impl SecretStore for MemoryStore {
    fn get(&self, account: &str) -> Result<Option<String>, ProvisionError> {
        Ok(self.map.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &str) -> Result<(), ProvisionError> {
        self.map
            .lock()
            .unwrap()
            .insert(account.to_owned(), secret.to_owned());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), ProvisionError> {
        self.map.lock().unwrap().remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supervise::ProvisionConfig;

    const SAMPLE_PASSWORD: &str = "hunter2-secret";

    fn net_with_password() -> SavedWifiNetwork {
        SavedWifiNetwork {
            ssid: "HomeNet".into(),
            encryption: WifiEncryption::Wpa2,
            password: Some(SAMPLE_PASSWORD.into()),
        }
    }

    #[test]
    fn saved_wifi_debug_redacts_password() {
        let dbg = format!("{:?}", net_with_password());
        assert!(
            !dbg.contains(SAMPLE_PASSWORD),
            "password leaked in Debug: {dbg}"
        );
        assert!(dbg.contains("<redacted>"), "no redaction marker: {dbg}");
        // Non-secret fields still render for diagnostics.
        assert!(dbg.contains("HomeNet"), "ssid missing from Debug: {dbg}");
    }

    #[test]
    fn provision_config_debug_redacts_wifi_password() {
        let cfg = ProvisionConfig {
            wifi: Some(net_with_password()),
            ..ProvisionConfig::default()
        };
        let dbg = format!("{cfg:?}");
        assert!(
            !dbg.contains(SAMPLE_PASSWORD),
            "password leaked via ProvisionConfig Debug: {dbg}"
        );
    }
}
