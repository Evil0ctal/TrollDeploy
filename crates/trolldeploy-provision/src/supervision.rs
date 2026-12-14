//! Pure-Rust self-signed supervision identity (no OpenSSL, no C).
//!
//! RSA keygen via RustCrypto `rsa` (ring cannot generate RSA), signing via ring through rcgen.

use rand::RngCore;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SerialNumber, PKCS_RSA_SHA256, PKCS_RSA_SHA512,
};
use rsa::pkcs8::EncodePrivateKey;
use rsa::RsaPrivateKey;
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};

use crate::error::ProvisionError;
use crate::types::{SecretStore, SupervisionIdentity, SUPERVISION_KEYCHAIN_ACCOUNT};

const RSA_BITS: usize = 2048;
const VALIDITY_DAYS: i64 = 3650;
const P12_FRIENDLY_NAME: &str = "TrollDeploy Supervision";

/// Certificate signature algorithm (RSA with SHA-256 or SHA-512).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SigAlg {
    #[default]
    Sha256,
    Sha512,
}

fn err(e: impl std::fmt::Display) -> ProvisionError {
    ProvisionError::SupervisionIdentity(e.to_string())
}

#[derive(Serialize, Deserialize)]
struct StoredIdentity {
    cert_der: String,
    key_pkcs8_der: String,
}

impl SupervisionIdentity {
    /// Generate a fresh self-signed supervision identity.
    pub fn generate(
        common_name: &str,
        organization: &str,
        sig: SigAlg,
    ) -> Result<Self, ProvisionError> {
        let mut rng = rand::rngs::OsRng;
        let sk = RsaPrivateKey::new(&mut rng, RSA_BITS).map_err(err)?;
        let pkcs8 = sk.to_pkcs8_der().map_err(err)?;
        let key_pkcs8_der = pkcs8.as_bytes().to_vec();
        let pk = rustls_pki_types::PrivatePkcs8KeyDer::from(key_pkcs8_der.as_slice());
        let alg = match sig {
            SigAlg::Sha256 => &PKCS_RSA_SHA256,
            SigAlg::Sha512 => &PKCS_RSA_SHA512,
        };
        let kp = KeyPair::from_pkcs8_der_and_sign_algo(&pk, alg).map_err(err)?;

        let mut p = CertificateParams::default();
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, common_name);
        p.distinguished_name = dn;
        let now = OffsetDateTime::now_utc();
        p.not_before = now - Duration::days(1);
        p.not_after = now + Duration::days(VALIDITY_DAYS);
        let mut serial = [0u8; 20];
        rng.fill_bytes(&mut serial);
        serial[0] &= 0x7f; // MSB clear: positive, ~159-bit
        p.serial_number = Some(SerialNumber::from(serial.to_vec()));
        p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        p.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
        ];
        p.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ServerAuth,
            ExtendedKeyUsagePurpose::ClientAuth,
        ];
        let cert = p.self_signed(&kp).map_err(err)?;
        Ok(Self {
            cert_der: cert.der().to_vec(),
            key_pkcs8_der,
            organization: organization.to_owned(),
        })
    }

    /// `SupervisorHostCertificates` value: the leaf DER only (the key never leaves the host).
    pub fn cert_for_cloud_config(&self) -> plist::Value {
        plist::Value::Array(vec![plist::Value::Data(self.cert_der.clone())])
    }

    /// PKCS#12 bundle (PBES2/AES-256 + HMAC-SHA256) for host-side storage.
    pub fn to_p12(&self, password: &str) -> Result<Vec<u8>, ProvisionError> {
        use p12_keystore::{
            Certificate, EncryptionAlgorithm, KeyStore, KeyStoreEntry, MacAlgorithm, PrivateKey,
            PrivateKeyChain,
        };
        let chain = PrivateKeyChain::new(
            b"supervision".to_vec(),
            PrivateKey::from_der(&self.key_pkcs8_der).map_err(err)?,
            [Certificate::from_der(&self.cert_der).map_err(err)?],
        );
        let mut ks = KeyStore::new();
        ks.add_entry(P12_FRIENDLY_NAME, KeyStoreEntry::PrivateKeyChain(chain));
        ks.writer(password)
            .encryption_algorithm(EncryptionAlgorithm::PbeWithHmacSha256AndAes256)
            .mac_algorithm(MacAlgorithm::HmacSha256)
            .write()
            .map_err(err)
    }

    /// Load the host's identity from `store`, or generate and persist one.
    pub fn load_or_create(
        store: &mut dyn SecretStore,
        organization: &str,
        sig: SigAlg,
    ) -> Result<Self, ProvisionError> {
        if let Some(raw) = store.get(SUPERVISION_KEYCHAIN_ACCOUNT)? {
            let s: StoredIdentity = serde_json::from_str(&raw).map_err(err)?;
            return Ok(Self {
                cert_der: hex::decode(s.cert_der).map_err(err)?,
                key_pkcs8_der: hex::decode(s.key_pkcs8_der).map_err(err)?,
                organization: organization.to_owned(),
            });
        }
        let id = Self::generate(organization, organization, sig)?;
        let raw = serde_json::to_string(&StoredIdentity {
            cert_der: hex::encode(&id.cert_der),
            key_pkcs8_der: hex::encode(&id.key_pkcs8_der),
        })
        .map_err(err)?;
        store.set(SUPERVISION_KEYCHAIN_ACCOUNT, &raw)?;
        Ok(id)
    }
}
