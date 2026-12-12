//! `installation_proxy` queries: enumerate system apps and resolve a
//! removable one by name.

use std::path::{Component, Path, PathBuf};

use idevice::services::installation_proxy::InstallationProxyClient;
use idevice::{IdeviceError, IdeviceService};

use crate::error::{Error, Result};
use crate::transport::usbmux::DeviceHandle;

/// Directory under which removable system apps live.
const REMOVABLE_ROOT: &str = "/private/var/containers/Bundle/Application";

/// Bundles that must never be targeted, even if removable. Matched
/// case-insensitively with any `.app` suffix stripped.
pub const BLOCKED_BUNDLES: &[&str] = &[
    "Settings",
    "Phone",
    "Messages",
    "Camera",
    "Photos",
    "Safari",
    "Mail",
    "AppStore",
    "FindMy",
    "Shortcuts",
    "Files",
    "Health",
    "Wallet",
    "Clock",
    "Calendar",
    "Weather",
    "Maps",
    "Music",
];

/// Default candidates, tried in order when no app is named explicitly.
pub const FALLBACK_CHAIN: &[&str] = &[
    "Tips",
    "GarageBand",
    "iMovie",
    "Keynote",
    "Numbers",
    "Pages",
    "Books",
    "Podcasts",
    "News",
    "Stocks",
];

/// How the target app is chosen.
#[derive(Debug, Clone)]
pub enum AppSource {
    /// Walk [`FALLBACK_CHAIN`] and take the first suitable app.
    DefaultWithFallback,
    /// Use exactly the named app; no fallback.
    Explicit(String),
}

/// A system-type app reported by `installation_proxy`.
#[derive(Debug, Clone)]
pub struct SystemApp {
    /// Bundle directory name, e.g. `Tips.app`.
    pub bundle_name: String,
    /// Full filesystem path of the bundle on the device.
    pub path: PathBuf,
    /// Parent directory name of `path` (the bundle container UUID); empty if none.
    pub container_uuid: String,
    /// `CFBundleIdentifier` from the browse response, if reported.
    pub bundle_identifier: Option<String>,
}

fn proxy_err(context: &str, e: &IdeviceError) -> Error {
    Error::Lockdown(format!("installation_proxy {context}: {e}"))
}

/// Build a [`SystemApp`] from a browse entry; `None` if it lacks a `Path`
/// string or the path has no file name.
fn app_from_entry(entry: &plist::Dictionary) -> Option<SystemApp> {
    let path = PathBuf::from(entry.get("Path")?.as_string()?);
    let bundle_identifier = entry
        .get("CFBundleIdentifier")
        .and_then(plist::Value::as_string)
        .map(str::to_owned);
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
        bundle_identifier,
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
        .filter_map(|v| app_from_entry(v.as_dictionary()?))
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
#[deprecated(since = "0.2.0", note = "use resolve_target")]
pub fn resolve_removable<'a>(apps: &'a [SystemApp], wanted_name: &str) -> Result<&'a SystemApp> {
    let wanted = normalize(wanted_name);
    let app = apps
        .iter()
        .find(|a| normalize(&a.bundle_name) == wanted)
        .ok_or_else(|| Error::AppNotFound {
            name: wanted_name.to_string(),
            available: available_names(apps),
        })?;
    if app.path.starts_with(REMOVABLE_ROOT) {
        Ok(app)
    } else {
        Err(Error::AppNotRemovable {
            name: wanted_name.to_string(),
        })
    }
}

fn is_uuid(s: &str) -> bool {
    const GROUPS: [usize; 5] = [8, 4, 4, 4, 12];
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == GROUPS.len()
        && parts
            .iter()
            .zip(GROUPS)
            .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// True iff `p` is exactly
/// `/private/var/containers/Bundle/Application/<UUID>/<name>.app`.
#[must_use]
pub fn is_removable(p: &Path) -> bool {
    let mut parts: Vec<&str> = Vec::with_capacity(8);
    let mut comps = p.components();
    if comps.next() != Some(Component::RootDir) {
        return false;
    }
    for c in comps {
        match c {
            Component::Normal(n) => match n.to_str() {
                Some(s) => parts.push(s),
                None => return false,
            },
            _ => return false,
        }
    }
    let [prefix @ .., uuid, name] = parts.as_slice() else {
        return false;
    };
    prefix == ["private", "var", "containers", "Bundle", "Application"]
        && is_uuid(uuid)
        && name
            .strip_suffix(".app")
            .is_some_and(|stem| !stem.is_empty())
}

/// True when `name` (case-insensitive, `.app` suffix ignored) is a blocklisted
/// system bundle that must never be used as an install vector.
#[must_use]
pub fn is_blocked(name: &str) -> bool {
    let n = normalize(name);
    BLOCKED_BUNDLES.iter().any(|b| normalize(b) == n)
}

fn is_candidate(a: &SystemApp) -> bool {
    is_removable(&a.path) && !is_blocked(&a.bundle_name)
}

/// Display names (no `.app`) of every removable, non-blocked app.
fn available_names(apps: &[SystemApp]) -> Vec<String> {
    apps.iter()
        .filter(|a| is_candidate(a))
        .map(|a| {
            a.bundle_name
                .strip_suffix(".app")
                .unwrap_or(&a.bundle_name)
                .to_owned()
        })
        .collect()
}

/// Choose the app to overwrite.
///
/// # Errors
/// [`Error::BlockedApp`] for a blocked explicit name; [`Error::AppNotFound`]
/// when an explicit name matches no candidate; [`Error::AppNotRemovable`] when
/// it matches an app outside the removable shape; [`Error::NoSuitableApp`]
/// when no [`FALLBACK_CHAIN`] entry is present.
pub fn resolve_target(apps: &[SystemApp], source: AppSource) -> Result<&SystemApp> {
    match source {
        AppSource::DefaultWithFallback => FALLBACK_CHAIN
            .iter()
            .find_map(|want| {
                let want = normalize(want);
                apps.iter()
                    .find(|a| normalize(&a.bundle_name) == want && is_candidate(a))
            })
            .ok_or_else(|| Error::NoSuitableApp {
                tried: FALLBACK_CHAIN.iter().map(|s| (*s).to_owned()).collect(),
                available: available_names(apps),
            }),
        AppSource::Explicit(name) => {
            if is_blocked(&name) {
                return Err(Error::BlockedApp { name });
            }
            let want = normalize(&name);
            match apps.iter().find(|a| normalize(&a.bundle_name) == want) {
                Some(a) if is_removable(&a.path) => Ok(a),
                Some(_) => Err(Error::AppNotRemovable { name }),
                None => Err(Error::AppNotFound {
                    name,
                    available: available_names(apps),
                }),
            }
        }
    }
}
