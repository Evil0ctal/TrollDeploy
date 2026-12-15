//! Entry/exit logging plus an optional timeout around a single device or orchestration step,
//! so a stalled step is named in the log and surfaces as a typed error instead of a hang.

use std::future::Future;
use std::time::{Duration, Instant};

use crate::error::ProvisionError;

/// Default per-operation ceiling for device round-trips.
pub const DEFAULT_OP_TIMEOUT_SECS: u64 = 30;
/// Ceiling for the device-side activation-info build (baseband wait can legitimately be long).
pub const ACTIVATION_INFO_TIMEOUT_SECS: u64 = 180;

/// Run `fut`, logging `enter`/`exit` at info. With `limit`, elapse yields `DeviceOpTimeout`.
/// Callers must never pass secrets in `step`.
pub async fn run_op<T, Fut>(
    step: &str,
    limit: Option<Duration>,
    fut: Fut,
) -> Result<T, ProvisionError>
where
    Fut: Future<Output = Result<T, ProvisionError>>,
{
    tracing::info!(step, "enter");
    let start = Instant::now();
    let result = match limit {
        Some(d) => match tokio::time::timeout(d, fut).await {
            Ok(r) => r,
            Err(_) => {
                tracing::error!(step, secs = d.as_secs(), "TIMED OUT");
                return Err(ProvisionError::DeviceOpTimeout {
                    step: step.to_owned(),
                    secs: d.as_secs(),
                });
            }
        },
        None => fut.await,
    };
    let ms = start.elapsed().as_millis();
    match &result {
        Ok(_) => tracing::info!(step, ms, "exit ok"),
        Err(e) => tracing::warn!(step, ms, error = %e, "exit err"),
    }
    result
}

#[must_use]
pub fn secs(s: u64) -> Option<Duration> {
    Some(Duration::from_secs(s))
}
