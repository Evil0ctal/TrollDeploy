//! HTTPS client for Apple's albert activation service.
//!
//! TLS verification is always on (rustls); it must never be disabled.

use std::path::{Path, PathBuf};
use std::time::Duration;

use plist::Dictionary;
use reqwest::multipart::Form;
use serde::Deserialize;

use crate::error::ProvisionError;

pub const USER_AGENT: &str = "iOS Device Activator (MobileActivation-592.103.2)";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const PING_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_DRM_HANDSHAKE: &str = "https://albert.apple.com/deviceservices/drmHandshake";
const DEFAULT_DEVICE_ACTIVATION: &str = "https://albert.apple.com/deviceservices/deviceActivation";
/// Env var naming an alternative albert config file.
pub const CONFIG_ENV: &str = "TROLLDEPLOY_ALBERT_CONFIG";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbertEndpoints {
    pub drm_handshake: String,
    pub device_activation: String,
}

#[derive(Debug, Default, Deserialize)]
struct ConfigFile {
    albert: Option<AlbertSection>,
}

#[derive(Debug, Default, Deserialize)]
struct AlbertSection {
    drm_handshake: Option<String>,
    device_activation: Option<String>,
}

impl AlbertEndpoints {
    pub fn defaults() -> Self {
        Self {
            drm_handshake: DEFAULT_DRM_HANDSHAKE.into(),
            device_activation: DEFAULT_DEVICE_ACTIVATION.into(),
        }
    }

    /// Missing file yields defaults; present keys override per field.
    pub fn from_config_file(path: &Path) -> Result<Self, ProvisionError> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::defaults()),
            Err(e) => return Err(e.into()),
        };
        let section = toml::from_str::<ConfigFile>(&text)?
            .albert
            .unwrap_or_default();
        let d = Self::defaults();
        Ok(Self {
            drm_handshake: section.drm_handshake.unwrap_or(d.drm_handshake),
            device_activation: section.device_activation.unwrap_or(d.device_activation),
        })
    }

    /// Config path from `TROLLDEPLOY_ALBERT_CONFIG`, else `<config_dir>/trolldeploy/albert.toml`.
    pub fn from_env_and_config() -> Result<Self, ProvisionError> {
        let path = std::env::var_os(CONFIG_ENV)
            .map(PathBuf::from)
            .or_else(|| dirs::config_dir().map(|d| d.join("trolldeploy").join("albert.toml")));
        match path {
            Some(p) => Self::from_config_file(&p),
            None => Ok(Self::defaults()),
        }
    }
}

#[derive(Debug, Clone)]
pub enum DeviceActivationResponse {
    AcceptedXml {
        body: String,
        headers: Dictionary,
    },
    BuddyML {
        body: String,
        looks_like_activation_lock: bool,
    },
}

pub struct AlbertClient {
    http: reqwest::Client,
    endpoints: AlbertEndpoints,
}

impl AlbertClient {
    pub fn with_endpoints(endpoints: AlbertEndpoints) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .build()
            .expect("static reqwest client config is valid");
        Self { http, endpoints }
    }

    pub fn defaults() -> Self {
        Self::with_endpoints(AlbertEndpoints::defaults())
    }

    pub async fn drm_handshake(&self, drm_request: &[u8]) -> Result<Vec<u8>, ProvisionError> {
        let resp = self
            .http
            .post(&self.endpoints.drm_handshake)
            .header("Content-Type", "application/x-apple-plist")
            .header("Accept", "application/xml")
            .body(drm_request.to_vec())
            .send()
            .await
            .map_err(map_send_err)?
            .error_for_status()?;
        Ok(resp.bytes().await?.to_vec())
    }

    pub async fn device_activation(
        &self,
        activation_info_xml: &str,
    ) -> Result<DeviceActivationResponse, ProvisionError> {
        let form = Form::new().text("activation-info", activation_info_xml.to_owned());
        let resp = self
            .http
            .post(&self.endpoints.device_activation)
            .header("Accept", "*/*")
            .multipart(form)
            .send()
            .await
            .map_err(map_send_err)?
            .error_for_status()?;

        let raw_ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let mime = raw_ct
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let headers = flatten_headers(resp.headers());
        let body = resp.text().await?;

        match mime.as_str() {
            "text/xml" | "application/xml" => {
                Ok(DeviceActivationResponse::AcceptedXml { body, headers })
            }
            "application/x-buddyml" => {
                let looks_like_activation_lock = buddyml_looks_like_activation_lock(&body);
                Ok(DeviceActivationResponse::BuddyML {
                    body,
                    looks_like_activation_lock,
                })
            }
            _ => Err(ProvisionError::AlbertUnexpectedContentType(raw_ct)),
        }
    }

    /// Reachability probe (HEAD on the configured drmHandshake URL).
    pub async fn ping(&self) -> Result<(), ProvisionError> {
        self.http
            .head(&self.endpoints.drm_handshake)
            .timeout(PING_TIMEOUT)
            .send()
            .await
            .map_err(map_send_err)?;
        Ok(())
    }
}

fn map_send_err(e: reqwest::Error) -> ProvisionError {
    if e.is_connect() || e.is_timeout() {
        ProvisionError::AlbertUnreachable(e.to_string())
    } else {
        ProvisionError::AlbertRequest(e)
    }
}

/// Flatten response headers to one string per name; later duplicates win (go-ios behavior).
fn flatten_headers(headers: &reqwest::header::HeaderMap) -> Dictionary {
    let mut dict = Dictionary::new();
    for (name, value) in headers {
        if let Ok(v) = value.to_str() {
            dict.insert(name.as_str().to_owned(), plist::Value::String(v.to_owned()));
        }
    }
    dict
}

/// Heuristic: an iCloud Activation Lock dialog asks for an Apple ID or a password
/// (`<editableTextRow ... secure="true">`); carrier/terms pages do not.
fn buddyml_looks_like_activation_lock(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(i) = rest.find("<editabletextrow") {
        let tail = &rest[i..];
        let end = tail.find('>').unwrap_or(tail.len());
        let tag = &tail[..end];
        if tag.contains("secure=\"true\"")
            || tag.contains("apple id")
            || tag.contains("appleid")
            || tag.contains("icloud")
        {
            return true;
        }
        rest = &tail[end..];
    }
    false
}
