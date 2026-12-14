//! `provision()`: the end-to-end orchestration (consent, preflight gate, activate, supervise,
//! escalate, push profiles, set language/time, helper install, postflight).

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde::Serialize;
use trolldeploy_core::doctor::CheckRecord;
use trolldeploy_core::install::pipeline::{install_one, InstallEvent, InstallOptions};
use trolldeploy_core::transport::installation_proxy::AppSource;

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
            signed_escalate: true,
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
    InstallingHelper,
    Postflight,
    Done,
}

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

/// Host-side inputs of the orchestration that tests need to override.
pub struct ProvisionEnv {
    pub pair_dir: PathBuf,
    pub internet_url: String,
    pub helper: Box<dyn HelperInstaller>,
}

impl ProvisionEnv {
    #[must_use]
    pub fn production() -> Self {
        Self {
            pair_dir: default_pair_dir(),
            internet_url: DEFAULT_INTERNET_URL.to_owned(),
            helper: Box::new(PipelineHelperInstaller),
        }
    }
}

pub async fn provision<F: FnMut(ProvisionStage) + Send>(
    session: &mut DeviceSession<'_>,
    identity: &SupervisionIdentity,
    config: ProvisionConfig,
    progress: F,
) -> Result<ProvisionReport, ProvisionError> {
    provision_with_env(
        session,
        identity,
        config,
        ProvisionEnv::production(),
        progress,
    )
    .await
}

pub async fn provision_with_env<F: FnMut(ProvisionStage) + Send>(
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
    let pre = run_op("provision.preflight", secs(config.op_timeout_secs.max(60)), async {
        Ok(preflight(
            session,
            &albert,
            &env.pair_dir,
            &env.internet_url,
            &config.organization,
        )
        .await)
    })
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
                secs(config.op_timeout_secs.max(ACTIVATION_INFO_TIMEOUT_SECS + 60)),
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
                secs(config.op_timeout_secs.max(ACTIVATION_INFO_TIMEOUT_SECS + 60)),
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
    set_lang_time(session, config.op_timeout_secs).await?;

    // 6. AFC SkipSetup marker: skipped. AFC is optional (research 2.5.7) and the device seam
    //    has no AFC method; the SkipSetup keys in CloudConfiguration already cover it.
    tracing::info!("provision.afc_skipsetup: skipped (optional; no AFC seam)");

    // 7. Helper install (own usbmux connection; the session is deliberately not threaded in).
    progress(ProvisionStage::InstallingHelper);
    // The helper install runs a restore + reboot, so it keeps its own (long) pacing, only logged.
    run_op("provision.install_helper", None, async {
        env.helper
            .install(&config.udid, &config.install_options, &|ev| {
                tracing::info!(?ev, "helper install event");
            })
            .await
    })
    .await?;

    // 8. Postflight: disagreement is reported, never fatal.
    progress(ProvisionStage::Postflight);
    let post = run_op("provision.postflight", secs(config.op_timeout_secs.max(60)), async {
        Ok(postflight(
            session,
            pushed.wifi_id.as_deref(),
            pushed.deferral_id.as_deref(),
            &config.udid,
        )
        .await)
    })
    .await?;
    let passed = |name: &str| {
        post.iter()
            .find(|r| r.name == name)
            .is_some_and(|r| r.status == trolldeploy_core::doctor::CheckStatus::Pass)
    };
    let report = ProvisionReport {
        activated: passed("activated"),
        supervised: passed("supervised"),
        wifi_installed: pushed.wifi_id.is_some() && passed("wi-fi profile"),
        deferral_installed: pushed.deferral_id.is_some() && passed("update-deferral profile"),
        helper_installed: true,
        autolock_never_honored: None,
        tap_count_observed: None,
        records: pre
            .records
            .iter()
            .chain(post.iter())
            .map(CheckRecordSerde::from)
            .collect(),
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
    run_op("supervise.get_cloud_configuration#1", t, wire::get_cloud_configuration(mc)).await?;
    run_op("supervise.hello_host#1", t, wire::hello_host(mc)).await?;
    let cfg = build_cloud_configuration(
        SKIP_SETUP_IOS15_17,
        Some(identity.cert_for_cloud_config()),
        &config.organization,
    );
    run_op("supervise.set_cloud_configuration", t, wire::set_cloud_configuration(mc, cfg)).await?;
    run_op("supervise.hello_host#2", t, wire::hello_host(mc)).await?;
    run_op("supervise.get_cloud_configuration#2", t, wire::get_cloud_configuration(mc)).await?;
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
            let challenge =
                run_op("escalate.escalate_with_cert", t, mc.escalate_with_cert(&identity.cert_der))
                    .await?;
            let signed = crate::cms_escalate::sign_challenge(
                &challenge,
                &identity.cert_der,
                &identity.key_pkcs8_der,
            )?;
            tracing::info!("escalate: challenge signed");
            run_op("escalate.escalate_response", t, mc.escalate_response(&signed)).await?;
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
    run_op("escalate.escalate_unsupervised", t, wire::escalate_unsupervised(mc)).await?;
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
        wifi_id = Some(push_one(mc, &build_wifi_profile(net, org), silent, secs, config.op_timeout_secs).await?);
    }
    let mut deferral_id = None;
    if let Some(days) = config.defer_updates_days {
        deferral_id =
            Some(push_one(mc, &build_update_deferral_profile(days, org), silent, secs, config.op_timeout_secs).await?);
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
    run_op("profiles.hello_host", secs(op_timeout_secs), wire::hello_host(mc)).await?;
    Ok(profile.identifier().to_owned())
}

async fn set_lang_time(
    session: &mut DeviceSession<'_>,
    op_timeout_secs: u64,
) -> Result<(), ProvisionError> {
    let t = secs(op_timeout_secs);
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
