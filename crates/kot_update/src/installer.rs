//! Verified download, unpack, bundle validation, clean abort cleanup, and
//! atomic macOS `.app` swap (SPEC-09 REQ-09.2).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail};
use futures::AsyncReadExt as _;
use http_client::HttpClient;
use kot_team::BUNDLE_ID;

use crate::manifest::{ReleaseManifest, TARGET_ARCH, UpdateError, check_manifest_upgrade};
use crate::verify::{sha256_file_hex, verify_manifest_signature};

/// RAII temporary staging directory that removes itself automatically on
/// drop unless `into_persisted()` is called after full verification succeeds.
pub struct StagingGuard {
    dir: Option<PathBuf>,
}

impl StagingGuard {
    pub fn new(base_dir: &Path, label: &str) -> Result<Self> {
        let dir = base_dir.join(format!("zed-kot-update-{label}-{}", std::process::id()));
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
        fs::create_dir_all(&dir)
            .with_context(|| format!("creating staging dir {}", dir.display()))?;
        Ok(Self { dir: Some(dir) })
    }

    pub fn path(&self) -> &Path {
        self.dir.as_deref().expect("staging dir already taken")
    }

    pub fn into_persisted(mut self) -> PathBuf {
        self.dir.take().expect("staging dir already taken")
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if let Some(dir) = self.dir.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// Returns true if the directory containing `installed_app` (e.g. `/Applications`)
/// is writable by the current user so an in-place swap can succeed.
pub fn is_app_dir_writable(installed_app: &Path) -> bool {
    let Some(parent) = installed_app.parent() else {
        return false;
    };
    let probe = parent.join(format!(".zed-kot-write-probe-{}", std::process::id()));
    match File::create(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Validates an unpacked `.app` directory:
/// - `Contents/Info.plist` exists
/// - `CFBundleIdentifier` equals `expected_bundle_id` (`com.zed-kot.app`)
/// - `CFBundleShortVersionString` equals `expected_version`
/// - `Contents/MacOS/zed-kot` exists
/// - `codesign --verify --deep --strict` succeeds (when `require_codesign` is true)
pub fn verify_unpacked_app_bundle(
    app_dir: &Path,
    expected_bundle_id: &str,
    expected_version: &str,
    require_codesign: bool,
) -> Result<()> {
    let plist = app_dir.join("Contents/Info.plist");
    if !plist.is_file() {
        bail!(UpdateError::InvalidBundle("missing Contents/Info.plist".into()));
    }
    let binary = app_dir.join("Contents/MacOS/zed-kot");
    if !binary.is_file() {
        bail!(UpdateError::InvalidBundle("missing Contents/MacOS/zed-kot".into()));
    }

    let bundle_id = read_plist_string(&plist, "CFBundleIdentifier")
        .ok_or_else(|| UpdateError::InvalidBundle("missing CFBundleIdentifier".into()))?;
    if bundle_id != expected_bundle_id {
        bail!(UpdateError::InvalidBundle(format!(
            "CFBundleIdentifier mismatch: expected {expected_bundle_id}, got {bundle_id}"
        )));
    }

    let bundle_ver = read_plist_string(&plist, "CFBundleShortVersionString")
        .ok_or_else(|| UpdateError::InvalidBundle("missing CFBundleShortVersionString".into()))?;
    if bundle_ver != expected_version {
        bail!(UpdateError::InvalidBundle(format!(
            "CFBundleShortVersionString mismatch: expected {expected_version}, got {bundle_ver}"
        )));
    }

    if require_codesign {
        let status = Command::new("codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(app_dir)
            .status()
            .context("running codesign --verify")?;
        if !status.success() {
            bail!(UpdateError::InvalidBundle(
                "codesign --verify --deep --strict failed".into()
            ));
        }
    }

    Ok(())
}

fn read_plist_string(plist: &Path, key: &str) -> Option<String> {
    let out = Command::new("plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(plist)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Downloads, verifies Ed25519 signature + SHA-256 + `.app` bundle integrity,
/// and returns the staged `.app` path plus its staging root directory.
/// Any error or interruption cleanly deletes all temporary files via `StagingGuard`.
pub async fn download_and_verify_release(
    http_client: &dyn HttpClient,
    manifest: &ReleaseManifest,
    current_version: &str,
    trusted_public_keys: &[&str],
    staging_base: &Path,
    allow_localhost_http: bool,
    require_codesign: bool,
) -> Result<(PathBuf, PathBuf)> {
    let Some(asset) = check_manifest_upgrade(manifest, current_version, allow_localhost_http)?
    else {
        bail!("release {} is not newer than {current_version}", manifest.version);
    };
    verify_manifest_signature(manifest, trusted_public_keys)?;

    let guard = StagingGuard::new(staging_base, &manifest.version)?;
    let zip_path = guard.path().join("zed-kot-darwin-arm64.zip");

    let mut response = http_client
        .get(&asset.url, http_client::AsyncBody::empty(), true)
        .await
        .with_context(|| format!("downloading {}", asset.url))?;
    if !response.status().is_success() {
        bail!("download failed with HTTP {}", response.status());
    }

    let mut out_file = File::create(&zip_path)?;
    let mut buf = vec![0u8; 64 * 1024];
    let body = response.body_mut();
    loop {
        let n = body.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        out_file.write_all(&buf[..n])?;
    }
    out_file.flush()?;
    drop(out_file);

    let actual_sha = sha256_file_hex(&zip_path)?;
    if actual_sha != asset.sha256 {
        bail!(UpdateError::ChecksumMismatch {
            expected: asset.sha256.clone(),
            actual: actual_sha,
        });
    }

    let unpacked_dir = guard.path().join("unpacked");
    fs::create_dir_all(&unpacked_dir)?;
    let ditto_status = Command::new("ditto")
        .args(["-x", "-k"])
        .arg(&zip_path)
        .arg(&unpacked_dir)
        .status()
        .context("extracting update zip with ditto")?;
    if !ditto_status.success() {
        bail!(UpdateError::InvalidBundle("ditto extraction failed".into()));
    }

    let mut found_apps = Vec::new();
    for entry in fs::read_dir(&unpacked_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() && path.extension().and_then(|e| e.to_str()) == Some("app") {
            found_apps.push(path);
        }
    }
    if found_apps.len() != 1 {
        bail!(UpdateError::InvalidBundle(format!(
            "expected exactly 1 .app bundle in archive, found {}",
            found_apps.len()
        )));
    }
    let staged_app = found_apps.remove(0);

    verify_unpacked_app_bundle(&staged_app, BUNDLE_ID, &manifest.version, require_codesign)?;

    // Remove the zip once unpacked and verified to keep staging compact.
    let _ = fs::remove_file(&zip_path);
    let staging_root = guard.into_persisted();
    Ok((staged_app, staging_root))
}

/// Atomically swaps `installed_app` with `staged_app` (rolling back if the
/// replacement move fails), removes the backup, and touches `installed_app`
/// so macOS refreshes its Finder/Dock icon.
pub fn atomic_swap_app(installed_app: &Path, staged_app: &Path) -> Result<()> {
    if !staged_app.is_dir() {
        bail!("staged app does not exist: {}", staged_app.display());
    }
    let backup = installed_app.with_extension("app.old");
    if backup.exists() {
        fs::remove_dir_all(&backup).with_context(|| format!("clearing stale {}", backup.display()))?;
    }

    let had_existing = installed_app.exists();
    if had_existing {
        fs::rename(installed_app, &backup).with_context(|| {
            format!(
                "moving existing {} to {}",
                installed_app.display(),
                backup.display()
            )
        })?;
    }

    if let Err(err) = fs::rename(staged_app, installed_app) {
        if had_existing && backup.exists() {
            let _ = fs::rename(&backup, installed_app);
        }
        return Err(err).with_context(|| {
            format!(
                "installing {} into {}",
                staged_app.display(),
                installed_app.display()
            )
        });
    }

    if backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }
    let _ = Command::new("touch").arg(installed_app).status();
    Ok(())
}

/// Convenience helper for verifying the expected target asset key exists.
pub fn target_arch() -> &'static str {
    TARGET_ARCH
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::AssetInfo;
    use crate::verify::{ED25519_SPKI_PREFIX, release_statement};
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair as _};
    use std::collections::BTreeMap;
    use std::io::Read as _;
    use std::net::TcpListener;
    use std::thread;

    fn make_dummy_app(dir: &Path, version: &str) -> PathBuf {
        let app = dir.join("zed-kot.app");
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>{BUNDLE_ID}</string>
  <key>CFBundleShortVersionString</key>
  <string>{version}</string>
  <key>CFBundleExecutable</key>
  <string>zed-kot</string>
</dict>
</plist>
"#
        );
        fs::write(app.join("Contents/Info.plist"), plist).unwrap();
        fs::write(app.join("Contents/MacOS/zed-kot"), format!("#!/bin/sh\necho {version}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(app.join("Contents/MacOS/zed-kot"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        app
    }

    #[test]
    fn e2e_signed_update_downloads_verifies_and_swaps_while_tampered_is_rejected() {
        let root = std::env::temp_dir().join(format!("zed-kot-upd-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        // Install v0.1.0
        let install_dir = root.join("Applications");
        fs::create_dir_all(&install_dir).unwrap();
        let installed_app = make_dummy_app(&install_dir, "0.1.0");

        // Build v0.2.0 zip
        let build_dir = root.join("build-0.2.0");
        fs::create_dir_all(&build_dir).unwrap();
        let built_app = make_dummy_app(&build_dir, "0.2.0");
        let zip_path = root.join("zed-kot-darwin-arm64.zip");
        assert!(
            Command::new("ditto")
                .args(["-c", "-k", "--sequesterRsrc", "--keepParent"])
                .arg(&built_app)
                .arg(&zip_path)
                .status()
                .unwrap()
                .success()
        );
        let zip_bytes = fs::read(&zip_path).unwrap();
        let sha256 = sha256_file_hex(&zip_path).unwrap();

        // Generate offline Ed25519 keypair
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let mut spki = Vec::with_capacity(44);
        spki.extend_from_slice(&ED25519_SPKI_PREFIX);
        spki.extend_from_slice(kp.public_key().as_ref());
        let pub_b64 = BASE64.encode(spki);

        let stmt = release_statement("0.2.0", TARGET_ARCH, &sha256);
        let sig_b64 = BASE64.encode(kp.sign(stmt.as_bytes()).as_ref());

        // Start a tiny local HTTP server serving both valid zip and tampered zip
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let valid_payload = zip_bytes.clone();
        let mut tampered_payload = zip_bytes;
        tampered_payload.push(0xff);

        let server_thread = thread::spawn(move || {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                let body = if req_str.contains("tampered.zip") {
                    &tampered_payload
                } else {
                    &valid_payload
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(body);
                let _ = stream.flush();
            }
        });

        // Use a minimal local HttpClient wrapper over std::net::TcpStream for test
        let http = LocalTestHttpClient;
        let staging_base = root.join("staging");
        fs::create_dir_all(&staging_base).unwrap();

        // 1. Tampered zip must fail SHA-256 and leave staging empty & v0.1.0 untouched
        let mut bad_assets = BTreeMap::new();
        bad_assets.insert(
            TARGET_ARCH.to_string(),
            AssetInfo {
                url: format!("http://127.0.0.1:{port}/tampered.zip"),
                sha256: sha256.clone(),
                signature: Some(sig_b64.clone()),
            },
        );
        let bad_manifest = ReleaseManifest {
            version: "0.2.0".into(),
            commit: "abc1234".into(),
            date: "2026-12-11T00:00:00Z".into(),
            assets: bad_assets,
        };
        let bad_res = smol::block_on(download_and_verify_release(
            &http,
            &bad_manifest,
            "0.1.0",
            &[pub_b64.as_str()],
            &staging_base,
            true,
            false,
        ));
        assert!(bad_res.is_err(), "tampered zip must be rejected");
        assert_eq!(
            fs::read_dir(&staging_base).unwrap().count(),
            0,
            "aborted staging dir must be cleaned up"
        );
        assert_eq!(
            read_plist_string(&installed_app.join("Contents/Info.plist"), "CFBundleShortVersionString").as_deref(),
            Some("0.1.0")
        );

        // 2. Valid signed zip downloads, verifies, and atomically swaps v0.1.0 -> v0.2.0
        let mut good_assets = BTreeMap::new();
        good_assets.insert(
            TARGET_ARCH.to_string(),
            AssetInfo {
                url: format!("http://127.0.0.1:{port}/good.zip"),
                sha256,
                signature: Some(sig_b64),
            },
        );
        let good_manifest = ReleaseManifest {
            version: "0.2.0".into(),
            commit: "abc1234".into(),
            date: "2026-12-11T00:00:00Z".into(),
            assets: good_assets,
        };
        let (staged_app, staging_root) = smol::block_on(download_and_verify_release(
            &http,
            &good_manifest,
            "0.1.0",
            &[pub_b64.as_str()],
            &staging_base,
            true,
            false,
        ))
        .expect("signed valid release should verify");

        atomic_swap_app(&installed_app, &staged_app).expect("atomic swap should succeed");
        let _ = fs::remove_dir_all(&staging_root);

        assert_eq!(
            read_plist_string(&installed_app.join("Contents/Info.plist"), "CFBundleShortVersionString").as_deref(),
            Some("0.2.0")
        );
        assert!(!installed_app.with_extension("app.old").exists());

        let _ = server_thread.join();
        let _ = fs::remove_dir_all(&root);
    }

    struct LocalTestHttpClient;

    impl HttpClient for LocalTestHttpClient {
        fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
            None
        }

        fn proxy(&self) -> Option<&http_client::Url> {
            None
        }

        fn send(
            &self,
            req: http_client::Request<http_client::AsyncBody>,
        ) -> futures::future::BoxFuture<'static, Result<http_client::Response<http_client::AsyncBody>>>
        {
            let uri = req.uri().clone();
            Box::pin(async move {
                let host = uri.host().unwrap_or("127.0.0.1");
                let port = uri.port_u16().unwrap_or(80);
                let path = uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
                let mut stream = std::net::TcpStream::connect((host, port))?;
                let raw_req = format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n");
                stream.write_all(raw_req.as_bytes())?;
                stream.flush()?;
                let mut resp_bytes = Vec::new();
                stream.read_to_end(&mut resp_bytes)?;
                let split = resp_bytes
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                    .map(|p| p + 4)
                    .unwrap_or(0);
                let body = resp_bytes[split..].to_vec();
                Ok(http_client::Response::builder()
                    .status(200)
                    .body(http_client::AsyncBody::from(body))?)
            })
        }
    }
}
