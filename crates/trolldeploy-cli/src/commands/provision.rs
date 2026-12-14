// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! `trolldeploy provision`: thin shim over `trolldeploy_provision::supervise::provision`.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use trolldeploy_core::transport::usbmux;
use trolldeploy_provision::albert::AlbertEndpoints;
use trolldeploy_provision::backend::{RealBackend, UsbmuxdAddr};
use trolldeploy_provision::supervise::{
    provision_stage_a, provision_stage_b, ProvisionConfig, ProvisionEnv, ProvisionReport,
    ProvisionStage,
};
use trolldeploy_provision::supervision::SigAlg;
use trolldeploy_provision::types::{
    keychain_account_for_ssid, KeyringStore, ProvisionOrder, SavedWifiNetwork, SecretStore,
    SupervisionIdentity, WifiEncryption,
};
use trolldeploy_provision::ProvisionError;

const EXIT_CONSENT: i32 = 1;
const EXIT_SETUP_BUDDY_HINT: i32 = 2;
const EXIT_NOT_AT_SETUP_BUDDY: i32 = 3;
const EXIT_ACTIVATION_LOCK: i32 = 4;
const EXIT_UNSUPPORTED_IOS: i32 = 5;
const EXIT_EXISTING_MDM: i32 = 6;
const EXIT_APPROVAL_TIMEOUT: i32 = 7;
const EXIT_OTHER: i32 = 10;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum OrderArg {
    ActivateFirst,
    SuperviseFirst,
}

/// Arguments for `trolldeploy provision`.
#[derive(Debug, Args)]
pub struct ProvisionArgs {
    /// Device UDID (defaults to the only attached device).
    pub udid: Option<String>,

    /// Wi-Fi network to pre-join (password from the OS keychain, else --wifi-password-file).
    #[arg(long, value_name = "SSID", conflicts_with = "no_wifi")]
    pub wifi_ssid: Option<String>,

    /// File holding the Wi-Fi password (trailing newline trimmed).
    #[arg(long, value_name = "PATH")]
    pub wifi_password_file: Option<PathBuf>,

    /// Do not push a Wi-Fi profile.
    #[arg(long)]
    pub no_wifi: bool,

    /// Defer iOS software updates for up to N days (0 = push no deferral profile; updates are deferred, not turned off).
    #[arg(long, value_name = "N", default_value_t = 90)]
    pub defer_updates_days: u32,

    /// Step order.
    #[arg(long, value_enum, default_value = "activate-first")]
    pub order: OrderArg,

    /// Opt in to the signed (CMS) Escalate flow (off by default; the baseline unsigned
    /// Escalate is the validated default). Conflicts with --no-signed-escalate.
    #[arg(long, overrides_with = "no_signed_escalate")]
    pub signed_escalate: bool,

    /// Use the baseline (unsigned) Escalate flow. This is the default; accepted for explicitness.
    #[arg(long, overrides_with = "signed_escalate")]
    pub no_signed_escalate: bool,

    /// Spike only: try to set auto-lock to Never.
    #[arg(long, hide = true)]
    pub try_autolock_never: bool,

    /// REQUIRED consent: supervising leaves a permanent "Supervised by <org>" banner, removable only by a factory erase (which also wipes the helper).
    #[arg(long)]
    pub i_understand_supervise_banner: bool,

    /// Resume at Stage B: install the helper on a device Stage A already supervised and that
    /// has since reached the Home screen (one Next tap at the Wi-Fi pane). Skips the banner
    /// consent prompt (supervision already happened) and requires IsSupervised = true.
    #[arg(long)]
    pub resume: bool,

    /// Organization name shown in the supervision banner.
    #[arg(long, value_name = "NAME", default_value = "TrollDeploy")]
    pub organization: String,

    /// Override the albert DRM handshake URL (https, apple.com unless custom host allowed).
    #[arg(long, value_name = "URL")]
    pub albert_drm_url: Option<String>,

    /// Override the albert device-activation URL (https, apple.com unless custom host allowed).
    #[arg(long, value_name = "URL")]
    pub albert_activation_url: Option<String>,

    /// Permit albert URL overrides outside apple.com.
    #[arg(long)]
    pub albert_allow_custom_host: bool,

    /// Spike: write the ProvisionReport as JSON to this path.
    #[arg(long, hide = true, value_name = "PATH")]
    pub spike_report: Option<PathBuf>,

    /// Spike: number of taps the operator observed (recorded in the report).
    #[arg(long, hide = true, value_name = "N")]
    pub observed_taps: Option<u32>,
}

/// `--defer-updates-days 0` means no deferral profile.
fn defer_days(n: u32) -> Option<u32> {
    (n > 0).then_some(n)
}

fn banner_disclosure(org: &str) -> String {
    format!(
        "Provisioning SUPERVISES this device. Settings will show a permanent \"Supervised by {org}\" \
banner that only a factory erase removes (a factory erase also wipes the helper).\nRe-run with --i-understand-supervise-banner to consent."
    )
}

fn exit_code_for(e: &ProvisionError) -> i32 {
    match e {
        ProvisionError::ConsentRequired => EXIT_CONSENT,
        ProvisionError::McInstallUnavailableAtSetupBuddy(_) => EXIT_SETUP_BUDDY_HINT,
        ProvisionError::NotAtSetupBuddy(_) => EXIT_NOT_AT_SETUP_BUDDY,
        ProvisionError::ActivationLockDetected => EXIT_ACTIVATION_LOCK,
        ProvisionError::UnsupportedIOSVersion(_) => EXIT_UNSUPPORTED_IOS,
        ProvisionError::ExistingMDMEnrollment(_) => EXIT_EXISTING_MDM,
        ProvisionError::ProfileApprovalTimeout(_) => EXIT_APPROVAL_TIMEOUT,
        _ => EXIT_OTHER,
    }
}

fn stage_label(s: ProvisionStage) -> &'static str {
    match s {
        ProvisionStage::Preflight => "Preflight checks",
        ProvisionStage::Activating => "Activating",
        ProvisionStage::Supervising => "Supervising",
        ProvisionStage::PushingProfiles => "Pushing profiles",
        ProvisionStage::Rebooting => "Rebooting",
        ProvisionStage::InstallingHelper => "Installing helper",
        ProvisionStage::Postflight => "Postflight checks",
        ProvisionStage::Done => "Done",
    }
}

/// Resolve the Wi-Fi password: OS keychain first, else the password file.
fn resolve_wifi(
    ssid: &str,
    password_file: Option<&Path>,
    store: &dyn SecretStore,
) -> Result<SavedWifiNetwork, String> {
    let from_keychain = store
        .get(&keychain_account_for_ssid(ssid))
        .map_err(|e| format!("keychain lookup failed: {e}"))?;
    let password = match (from_keychain, password_file) {
        (Some(p), _) => p,
        (None, Some(path)) => std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?
            .trim_end_matches(['\n', '\r'])
            .to_owned(),
        (None, None) => {
            return Err(format!(
                "no password source for Wi-Fi network \"{ssid}\": store it in the OS keychain or pass --wifi-password-file"
            ))
        }
    };
    Ok(SavedWifiNetwork {
        ssid: ssid.to_owned(),
        encryption: WifiEncryption::Wpa2,
        password: Some(password),
    })
}

fn confirm_on_tty(org: &str) -> bool {
    eprintln!(
        "{}",
        banner_disclosure(org).lines().next().unwrap_or_default()
    );
    eprint!("Proceed? [y/N] ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn build_config(args: &ProvisionArgs, udid: &str) -> Result<ProvisionConfig, (i32, String)> {
    let other = |m: String| (EXIT_OTHER, m);
    let wifi = match (&args.wifi_ssid, args.no_wifi) {
        (Some(ssid), false) => Some(
            resolve_wifi(ssid, args.wifi_password_file.as_deref(), &KeyringStore).map_err(other)?,
        ),
        _ => None,
    };
    if args.try_autolock_never && !cfg!(feature = "spike") {
        return Err(other(
            "--try-autolock-never requires a build with the `spike` feature".into(),
        ));
    }
    let albert = AlbertEndpoints::from_env_and_config()
        .and_then(|a| {
            a.with_validated_overrides(
                args.albert_drm_url.clone(),
                args.albert_activation_url.clone(),
                args.albert_allow_custom_host,
            )
        })
        .map_err(|e| other(e.to_string()))?;
    Ok(ProvisionConfig {
        udid: udid.to_owned(),
        order: match args.order {
            OrderArg::ActivateFirst => ProvisionOrder::ActivateThenSupervise,
            OrderArg::SuperviseFirst => ProvisionOrder::SuperviseThenActivate,
        },
        wifi,
        defer_updates_days: defer_days(args.defer_updates_days),
        try_autolock_never: args.try_autolock_never,
        signed_escalate: args.signed_escalate && !args.no_signed_escalate,
        organization: args.organization.clone(),
        albert,
        consent: true,
        ..ProvisionConfig::default()
    })
}

async fn resolve_udid(arg: Option<&str>) -> Result<String, String> {
    if let Some(u) = arg {
        return Ok(u.to_owned());
    }
    let devices = usbmux::list()
        .await
        .map_err(|e| format!("cannot list devices: {e}"))?;
    match devices.as_slice() {
        [d] => Ok(d.udid.clone()),
        [] => Err("no device attached".into()),
        _ => Err("multiple devices attached; pass a UDID".into()),
    }
}

/// The spinner progress callback shared by both stages.
fn make_progress() -> impl FnMut(ProvisionStage) + Send {
    let multi = MultiProgress::new();
    let style = ProgressStyle::with_template("{spinner} {msg}")
        .unwrap_or_else(|_| ProgressStyle::default_spinner());
    let mut current: Option<ProgressBar> = None;
    move |stage: ProvisionStage| {
        if let Some(prev) = current.take() {
            prev.finish_with_message(format!("done: {}", prev.message()));
        }
        if stage == ProvisionStage::Done {
            return;
        }
        let bar = multi.add(ProgressBar::new_spinner());
        bar.set_style(style.clone());
        bar.set_message(stage_label(stage));
        bar.enable_steady_tick(std::time::Duration::from_millis(120));
        current = Some(bar);
    }
}

/// Stage A against the real device: supervise, push profiles, reboot. Returns a
/// partial report (`helper_installed = false`). The provider is built inline so
/// the session can borrow it (the backend holds the provider for its lifetime).
async fn run_stage_a(
    udid: &str,
    config: ProvisionConfig,
    org: &str,
) -> Result<ProvisionReport, ProvisionError> {
    let identity = SupervisionIdentity::load_or_create(&mut KeyringStore, org, SigAlg::default())?;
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
    let provider = dev.to_provider(addr, "trolldeploy-provision");
    let mut backend = RealBackend::new(&provider);
    let mut session = backend.session(udid);
    provision_stage_a(
        &mut session,
        &identity,
        config,
        ProvisionEnv::production(),
        make_progress(),
    )
    .await
}

/// Stage B against the real device (a brand-new session built for this
/// invocation — the Stage A session died with the reboot): verify supervised,
/// wait for Home, install the helper, postflight.
async fn run_stage_b(
    udid: &str,
    config: ProvisionConfig,
) -> Result<ProvisionReport, ProvisionError> {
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
    let provider = dev.to_provider(addr, "trolldeploy-provision");
    let mut backend = RealBackend::new(&provider);
    let mut session = backend.session(udid);
    provision_stage_b(&mut session, config, ProvisionEnv::production(), make_progress()).await
}

/// Run `trolldeploy provision`; returns the process exit code.
///
/// Without `--resume` this runs Stage A (supervise + reboot); with `--resume`,
/// Stage B (helper install), which skips the banner consent prompt because
/// supervision — and its permanent banner — already happened in Stage A.
pub async fn run(args: &ProvisionArgs) -> i32 {
    // Stage A supervises and leaves a permanent banner, so it is consent-gated.
    // Stage B (--resume) only installs the helper onto an already-supervised
    // device, so re-prompting would be redundant.
    if !args.resume {
        if !args.i_understand_supervise_banner {
            eprintln!("error: {}", banner_disclosure(&args.organization));
            return EXIT_CONSENT;
        }
        if std::io::stdin().is_terminal() && !confirm_on_tty(&args.organization) {
            eprintln!("aborted: consent not given");
            return EXIT_CONSENT;
        }
    }
    // Pre-device guards (Wi-Fi password, albert URL validation) run before any device I/O.
    let udid = match resolve_udid(args.udid.as_deref()).await {
        Ok(u) => u,
        Err(m) => {
            // Still validate flags first so config errors surface even without a device.
            if let Err((code, msg)) = build_config(args, "") {
                eprintln!("error: {msg}");
                return code;
            }
            eprintln!("error: {m}");
            return EXIT_OTHER;
        }
    };
    let config = match build_config(args, &udid) {
        Ok(c) => c,
        Err((code, msg)) => {
            eprintln!("error: {msg}");
            return code;
        }
    };
    let result = if args.resume {
        run_stage_b(&udid, config).await
    } else {
        run_stage_a(&udid, config, &args.organization).await
    };
    match result {
        Ok(mut report) => {
            report.tap_count_observed = args.observed_taps.or(report.tap_count_observed);
            if let Some(path) = &args.spike_report {
                if let Err(e) = write_report(path, &report) {
                    eprintln!("error: could not write spike report: {e}");
                    return EXIT_OTHER;
                }
            }
            if args.resume {
                println!(
                    "provisioned {udid}: activated={} supervised={} helper_installed={}",
                    report.activated, report.supervised, report.helper_installed
                );
            } else {
                println!(
                    "stage A done for {udid}: supervised={} wifi={} deferral={}; the device is rebooting.",
                    report.supervised, report.wifi_installed, report.deferral_installed
                );
                println!(
                    "next: when the device shows the Wi-Fi screen, tap Next/Continue once to reach \
Home, then run `trolldeploy provision --resume {udid}` to install the helper."
                );
            }
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            if matches!(e, ProvisionError::McInstallUnavailableAtSetupBuddy(_)) {
                eprintln!("hint: tap past the first Setup Buddy screen (\"Set Up Manually\") once, then re-run.");
            }
            exit_code_for(&e)
        }
    }
}

fn write_report(path: &Path, report: &ProvisionReport) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(report).map_err(std::io::Error::other)?;
    std::fs::write(path, json)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(extra: &[&str]) -> ProvisionArgs {
        #[derive(clap::Parser)]
        struct W {
            #[command(flatten)]
            a: ProvisionArgs,
        }
        let mut v = vec!["x"];
        v.extend_from_slice(extra);
        <W as clap::Parser>::parse_from(v).a
    }

    #[test]
    fn signed_escalate_defaults_to_baseline_and_is_opt_in() {
        let cfg = |a: &ProvisionArgs| build_config(a, "u").unwrap().signed_escalate;
        let base = &["--no-wifi"];
        assert!(!cfg(&parse(base)));
        assert!(cfg(&parse(&["--no-wifi", "--signed-escalate"])));
        assert!(!cfg(&parse(&["--no-wifi", "--no-signed-escalate"])));
        assert!(!cfg(&parse(&[
            "--no-wifi",
            "--signed-escalate",
            "--no-signed-escalate"
        ])));
    }

    #[test]
    fn provision_defer_zero_means_none() {
        assert_eq!(defer_days(0), None);
        assert_eq!(defer_days(1), Some(1));
        assert_eq!(defer_days(90), Some(90));
    }

    #[test]
    fn exit_codes_match_brief() {
        assert_eq!(exit_code_for(&ProvisionError::ConsentRequired), 1);
        assert_eq!(
            exit_code_for(&ProvisionError::McInstallUnavailableAtSetupBuddy(
                "x".into()
            )),
            2
        );
        assert_eq!(
            exit_code_for(&ProvisionError::NotAtSetupBuddy("x".into())),
            3
        );
        assert_eq!(exit_code_for(&ProvisionError::ActivationLockDetected), 4);
        assert_eq!(
            exit_code_for(&ProvisionError::UnsupportedIOSVersion("18".into())),
            5
        );
        assert_eq!(
            exit_code_for(&ProvisionError::ExistingMDMEnrollment("p".into())),
            6
        );
        assert_eq!(exit_code_for(&ProvisionError::ProfileApprovalTimeout(1)), 7);
        assert_eq!(exit_code_for(&ProvisionError::AlreadyActivated), 10);
    }
}
