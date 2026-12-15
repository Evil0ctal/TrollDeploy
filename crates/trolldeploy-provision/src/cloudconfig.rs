//! `SetCloudConfiguration` inner dictionary builder (Addendum §C/§E).

use plist::{Dictionary, Value};

/// Build the CloudConfiguration dictionary.
///
/// With `cert` (`Some`): exactly 7 keys. Without: only `AllowPairing` + `SkipSetup`.
pub fn build_cloud_configuration(
    skip_setup: &[&str],
    cert: Option<Value>,
    organization: &str,
) -> Dictionary {
    let mut cc = Dictionary::new();
    cc.insert("AllowPairing".into(), true.into());
    let skip: Vec<Value> = skip_setup
        .iter()
        .map(|s| Value::String((*s).to_string()))
        .collect();
    cc.insert("SkipSetup".into(), Value::Array(skip));
    if let Some(cert) = cert {
        cc.insert("OrganizationName".into(), organization.into());
        cc.insert(
            "OrganizationMagic".into(),
            uuid::Uuid::new_v4().to_string().into(),
        );
        cc.insert("SupervisorHostCertificates".into(), cert);
        cc.insert("IsSupervised".into(), true.into());
        cc.insert("IsMultiUser".into(), false.into());
    }
    cc
}
