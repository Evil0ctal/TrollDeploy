#![cfg(feature = "test-support")]
use trolldeploy_provision::supervision::SigAlg;
use trolldeploy_provision::types::{
    MemoryStore, SecretStore, SupervisionIdentity, SUPERVISION_KEYCHAIN_ACCOUNT,
};
use x509_cert::der::{Decode, Encode};
use x509_cert::ext::pkix::{BasicConstraints, ExtendedKeyUsage, KeyUsage, KeyUsages};
use x509_cert::Certificate;

fn ext<'a, T: Decode<'a>>(c: &'a Certificate, oid: &str) -> T {
    let e = c
        .tbs_certificate
        .extensions
        .as_ref()
        .unwrap()
        .iter()
        .find(|e| e.extn_id.to_string() == oid)
        .unwrap_or_else(|| panic!("missing ext {oid}"));
    T::from_der(e.extn_value.as_bytes()).unwrap()
}

#[test]
fn generated_cert_reparses_with_expected_ku_eku_ca_validity_rsa2048() {
    let id = SupervisionIdentity::generate("TrollDeploy Test", "Org", SigAlg::Sha256).unwrap();
    let c = Certificate::from_der(&id.cert_der).unwrap();
    let ku: KeyUsage = ext(&c, "2.5.29.15");
    assert!(ku.0.contains(KeyUsages::DigitalSignature));
    assert!(ku.0.contains(KeyUsages::KeyCertSign));
    let eku: ExtendedKeyUsage = ext(&c, "2.5.29.37");
    let oids: Vec<String> = eku.0.iter().map(|o| o.to_string()).collect();
    assert!(oids.contains(&"1.3.6.1.5.5.7.3.1".to_string()));
    assert!(oids.contains(&"1.3.6.1.5.5.7.3.2".to_string()));
    let bc: BasicConstraints = ext(&c, "2.5.29.19");
    assert!(bc.ca);
    assert_eq!(c.tbs_certificate.issuer, c.tbs_certificate.subject);
    let nb = c
        .tbs_certificate
        .validity
        .not_before
        .to_unix_duration()
        .as_secs();
    let na = c
        .tbs_certificate
        .validity
        .not_after
        .to_unix_duration()
        .as_secs();
    let days = (na - nb) / 86400;
    assert!((3650..=3652).contains(&days), "validity days {days}");
    let spki = c.tbs_certificate.subject_public_key_info.to_der().unwrap();
    use rsa::pkcs8::DecodePublicKey;
    use rsa::traits::PublicKeyParts;
    let pk = rsa::RsaPublicKey::from_public_key_der(&spki).unwrap();
    assert_eq!(pk.size() * 8, 2048);
    assert_eq!(
        c.signature_algorithm.oid.to_string(),
        "1.2.840.113549.1.1.11"
    );
}

#[test]
fn cert_for_cloud_config_single_data_leaf() {
    let id = SupervisionIdentity::generate("T", "Org", SigAlg::Sha256).unwrap();
    match id.cert_for_cloud_config() {
        plist::Value::Array(a) => {
            assert_eq!(a.len(), 1);
            assert_eq!(a[0].as_data().unwrap(), id.cert_der.as_slice());
        }
        v => panic!("not array: {v:?}"),
    }
}

#[test]
fn to_p12_roundtrips() {
    let id = SupervisionIdentity::generate("T", "Org", SigAlg::Sha256).unwrap();
    let p12 = id.to_p12("pw").unwrap();
    let ks = p12_keystore::KeyStore::from_pkcs12(&p12, "pw", Default::default()).unwrap();
    let (_, chain) = ks.private_key_chain().expect("chain");
    assert_eq!(chain.certs()[0].as_der(), id.cert_der.as_slice());
    assert_eq!(chain.key().as_der(), id.key_pkcs8_der.as_slice());
    assert!(p12_keystore::KeyStore::from_pkcs12(&p12, "bad", Default::default()).is_err());
}

#[test]
fn load_or_create_persists_and_reuses() {
    let mut store = MemoryStore::new();
    let a = SupervisionIdentity::load_or_create(&mut store, "Org", SigAlg::Sha256).unwrap();
    assert!(store.get(SUPERVISION_KEYCHAIN_ACCOUNT).unwrap().is_some());
    let b = SupervisionIdentity::load_or_create(&mut store, "Org", SigAlg::Sha256).unwrap();
    assert_eq!(a.cert_der, b.cert_der);
    assert_eq!(a.key_pkcs8_der, b.key_pkcs8_der);
}

#[test]
fn sha512_variant_signs_with_sha512() {
    let id = SupervisionIdentity::generate("T", "Org", SigAlg::Sha512).unwrap();
    let c = Certificate::from_der(&id.cert_der).unwrap();
    assert_eq!(
        c.signature_algorithm.oid.to_string(),
        "1.2.840.113549.1.1.13"
    );
}
