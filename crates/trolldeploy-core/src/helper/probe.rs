//! Pre-flight detection of an already-installed `TrollStore` helper.

use crate::error::Result;
use crate::transport::installation_proxy::{list_system_apps, SystemApp};
use crate::transport::usbmux::DeviceHandle;

/// Sibling bundle ids dropped as a side effect of a helper install.
///
/// These are never removed (see the uninstall command), so they can outlive the
/// helper itself. Use only as a hint, never as proof of an install.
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
/// The verdict is scoped to the target container only. The container holding
/// the stock Apple bundle id for its slot means `NotInstalled`; holding any
/// other id means the helper overwrote it (`AlreadyInstalled`). A missing
/// container, a missing bundle id, or a slot name we have no stock id for is
/// `Ambiguous`.
///
/// `HELPER_SENTINEL_BUNDLE_IDS` is deliberately ignored here: the sibling
/// bundle is a never-removed orphan, so its presence says nothing about the
/// current state of the target container.
#[must_use]
pub fn classify(apps: &[SystemApp], container_uuid: &str) -> ProbeVerdict {
    let Some(app) = apps.iter().find(|a| a.container_uuid == container_uuid) else {
        return ProbeVerdict::Ambiguous;
    };
    let Some(id) = app.bundle_identifier.as_deref() else {
        return ProbeVerdict::Ambiguous;
    };
    let name = normalize(&app.bundle_name);
    // A slot name with no entry in APPLE_FALLBACK_BUNDLE_IDS (e.g. an explicit
    // `--app` outside the fallback table) is Ambiguous -> false by design: a
    // helper installed over such an app is intentionally not auto-detected.
    let Some((_, stock_id)) = APPLE_FALLBACK_BUNDLE_IDS
        .iter()
        .find(|(n, _)| normalize(n) == name)
    else {
        return ProbeVerdict::Ambiguous;
    };
    if *stock_id == id {
        ProbeVerdict::NotInstalled
    } else {
        ProbeVerdict::AlreadyInstalled
    }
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
