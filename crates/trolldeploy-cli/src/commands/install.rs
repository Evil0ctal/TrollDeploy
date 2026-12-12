// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! `trolldeploy install`: install the `TrollStore` persistence helper on one
//! or more devices.
//!
//! Phase 1 handles devices sequentially; Phase 3 is expected to add
//! concurrency and `--config`-driven fleets.

use trolldeploy_core::backup::bundle::Backup;
use trolldeploy_core::error::{Error, Result};
use trolldeploy_core::transport::lockdown::PairState;
use trolldeploy_core::transport::usbmux::DeviceHandle;
use trolldeploy_core::transport::{backup2, diagnostics, installation_proxy, lockdown, usbmux};

use crate::cli::InstallArgs;

/// Exit code: config / fatal error (per Design §5.4).
const EXIT_CONFIG_FATAL: i32 = 2;
/// Exit code: every requested device was unsupported.
const EXIT_ALL_UNSUPPORTED: i32 = 3;
/// Exit code: at least one device failed, but not all were unsupported.
const EXIT_PARTIAL_FAILURE: i32 = 1;
/// Exit code: every requested device installed successfully.
const EXIT_SUCCESS: i32 = 0;

/// Outcome of attempting a single device.
enum DeviceOutcome {
    Installed,
    Unsupported,
}

/// Run `trolldeploy install`. Returns the process exit code.
pub async fn run(args: &InstallArgs) -> i32 {
    if args.udid.is_empty() && args.config.is_none() {
        eprintln!("error: install requires --udid (one or more) or --config");
        return EXIT_CONFIG_FATAL;
    }
    if args.udid.is_empty() {
        // --config-driven fleets are a Phase 3 feature; Phase 1 only
        // handles a single device given directly on the command line.
        eprintln!("error: --config is not yet implemented");
        return EXIT_CONFIG_FATAL;
    }

    let total = args.udid.len();
    let mut installed = 0usize;
    let mut unsupported = 0usize;

    for udid in &args.udid {
        match install_one(udid, args).await {
            Ok(DeviceOutcome::Installed) => installed += 1,
            Ok(DeviceOutcome::Unsupported) => unsupported += 1,
            Err(e) => eprintln!("error: {udid}: {e}"),
        }
    }

    if unsupported == total {
        EXIT_ALL_UNSUPPORTED
    } else if installed == total {
        EXIT_SUCCESS
    } else {
        EXIT_PARTIAL_FAILURE
    }
}

/// Carry a single device through pairing, support, app-resolution, helper
/// resolution, sparse restore and (optionally) reboot.
async fn install_one(udid: &str, args: &InstallArgs) -> Result<DeviceOutcome> {
    let handle: DeviceHandle = usbmux::connect(udid).await?;

    match lockdown::pair_state(&handle).await? {
        PairState::Paired => {}
        PairState::Unpaired => {
            return Err(Error::Unpaired {
                udid: udid.to_string(),
            })
        }
    }

    let values = lockdown::device_values(&handle).await?;
    if let Err(e) = lockdown::is_supported(&values) {
        eprintln!("error: {udid}: {e}");
        return Ok(DeviceOutcome::Unsupported);
    }

    let apps = installation_proxy::list_system_apps(&handle).await?;
    // Migrated to resolve_target in a later task (2.5).
    #[allow(deprecated)]
    let app = installation_proxy::resolve_removable(&apps, &args.app)?;

    let helper =
        trolldeploy_core::helper::resolve(args.helper.as_deref(), args.helper_unverified).await?;

    let backup = Backup::trollstore_helper(&helper.0, &app.bundle_name, &app.container_uuid);
    backup2::restore_sparse(&handle, &backup).await?;

    if !args.no_reboot {
        diagnostics::restart(&handle).await?;
    }

    println!("OK {udid}");
    Ok(DeviceOutcome::Installed)
}
