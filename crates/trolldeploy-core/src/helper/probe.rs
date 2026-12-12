//! Pre-flight detection of an already-installed `TrollStore` helper.

use crate::error::Result;
use crate::transport::installation_proxy::{list_system_apps, SystemApp};
use crate::transport::usbmux::DeviceHandle;

/// Sibling bundle ids that only appear once the helper has been installed.
// Observed on two iOS 15.x devices during Task 2.11 smoke on 2026-12-12.
pub const HELPER_SENTINEL_BUNDLE_IDS: &[&str] = &["com.apple.MBHelperApp"];

/// Stock Apple bundle ids for the default fallback apps, keyed by name.
pub const APPLE_FALLBACK_BUNDLE_IDS: &[(&str, &str)] = &[
    ("Tips", "com.apple.tips"),
    ("GarageBand", "com.apple.mobilegarageband"),
    ("iMovie", "com.apple.iMovie"),
    ("Keynote", "com.apple.Keynote"),
    ("Numbers", "com.apple.Numbers"),
    ("Pages", "com.apple.Pages"),
    ("Books", "com.apple.iBooks"),
    ("Podcasts", "com.apple.podcasts"),
    ("News", "com.apple.news"),
    ("Stocks", "com.apple.stocks"),
];

/// Outcome of classifying a target container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeVerdict {
    /// The container still holds the stock Apple app.
    NotInstalled,
    /// The container holds the helper.
    AlreadyInstalled,
    /// Cannot tell.
    Ambiguous,
}

fn normalize(name: &str) -> String {
    let lower = name.to_lowercase();
    lower.strip_suffix(".app").unwrap_or(&lower).to_owned()
}

/// Classify the app living in `container_uuid`.
///
/// Any app in `apps` carrying a helper sentinel bundle id means the helper is
/// already installed, regardless of the target container.
#[must_use]
pub fn classify(apps: &[SystemApp], container_uuid: &str) -> ProbeVerdict {
    if apps.iter().any(|a| {
        a.bundle_identifier
            .as_deref()
            .is_some_and(|id| HELPER_SENTINEL_BUNDLE_IDS.contains(&id))
    }) {
        return ProbeVerdict::AlreadyInstalled;
    }
    let Some(app) = apps.iter().find(|a| a.container_uuid == container_uuid) else {
        return ProbeVerdict::Ambiguous;
    };
    let Some(id) = app.bundle_identifier.as_deref() else {
        return ProbeVerdict::Ambiguous;
    };
    let name = normalize(&app.bundle_name);
    if APPLE_FALLBACK_BUNDLE_IDS
        .iter()
        .any(|(n, apple)| normalize(n) == name && *apple == id)
    {
        return ProbeVerdict::NotInstalled;
    }
    ProbeVerdict::Ambiguous
}

/// True only when the target container already holds the helper.
/// `Ambiguous` maps to `false` (fail-open).
///
/// # Errors
/// Propagates errors from [`list_system_apps`].
pub async fn probe_installed(h: &DeviceHandle, app: &SystemApp) -> Result<bool> {
    let apps = list_system_apps(h).await?;
    Ok(matches!(
        classify(&apps, &app.container_uuid),
        ProbeVerdict::AlreadyInstalled
    ))
}
