//! Tracing bootstrap and the NDJSON event emitter.

pub mod events;

use std::path::PathBuf;
use std::sync::Mutex;

use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, Registry};

type BoxedLayer = Box<dyn Layer<Registry> + Send + Sync>;

/// Map `--quiet` / `-v` count to a default filter directive.
///
/// `quiet` wins and yields `error`; otherwise 0 -> `warn`, 1 -> `info`,
/// 2 -> `debug`, 3 or more -> `trace`.
#[must_use]
pub fn default_directive(verbose: u8, quiet: bool) -> &'static str {
    if quiet {
        return "error";
    }
    match verbose {
        0 => "warn",
        1 => "info",
        2 => "debug",
        _ => "trace",
    }
}

fn fmt_layer<W>(json: bool, writer: W, ansi: bool) -> BoxedLayer
where
    W: for<'w> tracing_subscriber::fmt::MakeWriter<'w> + Send + Sync + 'static,
{
    let layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(ansi);
    if json {
        layer.json().boxed()
    } else {
        layer.compact().boxed()
    }
}

/// Install the global tracing subscriber.
///
/// The default level derives from `verbose` / `quiet` (see
/// [`default_directive`]); `RUST_LOG` overrides it when set. Output goes to
/// stderr, and also to `log_file` (appended, created if missing) when given.
/// When `json` is true, events are emitted as JSON; otherwise as compact
/// text. If a global subscriber is already installed, a warning is logged
/// and `Ok(())` returned.
///
/// # Errors
///
/// Returns an error if `log_file` cannot be opened for appending.
pub fn init(json: bool, verbose: u8, quiet: bool, log_file: Option<PathBuf>) -> anyhow::Result<()> {
    use anyhow::Context;

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(default_directive(verbose, quiet)));
    // Diagnostics go to stderr so stdout stays the machine-readable --json contract.
    let mut layers: Vec<BoxedLayer> = vec![fmt_layer(json, std::io::stderr, true)];
    if let Some(path) = log_file {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("opening log file {}", path.display()))?;
        layers.push(fmt_layer(json, Mutex::new(file), false));
    }
    let installed = tracing_subscriber::registry()
        .with(layers)
        .with(filter)
        .try_init();
    if installed.is_err() {
        tracing::warn!("tracing subscriber already installed; keeping existing one");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::default_directive;

    #[test]
    fn directive_levels() {
        assert_eq!(default_directive(0, false), "warn");
        assert_eq!(default_directive(1, false), "info");
        assert_eq!(default_directive(2, false), "debug");
        assert_eq!(default_directive(3, false), "trace");
        assert_eq!(default_directive(9, false), "trace");
        assert_eq!(default_directive(0, true), "error");
    }
}
