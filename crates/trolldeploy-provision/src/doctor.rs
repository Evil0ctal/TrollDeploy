//! Phase 5 pre/post-flight checks and the Setup-Buddy gate.
//!
//! Every check returns core's [`CheckRecord`]; failures are `CheckStatus::Fail`, never `Err`.
//! The iOS window check reuses core's logic; all other Phase-5 checks live here so core stays
//! free of any dependency on this crate.

use std::path::{Path, PathBuf};
use std::time::Duration;

use trolldeploy_core::doctor::{check_ios_version, CheckRecord, CheckStatus};
use trolldeploy_core::transport::installation_proxy::AppSource;
use trolldeploy_core::transport::lockdown::DeviceValues;

use crate::activation::read_setup_gate;
use crate::albert::AlbertClient;
use crate::backend::{DeviceSession, McInstallLike};
use crate::error::ProvisionError;
use crate::mcinstall_wire as wire;
use crate::types::{SetupGate, ACTIVATION_STATE_ACTIVATED};

const INTERNET_TIMEOUT: Duration = Duration::from_secs(3);
/// Neutral endpoint for the real preflight (no Apple/albert traffic).
pub const DEFAULT_INTERNET_URL: &str = "https://www.apple.com/library/test/success.html";

const MDM_IDENTIFIERS: &[&str] = &["com.apple.mdm", "com.apple.configuration-profile-mdm"];
const MDM_PREFIX: &str = "com.apple.mdm.";

fn rec(name: &str, status: CheckStatus, hint: Option<String>) -> CheckRecord {
    CheckRecord {
        name: name.to_owned(),
        status,
        hint,
    }
}

fn pass(name: &str, hint: Option<String>) -> CheckRecord {
    rec(name, CheckStatus::Pass, hint)
}

fn fail(name: &str, hint: String) -> CheckRecord {
    rec(name, CheckStatus::Fail, Some(hint))
}

/// Setup-Buddy gate: only a fresh (or provably resumable) device may be supervised.
pub async fn check_setup_buddy_gate(session: &mut DeviceSession<'_>) -> CheckRecord {
    gate_with_raw(session).await.0
}

/// The gate record plus, on failure, the raw `ActivationState` (or "unknown") for the typed error.
async fn gate_with_raw(session: &mut DeviceSession<'_>) -> (CheckRecord, Option<String>) {
    const NAME: &str = "setup-buddy gate";
    match read_setup_gate(session).await {
        Ok(SetupGate::FreshUnactivated) => {
            (pass(NAME, Some("fresh, unactivated device".into())), None)
        }
        Ok(SetupGate::Resumable(s)) => (
            pass(
                NAME,
                Some(format!(
                    "unsupervised and still in Setup Assistant (state: {s}); resuming"
                )),
            ),
            None,
        ),
        Ok(SetupGate::AlreadyActivated(s)) => (
            fail(NAME, ProvisionError::NotAtSetupBuddy(s.clone()).to_string()),
            Some(s),
        ),
        Ok(SetupGate::Unknown) => (
            fail(
                NAME,
                "could not read ActivationState; refusing to proceed (fail closed)".into(),
            ),
            Some("unknown".into()),
        ),
        Err(e) => (
            fail(NAME, format!("could not read device state: {e}")),
            Some("unknown".into()),
        ),
    }
}

pub async fn check_albert_reachability(albert: &AlbertClient) -> CheckRecord {
    const NAME: &str = "albert reachable";
    match albert.ping().await {
        Ok(()) => pass(NAME, None),
        Err(e) => fail(NAME, e.to_string()),
    }
}

fn is_mdm_identifier(id: &str) -> bool {
    MDM_IDENTIFIERS.contains(&id) || id.starts_with(MDM_PREFIX)
}

/// Skips (does not fail) when MCInstall cannot be opened yet: the device simply has not been
/// opened for supervision, which says nothing about MDM enrollment.
pub async fn check_no_existing_mdm_profile(mc: &mut dyn McInstallLike) -> CheckRecord {
    mdm_with_raw(mc).await.0
}

/// The MDM record plus, on a blocking failure, the offending raw profile identifier.
async fn mdm_with_raw(mc: &mut dyn McInstallLike) -> (CheckRecord, Option<String>) {
    const NAME: &str = "no existing MDM enrollment";
    if wire::open(mc).await.is_err() {
        return (
            rec(
                NAME,
                CheckStatus::Skip,
                Some("MDM check deferred until the supervise session is open".into()),
            ),
            None,
        );
    }
    match wire::list_profiles(mc).await {
        Ok(profiles) => match profiles.iter().find(|p| is_mdm_identifier(&p.identifier)) {
            Some(p) => (
                fail(
                    NAME,
                    ProvisionError::ExistingMDMEnrollment(p.identifier.clone()).to_string(),
                ),
                Some(p.identifier.clone()),
            ),
            None => (pass(NAME, None), None),
        },
        Err(e) => (
            fail(NAME, format!("could not list profiles: {e}")),
            Some("unknown".into()),
        ),
    }
}

/// Default host directory holding usbmuxd/lockdown pair records.
#[must_use]
pub fn default_pair_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/var/db/lockdown")
    } else if cfg!(windows) {
        std::env::var_os("ProgramData")
            .map_or_else(|| PathBuf::from("C:\\ProgramData"), PathBuf::from)
            .join("Apple")
            .join("Lockdown")
    } else {
        PathBuf::from("/var/lib/lockdown")
    }
}

/// Pair records are stored as `<dir>/<UDID>.plist`.
pub fn check_pair_record_present(udid: &str, pair_dir: &Path) -> CheckRecord {
    const NAME: &str = "pair record";
    let valid = !udid.is_empty() && !udid.contains(['/', '\\']) && !udid.contains("..");
    if valid && pair_dir.join(format!("{udid}.plist")).is_file() {
        pass(NAME, None)
    } else {
        fail(
            NAME,
            ProvisionError::MissingPairRecord(udid.to_owned()).to_string(),
        )
    }
}

pub async fn check_internet_reachable(url: &str) -> CheckRecord {
    const NAME: &str = "internet reachable";
    let client = match reqwest::Client::builder().timeout(INTERNET_TIMEOUT).build() {
        Ok(c) => c,
        Err(e) => return fail(NAME, format!("http client: {e}")),
    };
    match client.head(url).send().await {
        Ok(_) => pass(NAME, None),
        Err(e) => fail(NAME, format!("cannot reach {url}: {e}")),
    }
}

/// Always `Pass`: the disclosure rides in the hint. Consent itself is enforced by the
/// orchestration / CLI / GUI layer, not by a doctor status.
#[must_use]
pub fn supervised_banner_notice(org: &str) -> CheckRecord {
    pass(
        "supervision banner",
        Some(format!(
            "this device will show a permanent \"Supervised by {org}\" banner in Settings; removable only by a factory erase"
        )),
    )
}

#[derive(Debug)]
pub struct PreflightReport {
    pub records: Vec<CheckRecord>,
    pub first_blocking: Option<ProvisionError>,
}

async fn read_string(
    session: &mut DeviceSession<'_>,
    key: &str,
) -> Result<Option<String>, ProvisionError> {
    Ok(session
        .lockdown
        .get_value(None, key)
        .await?
        .and_then(plist::Value::into_string))
}

async fn read_device_values(
    session: &mut DeviceSession<'_>,
) -> Result<DeviceValues, ProvisionError> {
    let product_version = read_string(session, "ProductVersion")
        .await?
        .unwrap_or_default();
    let build_version = read_string(session, "BuildVersion")
        .await?
        .unwrap_or_default();
    let device_class = read_string(session, "DeviceClass")
        .await?
        .unwrap_or_else(|| "iPhone".to_owned());
    Ok(DeviceValues {
        device_class,
        product_version,
        build_version,
    })
}

/// A record paired with the typed error to raise if it is the first failure.
type Step = (CheckRecord, Option<ProvisionError>);

fn step(r: CheckRecord, err: impl FnOnce(&CheckRecord) -> ProvisionError) -> Step {
    let e = (r.status == CheckStatus::Fail).then(|| err(&r));
    (r, e)
}

/// Also reports whether the lockdown read succeeded (proof the device answers a paired session).
async fn ios_step(session: &mut DeviceSession<'_>) -> (Step, bool) {
    match read_device_values(session).await {
        Ok(v) => (
            step(check_ios_version(&v), |_| {
                ProvisionError::UnsupportedIOSVersion(v.product_version.clone())
            }),
            !v.product_version.is_empty(),
        ),
        Err(e) => (
            step(
                fail(
                    "iOS version window",
                    format!("could not read iOS version: {e}"),
                ),
                |_| ProvisionError::UnsupportedIOSVersion("unknown".into()),
            ),
            false,
        ),
    }
}

/// Run every pre-flight check in order and report all of them. `first_blocking` is the typed
/// error for the first `Fail`; the caller aborts when it is `Some`.
///
/// Internet reachability has no dedicated error variant; its failure is reported as
/// `AlbertUnreachable` because activation is the step that needs the network.
pub async fn preflight(
    session: &mut DeviceSession<'_>,
    albert: &AlbertClient,
    pair_dir: &Path,
    internet_url: &str,
    org: &str,
) -> PreflightReport {
    let udid = session.udid.to_owned();
    let mut steps: Vec<Step> = Vec::with_capacity(7);

    let (ios, session_ok) = ios_step(session).await;
    steps.push(ios);
    let (gate, raw_state) = gate_with_raw(session).await;
    steps.push(step(gate, |_| {
        ProvisionError::NotAtSetupBuddy(raw_state.clone().unwrap_or_default())
    }));
    let mut pair = check_pair_record_present(&udid, pair_dir);
    if pair.status == CheckStatus::Fail && session_ok {
        // The device answered a paired lockdown read, so pairing demonstrably works.
        pair = rec(
            &pair.name,
            CheckStatus::Skip,
            Some("pair record not found at the default path, but the device responded to a paired session".into()),
        );
    }
    steps.push(step(pair, |_| {
        ProvisionError::MissingPairRecord(udid.clone())
    }));
    steps.push(step(check_internet_reachable(internet_url).await, |r| {
        ProvisionError::AlbertUnreachable(r.hint.clone().unwrap_or_default())
    }));
    steps.push(step(check_albert_reachability(albert).await, |r| {
        ProvisionError::AlbertUnreachable(r.hint.clone().unwrap_or_default())
    }));
    let (mdm, mdm_id) = mdm_with_raw(&mut *session.mcinstall).await;
    steps.push(step(mdm, |_| {
        ProvisionError::ExistingMDMEnrollment(mdm_id.clone().unwrap_or_default())
    }));
    steps.push((supervised_banner_notice(org), None));

    let mut records = Vec::with_capacity(steps.len());
    let mut first_blocking = None;
    for (r, e) in steps {
        if first_blocking.is_none() {
            first_blocking = e;
        }
        records.push(r);
    }
    PreflightReport {
        records,
        first_blocking,
    }
}

async fn helper_installed(udid: &str, app: AppSource) -> CheckRecord {
    use trolldeploy_core::helper::probe::{classify, ProbeVerdict};
    use trolldeploy_core::transport::installation_proxy::{list_system_apps, resolve_target};
    use trolldeploy_core::transport::usbmux;
    const NAME: &str = "helper installed";
    let handle = match usbmux::connect(udid).await {
        Ok(h) => h,
        Err(e) => return fail(NAME, format!("cannot reach device to verify: {e}")),
    };
    let apps = match list_system_apps(&handle).await {
        Ok(apps) => apps,
        Err(e) => return fail(NAME, format!("cannot list apps: {e}")),
    };
    // Container-scoped, and anchored to the SAME slot the install targeted: when
    // the operator pinned `--app`, verify that pinned slot, not the default
    // fallback (otherwise a pinned provision would check the wrong container).
    let target = match resolve_target(&apps, app) {
        Ok(t) => t,
        Err(e) => return fail(NAME, format!("cannot resolve the install target: {e}")),
    };
    match classify(&apps, &target.container_uuid) {
        ProbeVerdict::AlreadyInstalled => pass(NAME, None),
        ProbeVerdict::NotInstalled => fail(
            NAME,
            "helper not found: the target app is still the stock app".into(),
        ),
        ProbeVerdict::Ambiguous => fail(NAME, "cannot tell whether the helper is installed".into()),
    }
}

/// Post-flight verification. No auto-lock check: that setting is not readable.
///
/// `app` selects the install-vector slot the helper check resolves, so a
/// pinned-`--app` provision verifies the slot it actually targeted.
pub async fn postflight(
    session: &mut DeviceSession<'_>,
    wifi_id: Option<&str>,
    deferral_id: Option<&str>,
    udid: &str,
    app: AppSource,
) -> Vec<CheckRecord> {
    let mut out = Vec::new();

    out.push(match read_string(session, "ActivationState").await {
        Ok(Some(s)) if s == ACTIVATION_STATE_ACTIVATED => pass("activated", None),
        Ok(other) => fail("activated", format!("ActivationState: {other:?}")),
        Err(e) => fail("activated", e.to_string()),
    });

    let opened = wire::open(&mut *session.mcinstall).await;
    out.push(match &opened {
        Err(e) => fail("supervised", e.to_string()),
        Ok(()) => match wire::is_supervised(&mut *session.mcinstall).await {
            Ok(true) => pass("supervised", None),
            Ok(false) => fail("supervised", "device reports IsSupervised = false".into()),
            Err(e) => fail("supervised", e.to_string()),
        },
    });

    for (name, id) in [
        ("wi-fi profile", wifi_id),
        ("update-deferral profile", deferral_id),
    ] {
        let Some(id) = id else { continue };
        out.push(if opened.is_err() {
            fail(name, "MCInstall unavailable; cannot verify".into())
        } else {
            match wire::is_profile_installed(&mut *session.mcinstall, id).await {
                Ok(true) => pass(name, Some(id.to_owned())),
                Ok(false) => fail(name, format!("profile {id} not installed")),
                Err(e) => fail(name, e.to_string()),
            }
        });
    }

    out.push(helper_installed(udid, app).await);
    out
}

/// Run [`preflight`] against a real attached device (default albert endpoints and pair dir).
/// Returns `Err` only when the device cannot be reached at all.
pub async fn live_preflight(udid: &str, org: &str) -> Result<PreflightReport, ProvisionError> {
    use idevice::usbmuxd::UsbmuxdAddr;

    use crate::backend::RealBackend;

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
    let provider = dev.to_provider(addr, "trolldeploy-doctor");
    let mut backend = RealBackend::new(&provider);
    let mut session = backend.session(udid);
    let albert = AlbertClient::defaults();
    Ok(preflight(
        &mut session,
        &albert,
        &default_pair_dir(),
        DEFAULT_INTERNET_URL,
        org,
    )
    .await)
}
