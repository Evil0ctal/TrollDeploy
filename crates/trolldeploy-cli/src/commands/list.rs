// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! `trolldeploy list`: enumerate devices known to usbmuxd.

use trolldeploy_core::error::{Error, Result};
use trolldeploy_core::transport::usbmux::DeviceInfo;
use trolldeploy_core::transport::{lockdown, usbmux};

/// Run `trolldeploy list`.
///
/// Prints a plain table (`UDID | Class | Version | Build | Support`) of
/// every device usbmuxd reports, even when the list is empty. Per-device
/// failures (e.g. a device that disconnects mid-query) are reported inline
/// as an error row rather than aborting the whole listing.
///
/// `list` is a read-only survey: an unreachable usbmuxd daemon is treated as
/// "zero visible devices" (informational stderr line, exit 0), not a fatal
/// error. CI hosts without usbmuxd (Linux, Windows) rely on this.
///
/// # Errors
/// Only for non-transport failures from usbmuxd enumeration.
pub async fn run() -> Result<()> {
    println!(
        "{:<40} {:<10} {:<10} {:<10} Support",
        "UDID", "Class", "Version", "Build"
    );

    let devices = devices_or_empty(usbmux::list().await)?;
    for device in devices {
        print_row(&device.udid).await;
    }
    Ok(())
}

/// Treat `Error::Transport` (daemon unreachable) as an empty device list.
fn devices_or_empty(result: Result<Vec<DeviceInfo>>) -> Result<Vec<DeviceInfo>> {
    match result {
        Err(Error::Transport(msg)) => {
            eprintln!("usbmuxd unreachable - no devices available ({msg})");
            Ok(Vec::new())
        }
        other => other,
    }
}

async fn print_row(udid: &str) {
    match usbmux::connect(udid).await {
        Ok(handle) => match lockdown::device_values(&handle).await {
            Ok(values) => {
                let support = match lockdown::is_supported(&values) {
                    Ok(()) => "supported",
                    Err(_) => "unsupported",
                };
                println!(
                    "{:<40} {:<10} {:<10} {:<10} {}",
                    udid,
                    values.device_class,
                    values.product_version,
                    values.build_version,
                    support
                );
            }
            Err(e) => println!("{udid:<40} <error: {e}>"),
        },
        Err(e) => println!("{udid:<40} <error: {e}>"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_error_is_zero_devices() {
        let out = devices_or_empty(Err(Error::Transport("usbmuxd: refused".into())));
        assert!(out.expect("transport error must become Ok").is_empty());
    }

    #[test]
    fn other_errors_still_propagate() {
        let out = devices_or_empty(Err(Error::Plist("bad".into())));
        assert!(out.is_err());
    }
}
