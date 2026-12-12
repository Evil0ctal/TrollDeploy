use trolldeploy_core::backup::bundle::Backup;

#[test]
fn trollstore_helper_has_eight_entries() {
    let b = Backup::trollstore_helper(b"\x7fELF", "Tips.app", "DEAD-BEEF");
    assert_eq!(b.files.len(), 8);
}

#[test]
fn trollstore_helper_writes_sparse_bundle() {
    let tmp = tempfile::tempdir().unwrap();
    let b = Backup::trollstore_helper(b"helper-body", "Tips.app", "DEAD-BEEF");
    b.write_to_directory(tmp.path()).unwrap();
    for name in [
        "Manifest.mbdb",
        "Status.plist",
        "Manifest.plist",
        "Info.plist",
    ] {
        assert!(tmp.path().join(name).exists(), "{name} missing");
    }
    // The helper content must land in a sha1(domain+"-"+path)-named file.
    let hash = {
        use sha1::{Digest, Sha1};
        let d = Sha1::new()
            .chain_update("RootDomain-Library/Preferences/temp")
            .finalize();
        hex::encode(d)
    };
    assert!(tmp.path().join(hash).exists());
}
