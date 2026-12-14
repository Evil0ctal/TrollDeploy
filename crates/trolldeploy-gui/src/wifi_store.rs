// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Saved Wi-Fi networks for the Provision flow.
//!
//! Non-secret metadata (SSID + encryption) lives in `wifi_networks.toml`
//! under [`config_dir`]; the password lives only in the OS keychain, under
//! the same service/account scheme the CLI uses, so both front ends see the
//! same saved networks' secrets.

use std::path::PathBuf;

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use trolldeploy_provision::types::{
    config_dir, keychain_account_for_ssid, KeyringStore, SavedWifiNetwork, SecretStore,
    WifiEncryption,
};

const FILE_NAME: &str = "wifi_networks.toml";

/// Non-secret description of a saved network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedWifiMeta {
    pub ssid: String,
    pub encryption: WifiEncryption,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct MetaFile {
    #[serde(default)]
    networks: Vec<MetaEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct MetaEntry {
    ssid: String,
    encryption: String,
}

fn encryption_to_str(e: WifiEncryption) -> &'static str {
    match e {
        WifiEncryption::None => "none",
        WifiEncryption::Wep => "wep",
        WifiEncryption::Wpa => "wpa",
        WifiEncryption::Wpa2 => "wpa2",
        WifiEncryption::Wpa3 => "wpa3",
        WifiEncryption::Any => "any",
    }
}

fn encryption_from_str(s: &str) -> Result<WifiEncryption> {
    Ok(match s {
        "none" => WifiEncryption::None,
        "wep" => WifiEncryption::Wep,
        "wpa" => WifiEncryption::Wpa,
        "wpa2" => WifiEncryption::Wpa2,
        "wpa3" => WifiEncryption::Wpa3,
        "any" => WifiEncryption::Any,
        other => return Err(anyhow!("unknown Wi-Fi encryption '{other}'")),
    })
}

/// Keychain-backed saved-network store.
pub struct WifiStore {
    path: PathBuf,
    secrets: Box<dyn SecretStore>,
}

impl WifiStore {
    /// Production store: OS keychain + `config_dir()/wifi_networks.toml`.
    pub fn new() -> Result<Self> {
        let dir = config_dir().ok_or_else(|| anyhow!("no config directory available"))?;
        Ok(Self::with_parts(
            dir.join(FILE_NAME),
            Box::new(KeyringStore),
        ))
    }

    /// Store with an explicit metadata path and secret backend.
    #[must_use]
    pub fn with_parts(path: PathBuf, secrets: Box<dyn SecretStore>) -> Self {
        Self { path, secrets }
    }

    fn load(&self) -> Result<Vec<SavedWifiMeta>> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", self.path.display())),
        };
        let file: MetaFile =
            toml::from_str(&text).with_context(|| format!("parsing {}", self.path.display()))?;
        file.networks
            .into_iter()
            .map(|e| {
                Ok(SavedWifiMeta {
                    encryption: encryption_from_str(&e.encryption)?,
                    ssid: e.ssid,
                })
            })
            .collect()
    }

    fn save(&self, metas: &[SavedWifiMeta]) -> Result<()> {
        let file = MetaFile {
            networks: metas
                .iter()
                .map(|m| MetaEntry {
                    ssid: m.ssid.clone(),
                    encryption: encryption_to_str(m.encryption).to_owned(),
                })
                .collect(),
        };
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let text = toml::to_string_pretty(&file).context("serializing Wi-Fi networks")?;
        std::fs::write(&self.path, text).with_context(|| format!("writing {}", self.path.display()))
    }

    /// All saved networks (metadata only).
    pub fn list(&self) -> Result<Vec<SavedWifiMeta>> {
        self.load()
    }

    /// Save (or replace) a network; the password goes only to the keychain.
    pub fn add(&self, meta: SavedWifiMeta, password: &str) -> Result<()> {
        let account = keychain_account_for_ssid(&meta.ssid);
        let mut metas = self.load()?;
        self.secrets
            .set(&account, password)
            .map_err(|e| anyhow!("could not store the Wi-Fi password in the keychain: {e}"))?;
        metas.retain(|m| m.ssid != meta.ssid);
        metas.push(meta);
        self.save(&metas)
    }

    /// Build the network the provision flow consumes, password included.
    pub fn resolve(&self, ssid: &str) -> Result<SavedWifiNetwork> {
        let meta = self
            .load()?
            .into_iter()
            .find(|m| m.ssid == ssid)
            .ok_or_else(|| anyhow!("no saved Wi-Fi network named '{ssid}'"))?;
        let password = self
            .secrets
            .get(&keychain_account_for_ssid(ssid))
            .map_err(|e| anyhow!("could not read the Wi-Fi password from the keychain: {e}"))?;
        Ok(SavedWifiNetwork {
            ssid: meta.ssid,
            encryption: meta.encryption,
            password,
        })
    }

    /// Remove both the metadata entry and the keychain secret.
    pub fn remove(&self, ssid: &str) -> Result<()> {
        self.secrets
            .delete(&keychain_account_for_ssid(ssid))
            .map_err(|e| anyhow!("could not remove the Wi-Fi password from the keychain: {e}"))?;
        let mut metas = self.load()?;
        metas.retain(|m| m.ssid != ssid);
        self.save(&metas)
    }
}

/// Load every saved network (metadata only) through the production store.
///
/// On failure returns a short, user-facing message (no secrets: `list` reads
/// only the TOML metadata, never the keychain).
pub fn load_saved() -> Result<Vec<SavedWifiMeta>, String> {
    WifiStore::new()
        .and_then(|store| store.list())
        .map_err(|e| format!("Could not read saved Wi-Fi networks: {e}"))
}

/// Save (or replace) a network. The `password` is handed only to the keychain
/// via [`WifiStore::add`]; it is never returned, logged, or written to the TOML,
/// and the error message below carries no secret.
pub fn add_saved(meta: SavedWifiMeta, password: &str) -> Result<(), String> {
    WifiStore::new()
        .and_then(|store| store.add(meta, password))
        .map_err(|e| format!("Could not save the Wi-Fi network: {e}"))
}

/// Remove a saved network (metadata entry and keychain secret).
pub fn remove_saved(ssid: &str) -> Result<(), String> {
    WifiStore::new()
        .and_then(|store| store.remove(ssid))
        .map_err(|e| format!("Could not remove the Wi-Fi network: {e}"))
}

/// Refresh the caller's saved-network list from the store, recording any error
/// (cleared on success). Never panics. Kept free of `AppState` so the store
/// module stays decoupled from the UI state type.
pub fn refresh_into(saved: &mut Vec<SavedWifiMeta>, error: &mut Option<String>) {
    match load_saved() {
        Ok(list) => {
            *saved = list;
            *error = None;
        }
        Err(e) => *error = Some(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use trolldeploy_provision::types::MemoryStore;

    /// Lets a test keep a handle on the secret store the `WifiStore` owns.
    struct Shared(Arc<MemoryStore>);
    impl SecretStore for Shared {
        fn get(&self, a: &str) -> Result<Option<String>, trolldeploy_provision::ProvisionError> {
            self.0.get(a)
        }
        fn set(&self, a: &str, s: &str) -> Result<(), trolldeploy_provision::ProvisionError> {
            self.0.set(a, s)
        }
        fn delete(&self, a: &str) -> Result<(), trolldeploy_provision::ProvisionError> {
            self.0.delete(a)
        }
    }

    /// Sets an env var and restores the previous value on drop (even on panic).
    struct EnvGuard {
        key: &'static str,
        prev: Option<std::ffi::OsString>,
    }
    impl EnvGuard {
        fn set(key: &'static str, val: &std::path::Path) -> Self {
            let prev = std::env::var_os(key);
            std::env::set_var(key, val);
            Self { key, prev }
        }
    }
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }

    fn fixture() -> (tempfile::TempDir, Arc<MemoryStore>, WifiStore) {
        let dir = tempfile::tempdir().unwrap();
        let mem = Arc::new(MemoryStore::new());
        let store = WifiStore::with_parts(
            dir.path().join(FILE_NAME),
            Box::new(Shared(Arc::clone(&mem))),
        );
        (dir, mem, store)
    }

    fn home() -> SavedWifiMeta {
        SavedWifiMeta {
            ssid: "Home".into(),
            encryption: WifiEncryption::Wpa2,
        }
    }

    #[test]
    fn add_and_resolve_roundtrip() {
        let (_d, _m, store) = fixture();
        store.add(home(), "hunter2").unwrap();
        let net = store.resolve("Home").unwrap();
        assert_eq!(net.ssid, "Home");
        assert_eq!(net.encryption, WifiEncryption::Wpa2);
        assert_eq!(net.password.as_deref(), Some("hunter2"));
    }

    #[test]
    fn list_returns_added() {
        let (_d, _m, store) = fixture();
        assert!(store.list().unwrap().is_empty());
        store.add(home(), "a").unwrap();
        store
            .add(
                SavedWifiMeta {
                    ssid: "Cafe".into(),
                    encryption: WifiEncryption::None,
                },
                "",
            )
            .unwrap();
        store.add(home(), "b").unwrap(); // replace, no duplicate
        let list = store.list().unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.contains(&home()));
    }

    #[test]
    fn remove_deletes_both() {
        let (d, mem, store) = fixture();
        store.add(home(), "hunter2").unwrap();
        store.remove("Home").unwrap();
        assert!(store.list().unwrap().is_empty());
        assert_eq!(mem.get(&keychain_account_for_ssid("Home")).unwrap(), None);
        assert!(store.resolve("Home").is_err());
        let toml = std::fs::read_to_string(d.path().join(FILE_NAME)).unwrap();
        assert!(!toml.contains("Home"));
    }

    #[test]
    fn password_never_written_to_toml() {
        let (d, _m, store) = fixture();
        store.add(home(), "hunter2").unwrap();
        let toml = std::fs::read_to_string(d.path().join(FILE_NAME)).unwrap();
        assert!(!toml.contains("hunter2"));
    }

    #[test]
    fn cli_and_gui_share_keychain_account() {
        let (_d, mem, store) = fixture();
        store.add(home(), "hunter2").unwrap();
        // The CLI reads/writes the secret at keychain_account_for_ssid(ssid);
        // the GUI store must have used exactly that account.
        let cli_account = keychain_account_for_ssid("Home");
        assert_eq!(mem.get(&cli_account).unwrap().as_deref(), Some("hunter2"));
        // A secret written the CLI way (seed only, no GUI add) must be found
        // by the GUI store through the same account. Write metadata only,
        // so `add` cannot overwrite the seeded secret.
        mem.set(&keychain_account_for_ssid("Cafe"), "seeded-by-cli")
            .unwrap();
        let mut metas = store.list().unwrap();
        metas.push(SavedWifiMeta {
            ssid: "Cafe".into(),
            encryption: WifiEncryption::Wpa,
        });
        store.save(&metas).unwrap();
        assert_eq!(
            store.resolve("Cafe").unwrap().password.as_deref(),
            Some("seeded-by-cli")
        );
    }

    #[test]
    fn missing_file_is_empty_and_new_honors_config_dir_env() {
        let dir = tempfile::tempdir().unwrap();
        // Only test in this crate touching the env var; guard restores it on panic.
        let _guard = EnvGuard::set("TROLLDEPLOY_CONFIG_DIR", dir.path());
        let store = WifiStore::new().unwrap();
        assert_eq!(store.path, dir.path().join(FILE_NAME));
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    #[ignore = "touches the real OS keychain"]
    fn real_keyring_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = WifiStore::with_parts(dir.path().join(FILE_NAME), Box::new(KeyringStore));
        let meta = SavedWifiMeta {
            ssid: "td-test-ssid".into(),
            encryption: WifiEncryption::Wpa2,
        };
        store.add(meta, "pw").unwrap();
        assert_eq!(
            store.resolve("td-test-ssid").unwrap().password.as_deref(),
            Some("pw")
        );
        store.remove("td-test-ssid").unwrap();
    }
}
