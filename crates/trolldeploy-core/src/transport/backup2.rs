//! `MobileBackup2` sparse-restore invocation wrapper.
//!
//! Serializes a [`Backup`] bundle into a temp directory, drives
//! `idevice`'s `MobileBackup2` restore with the sparse-restore options
//! (`system=true, reboot=false, copy=false, source="."`), and maps the
//! resulting error strings onto the crate's [`Error`] taxonomy.
//!
//! The error vocabulary is anchored on upstream `TrollRestore`
//! (`trollstore.py`): a device message containing `"Find My"` means Find
//! My is still enabled on the account and the restore cannot proceed;
//! a message containing `"crash_on_purpose"` is the expected canary
//! signal upstream intentionally triggers to tear the service down once
//! the bundle has been applied, and is therefore treated as success.

use idevice::services::mobilebackup2::{FsBackupDelegate, MobileBackup2Client, RestoreOptions};
use idevice::IdeviceService;

use crate::backup::bundle::Backup;
use crate::error::{Error, Result};
use crate::transport::usbmux::DeviceHandle;

/// Source identifier used for sparse restores: the bundle lives directly
/// inside the temp dir, with no per-UDID subdirectory. `backup_root.join(".")`
/// resolves back to `backup_root` itself.
const SPARSE_RESTORE_SOURCE: &str = ".";

/// Map a MobileBackup2 restore error string onto the crate's error taxonomy.
///
/// * Any message containing `"Find My"` → [`Error::FindMyEnabled`].
/// * Any message containing `"crash_on_purpose"` → `Ok(())`. Upstream's
///   sparse-restore bundle deliberately writes a file whose domain embeds
///   `crash_on_purpose`, which crashes the backup service once the rest
///   of the bundle has been applied; the resulting error is the expected
///   success signal.
/// * Anything else bubbles out as [`Error::Transport`] carrying the raw
///   message verbatim, so the caller can surface it without loss.
///
/// # Errors
/// See the mapping above. This function is pure logic and never panics.
///
/// Visibility: brief 1.7 asked for `pub(crate)` for internal reuse, but the
/// integration test it also prescribes lives outside the crate and must be
/// able to import the symbol. `pub` + `#[doc(hidden)]` keeps the surface
/// out of the public rustdoc while still letting the test reach it.
#[doc(hidden)]
pub fn classify_error(msg: &str) -> Result<()> {
    if msg.contains("Find My") {
        return Err(Error::FindMyEnabled);
    }
    if msg.contains("crash_on_purpose") {
        return Ok(());
    }
    Err(Error::Transport(msg.to_owned()))
}

/// Extract an error description from a `MobileBackup2` final-status plist.
///
/// A non-zero `ErrorCode` in the final response dictionary marks a
/// restore failure. Upstream pymobiledevice3 surfaces the paired
/// `ErrorDescription` string as the exception message; we do the same.
/// When the key is absent we fall back to a synthetic marker so the
/// classifier still has something to match against.
fn error_description(dict: &plist::Dictionary) -> Option<String> {
    let code = dict
        .get("ErrorCode")
        .and_then(plist::Value::as_unsigned_integer);
    let is_err = code.is_some_and(|c| c != 0);
    if !is_err {
        return None;
    }
    let desc = dict
        .get("ErrorDescription")
        .and_then(plist::Value::as_string)
        .map_or_else(
            || {
                format!(
                    "mobilebackup2 restore failed with ErrorCode {}",
                    code.unwrap_or(0)
                )
            },
            str::to_owned,
        );
    Some(desc)
}

/// Serialize `backup` to a temp dir and invoke `MobileBackup2` sparse restore.
///
/// Upstream sparse-restore invariants (`trollstore.py` line 132 + its
/// pinned `sparserestore` module):
/// * `RestoreSystemFiles = true` — the whole point of the technique.
/// * `RestoreShouldReboot = false` — upstream reboots separately through
///   `DiagnosticsService` after classifying the failure.
/// * `RestoreDontCopyBackup = true` (i.e. `copy=false`) — the bundle is
///   fed straight in rather than staged.
/// * `SourceIdentifier = "."` — no per-UDID subdirectory.
///
/// # Errors
/// * [`Error::FindMyEnabled`] if the device rejects the restore because
///   Find My is on.
/// * [`Error::Transport`] for any other `idevice` failure, carrying the
///   raw error string.
/// * [`Error::Io`] if the temp dir or bundle files can't be written.
///
/// A device-reported `crash_on_purpose` error is converted to `Ok(())`.
pub async fn restore_sparse(h: &DeviceHandle, backup: &Backup) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    backup.write_to_directory(tmp.path())?;

    let mut client = MobileBackup2Client::connect(h.provider())
        .await
        .map_err(|e| Error::Transport(format!("mobilebackup2 connect: {e}")))?;

    let options = RestoreOptions::new()
        .with_reboot(false)
        .with_copy(false)
        .with_system_files(true);

    let delegate = FsBackupDelegate;
    // `restore_from_path` is a large future (~34 KiB per clippy); box it so
    // it doesn't bloat the caller's stack frame.
    let result = Box::pin(client.restore_from_path(
        tmp.path(),
        Some(SPARSE_RESTORE_SOURCE),
        Some(options),
        &delegate,
    ))
    .await;

    match result {
        Err(e) => classify_error(&e.to_string()),
        Ok(Some(dict)) => match error_description(&dict) {
            Some(desc) => classify_error(&desc),
            None => Ok(()),
        },
        Ok(None) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::{classify_error, error_description};
    use crate::error::Error;

    #[test]
    fn classify_find_my_before_crash() {
        // A message mentioning both wins Find My, since that is the
        // actionable user-facing condition.
        let msg = "Find My and crash_on_purpose";
        assert!(matches!(classify_error(msg), Err(Error::FindMyEnabled)));
    }

    #[test]
    fn error_description_zero_code_is_none() {
        let mut d = plist::Dictionary::new();
        d.insert("ErrorCode".into(), plist::Value::Integer(0u64.into()));
        d.insert(
            "ErrorDescription".into(),
            plist::Value::String("ignored".into()),
        );
        assert!(error_description(&d).is_none());
    }

    #[test]
    fn error_description_extracts_string() {
        let mut d = plist::Dictionary::new();
        d.insert("ErrorCode".into(), plist::Value::Integer(207u64.into()));
        d.insert(
            "ErrorDescription".into(),
            plist::Value::String("Find My is on".into()),
        );
        assert_eq!(error_description(&d).as_deref(), Some("Find My is on"));
    }

    #[test]
    fn error_description_missing_falls_back() {
        let mut d = plist::Dictionary::new();
        d.insert("ErrorCode".into(), plist::Value::Integer(42u64.into()));
        let out = error_description(&d).expect("non-zero code yields a description");
        assert!(out.contains("42"));
    }
}
