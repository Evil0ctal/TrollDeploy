#![warn(clippy::all, clippy::pedantic)]

pub mod backup;
pub mod config;
pub mod doctor;
pub mod error;
pub mod helper;
pub mod install;
pub mod telemetry;
pub mod transport;
pub mod udid;
pub mod watch;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
