//! lockdownd queries: pairing probe, device identity values and the iOS
//! support-window check.

use idevice::provider::IdeviceProvider;
use idevice::services::lockdown::LockdownClient;
use idevice::{IdeviceError, IdeviceService};

use crate::error::{Error, Result};
use crate::transport::usbmux::DeviceHandle;

/// iOS 17.0 builds accepted by the support window.
const IOS_17_0_BUILDS: [&str; 4] = ["21A326", "21A327", "21A329", "21A331"];
/// The only accepted iOS 16.7 build.
const IOS_16_7_BUILD: &str = "20H18";
/// Marker text `idevice` uses when usbmuxd has no pair record for a UDID.
const MISSING_RECORD_MARKER: &str = "missing PairRecordData";

/// Identity values read from lockdownd.
#[derive(Debug, Clone)]
pub struct DeviceValues {
    pub device_class: String,
    pub product_version: String,
    pub build_version: String,
}

/// Whether the host holds a valid pairing with the device.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PairState {
    Paired,
    Unpaired,
}

fn lockdown_err(context: &str, e: &IdeviceError) -> Error {
    Error::Lockdown(format!("{context}: {e}"))
}

/// Probe whether the host is paired with the device.
///
/// A missing pair record in usbmuxd, or a device that rejects the host id
/// (`InvalidHostID`, i.e. a stale record), yields [`PairState::Unpaired`].
///
/// # Errors
/// [`Error::Lockdown`] for any other failure (connection, TLS, locked device).
pub async fn pair_state(h: &DeviceHandle) -> Result<PairState> {
    let provider = h.provider();
    let record = match provider.get_pairing_file().await {
        Ok(r) => r,
        Err(IdeviceError::UnexpectedResponse(msg)) if msg.contains(MISSING_RECORD_MARKER) => {
            return Ok(PairState::Unpaired);
        }
        Err(e) => return Err(lockdown_err("cannot read pair record", &e)),
    };
    let mut client = LockdownClient::connect(provider)
        .await
        .map_err(|e| lockdown_err("cannot connect to lockdownd", &e))?;
    match client.start_session(&record).await {
        Ok(_) => Ok(PairState::Paired),
        Err(IdeviceError::InvalidHostID) => Ok(PairState::Unpaired),
        Err(e) => Err(lockdown_err("cannot start lockdown session", &e)),
    }
}

async fn string_value(client: &mut LockdownClient, key: &str) -> Result<String> {
    let value = client
        .get_value(Some(key), None)
        .await
        .map_err(|e| lockdown_err(&format!("GetValue {key}"), &e))?;
    value
        .as_string()
        .map(str::to_owned)
        .ok_or_else(|| Error::Lockdown(format!("GetValue {key}: expected a string value")))
}

/// Read `DeviceClass`, `ProductVersion` and `BuildVersion` from lockdownd.
///
/// These keys are readable without a pairing session.
///
/// # Errors
/// [`Error::Lockdown`] if the connection fails or a value is missing or not a string.
pub async fn device_values(h: &DeviceHandle) -> Result<DeviceValues> {
    let mut client = LockdownClient::connect(h.provider())
        .await
        .map_err(|e| lockdown_err("cannot connect to lockdownd", &e))?;
    Ok(DeviceValues {
        device_class: string_value(&mut client, "DeviceClass").await?,
        product_version: string_value(&mut client, "ProductVersion").await?,
        build_version: string_value(&mut client, "BuildVersion").await?,
    })
}

/// Lockdown domain holding the Find My iPhone state.
const FMIP_DOMAIN: &str = "com.apple.fmip";
/// Key in [`FMIP_DOMAIN`] that is true while Find My is enabled.
const FMIP_KEY_IS_ASSOCIATED: &str = "IsAssociated";

/// Interpret the `IsAssociated` value; anything but a boolean is unknown.
#[must_use]
pub fn parse_is_associated(v: &plist::Value) -> Option<bool> {
    v.as_boolean()
}

/// Whether Find My is enabled on the device (`None` = cannot tell).
///
/// The `com.apple.fmip` domain is session-gated, so this needs a pair
/// record and a lockdown session. The key is unverified on hardware; an
/// unreadable value yields `Ok(None)` rather than an error.
///
/// # Errors
/// [`Error::Lockdown`] if the pair record cannot be read or lockdownd cannot
/// be reached.
pub async fn find_my_enabled(h: &DeviceHandle) -> Result<Option<bool>> {
    let provider = h.provider();
    let record = provider
        .get_pairing_file()
        .await
        .map_err(|e| lockdown_err("cannot read pair record", &e))?;
    let mut client = LockdownClient::connect(provider)
        .await
        .map_err(|e| lockdown_err("cannot connect to lockdownd", &e))?;
    if let Err(e) = client.start_session(&record).await {
        tracing::debug!("find my: cannot start lockdown session: {e}");
        return Ok(None);
    }
    match client
        .get_value(Some(FMIP_KEY_IS_ASSOCIATED), Some(FMIP_DOMAIN))
        .await
    {
        Ok(v) => Ok(parse_is_associated(&v)),
        Err(e) => {
            tracing::debug!("find my: GetValue {FMIP_DOMAIN}/{FMIP_KEY_IS_ASSOCIATED}: {e}");
            Ok(None)
        }
    }
}

/// Map a lockdown `DeviceClass` to the OS name used in messages.
#[must_use]
pub(crate) fn device_class_to_os_name(device_class: &str) -> &'static str {
    match device_class {
        "iPhone" | "iPod" => "iOS",
        "iPad" => "iPadOS",
        "AppleTV" => "tvOS",
        "Watch" => "watchOS",
        "AudioAccessory" => "HomePod Software Version",
        "RealityDevice" => "visionOS",
        _ => "",
    }
}

/// Parse `major.minor[.patch]`; anything else is `None`.
fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut parts = s.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = match parts.next() {
        Some(p) => p.parse().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn in_window(version: (u32, u32, u32), build: &str) -> bool {
    match version {
        (15, minor, _) => minor >= 2,
        (16, 7, _) => build == IOS_16_7_BUILD,
        (16, _, _) => true,
        (17, 0, 0) => IOS_17_0_BUILDS.contains(&build),
        _ => false,
    }
}

/// Whether `version` is inside the supported window for at least one build.
///
/// Used when only a version string is known (no `BuildVersion`); defers to the same
/// window logic as [`is_supported`].
#[must_use]
pub fn version_may_be_supported(version: &str) -> bool {
    parse_version(version).is_some_and(|ver| {
        in_window(ver, "")
            || in_window(ver, IOS_16_7_BUILD)
            || IOS_17_0_BUILDS.iter().any(|b| in_window(ver, b))
    })
}

/// Check the device against the supported iOS window.
///
/// Accepted: 15.2 through 16.6.x, 16.7 only as build `20H18`, and 17.0 only
/// for builds 21A326, 21A327, 21A329 and 21A331. An unparseable version is
/// treated as unsupported.
///
/// # Errors
/// [`Error::Unsupported`] when the device is outside the window.
pub fn is_supported(v: &DeviceValues) -> core::result::Result<(), Error> {
    let ok = parse_version(&v.product_version).is_some_and(|ver| in_window(ver, &v.build_version));
    if ok {
        Ok(())
    } else {
        Err(Error::Unsupported {
            os: device_class_to_os_name(&v.device_class).to_owned(),
            version: v.product_version.clone(),
            build: v.build_version.clone(),
        })
    }
}
