// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! `trolldeploy list`: enumerate devices known to usbmuxd.

use trolldeploy_core::transport::{lockdown, usbmux};

/// Run `trolldeploy list`.
///
/// Prints a plain table (`UDID | Class | Version | Build | Support`) of
/// every device usbmuxd reports, even when the list is empty. Per-device
/// failures (e.g. a device that disconnects mid-query) are reported inline
/// as an error row rather than aborting the whole listing.
///
/// # Errors
/// Only if usbmuxd itself cannot be reached.
pub async fn run() -> trolldeploy_core::error::Result<()> {
    println!(
        "{:<40} {:<10} {:<10} {:<10} Support",
        "UDID", "Class", "Version", "Build"
    );

    let devices = usbmux::list().await?;
    for device in devices {
        print_row(&device.udid).await;
    }
    Ok(())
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
