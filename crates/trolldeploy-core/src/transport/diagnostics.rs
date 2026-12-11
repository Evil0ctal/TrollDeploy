//! `diagnostics_relay` wrapper: reboot the device.

use idevice::services::diagnostics_relay::DiagnosticsRelayClient;
use idevice::IdeviceService;

use crate::error::{Error, Result};
use crate::transport::usbmux::DeviceHandle;

/// Ask the device to restart via the `diagnostics_relay` `Restart` request.
///
/// # Errors
/// [`Error::Transport`] if the service cannot be reached or the request fails.
pub async fn restart(h: &DeviceHandle) -> Result<()> {
    let mut client = DiagnosticsRelayClient::connect(h.provider())
        .await
        .map_err(|e| Error::Transport(format!("diagnostics_relay connect: {e}")))?;
    client
        .restart()
        .await
        .map_err(|e| Error::Transport(format!("diagnostics_relay restart: {e}")))
}
