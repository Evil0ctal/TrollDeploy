//! usbmuxd device enumeration and per-device session setup.
//!
//! Thin facade over `idevice`'s usbmuxd client. Pairing state is *not*
//! checked here; that is the concern of the lockdown layer.

use std::fmt;

use idevice::provider::UsbmuxdProvider;
use idevice::usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection, UsbmuxdDevice};
use idevice::IdeviceError;

use crate::error::{Error, Result};

/// Label sent to usbmuxd / lockdown to identify this client.
const CLIENT_LABEL: &str = "trolldeploy";

/// How a device is attached to the host.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConnectionType {
    Usb,
    Wifi,
}

/// A device reported by usbmuxd.
#[derive(Debug)]
pub struct DeviceInfo {
    pub udid: String,
    pub connection_type: ConnectionType,
}

/// Opaque per-device session handle.
///
/// Wraps an `idevice` usbmuxd provider, which opens a fresh mux connection
/// for every service started through it.
pub struct DeviceHandle {
    udid: String,
    provider: UsbmuxdProvider,
}

impl DeviceHandle {
    /// UDID of the device this handle refers to.
    #[must_use]
    pub fn udid(&self) -> &str {
        &self.udid
    }

    /// Underlying `idevice` provider, for use by sibling transport modules.
    #[allow(dead_code)]
    pub(crate) fn provider(&self) -> &UsbmuxdProvider {
        &self.provider
    }
}

impl fmt::Debug for DeviceHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceHandle")
            .field("udid", &self.udid)
            .finish_non_exhaustive()
    }
}

fn resolve_addr() -> Result<UsbmuxdAddr> {
    UsbmuxdAddr::from_env_var()
        .map_err(|e| Error::Transport(format!("invalid USBMUXD_SOCKET_ADDRESS: {e}")))
}

fn endpoint(addr: &UsbmuxdAddr) -> String {
    match addr {
        #[cfg(unix)]
        UsbmuxdAddr::UnixSocket(path) => path.clone(),
        UsbmuxdAddr::TcpSocket(sock) => sock.to_string(),
    }
}

async fn open(addr: &UsbmuxdAddr) -> Result<UsbmuxdConnection> {
    addr.connect(0)
        .await
        .map_err(|e| Error::Transport(format!("cannot reach usbmuxd at {}: {e}", endpoint(addr))))
}

fn map_connection(conn: &Connection) -> Option<ConnectionType> {
    match conn {
        Connection::Usb => Some(ConnectionType::Usb),
        Connection::Network(_) => Some(ConnectionType::Wifi),
        Connection::Unknown(_) => None,
    }
}

fn to_info(dev: &UsbmuxdDevice) -> Option<DeviceInfo> {
    let mapped = map_connection(&dev.connection_type);
    if mapped.is_none() {
        tracing::warn!(
            udid = %dev.udid,
            raw = ?dev.connection_type,
            "skipping device with unsupported connection type"
        );
    }
    mapped.map(|connection_type| DeviceInfo {
        udid: dev.udid.clone(),
        connection_type,
    })
}

/// Enumerate devices known to usbmuxd.
///
/// # Errors
/// [`Error::Transport`] if usbmuxd is unreachable or replies malformed data.
pub async fn list() -> Result<Vec<DeviceInfo>> {
    let addr = resolve_addr()?;
    let mut conn = open(&addr).await?;
    let devices = conn.get_devices().await.map_err(|e| {
        Error::Transport(format!(
            "usbmuxd at {} failed to list devices: {e}",
            endpoint(&addr)
        ))
    })?;
    Ok(devices.iter().filter_map(to_info).collect())
}

/// Open a session for one device.
///
/// # Errors
/// [`Error::Transport`] if usbmuxd is unreachable or the UDID is not attached.
pub async fn connect(udid: &str) -> Result<DeviceHandle> {
    let addr = resolve_addr()?;
    let mut conn = open(&addr).await?;
    let dev = conn.get_device(udid).await.map_err(|e| match e {
        IdeviceError::DeviceNotFound => Error::Transport(format!(
            "device {udid} not found via usbmuxd at {}",
            endpoint(&addr)
        )),
        other => Error::Transport(format!(
            "usbmuxd at {} failed to look up {udid}: {other}",
            endpoint(&addr)
        )),
    })?;
    let provider = dev.to_provider(addr, CLIENT_LABEL);
    Ok(DeviceHandle {
        udid: dev.udid,
        provider,
    })
}
