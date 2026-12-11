#![warn(clippy::all, clippy::pedantic)]

pub mod backup;
pub mod error;
pub mod helper;
pub mod telemetry;
pub mod transport;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
