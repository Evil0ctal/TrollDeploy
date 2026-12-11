use sha1::{Digest, Sha1};
use trolldeploy_core::backup::mbdb::{FileMode, Mbdb, MbdbRecord};

fn default_mode() -> FileMode {
    FileMode::S_IRUSR
        | FileMode::S_IWUSR
        | FileMode::S_IXUSR
        | FileMode::S_IRGRP
        | FileMode::S_IXGRP
        | FileMode::S_IROTH
        | FileMode::S_IXOTH
}

fn single_file_record() -> MbdbRecord {
    MbdbRecord {
        domain: "RootDomain".into(),
        filename: "Library/Preferences/temp".into(),
        link: String::new(),
        hash: Sha1::digest(b"").to_vec(),
        key: Vec::new(),
        mode: default_mode() | FileMode::S_IFREG,
        inode: 0x0102_0304_0506_0708,
        user_id: 33,
        group_id: 33,
        mtime: 0,
        atime: 0,
        ctime: 0,
        size: 0,
        flags: 4,
        properties: Vec::new(),
    }
}

fn with_properties_record() -> MbdbRecord {
    MbdbRecord {
        domain: "SysContainerDomain-/example/path".into(),
        filename: String::new(),
        link: String::new(),
        hash: Vec::new(),
        key: Vec::new(),
        mode: default_mode() | FileMode::S_IFDIR,
        inode: 0,
        user_id: 501,
        group_id: 501,
        mtime: 0,
        atime: 0,
        ctime: 0,
        size: 0,
        flags: 4,
        properties: vec![("foo".into(), "bar".into()), ("key".into(), "value".into())],
    }
}

#[test]
fn single_file_matches_python_golden() {
    let got = Mbdb {
        records: vec![single_file_record()],
    }
    .to_bytes();
    let golden = std::fs::read("tests/fixtures/mbdb/single_file.mbdb").unwrap();
    assert_eq!(got, golden, "mbdb encoder diverged from upstream Python");
}

#[test]
fn with_properties_matches_python_golden() {
    let got = Mbdb {
        records: vec![with_properties_record()],
    }
    .to_bytes();
    let golden = std::fs::read("tests/fixtures/mbdb/with_properties.mbdb").unwrap();
    assert_eq!(got, golden, "mbdb encoder diverged from upstream Python");
}
