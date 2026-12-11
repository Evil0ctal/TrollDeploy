//! Core error type shared by every `TrollDeploy` module.

/// Errors produced by `trolldeploy-core`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("transport failure: {0}")]
    Transport(String),
    #[error("lockdown failure: {0}")]
    Lockdown(String),
    #[error("{os} {version} ({build}) is not supported")]
    Unsupported {
        os: String,
        version: String,
        build: String,
    },
    #[error("device {udid} is not paired")]
    Unpaired { udid: String },
    #[error("app not found: {name}")]
    AppNotFound { name: String },
    #[error("app is not removable: {name}")]
    AppNotRemovable { name: String },
    #[error("Find My must be disabled before restore")]
    FindMyEnabled,
    #[error("helper SHA-256 mismatch: expected {expected_sha256}, got {got_sha256}")]
    HelperMismatch {
        expected_sha256: String,
        got_sha256: String,
    },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("HTTP error: {0}")]
    Http(String),
    #[error("plist error: {0}")]
    Plist(String),
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Error::Http(e.to_string())
    }
}

impl From<plist::Error> for Error {
    fn from(e: plist::Error) -> Self {
        Error::Plist(e.to_string())
    }
}

/// Crate-wide result alias.
pub type Result<T> = core::result::Result<T, Error>;
