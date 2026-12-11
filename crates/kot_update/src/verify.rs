//! Pure-Rust Ed25519 signature verification (`ring`) and streaming SHA-256
//! digest checks for signed `zed-kot` releases (SPEC-09 REQ-09.2).

use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::{Context as _, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ring::signature::{ED25519, UnparsedPublicKey};
use sha2::{Digest, Sha256};

use crate::manifest::{ReleaseManifest, TARGET_ARCH, UpdateError};

/// Standard 12-byte ASN.1 SubjectPublicKeyInfo (SPKI) DER prefix for Ed25519
/// (OID 1.3.101.112) as produced by OpenSSL / Node `crypto.export({ type: "spki", format: "der" })`.
pub const ED25519_SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

/// Canonical statement signed by `.zed-kot/sign-release.sh` and verified by
/// every installed `zed-kot` binary before trusting a release archive.
pub fn release_statement(version: &str, arch: &str, sha256_hex: &str) -> String {
    format!("zed-kot release\n{version}\n{arch}\n{sha256_hex}\n")
}

/// Decodes a base64-encoded Ed25519 public key (either 44-byte SPKI DER or
/// raw 32-byte key) into its 32-byte public key material.
pub fn decode_spki_ed25519_public_key(base64_key: &str) -> Result<[u8; 32]> {
    let bytes = BASE64
        .decode(base64_key.trim())
        .context("decoding base64 Ed25519 public key")?;
    if bytes.len() == 32 {
        let mut raw = [0u8; 32];
        raw.copy_from_slice(&bytes);
        return Ok(raw);
    }
    if bytes.len() == 44 && bytes[..12] == ED25519_SPKI_PREFIX {
        let mut raw = [0u8; 32];
        raw.copy_from_slice(&bytes[12..]);
        return Ok(raw);
    }
    bail!("unsupported Ed25519 public key encoding ({} bytes)", bytes.len())
}

/// Verifies `manifest`'s `darwin-arm64` Ed25519 signature against any trusted
/// base64 public key in `trusted_public_keys`.
pub fn verify_manifest_signature(
    manifest: &ReleaseManifest,
    trusted_public_keys: &[&str],
) -> Result<()> {
    if trusted_public_keys.is_empty() {
        bail!(UpdateError::InvalidSignature);
    }
    let asset = manifest
        .assets
        .get(TARGET_ARCH)
        .ok_or(UpdateError::MissingAsset)?;
    let sig_b64 = asset
        .signature
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or(UpdateError::MissingSignature)?;
    let sig_bytes = BASE64
        .decode(sig_b64.trim())
        .map_err(|_| UpdateError::InvalidSignature)?;
    if sig_bytes.len() != 64 {
        bail!(UpdateError::InvalidSignature);
    }

    let statement = release_statement(&manifest.version, TARGET_ARCH, &asset.sha256);
    for key_b64 in trusted_public_keys {
        let Ok(raw_key) = decode_spki_ed25519_public_key(key_b64) else {
            continue;
        };
        let verifier = UnparsedPublicKey::new(&ED25519, raw_key);
        if verifier.verify(statement.as_bytes(), &sig_bytes).is_ok() {
            return Ok(());
        }
    }

    bail!(UpdateError::InvalidSignature)
}

/// Computes lowercase hex SHA-256 of a file using streaming 64 KiB reads.
pub fn sha256_file_hex(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{AssetInfo, check_manifest_upgrade};
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair as _};
    use std::collections::BTreeMap;

    fn test_keypair_and_spki_b64() -> (Ed25519KeyPair, String) {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let mut spki = Vec::with_capacity(44);
        spki.extend_from_slice(&ED25519_SPKI_PREFIX);
        spki.extend_from_slice(kp.public_key().as_ref());
        (kp, BASE64.encode(spki))
    }

    fn signed_manifest(kp: &Ed25519KeyPair, version: &str, sha256: &str) -> ReleaseManifest {
        let stmt = release_statement(version, TARGET_ARCH, sha256);
        let sig = BASE64.encode(kp.sign(stmt.as_bytes()).as_ref());
        let mut assets = BTreeMap::new();
        assets.insert(
            TARGET_ARCH.to_string(),
            AssetInfo {
                url: format!("https://github.com/example/zed-kot/releases/download/v{version}/zed-kot-darwin-arm64.zip"),
                sha256: sha256.to_string(),
                signature: Some(sig),
            },
        );
        ReleaseManifest {
            version: version.to_string(),
            commit: "deadbeef".to_string(),
            date: "2026-12-11T00:00:00Z".to_string(),
            assets,
        }
    }

    #[test]
    fn verifies_valid_spki_ed25519_signature_and_rejects_tampering() {
        let (kp, pub_b64) = test_keypair_and_spki_b64();
        let (_, other_pub_b64) = test_keypair_and_spki_b64();
        let sha = "a".repeat(64);
        let manifest = signed_manifest(&kp, "0.2.0", &sha);

        assert!(check_manifest_upgrade(&manifest, "0.1.0", false).unwrap().is_some());
        assert!(check_manifest_upgrade(&manifest, "0.2.0", false).unwrap().is_none());
        assert!(verify_manifest_signature(&manifest, &[pub_b64.as_str()]).is_ok());

        // Wrong key rejected
        assert!(verify_manifest_signature(&manifest, &[other_pub_b64.as_str()]).is_err());

        // Tampered version rejected
        let mut tampered_ver = manifest.clone();
        tampered_ver.version = "0.2.1".to_string();
        assert!(verify_manifest_signature(&tampered_ver, &[pub_b64.as_str()]).is_err());

        // Tampered SHA-256 rejected
        let mut tampered_sha = manifest.clone();
        tampered_sha.assets.get_mut(TARGET_ARCH).unwrap().sha256 = "b".repeat(64);
        assert!(verify_manifest_signature(&tampered_sha, &[pub_b64.as_str()]).is_err());

        // Unsigned manifest rejected
        let mut unsigned = manifest;
        unsigned.assets.get_mut(TARGET_ARCH).unwrap().signature = None;
        assert!(verify_manifest_signature(&unsigned, &[pub_b64.as_str()]).is_err());
    }

    #[test]
    fn refuses_non_https_urls_unless_localhost_override_enabled() {
        let (kp, _) = test_keypair_and_spki_b64();
        let sha = "c".repeat(64);
        let mut manifest = signed_manifest(&kp, "0.2.0", &sha);
        manifest.assets.get_mut(TARGET_ARCH).unwrap().url =
            "http://127.0.0.1:9999/zed-kot.zip".to_string();

        assert!(check_manifest_upgrade(&manifest, "0.1.0", false).is_err());
        assert!(check_manifest_upgrade(&manifest, "0.1.0", true).unwrap().is_some());

        manifest.assets.get_mut(TARGET_ARCH).unwrap().url =
            "http://evil.example.com/zed-kot.zip".to_string();
        assert!(check_manifest_upgrade(&manifest, "0.1.0", true).is_err());
    }
}
