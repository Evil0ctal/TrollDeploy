//! Restrictions profiles (Addendum §D).

use crate::mobileconfig::Profile;
use crate::wifi::profile_uuid;
use plist::Dictionary;

pub const RESTRICTIONS_IDENTIFIER: &str = "com.trolldeploy.provision.restrictions";

/// Defer iOS software-update visibility for `delay_days` (clamped 1-90).
///
/// Supervised-only; iOS 11.3-17. This defers updates up to 90 days per release;
/// it does NOT permanently disable updates.
pub fn build_update_deferral_profile(delay_days: u32, organization: &str) -> Profile {
    let mut p = Dictionary::new();
    p.insert("PayloadDisplayName".into(), "Restrictions".into());
    p.insert(
        "PayloadIdentifier".into(),
        format!("{RESTRICTIONS_IDENTIFIER}.applicationaccess").into(),
    );
    p.insert("PayloadType".into(), "com.apple.applicationaccess".into());
    p.insert(
        "PayloadUUID".into(),
        profile_uuid("restrictions.payload").into(),
    );
    p.insert("PayloadVersion".into(), 1i64.into());
    p.insert("forceDelayedSoftwareUpdates".into(), true.into());
    p.insert(
        "enforcedSoftwareUpdateDelay".into(),
        i64::from(delay_days.clamp(1, 90)).into(),
    );
    Profile::new(
        RESTRICTIONS_IDENTIFIER.to_string(),
        profile_uuid("restrictions"),
        "Update deferral".to_string(),
        organization.to_string(),
        p,
    )
}

/// Passcode auto-lock cap (`maxInactivity`, 0-15 minutes).
///
/// EXPERIMENTAL, off by default (Task 13 spike only). Per Addendum §D this
/// payload CANNOT express "Never" (15 min is the schema maximum and the value
/// is a cap, not a forced setting), and its presence can force a passcode
/// prompt on a fresh device, breaking the hands-off flow.
#[cfg(feature = "experimental-autolock")]
pub fn build_passcode_autolock_profile(max_inactivity_minutes: u8, organization: &str) -> Profile {
    const ID: &str = "com.trolldeploy.provision.autolock";
    let mut p = Dictionary::new();
    p.insert("PayloadDisplayName".into(), "Passcode".into());
    p.insert(
        "PayloadIdentifier".into(),
        format!("{ID}.passwordpolicy").into(),
    );
    p.insert(
        "PayloadType".into(),
        "com.apple.mobiledevice.passwordpolicy".into(),
    );
    p.insert(
        "PayloadUUID".into(),
        profile_uuid("autolock.payload").into(),
    );
    p.insert("PayloadVersion".into(), 1i64.into());
    p.insert(
        "maxInactivity".into(),
        i64::from(max_inactivity_minutes.min(15)).into(),
    );
    Profile::new(
        ID.to_string(),
        profile_uuid("autolock"),
        "Auto-lock".to_string(),
        organization.to_string(),
        p,
    )
}
