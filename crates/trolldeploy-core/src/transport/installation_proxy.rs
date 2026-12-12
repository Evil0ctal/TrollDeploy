//! `installation_proxy` queries: enumerate system apps and resolve a
//! removable one by name.

use std::path::{Path, PathBuf};

use idevice::services::installation_proxy::InstallationProxyClient;
use idevice::{IdeviceError, IdeviceService};

use crate::error::{Error, Result};
use crate::transport::usbmux::DeviceHandle;

/// Directory under which removable system apps live.
const REMOVABLE_ROOT: &str = "/private/var/containers/Bundle/Application";

/// A system-type app reported by `installation_proxy`.
#[derive(Debug, Clone)]
pub struct SystemApp {
    /// Bundle directory name, e.g. `Tips.app`.
    pub bundle_name: String,
    /// Full filesystem path of the bundle on the device.
    pub path: PathBuf,
    /// Parent directory name of `path` (the bundle container UUID); empty if none.
    pub container_uuid: String,
}

fn proxy_err(context: &str, e: &IdeviceError) -> Error {
    Error::Lockdown(format!("installation_proxy {context}: {e}"))
}

/// Build a [`SystemApp`] from a `Path` attribute; `None` if it has no file name.
fn app_from_path(path: PathBuf) -> Option<SystemApp> {
    let bundle_name = path.file_name()?.to_string_lossy().into_owned();
    let container_uuid = path
        .parent()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(SystemApp {
        bundle_name,
        path,
        container_uuid,
    })
}

/// Enumerate apps of type `System`.
///
/// Uses `Browse` with `ApplicationType = System` and
/// `ReturnAttributes = [CFBundleIdentifier, Path]`; entries without a `Path`
/// string are skipped.
///
/// # Errors
/// [`Error::Lockdown`] if the service cannot be reached or the browse fails.
pub async fn list_system_apps(h: &DeviceHandle) -> Result<Vec<SystemApp>> {
    let mut client = InstallationProxyClient::connect(h.provider())
        .await
        .map_err(|e| proxy_err("connect", &e))?;
    let mut options = plist::Dictionary::new();
    options.insert("ApplicationType".into(), "System".into());
    options.insert(
        "ReturnAttributes".into(),
        plist::Value::Array(vec!["CFBundleIdentifier".into(), "Path".into()]),
    );
    let entries = client
        .browse(Some(plist::Value::Dictionary(options)))
        .await
        .map_err(|e| proxy_err("browse", &e))?;
    Ok(entries
        .iter()
        .filter_map(|v| v.as_dictionary()?.get("Path")?.as_string())
        .filter_map(|p| app_from_path(PathBuf::from(p)))
        .collect())
}

fn normalize(name: &str) -> String {
    let lower = name.to_lowercase();
    lower.strip_suffix(".app").unwrap_or(&lower).to_owned()
}

/// Find a removable system app by name (case-insensitive, `.app` optional).
///
/// # Errors
/// [`Error::AppNotFound`] if no app matches; [`Error::AppNotRemovable`] if the
/// match lives outside `/private/var/containers/Bundle/Application`.
pub fn resolve_removable<'a>(apps: &'a [SystemApp], wanted_name: &str) -> Result<&'a SystemApp> {
    let wanted = normalize(wanted_name);
    let app = apps
        .iter()
        .find(|a| normalize(&a.bundle_name) == wanted)
        .ok_or_else(|| Error::AppNotFound {
            name: wanted_name.to_string(),
            available: Vec::new(),
        })?;
    if app.path.starts_with(REMOVABLE_ROOT) {
        Ok(app)
    } else {
        Err(Error::AppNotRemovable {
            name: wanted_name.to_string(),
        })
    }
}
