//! Typed MCInstall helpers over the `McInstallLike` seam: one import surface for the
//! doctor and orchestration. Framing/wire logic lives in the idevice fork, not here.

use crate::backend::{InstalledProfile, McInstallLike};
use crate::error::ProvisionError;

/// Open the MCInstall service. Any start failure is the pre-"Set Up Manually"
/// Setup-Buddy signal, so it is always reported as `McInstallUnavailableAtSetupBuddy`.
pub async fn open(mc: &mut dyn McInstallLike) -> Result<(), ProvisionError> {
    match mc.open().await {
        Ok(()) => Ok(()),
        Err(e @ ProvisionError::McInstallUnavailableAtSetupBuddy(_)) => Err(e),
        Err(e) => Err(ProvisionError::McInstallUnavailableAtSetupBuddy(
            e.to_string(),
        )),
    }
}

/// Device `Status == Error(reason)` surfaces as `McInstallFailed(reason)` (forwarded as-is).
pub async fn install_profile(
    mc: &mut dyn McInstallLike,
    bytes: &[u8],
) -> Result<(), ProvisionError> {
    mc.add_profile(bytes).await
}

#[cfg(feature = "signed-escalate")]
pub async fn install_profile_silent(
    mc: &mut dyn McInstallLike,
    bytes: &[u8],
) -> Result<(), ProvisionError> {
    mc.add_profile_silent(bytes).await
}

pub async fn list_profiles(
    mc: &mut dyn McInstallLike,
) -> Result<Vec<InstalledProfile>, ProvisionError> {
    mc.get_profile_list().await
}

/// Matches on the profile *identifier* (not the uuid).
pub async fn is_profile_installed(
    mc: &mut dyn McInstallLike,
    identifier: &str,
) -> Result<bool, ProvisionError> {
    Ok(list_profiles(mc)
        .await?
        .iter()
        .any(|p| p.identifier == identifier))
}

pub async fn set_cloud_configuration(
    mc: &mut dyn McInstallLike,
    cfg: plist::Dictionary,
) -> Result<(), ProvisionError> {
    mc.set_cloud_configuration(cfg).await
}

pub async fn get_cloud_configuration(
    mc: &mut dyn McInstallLike,
) -> Result<plist::Dictionary, ProvisionError> {
    mc.get_cloud_configuration().await
}

pub async fn escalate_unsupervised(mc: &mut dyn McInstallLike) -> Result<(), ProvisionError> {
    mc.escalate_unsupervised().await
}

pub async fn is_supervised(mc: &mut dyn McInstallLike) -> Result<bool, ProvisionError> {
    mc.is_supervised().await
}

pub async fn flush(mc: &mut dyn McInstallLike) -> Result<(), ProvisionError> {
    mc.flush().await
}

pub async fn hello_host(mc: &mut dyn McInstallLike) -> Result<(), ProvisionError> {
    mc.hello_host().await
}
