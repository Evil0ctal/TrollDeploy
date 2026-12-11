// SPDX-License-Identifier: MIT
//
// This module is a port of upstream `sparserestore/backup.py` and the
// TrollStore sparse-restore layout from `trollstore.py`
// (JJTech0130/TrollRestore, MIT-licensed).
// Upstream contributors: JJTech, Nathan (verygenericname),
// Mike (TheMasterOfMike), Dhinak G.
// See NOTICE for broader attribution.

//! Sparse-restore bundle builder.
//!
//! Produces a four-file directory (`Manifest.mbdb`, `Status.plist`,
//! `Manifest.plist`, `Info.plist`) plus content files named by
//! `sha1(domain + "-" + path)` (hex), matching upstream `TrollRestore`
//! byte-for-byte except where upstream itself uses the current wall clock
//! (`mtime`, `atime`, `ctime`) or a random inode.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use sha1::{Digest, Sha1};

use crate::backup::mbdb::{FileMode, Mbdb, MbdbRecord};
use crate::error::Result;

/// Default POSIX mode used by upstream for every entry: RWX:RX:RX (0o755).
fn default_mode() -> FileMode {
    FileMode::S_IRUSR
        | FileMode::S_IWUSR
        | FileMode::S_IXUSR
        | FileMode::S_IRGRP
        | FileMode::S_IXGRP
        | FileMode::S_IROTH
        | FileMode::S_IXOTH
}

/// `BackupKeyBag` blob embedded verbatim from upstream
/// `sparserestore/backup.py`.
///
/// Upstream MIT credit: `JJTech`, Nathan (`verygenericname`),
/// Mike (`TheMasterOfMike`), Dhinak G.
const BACKUP_KEY_BAG_B64: &str = "\
    VkVSUwAAAAQAAAAFVFlQRQAAAAQAAAABVVVJRAAAABDud41d1b9NBICR1BH9JfVtSE1D\
    SwAAACgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAV1JBUAAA\
    AAQAAAAAU0FMVAAAABRY5Ne2bthGQ5rf4O3gikep1e6tZUlURVIAAAAEAAAnEFVVSUQA\
    AAAQB7R8awiGR9aba1UuVahGPENMQVMAAAAEAAAAAVdSQVAAAAAEAAAAAktUWVAAAAAE\
    AAAAAFdQS1kAAAAoN3kQAJloFg+ukEUY+v5P+dhc/Welw/oucsyS40UBh67ZHef5ZMk9\
    UVVVSUQAAAAQgd0cg0hSTgaxR3PVUbcEkUNMQVMAAAAEAAAAAldSQVAAAAAEAAAAAktU\
    WVAAAAAEAAAAAFdQS1kAAAAoMiQTXx0SJlyrGJzdKZQ+SfL124w+2Tf/3d1R2i9yNj9z\
    ZCHNJhnorVVVSUQAAAAQf7JFQiBOS12JDD7qwKNTSkNMQVMAAAAEAAAAA1dSQVAAAAAE\
    AAAAAktUWVAAAAAEAAAAAFdQS1kAAAAoSEelorROJA46ZUdwDHhMKiRguQyqHukotrxh\
    jIfqiZ5ESBXX9txi51VVSUQAAAAQfF0G/837QLq01xH9+66vx0NMQVMAAAAEAAAABFdS\
    QVAAAAAEAAAAAktUWVAAAAAEAAAAAFdQS1kAAAAol0BvFhd5bu4Hr75XqzNf4g0fMqZA\
    ie6OxI+x/pgm6Y95XW17N+ZIDVVVSUQAAAAQimkT2dp1QeadMu1KhJKNTUNMQVMAAAAE\
    AAAABVdSQVAAAAAEAAAAA0tUWVAAAAAEAAAAAFdQS1kAAAAo2N2DZarQ6GPoWRgTiy/t\
    djKArOqTaH0tPSG9KLbIjGTOcLodhx23xFVVSUQAAAAQQV37JVZHQFiKpoNiGmT6+ENM\
    QVMAAAAEAAAABldSQVAAAAAEAAAAA0tUWVAAAAAEAAAAAFdQS1kAAAAofe2QSvDC2cV7\
    Etk4fSBbgqDx5ne/z1VHwmJ6NdVrTyWi80Sy869DM1VVSUQAAAAQFzkdH+VgSOmTj3yE\
    cfWmMUNMQVMAAAAEAAAAB1dSQVAAAAAEAAAAA0tUWVAAAAAEAAAAAFdQS1kAAAAo7kLY\
    PQ/DnHBERGpaz37eyntIX/XzovsS0mpHW3SoHvrb9RBgOB+WblVVSUQAAAAQEBpgKOz9\
    Tni8F9kmSXd0sENMQVMAAAAEAAAACFdSQVAAAAAEAAAAA0tUWVAAAAAEAAAAAFdQS1kA\
    AAAo5mxVoyNFgPMzphYhm1VG8Fhsin/xX+r6mCd9gByF5SxeolAIT/ICF1VVSUQAAAAQ\
    rfKB2uPSQtWh82yx6w4BoUNMQVMAAAAEAAAACVdSQVAAAAAEAAAAA0tUWVAAAAAEAAAA\
    AFdQS1kAAAAo5iayZBwcRa1c1MMx7vh6lOYux3oDI/bdxFCW1WHCQR/Ub1MOv+QaYFVV\
    SUQAAAAQiLXvK3qvQza/mea5inss/0NMQVMAAAAEAAAACldSQVAAAAAEAAAAA0tUWVAA\
    AAAEAAAAAFdQS1kAAAAoD2wHX7KriEe1E31z7SQ7/+AVymcpARMYnQgegtZD0Mq2U55u\
    xwNr2FVVSUQAAAAQ/Q9feZxLS++qSe/a4emRRENMQVMAAAAEAAAAC1dSQVAAAAAEAAAA\
    A0tUWVAAAAAEAAAAAFdQS1kAAAAocYda2jyYzzSKggRPw/qgh6QPESlkZedgDUKpTr4Z\
    Z8FDgd7YoALY1g==";

fn backup_key_bag_bytes() -> Vec<u8> {
    let cleaned: String = BACKUP_KEY_BAG_B64
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .expect("BackupKeyBag base64 is a compile-time constant")
}

/// Current wall-clock seconds since the UNIX epoch, saturating at `u32::MAX`
/// (year 2106). Matches upstream's `int(datetime.now().timestamp())`.
fn now_secs_u32() -> u32 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    u32::try_from(secs).unwrap_or(u32::MAX)
}

/// One file, directory, or symlink inside a sparse-restore bundle.
#[derive(Debug, Clone)]
pub enum BackupFile {
    /// Regular file.
    Concrete {
        domain: String,
        path: String,
        contents: Vec<u8>,
        owner: u32,
        group: u32,
        mode: FileMode,
        /// When `None`, a random 64-bit inode is generated on encode.
        inode: Option<u64>,
    },
    /// Directory. Inode is not respected for directories (upstream sets 0).
    Directory {
        domain: String,
        path: String,
        owner: u32,
        group: u32,
        mode: FileMode,
    },
    /// Symbolic link pointing at `target`.
    SymbolicLink {
        domain: String,
        path: String,
        target: String,
        owner: u32,
        group: u32,
        mode: FileMode,
        /// When `None`, a random 64-bit inode is generated on encode.
        inode: Option<u64>,
    },
}

impl BackupFile {
    /// Short-hand regular file with sane defaults (mode 0o755, uid/gid 0).
    #[must_use]
    pub fn concrete(domain: impl Into<String>, path: impl Into<String>, contents: Vec<u8>) -> Self {
        BackupFile::Concrete {
            domain: domain.into(),
            path: path.into(),
            contents,
            owner: 0,
            group: 0,
            mode: default_mode(),
            inode: None,
        }
    }

    /// Short-hand directory with sane defaults.
    #[must_use]
    pub fn directory(domain: impl Into<String>, path: impl Into<String>) -> Self {
        BackupFile::Directory {
            domain: domain.into(),
            path: path.into(),
            owner: 0,
            group: 0,
            mode: default_mode(),
        }
    }

    /// Domain this entry lives in.
    #[must_use]
    pub fn domain(&self) -> &str {
        match self {
            BackupFile::Concrete { domain, .. }
            | BackupFile::Directory { domain, .. }
            | BackupFile::SymbolicLink { domain, .. } => domain,
        }
    }

    /// Path within the domain.
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            BackupFile::Concrete { path, .. }
            | BackupFile::Directory { path, .. }
            | BackupFile::SymbolicLink { path, .. } => path,
        }
    }

    /// Lower this entry to its MBDB record representation.
    ///
    /// Random inodes (for `Concrete` / `SymbolicLink` with `inode: None`)
    /// are generated via `rand::random::<u64>()` on every call, matching
    /// upstream `random.randbytes(8)` semantics.
    #[must_use]
    pub fn to_record(&self) -> MbdbRecord {
        let now = now_secs_u32();
        match self {
            BackupFile::Concrete {
                domain,
                path,
                contents,
                owner,
                group,
                mode,
                inode,
            } => {
                let hash = Sha1::digest(contents).to_vec();
                MbdbRecord {
                    domain: domain.clone(),
                    filename: path.clone(),
                    link: String::new(),
                    hash,
                    key: Vec::new(),
                    mode: *mode | FileMode::S_IFREG,
                    inode: inode.unwrap_or_else(rand::random),
                    user_id: *owner,
                    group_id: *group,
                    mtime: now,
                    atime: now,
                    ctime: now,
                    size: contents.len() as u64,
                    flags: 4,
                    properties: Vec::new(),
                }
            }
            BackupFile::Directory {
                domain,
                path,
                owner,
                group,
                mode,
            } => MbdbRecord {
                domain: domain.clone(),
                filename: path.clone(),
                link: String::new(),
                hash: Vec::new(),
                key: Vec::new(),
                mode: *mode | FileMode::S_IFDIR,
                // inode is not respected for directories
                inode: 0,
                user_id: *owner,
                group_id: *group,
                mtime: now,
                atime: now,
                ctime: now,
                size: 0,
                flags: 4,
                properties: Vec::new(),
            },
            BackupFile::SymbolicLink {
                domain,
                path,
                target,
                owner,
                group,
                mode,
                inode,
            } => MbdbRecord {
                domain: domain.clone(),
                filename: path.clone(),
                link: target.clone(),
                hash: Vec::new(),
                key: Vec::new(),
                mode: *mode | FileMode::S_IFLNK,
                inode: inode.unwrap_or_else(rand::random),
                user_id: *owner,
                group_id: *group,
                mtime: now,
                atime: now,
                ctime: now,
                size: 0,
                flags: 4,
                properties: Vec::new(),
            },
        }
    }
}

/// A sparse-restore bundle: an ordered list of entries.
#[derive(Debug, Clone, Default)]
pub struct Backup {
    pub files: Vec<BackupFile>,
}

/// Hex-encoded `sha1(domain + "-" + path)`, the on-disk name for a
/// concrete-file's payload inside a sparse-restore bundle.
fn content_filename(domain: &str, path: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(domain.as_bytes());
    hasher.update(b"-");
    hasher.update(path.as_bytes());
    hex::encode(hasher.finalize())
}

fn status_plist_bytes() -> Result<Vec<u8>> {
    let mut d = plist::Dictionary::new();
    d.insert("BackupState".into(), plist::Value::String("new".into()));
    d.insert(
        "Date".into(),
        plist::Value::Date(plist::Date::from(UNIX_EPOCH)),
    );
    d.insert("IsFullBackup".into(), plist::Value::Boolean(false));
    d.insert(
        "SnapshotState".into(),
        plist::Value::String("finished".into()),
    );
    d.insert(
        "UUID".into(),
        plist::Value::String("00000000-0000-0000-0000-000000000000".into()),
    );
    d.insert("Version".into(), plist::Value::String("2.4".into()));
    let mut out = Vec::new();
    plist::Value::Dictionary(d).to_writer_xml(&mut out)?;
    Ok(out)
}

fn manifest_plist_bytes() -> Result<Vec<u8>> {
    let mut d = plist::Dictionary::new();
    d.insert(
        "BackupKeyBag".into(),
        plist::Value::Data(backup_key_bag_bytes()),
    );
    d.insert(
        "Lockdown".into(),
        plist::Value::Dictionary(plist::Dictionary::new()),
    );
    d.insert(
        "SystemDomainsVersion".into(),
        plist::Value::String("20.0".into()),
    );
    d.insert("Version".into(), plist::Value::String("9.1".into()));
    let mut out = Vec::new();
    plist::Value::Dictionary(d).to_writer_xml(&mut out)?;
    Ok(out)
}

fn info_plist_bytes() -> Result<Vec<u8>> {
    let mut out = Vec::new();
    plist::Value::Dictionary(plist::Dictionary::new()).to_writer_xml(&mut out)?;
    Ok(out)
}

impl Backup {
    /// Write the four bundle metadata files plus one payload file per
    /// `Concrete` entry into `dir`. `dir` must already exist.
    ///
    /// # Errors
    ///
    /// Returns [`crate::error::Error::Io`] on filesystem failure, or
    /// [`crate::error::Error::Plist`] if any of the plists fail to encode.
    pub fn write_to_directory(&self, dir: &Path) -> Result<()> {
        // Payload files first, to mirror upstream's write order.
        for file in &self.files {
            if let BackupFile::Concrete {
                domain,
                path,
                contents,
                ..
            } = file
            {
                let name = content_filename(domain, path);
                std::fs::write(dir.join(name), contents)?;
            }
        }

        let records: Vec<MbdbRecord> = self.files.iter().map(BackupFile::to_record).collect();
        let mbdb = Mbdb { records };
        std::fs::write(dir.join("Manifest.mbdb"), mbdb.to_bytes())?;

        std::fs::write(dir.join("Status.plist"), status_plist_bytes()?)?;
        std::fs::write(dir.join("Manifest.plist"), manifest_plist_bytes()?)?;
        std::fs::write(dir.join("Info.plist"), info_plist_bytes()?)?;
        Ok(())
    }

    /// Reconstruct the exact 8-entry sparse-restore layout from upstream
    /// `trollstore.py` lines 100-129, with `app_name` and `container_uuid`
    /// substituted for the removable app being displaced.
    ///
    /// `app_name` is expected to include the trailing `.app` suffix. The
    /// binary name inside the bundle is derived by stripping that suffix
    /// (upstream: `app.split('.')[0]`).
    #[must_use]
    pub fn trollstore_helper(helper_bytes: &[u8], app_name: &str, container_uuid: &str) -> Self {
        let bin_name = app_name.split('.').next().unwrap_or(app_name);
        let app_dir_domain = format!(
            "SysContainerDomain-../../../../../../../../var/backup/var/containers/Bundle/Application/{container_uuid}/{app_name}"
        );
        let bin_file_domain = format!(
            "SysContainerDomain-../../../../../../../../var/backup/var/containers/Bundle/Application/{container_uuid}/{app_name}/{bin_name}"
        );

        let files = vec![
            BackupFile::directory("RootDomain", ""),
            BackupFile::directory("RootDomain", "Library"),
            BackupFile::directory("RootDomain", "Library/Preferences"),
            BackupFile::Concrete {
                domain: "RootDomain".into(),
                path: "Library/Preferences/temp".into(),
                contents: helper_bytes.to_vec(),
                owner: 33,
                group: 33,
                mode: default_mode(),
                inode: Some(0),
            },
            BackupFile::Directory {
                domain: app_dir_domain,
                path: String::new(),
                owner: 33,
                group: 33,
                mode: default_mode(),
            },
            BackupFile::Concrete {
                domain: bin_file_domain,
                path: String::new(),
                contents: Vec::new(),
                owner: 33,
                group: 33,
                mode: default_mode(),
                inode: Some(0),
            },
            // Break the hard link.
            BackupFile::Concrete {
                domain:
                    "SysContainerDomain-../../../../../../../../var/.backup.i/var/root/Library/Preferences/temp"
                        .into(),
                path: String::new(),
                contents: Vec::new(),
                owner: 501,
                group: 501,
                mode: default_mode(),
                inode: None,
            },
            BackupFile::Concrete {
                domain: "SysContainerDomain-../../../../../../../../crash_on_purpose".into(),
                path: String::new(),
                contents: Vec::new(),
                owner: 0,
                group: 0,
                mode: default_mode(),
                inode: None,
            },
        ];

        Backup { files }
    }
}

#[cfg(test)]
mod tests {
    use super::{backup_key_bag_bytes, content_filename, Backup, BackupFile};

    #[test]
    fn content_filename_matches_sha1_hex() {
        // sha1("RootDomain-Library/Preferences/temp")
        let got = content_filename("RootDomain", "Library/Preferences/temp");
        assert_eq!(got.len(), 40);
        assert!(got.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn backup_key_bag_decodes() {
        let bytes = backup_key_bag_bytes();
        // Upstream blob begins with the TLV `VERS` tag.
        assert_eq!(&bytes[..4], b"VERS");
        // 1336 bytes per the upstream base64 blob (whitespace stripped).
        assert_eq!(bytes.len(), 1336);
    }

    #[test]
    fn trollstore_helper_substitutes_app_name() {
        let b = Backup::trollstore_helper(b"x", "Tips.app", "ABCD-EFGH");
        // Fifth entry (index 4) is the directory whose domain embeds the UUID + app.
        let dir = &b.files[4];
        assert!(dir.domain().contains("ABCD-EFGH"));
        assert!(dir.domain().ends_with("Tips.app"));
        // Sixth entry (index 5) is the binary file whose path ends in /Tips.
        let bin = &b.files[5];
        assert!(bin.domain().ends_with("Tips.app/Tips"));
    }

    #[test]
    fn to_record_sets_file_mode_bits() {
        let f = BackupFile::concrete("RootDomain", "a/b", b"hi".to_vec());
        let r = f.to_record();
        assert!(r.mode.contains(crate::backup::mbdb::FileMode::S_IFREG));
    }
}
