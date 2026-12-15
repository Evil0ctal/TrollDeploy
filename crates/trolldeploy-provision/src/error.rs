//! All Phase 5 provisioning errors.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProvisionError {
    #[error("provisioning supervises this device and leaves a permanent \"Supervised\" banner in Settings (removable only by a factory erase). Re-run with consent to proceed.")]
    ConsentRequired,
    #[error("Activation Lock is enabled on this device. TrollDeploy cannot and will not bypass Activation Lock. If you own this device, remove it from Find My iPhone before retrying.")]
    ActivationLockDetected,
    #[error("device is not a fresh device at Setup Buddy (state: {0}); TrollDeploy refuses to supervise a device that may hold your data. Erase it (Settings → General → Transfer or Reset → Erase) and retry.")]
    NotAtSetupBuddy(String),
    #[error("the device would not accept configuration yet: {0}. Swipe past the first screen (\"Set Up Manually\") on the device, then retry — the rest is hands-off.")]
    McInstallUnavailableAtSetupBuddy(String),
    #[error("albert returned a BuddyML form (carrier/terms, not Activation Lock): {0}")]
    BuddyMLDetected(String),
    #[error("albert returned unexpected content type: {0}")]
    AlbertUnexpectedContentType(String),
    #[error("albert endpoint unreachable: {0}")]
    AlbertUnreachable(String),
    #[error("albert endpoint override rejected: {0}")]
    InvalidAlbertEndpoint(String),
    #[error("albert request failed: {0}")]
    AlbertRequest(#[from] reqwest::Error),
    #[error("could not create/load the supervision identity: {0}")]
    SupervisionIdentity(String),
    #[error("signed Escalate was requested but the signed-escalate feature is not compiled in")]
    SignedEscalateUnavailable,
    #[error("--resume needs a device that Stage A already supervised, but this device reports IsSupervised = false. Run `trolldeploy provision` (without --resume) first, then re-run with --resume.")]
    ResumeNotSupervised,
    #[error("the device is not at the Home screen yet ({0}). Tap Next/Continue at the Wi-Fi screen on the device to finish Setup Assistant, then re-run `trolldeploy provision --resume`.")]
    DeviceNotAtHome(String),
    #[error("could not CMS-sign the Escalate challenge: {0}")]
    CmsSign(String),
    #[error("MCInstall failed: {0}")]
    McInstallFailed(String),
    #[error("profile install was not confirmed after {0} seconds")]
    ProfileApprovalTimeout(u64),
    #[error("device operation \"{step}\" did not complete within {secs} seconds")]
    DeviceOpTimeout { step: String, secs: u64 },
    #[error("iOS {0} is not supported; the helper is not supported on iOS 18 or later")]
    UnsupportedIOSVersion(String),
    #[error("device is already activated")]
    AlreadyActivated,
    #[error("device is already enrolled in MDM (profile {0}); refusing to proceed. Remove the MDM profile first.")]
    ExistingMDMEnrollment(String),
    #[error("keychain access denied: {0}")]
    KeychainDenied(String),
    #[error("no pair record for device {0}; trust the device first")]
    MissingPairRecord(String),
    #[error("device error: {0}")]
    Idevice(String),
    #[error("plist error: {0}")]
    Plist(#[from] plist::Error),
    #[error("config parse error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
