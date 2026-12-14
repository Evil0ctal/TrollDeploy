//! Activation state machine and the Setup-Buddy gate (research doc 07 section 2.4 and Addendum F).

use crate::albert::{AlbertClient, DeviceActivationResponse};
use crate::backend::{DeviceSession, LockdownLike};
use crate::error::ProvisionError;
use crate::types::{SetupGate, ACTIVATION_STATE_UNACTIVATED};

/// BasebandWaitCount used for devices with a cellular baseband (matches go-ios).
const BASEBAND_WAIT_COUNT: u32 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationOutcome {
    Activated,
    AlreadyActivated,
}

/// Classify the device. Exact-literal and fail-closed: only the literal `"Unactivated"` is
/// fresh; anything else is `AlreadyActivated` unless the device is provably unsupervised and
/// not past Setup Assistant (`Resumable`, the no-wipe re-run path).
///
/// Takes the whole session because `Resumable` needs `GetCloudConfiguration` (MCInstall).
/// If MCInstall cannot answer, the result stays `AlreadyActivated` (fail closed).
pub async fn read_setup_gate(
    session: &mut DeviceSession<'_>,
) -> Result<SetupGate, ProvisionError> {
    let state = session
        .lockdown
        .get_value(None, "ActivationState")
        .await?
        .and_then(|v| v.into_string());
    let Some(raw) = state else {
        return Ok(SetupGate::Unknown);
    };
    if raw == ACTIVATION_STATE_UNACTIVATED {
        return Ok(SetupGate::FreshUnactivated);
    }
    if is_unsupervised(session).await && !setup_done(&mut *session.lockdown).await {
        return Ok(SetupGate::Resumable(raw));
    }
    Ok(SetupGate::AlreadyActivated(raw))
}

/// True only when MCInstall positively reports `IsSupervised == false`.
async fn is_unsupervised(session: &mut DeviceSession<'_>) -> bool {
    if session.mcinstall.open().await.is_err() {
        return false;
    }
    match session.mcinstall.get_cloud_configuration().await {
        Ok(cfg) => cfg.get("IsSupervised").and_then(|v| v.as_boolean()) == Some(false),
        Err(_) => false,
    }
}

/// Advisory only: `SetupDone == true` blocks `Resumable`; absence or error means "no info".
async fn setup_done(lockdown: &mut dyn LockdownLike) -> bool {
    matches!(
        lockdown.get_value(Some("com.apple.purplebuddy"), "SetupDone").await,
        Ok(Some(v)) if v.as_boolean() == Some(true)
    )
}

fn to_xml(value: &plist::Value) -> Result<Vec<u8>, ProvisionError> {
    let mut buf = Vec::new();
    plist::to_writer_xml(&mut buf, value)?;
    Ok(buf)
}

/// Drive the full albert activation. Short-circuits when the device is already activated.
pub async fn activate(
    session: &mut DeviceSession<'_>,
    albert: &AlbertClient,
) -> Result<ActivationOutcome, ProvisionError> {
    // 1. gate
    match read_setup_gate(session).await? {
        SetupGate::FreshUnactivated => {}
        SetupGate::AlreadyActivated(_) | SetupGate::Resumable(_) => {
            return Ok(ActivationOutcome::AlreadyActivated)
        }
        SetupGate::Unknown => {
            return Err(ProvisionError::NotAtSetupBuddy("unknown".into()));
        }
    }

    // 2. baseband?
    let has_baseband = session
        .lockdown
        .get_value(None, "TelephonyCapability")
        .await?
        .and_then(|v| v.as_boolean())
        .unwrap_or(false);

    // 3-4. session info -> drmHandshake
    let session_info = session.activation.create_session_info().await?;
    let handshake = albert.drm_handshake(&to_xml(&session_info)?).await?;

    // 5. device-signed activation info (fresh connection per RPC)
    let info = session
        .activation
        .create_tunnel1_activation_info(&handshake, has_baseband.then_some(BASEBAND_WAIT_COUNT))
        .await?;
    let info_xml = String::from_utf8(to_xml(&info)?)
        .map_err(|e| ProvisionError::Idevice(format!("activation info not UTF-8: {e}")))?;

    // 6. deviceActivation
    match albert.device_activation(&info_xml).await? {
        DeviceActivationResponse::BuddyML {
            looks_like_activation_lock: true,
            ..
        } => return Err(ProvisionError::ActivationLockDetected),
        DeviceActivationResponse::BuddyML { body, .. } => {
            return Err(ProvisionError::BuddyMLDetected(body))
        }
        DeviceActivationResponse::AcceptedXml { body, headers } => {
            session
                .activation
                .handle_activation_info_with_session(body.as_bytes(), headers)
                .await?;
        }
    }

    // 7. defensive acknowledgement (some iOS versions set it themselves)
    session
        .lockdown
        .set_value("ActivationStateAcknowledged", plist::Value::Boolean(true))
        .await?;
    Ok(ActivationOutcome::Activated)
}
