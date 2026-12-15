#![cfg(feature = "signed-escalate")]
use cms::signed_data::SignedData;
use der::{Decode, Encode};
use trolldeploy_provision::cms_escalate::sign_challenge;
use trolldeploy_provision::supervision::SigAlg;
use trolldeploy_provision::types::SupervisionIdentity;

const SHA256_OID: &str = "2.16.840.1.101.3.4.2.1";

#[test]
fn sign_challenge_produces_parseable_pkcs7() {
    let id = SupervisionIdentity::generate("TrollDeploy Test", "Org", SigAlg::Sha256).unwrap();
    let challenge = b"fixed-challenge-bytes-0123456789";
    let der = sign_challenge(challenge, &id.cert_der, &id.key_pkcs8_der).unwrap();

    let ci = cms::content_info::ContentInfo::from_der(&der).unwrap();
    assert_eq!(ci.content_type.to_string(), "1.2.840.113549.1.7.2");
    let sd: SignedData = ci.content.decode_as().unwrap();
    assert_eq!(sd.signer_infos.0.len(), 1);
    let si = sd.signer_infos.0.get(0).unwrap();
    assert_eq!(si.digest_alg.oid.to_string(), SHA256_OID);
    // attached content
    assert!(sd.encap_content_info.econtent.is_some());
    // embedded cert equals the supervisor cert
    let certs = sd.certificates.as_ref().unwrap();
    assert_eq!(certs.0.len(), 1);
    let cms::cert::CertificateChoices::Certificate(c) = certs.0.get(0).unwrap() else {
        panic!("expected plain certificate")
    };
    assert_eq!(c.to_der().unwrap(), id.cert_der);
}

#[test]
fn sign_challenge_rejects_garbage_inputs() {
    assert!(sign_challenge(b"x", b"not a cert", b"not a key").is_err());
}

#[test]
fn openssl_roundtrip_if_available() {
    use std::process::Command;
    if Command::new("openssl").arg("version").output().is_err() {
        eprintln!("skip: openssl not on PATH");
        return;
    }
    let id = SupervisionIdentity::generate("TrollDeploy Test", "Org", SigAlg::Sha256).unwrap();
    let der = sign_challenge(b"challenge", &id.cert_der, &id.key_pkcs8_der).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("s.der");
    std::fs::write(&f, der).unwrap();
    let out = Command::new("openssl")
        .args(["smime", "-verify", "-noverify", "-inform", "DER", "-in"])
        .arg(&f)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
