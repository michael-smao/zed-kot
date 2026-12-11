//! Offline Ed25519-signed self-updater for zed-kot (SPEC-09).
//!
//! Fetches `latest.json` from GitHub Releases (or `ZED_KOT_UPDATE_URL` during
//! local testing), verifies the Ed25519 signature over the canonical release
//! statement against embedded public keys, verifies SHA-256 + macOS `.app`
//! bundle identity/version/codesign, and stages an atomic swap.

pub mod installer;
pub mod manifest;
mod service;
pub mod verify;

use std::sync::Arc;

use gpui::{App, actions};
use http_client::HttpClient;

pub use installer::{
    StagingGuard, atomic_swap_app, download_and_verify_release, is_app_dir_writable,
    verify_unpacked_app_bundle,
};
pub use manifest::{AssetInfo, ReleaseManifest, UpdateError, check_manifest_upgrade};
pub use service::{UpdateGlobalState, UpdateStatus, UpdateStatusItem};
pub use verify::{
    ED25519_SPKI_PREFIX, decode_spki_ed25519_public_key, release_statement, sha256_file_hex,
    verify_manifest_signature,
};

actions!(
    kot_update,
    [
        /// Manually check GitHub Releases for a signed zed-kot update.
        CheckForUpdates,
        /// Apply a verified, staged update and relaunch zed-kot.
        ApplyUpdate,
    ]
);

pub fn init(http_client: Arc<dyn HttpClient>, cx: &mut App) {
    service::init(http_client, cx);
}
