//! `.mobileconfig` top-level wrapper (Addendum §D).

use crate::ProvisionError;
use plist::{Dictionary, Value};

/// A configuration profile: one inner payload wrapped in the top-level
/// `Configuration` dictionary.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub payload_identifier: String,
    pub payload_uuid: String,
    pub display_name: String,
    organization: String,
    /// The single inner payload dictionary.
    body: Dictionary,
}

impl Profile {
    pub fn new(
        payload_identifier: String,
        payload_uuid: String,
        display_name: String,
        organization: String,
        body: Dictionary,
    ) -> Self {
        Self {
            payload_identifier,
            payload_uuid,
            display_name,
            organization,
            body,
        }
    }

    pub fn identifier(&self) -> &str {
        &self.payload_identifier
    }

    /// Serialize to XML plist bytes.
    pub fn to_plist_bytes(&self) -> Result<Vec<u8>, ProvisionError> {
        let mut top = Dictionary::new();
        top.insert("PayloadType".into(), "Configuration".into());
        top.insert("PayloadVersion".into(), 1i64.into());
        top.insert(
            "PayloadIdentifier".into(),
            self.payload_identifier.clone().into(),
        );
        top.insert("PayloadUUID".into(), self.payload_uuid.clone().into());
        top.insert(
            "PayloadDisplayName".into(),
            self.display_name.clone().into(),
        );
        top.insert(
            "PayloadOrganization".into(),
            self.organization.clone().into(),
        );
        top.insert(
            "PayloadContent".into(),
            Value::Array(vec![Value::Dictionary(self.body.clone())]),
        );
        let mut out = Vec::new();
        plist::to_writer_xml(&mut out, &Value::Dictionary(top))?;
        Ok(out)
    }
}

/// Replace runs of non `[a-zA-Z0-9]` with `-` and trim leading/trailing `-`.
pub fn sanitize_identifier(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_run = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push('-');
            in_run = true;
        }
    }
    out.trim_matches('-').to_string()
}
