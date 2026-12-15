//! `installation_proxy` queries: enumerate system apps and resolve a
//! removable one by name.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use idevice::services::installation_proxy::InstallationProxyClient;
use idevice::{IdeviceError, IdeviceService};

use crate::error::{Error, Result};
use crate::transport::usbmux::DeviceHandle;

/// How many times `browse` is retried while the candidate set is empty.
const DEFAULT_BROWSE_ATTEMPTS: u32 = 5;

/// Backoff between browse retries in production.
const DEFAULT_BROWSE_DELAY: Duration = Duration::from_millis(500);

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

/// Run one `Browse` call for system apps and parse the response.
///
/// A browse that is mid-flight at read time can legitimately report zero
/// entries (see [`list_system_apps_with`]); this function does not retry.
async fn browse_system_apps_once(client: &mut InstallationProxyClient) -> Result<Vec<SystemApp>> {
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

/// Retry `browse` over an already-connected client while it reports an empty
/// candidate set, up to `attempts` tries with `delay` between them.
///
/// A transient empty browse (the device mid-boot, or a response read before
/// `installd` has populated its list) is not authoritative: unlike
/// [`list_system_apps`], this never returns `Ok(vec![])`. Exhausting the
/// retry ceiling without a single non-empty read is
/// [`Error::AppListUnavailable`].
///
/// # Errors
/// [`Error::Lockdown`] if a browse call itself fails;
/// [`Error::AppListUnavailable`] if every attempt reports an empty list.
async fn list_system_apps_with(
    client: &mut InstallationProxyClient,
    attempts: u32,
    delay: Duration,
) -> Result<Vec<SystemApp>> {
    debug_assert!(attempts >= 1, "attempts must be at least 1");
    for attempt in 1..=attempts {
        let apps = browse_system_apps_once(client).await?;
        if !apps.is_empty() {
            return Ok(apps);
        }
        if attempt < attempts {
            tokio::time::sleep(delay).await;
        }
    }
    Err(Error::AppListUnavailable)
}

/// Enumerate apps of type `System`.
///
/// Uses `Browse` with `ApplicationType = System` and
/// `ReturnAttributes = [CFBundleIdentifier, Path]`; entries without a `Path`
/// string are skipped. A transient empty browse is retried with short
/// backoff (see [`list_system_apps_with`]) rather than treated as
/// authoritative, since apps under `/private/var/containers/Bundle/Application`
/// legitimately don't exist yet while the device is still in Setup Assistant.
///
/// # Errors
/// [`Error::Lockdown`] if the service cannot be reached or a browse call
/// fails; [`Error::AppListUnavailable`] if every retry reports an empty list.
pub async fn list_system_apps(h: &DeviceHandle) -> Result<Vec<SystemApp>> {
    let mut client = InstallationProxyClient::connect(h.provider())
        .await
        .map_err(|e| proxy_err("connect", &e))?;
    list_system_apps_with(&mut client, DEFAULT_BROWSE_ATTEMPTS, DEFAULT_BROWSE_DELAY).await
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

/// Backoff between [`wait_for_candidate`] polls.
const WAIT_FOR_CANDIDATE_DELAY: Duration = Duration::from_secs(1);

/// Poll until a resolvable install-vector app exists on the device.
///
/// Combines [`list_system_apps`] and [`resolve_target`], retrying up to
/// `ceiling` times with a short backoff when the list is transiently
/// unavailable ([`Error::AppListUnavailable`]) or populated but has no
/// matching candidate yet ([`Error::NoSuitableApp`] /
/// [`Error::AppNotFound`]) — the shape seen while a device is still settling
/// into Home after Setup Assistant. Any other error (e.g. a blocked or
/// non-removable explicit app) returns immediately.
///
/// Intended for reuse by Stage B's readiness wait and by callers that must
/// not act on a system-app list that may still be forming.
///
/// # Errors
/// The last retryable error once `ceiling` attempts are exhausted, or any
/// non-retryable error immediately.
pub async fn wait_for_candidate(
    h: &DeviceHandle,
    app: Option<String>,
    ceiling: u32,
) -> Result<SystemApp> {
    wait_for_candidate_with(
        || list_system_apps(h),
        app,
        ceiling,
        WAIT_FOR_CANDIDATE_DELAY,
    )
    .await
}

/// Poll `fetch` (the app-list source) until it yields a resolvable candidate.
///
/// The retry/backoff/classification core of [`wait_for_candidate`], split out
/// so the `delay` and the list source are injectable: tests drive it with
/// `Duration::ZERO` and a scripted `fetch` instead of a live device, and Stage
/// B reuses it through [`wait_for_candidate`]. A transiently empty list
/// ([`Error::AppListUnavailable`]) or a populated-but-not-yet-matching list
/// ([`Error::NoSuitableApp`] / [`Error::AppNotFound`]) is retried; any other
/// error returns immediately.
///
/// # Errors
/// The last retryable error once `ceiling` attempts are exhausted, or any
/// non-retryable error immediately.
async fn wait_for_candidate_with<F, Fut>(
    mut fetch: F,
    app: Option<String>,
    ceiling: u32,
    delay: Duration,
) -> Result<SystemApp>
where
    F: FnMut() -> Fut,
    Fut: core::future::Future<Output = Result<Vec<SystemApp>>>,
{
    debug_assert!(ceiling >= 1, "ceiling must be at least 1");
    let source = || match &app {
        Some(name) => AppSource::Explicit(name.clone()),
        None => AppSource::DefaultWithFallback,
    };
    let mut last_err = Error::AppListUnavailable;
    for attempt in 1..=ceiling {
        match fetch().await {
            Ok(apps) => match resolve_target(&apps, source()) {
                Ok(found) => return Ok(found.clone()),
                Err(e @ (Error::NoSuitableApp { .. } | Error::AppNotFound { .. })) => {
                    last_err = e;
                }
                Err(e) => return Err(e),
            },
            Err(e @ Error::AppListUnavailable) => last_err = e,
            Err(e) => return Err(e),
        }
        if attempt < ceiling {
            tokio::time::sleep(delay).await;
        }
    }
    Err(last_err)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use idevice::services::installation_proxy::InstallationProxyClient;
    use idevice::Idevice;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

    use super::{list_system_apps_with, wait_for_candidate_with, Error, SystemApp};

    /// A resolvable Tips candidate under the removable root.
    fn tips_app() -> SystemApp {
        SystemApp {
            bundle_name: "Tips.app".into(),
            path: std::path::PathBuf::from(
                "/private/var/containers/Bundle/Application/00000000-0000-0000-0000-000000000000/Tips.app",
            ),
            container_uuid: "00000000-0000-0000-0000-000000000000".into(),
            bundle_identifier: Some("com.apple.tips".into()),
        }
    }

    #[tokio::test]
    async fn wait_for_candidate_retries_until_candidate_appears() {
        // First two reads are empty (device still settling), the third resolves.
        let calls = std::cell::Cell::new(0u32);
        let found = wait_for_candidate_with(
            || {
                let n = calls.get();
                calls.set(n + 1);
                async move {
                    if n < 2 {
                        Ok(Vec::new())
                    } else {
                        Ok(vec![tips_app()])
                    }
                }
            },
            None,
            5,
            Duration::ZERO,
        )
        .await
        .expect("candidate should appear after the empty reads");
        assert_eq!(found.bundle_name, "Tips.app");
        assert_eq!(calls.get(), 3);
    }

    #[tokio::test]
    async fn wait_for_candidate_ceiling_exhausted_is_err_not_ok() {
        // A list that never produces a candidate exhausts the ceiling as a
        // retryable NoSuitableApp (the shape Stage B maps to "not at Home yet").
        let result =
            wait_for_candidate_with(|| async { Ok(Vec::new()) }, None, 3, Duration::ZERO).await;
        assert!(
            matches!(result, Err(Error::NoSuitableApp { .. })),
            "expected Err(NoSuitableApp), got {result:?}"
        );
    }

    #[tokio::test]
    async fn wait_for_candidate_returns_non_retryable_immediately() {
        // A blocked explicit app is not a timing problem: surface it at once,
        // without burning the retry ceiling.
        let calls = std::cell::Cell::new(0u32);
        let result = wait_for_candidate_with(
            || {
                calls.set(calls.get() + 1);
                async { Ok(vec![tips_app()]) }
            },
            Some("Settings".into()),
            5,
            Duration::ZERO,
        )
        .await;
        assert!(
            matches!(result, Err(Error::BlockedApp { .. })),
            "expected Err(BlockedApp), got {result:?}"
        );
        assert_eq!(calls.get(), 1, "non-retryable error must not retry");
    }

    /// Build a client over an in-memory duplex stream (test seam).
    fn test_client(stream: DuplexStream) -> InstallationProxyClient {
        InstallationProxyClient::new(Idevice::new(Box::new(stream), "installation-proxy-test"))
    }

    /// One `installd` Browse reply: a `CurrentList` array plus `Status`.
    fn browse_reply(entries: Vec<plist::Value>) -> plist::Value {
        let mut dict = plist::Dictionary::new();
        dict.insert("CurrentList".into(), plist::Value::Array(entries));
        dict.insert("Status".into(), "Complete".into());
        plist::Value::Dictionary(dict)
    }

    fn system_app_entry(bundle_id: &str, path: &str) -> plist::Value {
        let mut dict = plist::Dictionary::new();
        dict.insert("CFBundleIdentifier".into(), bundle_id.into());
        dict.insert("Path".into(), path.into());
        plist::Value::Dictionary(dict)
    }

    /// Read one framed Browse request off the server end (ignores its body).
    async fn read_browse_request(server: &mut DuplexStream) {
        let mut len = [0u8; 4];
        server.read_exact(&mut len).await.unwrap();
        let n = u32::from_be_bytes(len);
        let mut body = vec![0u8; n as usize];
        server.read_exact(&mut body).await.unwrap();
    }

    /// Write one framed plist reply on the server end.
    async fn write_reply(server: &mut DuplexStream, reply: &plist::Value) {
        let mut buf = Vec::new();
        reply.to_writer_xml(&mut buf).unwrap();
        server
            .write_all(&u32::try_from(buf.len()).unwrap().to_be_bytes())
            .await
            .unwrap();
        server.write_all(&buf).await.unwrap();
        server.flush().await.unwrap();
    }

    /// Serve `replies` in order, one per Browse request received.
    async fn serve_replies(mut server: DuplexStream, replies: Vec<plist::Value>) {
        for reply in replies {
            read_browse_request(&mut server).await;
            write_reply(&mut server, &reply).await;
        }
    }

    #[tokio::test]
    async fn empty_then_populated_browse_returns_populated_set() {
        let (client_end, server) = tokio::io::duplex(64 * 1024);
        tokio::spawn(serve_replies(
            server,
            vec![
                browse_reply(vec![]),
                browse_reply(vec![system_app_entry(
                    "com.apple.tips",
                    "/private/var/containers/Bundle/Application/00000000-0000-0000-0000-000000000000/Tips.app",
                )]),
            ],
        ));
        let mut client = test_client(client_end);

        let apps = list_system_apps_with(&mut client, 5, Duration::ZERO)
            .await
            .expect("retry should surface the populated browse");

        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].bundle_name, "Tips.app");
        assert_eq!(apps[0].bundle_identifier.as_deref(), Some("com.apple.tips"));
    }

    #[tokio::test]
    async fn ceiling_exhausted_on_persistent_empty_browse_is_err_not_ok_empty() {
        let (client_end, server) = tokio::io::duplex(64 * 1024);
        let attempts = 3;
        tokio::spawn(serve_replies(
            server,
            (0..attempts).map(|_| browse_reply(vec![])).collect(),
        ));
        let mut client = test_client(client_end);

        let result = list_system_apps_with(&mut client, attempts, Duration::ZERO).await;

        assert!(
            matches!(result, Err(Error::AppListUnavailable)),
            "expected Err(AppListUnavailable), got {result:?}"
        );
    }
}
