//! The two-stage provisioning flow.
//!
//! A real-device spike proved the TrollStore **helper** install only works once
//! the device is at the Home screen — its install vector (a removable system
//! app) does not exist while the device is still in Setup Assistant. So
//! provisioning is split in two:
//!
//! - [`provision_stage_a`] — at Setup Buddy: consent, preflight gate, activate,
//!   supervise, escalate, push Wi-Fi/deferral profiles, set language/time, then
//!   **actively reboot** so the abbreviated Setup Assistant runs. It returns a
//!   *partial* report (`helper_installed = false`); the helper is not touched.
//! - [`provision_stage_b`] — after the operator taps Next once at the Wi-Fi pane
//!   and the device reaches Home (`provision --resume`): a bounded readiness
//!   wait, the helper install, then postflight with a *real* `helper_installed`.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde::Serialize;
use trolldeploy_core::doctor::CheckRecord;
use trolldeploy_core::install::pipeline::{install_one, InstallEvent, InstallOptions};
use trolldeploy_core::transport::installation_proxy::{wait_for_candidate, AppSource};
use trolldeploy_core::transport::{diagnostics, usbmux};

use crate::activation::activate;
use crate::albert::{AlbertClient, AlbertEndpoints};
use crate::backend::DeviceSession;
use crate::cloudconfig::build_cloud_configuration;
use crate::doctor::{default_pair_dir, postflight, preflight, DEFAULT_INTERNET_URL};
use crate::error::ProvisionError;
use crate::mcinstall_wire as wire;
use crate::mobileconfig::Profile;
use crate::oplog::{run_op, secs, ACTIVATION_INFO_TIMEOUT_SECS, DEFAULT_OP_TIMEOUT_SECS};
use crate::restrictions::build_update_deferral_profile;
use crate::skipkeys::SKIP_SETUP_IOS15_17;
use crate::types::{ProvisionOrder, SavedWifiNetwork, SupervisionIdentity};
use crate::wifi::build_wifi_profile;

const LOCALE_DOMAIN: &str = "com.apple.international";
const DEFAULT_LOCALE: &str = "en_US";
const DEFAULT_LANGUAGE: &str = "en";
const FALLBACK_TIMEZONE: &str = "UTC";

#[derive(Debug, Clone)]
pub struct ProvisionConfig {
    pub udid: String,
    pub order: ProvisionOrder,
    pub wifi: Option<SavedWifiNetwork>,
    pub defer_updates_days: Option<u32>,
    pub try_autolock_never: bool,
    pub signed_escalate: bool,
    pub organization: String,
    pub albert: AlbertEndpoints,
    pub consent: bool,
    pub approval_timeout_secs: u64,
    /// Ceiling for each individual device/orchestration step (a stall errors instead of hanging).
    pub op_timeout_secs: u64,
    pub install_options: InstallOptions,
}

impl Default for ProvisionConfig {
    fn default() -> Self {
        Self {
            udid: String::new(),
            order: ProvisionOrder::ActivateThenSupervise,
            wifi: None,
            defer_updates_days: Some(90),
            try_autolock_never: false,
            signed_escalate: false,
            organization: "TrollDeploy".to_owned(),
            albert: AlbertEndpoints::defaults(),
            consent: false,
            approval_timeout_secs: 120,
            op_timeout_secs: DEFAULT_OP_TIMEOUT_SECS,
            install_options: InstallOptions {
                app: AppSource::DefaultWithFallback,
                reboot: true,
                reinstall: false,
                helper: None,
                helper_unverified: false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvisionStage {
    Preflight,
    Activating,
    Supervising,
    PushingProfiles,
    /// Stage A's terminal step: the active reboot into the abbreviated Setup
    /// Assistant. The helper install (Stage B) runs only once the device is at
    /// Home.
    Rebooting,
    InstallingHelper,
    Postflight,
    Done,
}

/// Readiness-wait ceiling for Stage B, in [`wait_for_candidate`] attempts.
///
/// With that function's ~1s backoff this is roughly a 75-second budget for the
/// install-vector app to appear after the operator taps past the Wi-Fi pane —
/// enough slack for a slightly-early `--resume`, short enough that a device
/// still stuck in Setup Assistant fails with a clear re-run message.
const STAGE_B_READY_CEILING: u32 = 75;

/// Serializable mirror of core's `CheckRecord` (status as its lowercase label).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckRecordSerde {
    pub name: String,
    pub status: String,
    pub hint: Option<String>,
}

impl From<&CheckRecord> for CheckRecordSerde {
    fn from(r: &CheckRecord) -> Self {
        Self {
            name: r.name.clone(),
            status: r.status.label().to_owned(),
            hint: r.hint.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProvisionReport {
    pub activated: bool,
    pub supervised: bool,
    pub wifi_installed: bool,
    pub deferral_installed: bool,
    pub helper_installed: bool,
    /// Never set from code: the operator records the spike observation (I7).
    pub autolock_never_honored: Option<bool>,
    /// Never set from code: the operator records the spike observation (I7).
    pub tap_count_observed: Option<u32>,
    pub records: Vec<CheckRecordSerde>,
}

/// Seam over the standalone Phase-1 helper install (it opens its own usbmux connection).
#[async_trait]
pub trait HelperInstaller: Send + Sync {
    async fn install(
        &self,
        udid: &str,
        opts: &InstallOptions,
        on_event: &(dyn Fn(InstallEvent) + Send + Sync),
    ) -> Result<(), ProvisionError>;
}

/// Production installer: `install::pipeline::install_one`.
pub struct PipelineHelperInstaller;

#[async_trait]
impl HelperInstaller for PipelineHelperInstaller {
    async fn install(
        &self,
        udid: &str,
        opts: &InstallOptions,
        on_event: &(dyn Fn(InstallEvent) + Send + Sync),
    ) -> Result<(), ProvisionError> {
        install_one(udid, opts, on_event)
            .await
            .map(|_| ())
            .map_err(|e| ProvisionError::Idevice(format!("helper install failed: {e}")))
    }
}

/// Seam over Stage A's active reboot. Opens its own short-lived usbmux
/// connection (the device session does not model a reboot), mirroring how
/// `install_one` opens its own connection to reboot.
#[async_trait]
pub trait DeviceRebooter: Send + Sync {
    async fn reboot(&self, udid: &str) -> Result<(), ProvisionError>;
}

/// Production rebooter: `diagnostics_relay` `Restart`.
pub struct DiagnosticsRebooter;

#[async_trait]
impl DeviceRebooter for DiagnosticsRebooter {
    async fn reboot(&self, udid: &str) -> Result<(), ProvisionError> {
        let handle = usbmux::connect(udid)
            .await
            .map_err(|e| ProvisionError::Idevice(format!("cannot reach device to reboot: {e}")))?;
        diagnostics::restart(&handle)
            .await
            .map_err(|e| ProvisionError::Idevice(format!("reboot request failed: {e}")))
    }
}

/// Seam over Stage B's bounded readiness wait. Opens its own usbmux connection
/// and blocks until the install-vector app resolves (device reached Home), or
/// errors with a clear "not at Home yet" message once the ceiling is exhausted.
#[async_trait]
pub trait HomeReadiness: Send + Sync {
    async fn wait_until_home(&self, udid: &str, app: &AppSource) -> Result<(), ProvisionError>;
}

/// Production readiness wait: core's [`wait_for_candidate`] against a fresh
/// connection, honoring the operator's pinned `--app` (so an early `--resume`
/// waits on the slot it will actually overwrite).
pub struct WaitForCandidateReadiness;

#[async_trait]
impl HomeReadiness for WaitForCandidateReadiness {
    async fn wait_until_home(&self, udid: &str, app: &AppSource) -> Result<(), ProvisionError> {
        let handle = usbmux::connect(udid)
            .await
            .map_err(|e| ProvisionError::DeviceNotAtHome(format!("cannot reach device: {e}")))?;
        let want = match app {
            AppSource::Explicit(name) => Some(name.clone()),
            AppSource::DefaultWithFallback => None,
        };
        wait_for_candidate(&handle, want, STAGE_B_READY_CEILING)
            .await
            .map(|_| ())
            .map_err(|e| ProvisionError::DeviceNotAtHome(e.to_string()))
    }
}

/// Host-side inputs of the orchestration that tests need to override.
///
/// The three seams cover every device operation that runs on its own usbmux
/// connection rather than the threaded `DeviceSession`: the Stage A reboot, the
/// Stage B readiness wait, and the Stage B helper install.
pub struct ProvisionEnv {
    pub pair_dir: PathBuf,
    pub internet_url: String,
    pub helper: Box<dyn HelperInstaller>,
    pub rebooter: Box<dyn DeviceRebooter>,
    pub readiness: Box<dyn HomeReadiness>,
}

impl ProvisionEnv {
    #[must_use]
    pub fn production() -> Self {
        Self {
            pair_dir: default_pair_dir(),
            internet_url: DEFAULT_INTERNET_URL.to_owned(),
            helper: Box::new(PipelineHelperInstaller),
            rebooter: Box::new(DiagnosticsRebooter),
            readiness: Box::new(WaitForCandidateReadiness),
        }
    }
}

/// Deterministic profile identifiers for `config`, recomputed from the same
/// inputs `push_profiles` used in Stage A (the builders derive the identifier
/// from the SSID / fixed seeds, so Stage B needs no handoff state — §4.3).
fn profile_ids(config: &ProvisionConfig) -> (Option<String>, Option<String>) {
    let wifi_id = config.wifi.as_ref().map(|net| {
        build_wifi_profile(net, &config.organization)
            .identifier()
            .to_owned()
    });
    let deferral_id = config.defer_updates_days.map(|days| {
        build_update_deferral_profile(days, &config.organization)
            .identifier()
            .to_owned()
    });
    (wifi_id, deferral_id)
}

/// **Stage A** — run at Setup Buddy; ends by actively rebooting the device.
///
/// Steps 1-7 (consent → preflight/gate → activate + supervise → escalate → push
/// Wi-Fi/deferral → language/time) exactly as before, then reboots via
/// `env.rebooter` so the abbreviated Setup Assistant runs. The helper is **not**
/// installed here (its install vector doesn't exist until the device is at
/// Home). Returns a *partial* [`ProvisionReport`]: `activated`/`supervised` and
/// the profile flags reflect the steps that just ran; `helper_installed` is
/// `false`. The authoritative, device-verified report is produced by
/// [`provision_stage_b`].
pub async fn provision_stage_a<F: FnMut(ProvisionStage) + Send>(
    session: &mut DeviceSession<'_>,
    identity: &SupervisionIdentity,
    config: ProvisionConfig,
    env: ProvisionEnv,
    mut progress: F,
) -> Result<ProvisionReport, ProvisionError> {
    // 1. Consent and feature gating happen before any device I/O or progress.
    if !config.consent {
        return Err(ProvisionError::ConsentRequired);
    }
    if config.signed_escalate && !cfg!(feature = "signed-escalate") {
        // Fail fast rather than after the device has already been half-provisioned (I6).
        return Err(ProvisionError::SignedEscalateUnavailable);
    }

    let albert = AlbertClient::with_endpoints(config.albert.clone());
    progress(ProvisionStage::Preflight);
    let pre = run_op(
        "provision.preflight",
        secs(config.op_timeout_secs.max(60)),
        async {
            Ok(preflight(
                session,
                &albert,
                &env.pair_dir,
                &env.internet_url,
                &config.organization,
            )
            .await)
        },
    )
    .await?;
    if let Some(e) = pre.first_blocking {
        return Err(e);
    }

    // 2. Activate / supervise in the configured order.
    match config.order {
        ProvisionOrder::ActivateThenSupervise => {
            progress(ProvisionStage::Activating);
            run_op(
                "provision.activate",
                secs(
                    config
                        .op_timeout_secs
                        .max(ACTIVATION_INFO_TIMEOUT_SECS + 60),
                ),
                activate(session, &albert),
            )
            .await?;
            progress(ProvisionStage::Supervising);
            supervise_block(session, identity, &config).await?;
        }
        ProvisionOrder::SuperviseThenActivate => {
            progress(ProvisionStage::Supervising);
            supervise_block(session, identity, &config).await?;
            progress(ProvisionStage::Activating);
            run_op(
                "provision.activate",
                secs(
                    config
                        .op_timeout_secs
                        .max(ACTIVATION_INFO_TIMEOUT_SECS + 60),
                ),
                activate(session, &albert),
            )
            .await?;
        }
    }

    // 3. Escalate.
    escalate(session, identity, &config).await?;
    tracing::info!("provision: escalate done");

    // 4. Profiles.
    progress(ProvisionStage::PushingProfiles);
    let pushed = push_profiles(session, &config).await?;

    // 5. Language / time.
    set_lang_time(session).await?;

    // 6. AFC SkipSetup marker: skipped. AFC is optional (research 2.5.7) and the device seam
    //    has no AFC method; the SkipSetup keys in CloudConfiguration already cover it.
    tracing::info!("provision.afc_skipsetup: skipped (optional; no AFC seam)");

    // 7. Reboot: the device must reach Home before the helper install (Stage B)
    //    can resolve an install vector. Open a short-lived connection just for
    //    the reboot, mirroring how `install_one` reboots.
    progress(ProvisionStage::Rebooting);
    run_op(
        "provision.reboot",
        secs(config.op_timeout_secs.max(60)),
        env.rebooter.reboot(&config.udid),
    )
    .await?;

    // Partial report: the steps above succeeded, but the helper is intentionally
    // untouched until `provision --resume` (Stage B). No postflight here — the
    // reboot has already torn down the session, and verification belongs to
    // Stage B once the device is back at Home.
    Ok(ProvisionReport {
        activated: true,
        supervised: true,
        wifi_installed: pushed.wifi_id.is_some(),
        deferral_installed: pushed.deferral_id.is_some(),
        helper_installed: false,
        autolock_never_honored: None,
        tap_count_observed: None,
        records: pre.records.iter().map(CheckRecordSerde::from).collect(),
    })
}

/// **Stage B** — run once the device is at Home (`provision --resume`).
///
/// Requires a device Stage A already supervised (fails fast with
/// [`ProvisionError::ResumeNotSupervised`] otherwise, so the banner consent is
/// not re-prompted for nothing), waits (bounded) for the install vector to
/// appear, installs the helper, then runs postflight and builds the final
/// report with a **real** `helper_installed` taken from the postflight record.
///
/// `session` is a *fresh* session for this invocation: the CLI's `--resume`
/// path builds a brand-new backend (the Stage A session cannot survive the
/// reboot — `backend.rs` has no reconnect), so this is the "own backend"
/// §4.4 calls for, while staying testable with the mock rig.
pub async fn provision_stage_b<F: FnMut(ProvisionStage) + Send>(
    session: &mut DeviceSession<'_>,
    config: ProvisionConfig,
    env: ProvisionEnv,
    mut progress: F,
) -> Result<ProvisionReport, ProvisionError> {
    // Precondition: --resume is only valid on a device Stage A already
    // supervised. Check before any heavy work so an accidental --resume on a
    // fresh device fails fast instead of installing onto an unsupervised device.
    let t = secs(config.op_timeout_secs);
    run_op("resume.open", t, wire::open(&mut *session.mcinstall)).await?;
    let supervised = run_op(
        "resume.is_supervised",
        t,
        wire::is_supervised(&mut *session.mcinstall),
    )
    .await?;
    if !supervised {
        return Err(ProvisionError::ResumeNotSupervised);
    }

    // Bounded readiness wait: the device must be at Home (install vector
    // resolvable). A slightly-early --resume waits it out; a device still in
    // Setup Assistant exhausts the ceiling and returns DeviceNotAtHome.
    run_op(
        "provision.wait_home",
        None,
        env.readiness
            .wait_until_home(&config.udid, &config.install_options.app),
    )
    .await?;

    // Helper install (own usbmux connection). Post-P3 `install_one` does its own
    // post-reboot reconnect + verify and returns a hard error if the helper did
    // not land; that error propagates straight out of here.
    progress(ProvisionStage::InstallingHelper);
    run_op("provision.install_helper", None, async {
        env.helper
            .install(&config.udid, &config.install_options, &|ev| {
                tracing::info!(?ev, "helper install event");
            })
            .await
    })
    .await?;

    // Postflight: disagreement is reported, never fatal. Deterministic profile
    // ids are recomputed from config (§4.3); the helper check verifies the slot
    // the operator actually targeted (pinned --app honored).
    progress(ProvisionStage::Postflight);
    let (wifi_id, deferral_id) = profile_ids(&config);
    let post = run_op(
        "provision.postflight",
        secs(config.op_timeout_secs.max(60)),
        async {
            Ok(postflight(
                session,
                wifi_id.as_deref(),
                deferral_id.as_deref(),
                &config.udid,
                config.install_options.app.clone(),
            )
            .await)
        },
    )
    .await?;
    let passed = |name: &str| {
        post.iter()
            .find(|r| r.name == name)
            .is_some_and(|r| r.status == trolldeploy_core::doctor::CheckStatus::Pass)
    };
    let report = ProvisionReport {
        activated: passed("activated"),
        supervised: passed("supervised"),
        wifi_installed: wifi_id.is_some() && passed("wi-fi profile"),
        deferral_installed: deferral_id.is_some() && passed("update-deferral profile"),
        // Real, device-derived: the postflight helper record (container-scoped,
        // honoring the pinned app) replaces the old hard-coded `true`. The P3
        // verify inside `install_one` above is the first confirmation; this is a
        // second, independent one.
        helper_installed: passed("helper installed"),
        autolock_never_honored: None,
        tap_count_observed: None,
        records: post.iter().map(CheckRecordSerde::from).collect(),
    };
    progress(ProvisionStage::Done);
    Ok(report)
}

/// Open MCInstall and write the supervising CloudConfiguration (Addendum C order).
async fn supervise_block(
    session: &mut DeviceSession<'_>,
    identity: &SupervisionIdentity,
    config: &ProvisionConfig,
) -> Result<(), ProvisionError> {
    let mc = &mut *session.mcinstall;
    let t = secs(config.op_timeout_secs);
    run_op("supervise.open", t, wire::open(mc)).await?;
    run_op("supervise.flush", t, wire::flush(mc)).await?;
    run_op(
        "supervise.get_cloud_configuration#1",
        t,
        wire::get_cloud_configuration(mc),
    )
    .await?;
    run_op("supervise.hello_host#1", t, wire::hello_host(mc)).await?;
    let cfg = build_cloud_configuration(
        SKIP_SETUP_IOS15_17,
        Some(identity.cert_for_cloud_config()),
        &config.organization,
    );
    run_op(
        "supervise.set_cloud_configuration",
        t,
        wire::set_cloud_configuration(mc, cfg),
    )
    .await?;
    run_op("supervise.hello_host#2", t, wire::hello_host(mc)).await?;
    run_op(
        "supervise.get_cloud_configuration#2",
        t,
        wire::get_cloud_configuration(mc),
    )
    .await?;
    run_op("supervise.hello_host#3", t, wire::hello_host(mc)).await
}

async fn escalate(
    session: &mut DeviceSession<'_>,
    identity: &SupervisionIdentity,
    config: &ProvisionConfig,
) -> Result<(), ProvisionError> {
    let mc = &mut *session.mcinstall;
    let t = secs(config.op_timeout_secs);
    if config.signed_escalate {
        #[cfg(feature = "signed-escalate")]
        {
            let challenge = run_op(
                "escalate.escalate_with_cert",
                t,
                mc.escalate_with_cert(&identity.cert_der),
            )
            .await?;
            let signed = crate::cms_escalate::sign_challenge(
                &challenge,
                &identity.cert_der,
                &identity.key_pkcs8_der,
            )?;
            tracing::info!("escalate: challenge signed");
            run_op(
                "escalate.escalate_response",
                t,
                mc.escalate_response(&signed),
            )
            .await?;
            return run_op(
                "escalate.proceed_with_keybag_migration",
                t,
                mc.proceed_with_keybag_migration(),
            )
            .await;
        }
        #[cfg(not(feature = "signed-escalate"))]
        {
            let _ = identity;
            return Err(ProvisionError::SignedEscalateUnavailable);
        }
    }
    run_op(
        "escalate.escalate_unsupervised",
        t,
        wire::escalate_unsupervised(mc),
    )
    .await?;
    run_op("escalate.hello_host", t, wire::hello_host(mc)).await
}

struct Pushed {
    wifi_id: Option<String>,
    deferral_id: Option<String>,
}

async fn push_profiles(
    session: &mut DeviceSession<'_>,
    config: &ProvisionConfig,
) -> Result<Pushed, ProvisionError> {
    let mc = &mut *session.mcinstall;
    let org = &config.organization;
    let secs = config.approval_timeout_secs;
    let silent = config.signed_escalate;

    let mut wifi_id = None;
    if let Some(net) = &config.wifi {
        wifi_id = Some(
            push_one(
                mc,
                &build_wifi_profile(net, org),
                silent,
                secs,
                config.op_timeout_secs,
            )
            .await?,
        );
    }
    let mut deferral_id = None;
    if let Some(days) = config.defer_updates_days {
        deferral_id = Some(
            push_one(
                mc,
                &build_update_deferral_profile(days, org),
                silent,
                secs,
                config.op_timeout_secs,
            )
            .await?,
        );
    }
    // go-ios's `usbrestrictedmode` initialProfile is intentionally not pushed (N4).
    if config.try_autolock_never {
        #[cfg(feature = "experimental-autolock")]
        {
            let p = crate::restrictions::build_passcode_autolock_profile(15, org);
            push_one(mc, &p, silent, secs, config.op_timeout_secs).await?;
        }
        #[cfg(not(feature = "experimental-autolock"))]
        tracing::debug!("try_autolock_never ignored: experimental-autolock feature is off");
    }
    Ok(Pushed {
        wifi_id,
        deferral_id,
    })
}

/// Install one profile under the approval timeout, then `HelloHost` (Addendum C order).
async fn push_one(
    mc: &mut dyn crate::backend::McInstallLike,
    profile: &Profile,
    silent: bool,
    timeout_secs: u64,
    op_timeout_secs: u64,
) -> Result<String, ProvisionError> {
    let bytes = profile.to_plist_bytes()?;
    let step = format!("profiles.add_profile({})", profile.identifier());
    let install = async {
        #[cfg(feature = "signed-escalate")]
        if silent {
            return wire::install_profile_silent(&mut *mc, &bytes).await;
        }
        let _ = silent;
        wire::install_profile(&mut *mc, &bytes).await
    };
    tracing::info!(step = %step, "enter (awaiting on-device approval, up to {timeout_secs}s)");
    tokio::time::timeout(Duration::from_secs(timeout_secs), install)
        .await
        .map_err(|_| {
            tracing::error!(step = %step, "TIMED OUT awaiting approval");
            ProvisionError::ProfileApprovalTimeout(timeout_secs)
        })??;
    tracing::info!(step = %step, "exit ok");
    run_op(
        "profiles.hello_host",
        secs(op_timeout_secs),
        wire::hello_host(mc),
    )
    .await?;
    Ok(profile.identifier().to_owned())
}

async fn set_lang_time(session: &mut DeviceSession<'_>) -> Result<(), ProvisionError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let ld = &mut *session.lockdown;
    ld.set_value_for_domain("Locale", LOCALE_DOMAIN, DEFAULT_LOCALE.into())
        .await?;
    ld.set_value_for_domain("Language", LOCALE_DOMAIN, DEFAULT_LANGUAGE.into())
        .await?;
    ld.set_value_for_domain("TimeIntervalSince1970", "", plist::Value::Real(now))
        .await?;
    ld.set_value_for_domain("TimeZone", "", host_timezone().into())
        .await
}

/// Best-effort host IANA timezone: `$TZ`, else the `/etc/localtime` symlink target, else UTC.
fn host_timezone() -> String {
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim_start_matches(':').to_owned();
        if !tz.is_empty() {
            return tz;
        }
    }
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| {
            let p = p.to_string_lossy().into_owned();
            p.split_once("zoneinfo/").map(|(_, tz)| tz.to_owned())
        })
        .filter(|tz| !tz.is_empty())
        .unwrap_or_else(|| FALLBACK_TIMEZONE.to_owned())
}
