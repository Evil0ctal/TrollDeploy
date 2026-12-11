#![warn(clippy::all, clippy::pedantic)]

pub mod error;
pub mod telemetry;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
