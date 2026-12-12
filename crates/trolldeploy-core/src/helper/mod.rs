//! Resolves the pinned `TrollStore` persistence helper binary.
//!
//! Resolution order: explicit path, on-disk cache keyed by pinned hash,
//! then download from the pinned release URL. All paths except an explicit
//! path with `allow_unverified` are SHA-256 verified.

pub(crate) mod pinned;
pub mod probe;

use std::fmt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use pinned::{PINNED_SHA256_HEX, PINNED_TAG, PINNED_URL};

/// Raw helper bytes. `Debug` prints only the length.
pub struct HelperBytes(pub Vec<u8>);

impl fmt::Debug for HelperBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HelperBytes({} bytes)", self.0.len())
    }
}

/// Cache location: `<cache_dir>/trolldeploy/helper/<pinned-sha256>.bin`.
#[must_use]
pub fn cache_path() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("trolldeploy")
        .join("helper")
        .join(format!("{PINNED_SHA256_HEX}.bin"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn verify(bytes: Vec<u8>) -> Result<HelperBytes> {
    let got = sha256_hex(&bytes);
    if got == PINNED_SHA256_HEX {
        Ok(HelperBytes(bytes))
    } else {
        Err(Error::HelperMismatch {
            expected_sha256: PINNED_SHA256_HEX.to_owned(),
            got_sha256: got,
        })
    }
}

fn write_cache(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)
}

/// Resolve the helper bytes.
///
/// # Errors
/// Returns [`Error::Io`] on unreadable explicit paths, [`Error::Http`] on
/// download failure, and [`Error::HelperMismatch`] when the SHA-256 differs
/// from the pinned value (unless `allow_unverified` with an explicit path).
pub async fn resolve(explicit: Option<&Path>, allow_unverified: bool) -> Result<HelperBytes> {
    if let Some(path) = explicit {
        let bytes = std::fs::read(path)?;
        return if allow_unverified {
            Ok(HelperBytes(bytes))
        } else {
            verify(bytes)
        };
    }

    let cache = cache_path();
    if let Ok(cached) = std::fs::read(&cache) {
        if let Ok(ok) = verify(cached) {
            return Ok(ok);
        }
        tracing::warn!(path = %cache.display(), "cached helper failed verification; re-downloading");
    }

    tracing::info!(
        tag = PINNED_TAG,
        url = PINNED_URL,
        "downloading pinned helper"
    );
    let bytes = reqwest::Client::new()
        .get(PINNED_URL)
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?
        .to_vec();
    let verified = verify(bytes)?;
    if let Err(e) = write_cache(&cache, &verified.0) {
        tracing::warn!(path = %cache.display(), error = %e, "failed to write helper cache");
    }
    Ok(verified)
}
