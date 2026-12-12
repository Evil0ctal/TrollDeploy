//! One-off smoke helper: dump every system app on a device with its
//! bundle_identifier + container_uuid, so we can discover the real
//! TrollStore helper bundle id after a successful install.

use trolldeploy_core::transport::installation_proxy;
use trolldeploy_core::transport::usbmux;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let udid = std::env::args()
        .nth(1)
        .ok_or("usage: dump_system_apps <udid>")?;
    let handle = usbmux::connect(&udid).await?;
    let apps = installation_proxy::list_system_apps(&handle).await?;
    println!("found {} system apps on {udid}:", apps.len());
    for a in &apps {
        println!(
            "  {:40}  uuid={:36}  bundle_id={:?}",
            a.bundle_name, a.container_uuid, a.bundle_identifier
        );
    }
    Ok(())
}
