// SPDX-License-Identifier: MIT
//
// This encoder is a byte-exact port of upstream
// `sparserestore/mbdb.py` (JJTech0130/TrollRestore, MIT-licensed).
// Upstream contributors: JJTech, Nathan (verygenericname),
// Mike (TheMasterOfMike), Dhinak G.
// See NOTICE for broader attribution.

//! MBDB (`Manifest.mbdb`) encoder.
//!
//! Layout: `b"mbdb\x05\x00"` header followed by records. All integers are
//! big-endian. Unlike upstream's *decoder*, the encoder never emits the
//! `0xFFFF` "null" length sentinel: empty fields are written as length 0
//! with no payload bytes.

// Octal mode constants mirror upstream's literals and are clearer unseparated.
#![allow(clippy::unreadable_literal)]

use bitflags::bitflags;

bitflags! {
    /// POSIX file mode bits as stored in an MBDB record.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct FileMode: u16 {
        const S_IFIFO  = 0o0010000;
        const S_IFCHR  = 0o0020000;
        const S_IFDIR  = 0o0040000;
        const S_IFBLK  = 0o0060000;
        const S_IFREG  = 0o0100000;
        const S_IFLNK  = 0o0120000;
        const S_IFSOCK = 0o0140000;
        const S_IRUSR  = 0o0000400;
        const S_IWUSR  = 0o0000200;
        const S_IXUSR  = 0o0000100;
        const S_IRGRP  = 0o0000040;
        const S_IWGRP  = 0o0000020;
        const S_IXGRP  = 0o0000010;
        const S_IROTH  = 0o0000004;
        const S_IWOTH  = 0o0000002;
        const S_IXOTH  = 0o0000001;
        const S_ISUID  = 0o0004000;
        const S_ISGID  = 0o0002000;
        const S_ISVTX  = 0o0001000;
    }
}

/// One file/directory entry in an MBDB manifest.
#[derive(Debug, Clone)]
pub struct MbdbRecord {
    pub domain: String,
    pub filename: String,
    pub link: String,
    pub hash: Vec<u8>,
    pub key: Vec<u8>,
    pub mode: FileMode,
    pub inode: u64,
    pub user_id: u32,
    pub group_id: u32,
    pub mtime: u32,
    pub atime: u32,
    pub ctime: u32,
    pub size: u64,
    pub flags: u8,
    pub properties: Vec<(String, String)>,
}

/// A whole MBDB manifest.
#[derive(Debug, Clone)]
pub struct Mbdb {
    pub records: Vec<MbdbRecord>,
}

const HEADER: &[u8; 6] = b"mbdb\x05\x00";

/// Write a 2-byte big-endian length followed by the payload.
///
/// Upstream (Python) raises `OverflowError` when a field exceeds 65535
/// bytes; we panic likewise rather than emit a corrupt manifest.
fn put_lv(out: &mut Vec<u8>, bytes: &[u8]) {
    let len = u16::try_from(bytes.len()).expect("MBDB field longer than 65535 bytes");
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(bytes);
}

impl MbdbRecord {
    /// Encode this record.
    ///
    /// # Panics
    ///
    /// Panics if any variable-length field exceeds 65535 bytes or there are
    /// more than 255 properties (both are unrepresentable in the format).
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut d = Vec::new();
        put_lv(&mut d, self.domain.as_bytes());
        put_lv(&mut d, self.filename.as_bytes());
        put_lv(&mut d, self.link.as_bytes());
        put_lv(&mut d, &self.hash);
        put_lv(&mut d, &self.key);
        d.extend_from_slice(&self.mode.bits().to_be_bytes());
        d.extend_from_slice(&self.inode.to_be_bytes());
        d.extend_from_slice(&self.user_id.to_be_bytes());
        d.extend_from_slice(&self.group_id.to_be_bytes());
        d.extend_from_slice(&self.mtime.to_be_bytes());
        d.extend_from_slice(&self.atime.to_be_bytes());
        d.extend_from_slice(&self.ctime.to_be_bytes());
        d.extend_from_slice(&self.size.to_be_bytes());
        d.push(self.flags);
        d.push(u8::try_from(self.properties.len()).expect("MBDB: more than 255 properties"));
        for (name, value) in &self.properties {
            put_lv(&mut d, name.as_bytes());
            put_lv(&mut d, value.as_bytes());
        }
        d
    }
}

impl Mbdb {
    /// Encode the manifest: header followed by every record.
    ///
    /// # Panics
    ///
    /// See [`MbdbRecord::to_bytes`].
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut d = HEADER.to_vec();
        for record in &self.records {
            d.extend_from_slice(&record.to_bytes());
        }
        d
    }
}
