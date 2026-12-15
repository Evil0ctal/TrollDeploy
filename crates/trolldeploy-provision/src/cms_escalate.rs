//! Pure-Rust CMS signer for the signed-Escalate fallback (der 0.7 / cms 0.2.3 only;
//! never mix with the der 0.8 types used by `supervision::to_p12`).

use cms::builder::{SignedDataBuilder, SignerInfoBuilder};
use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::signed_data::{EncapsulatedContentInfo, SignerIdentifier};
use der::asn1::OctetString;
use der::{Any, Decode, Encode, Tag};
use rsa::pkcs1v15::{Signature, SigningKey};
use rsa::pkcs8::DecodePrivateKey;
use sha2::Sha256;
use spki::AlgorithmIdentifierOwned;
use x509_cert::Certificate;

use crate::error::ProvisionError;

fn err(stage: &str, e: impl std::fmt::Display) -> ProvisionError {
    ProvisionError::CmsSign(format!("{stage}: {e}"))
}

/// Sign the device `Challenge` into a DER PKCS#7 `SignedData` (attached content, SHA-256,
/// RSA PKCS#1 v1.5, supervisor cert embedded, `IssuerAndSerialNumber` signer id).
pub fn sign_challenge(
    challenge: &[u8],
    cert_der: &[u8],
    key_pkcs8_der: &[u8],
) -> Result<Vec<u8>, ProvisionError> {
    let cert = Certificate::from_der(cert_der).map_err(|e| err("parse certificate", e))?;
    let key = rsa::RsaPrivateKey::from_pkcs8_der(key_pkcs8_der)
        .map_err(|_| ProvisionError::CmsSign("parse private key".into()))?;

    let octets = OctetString::new(challenge).map_err(|e| err("challenge", e))?;
    let content = EncapsulatedContentInfo {
        econtent_type: const_oid::db::rfc5911::ID_DATA,
        econtent: Some(
            Any::new(
                Tag::OctetString,
                octets.to_der().map_err(|e| err("challenge", e))?,
            )
            .map_err(|e| err("challenge", e))?,
        ),
    };
    let sha256 = AlgorithmIdentifierOwned {
        oid: const_oid::db::rfc5912::ID_SHA_256,
        parameters: None,
    };
    let sid = SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
        issuer: cert.tbs_certificate.issuer.clone(),
        serial_number: cert.tbs_certificate.serial_number.clone(),
    });
    let signer = SigningKey::<Sha256>::new(key);
    let sib = SignerInfoBuilder::new(&signer, sid, sha256.clone(), &content, None)
        .map_err(|e| err("signer info", e))?;
    let ci = SignedDataBuilder::new(&content)
        .add_digest_algorithm(sha256)
        .map_err(|e| err("digest algorithm", e))?
        .add_certificate(CertificateChoices::Certificate(cert))
        .map_err(|e| err("certificate", e))?
        .add_signer_info::<SigningKey<Sha256>, Signature>(sib)
        .map_err(|e| err("add signer", e))?
        .build()
        .map_err(|e| err("build", e))?;
    ci.to_der().map_err(|e| err("encode", e))
}
