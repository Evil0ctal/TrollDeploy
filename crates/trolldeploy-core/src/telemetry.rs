//! Tracing bootstrap and the NDJSON event emitter.

pub mod events;

use tracing_subscriber::EnvFilter;

/// Install the global tracing subscriber.
///
/// The filter comes from `RUST_LOG`, defaulting to `info`. When `json` is
/// true, events are emitted as JSON; otherwise as compact text. If a global
/// subscriber is already installed, a warning is logged and `Ok(())` returned.
///
/// # Errors
///
/// Currently infallible; the `Result` is kept for forward compatibility.
pub fn init(json: bool) -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // Diagnostics go to stderr so stdout stays the machine-readable --json contract.
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr);
    let installed = if json {
        builder.json().try_init()
    } else {
        builder.compact().try_init()
    };
    if installed.is_err() {
        tracing::warn!("tracing subscriber already installed; keeping existing one");
    }
    Ok(())
}
