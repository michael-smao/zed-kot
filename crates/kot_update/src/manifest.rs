//! Release manifest (`latest.json`) schema and upgrade validation (SPEC-09).

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use semver::Version;
use serde::{Deserialize, Serialize};

pub const TARGET_ARCH: &str = "darwin-arm64";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetInfo {
    pub url: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub version: String,
    pub commit: String,
    pub date: String,
    pub assets: BTreeMap<String, AssetInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    InvalidVersion(String),
    MissingAsset,
    InsecureUrl(String),
    InvalidSha256(String),
    MissingSignature,
    InvalidSignature,
    ChecksumMismatch { expected: String, actual: String },
    InvalidBundle(String),
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidVersion(v) => write!(f, "invalid semver version in manifest: {v}"),
            Self::MissingAsset => write!(f, "manifest missing {TARGET_ARCH} asset"),
            Self::InsecureUrl(u) => write!(f, "refusing non-HTTPS update URL: {u}"),
            Self::InvalidSha256(s) => write!(f, "invalid SHA-256 hex digest in manifest: {s}"),
            Self::MissingSignature => write!(f, "manifest asset has no Ed25519 signature"),
            Self::InvalidSignature => write!(f, "Ed25519 signature verification failed"),
            Self::ChecksumMismatch { expected, actual } => {
                write!(f, "SHA-256 mismatch: expected {expected}, got {actual}")
            }
            Self::InvalidBundle(msg) => write!(f, "invalid unpacked app bundle: {msg}"),
        }
    }
}

impl std::error::Error for UpdateError {}

/// Checks whether `manifest` describes a valid, strictly newer upgrade over
/// `current_version` and returns its `darwin-arm64` asset.
pub fn check_manifest_upgrade<'a>(
    manifest: &'a ReleaseManifest,
    current_version: &str,
    allow_localhost_http: bool,
) -> Result<Option<&'a AssetInfo>> {
    let current = Version::parse(current_version.trim())
        .map_err(|_| UpdateError::InvalidVersion(current_version.to_string()))?;
    let candidate = Version::parse(manifest.version.trim())
        .map_err(|_| UpdateError::InvalidVersion(manifest.version.clone()))?;

    if candidate <= current {
        return Ok(None);
    }

    let asset = manifest
        .assets
        .get(TARGET_ARCH)
        .ok_or(UpdateError::MissingAsset)?;

    validate_download_url(&asset.url, allow_localhost_http)?;
    validate_sha256_hex(&asset.sha256)?;

    if asset.signature.as_deref().unwrap_or("").trim().is_empty() {
        bail!(UpdateError::MissingSignature);
    }

    Ok(Some(asset))
}

pub fn validate_download_url(url: &str, allow_localhost_http: bool) -> Result<()> {
    if url.starts_with("https://") {
        return Ok(());
    }
    if allow_localhost_http
        && (url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:"))
    {
        return Ok(());
    }
    bail!(UpdateError::InsecureUrl(url.to_string()))
}

pub fn validate_sha256_hex(hex: &str) -> Result<()> {
    if hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        Ok(())
    } else {
        bail!(UpdateError::InvalidSha256(hex.to_string()))
    }
}
