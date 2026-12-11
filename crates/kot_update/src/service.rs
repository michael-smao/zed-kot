//! Background update checker (startup + hourly), GPUI actions, and
//! unobtrusive status bar indicator (SPEC-09).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use futures::AsyncReadExt as _;
use gpui::{App, Context, Global, IntoElement, Render, SharedString, Window};
use http_client::HttpClient;
use kot_team::{KOT_UPDATE_MANIFEST_URL, KOT_UPDATE_PUBLIC_KEYS, KOT_VERSION};
use parking_lot::Mutex;
use ui::{Button, ButtonStyle, Color, LabelSize, prelude::*};
use workspace::{HideStatusItem, StatusItemView, Workspace};

use crate::{
    ApplyUpdate, CheckForUpdates,
    installer::{atomic_swap_app, download_and_verify_release, is_app_dir_writable},
    manifest::{ReleaseManifest, check_manifest_upgrade},
    verify::verify_manifest_signature,
};

const INITIAL_CHECK_DELAY: Duration = Duration::from_secs(15);
const POLL_INTERVAL: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Default)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    ReadyToInstall {
        version: String,
        staged_app: PathBuf,
        staging_root: PathBuf,
    },
    ManualDownload {
        version: String,
        url: String,
    },
    UpToDate,
    Failed(String),
}

pub struct UpdateGlobalState {
    http_client: Arc<dyn HttpClient>,
    status: Mutex<UpdateStatus>,
}

impl Global for UpdateGlobalState {}

impl UpdateGlobalState {
    fn new(http_client: Arc<dyn HttpClient>) -> Self {
        Self {
            http_client,
            status: Mutex::new(UpdateStatus::Idle),
        }
    }

    pub fn status(&self) -> UpdateStatus {
        self.status.lock().clone()
    }

    fn set_status(&self, next: UpdateStatus) {
        *self.status.lock() = next;
    }
}

fn current_app_bundle_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    // <App>.app/Contents/MacOS/zed-kot -> <App>.app
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    if app.extension().and_then(|e| e.to_str()) == Some("app") {
        Some(app.to_path_buf())
    } else {
        None
    }
}

fn effective_manifest_url() -> (Option<String>, bool) {
    if std::env::var("ZED_KOT_DISABLE_UPDATE_CHECK")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    {
        return (None, false);
    }
    if let Ok(override_url) = std::env::var("ZED_KOT_UPDATE_URL")
        && !override_url.trim().is_empty()
    {
        return (Some(override_url.trim().to_string()), true);
    }
    if KOT_UPDATE_PUBLIC_KEYS.is_empty() || KOT_UPDATE_MANIFEST_URL.is_empty() {
        return (None, false);
    }
    (Some(KOT_UPDATE_MANIFEST_URL.to_string()), false)
}

fn effective_public_keys() -> Vec<String> {
    if let Ok(override_keys) = std::env::var("ZED_KOT_UPDATE_PUBLIC_KEYS")
        && !override_keys.trim().is_empty()
    {
        return override_keys
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    KOT_UPDATE_PUBLIC_KEYS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

pub fn init(http_client: Arc<dyn HttpClient>, cx: &mut App) {
    cx.set_global(UpdateGlobalState::new(http_client));

    cx.observe_new(
        |workspace: &mut Workspace, _window, _cx: &mut Context<Workspace>| {
            workspace
                .register_action(|_workspace, _: &CheckForUpdates, _window, cx| {
                    spawn_update_check(cx);
                })
                .register_action(|_workspace, _: &ApplyUpdate, _window, cx| {
                    apply_ready_update(cx);
                });
        },
    )
    .detach();

    // Only poll when update signing keys are embedded (or local test override
    // is configured), guaranteeing zero cold-start network calls otherwise.
    let (manifest_url, _) = effective_manifest_url();
    if manifest_url.is_some() {
        cx.spawn(async move |cx| {
            smol::Timer::after(INITIAL_CHECK_DELAY).await;
            loop {
                cx.update(spawn_update_check);
                smol::Timer::after(POLL_INTERVAL).await;
            }
        })
        .detach();
    }
}

fn spawn_update_check(cx: &mut App) {
    let Some((manifest_url, allow_localhost)) = ({
        let (url, local) = effective_manifest_url();
        url.map(|u| (u, local))
    }) else {
        return;
    };
    let Some(http_client) = cx
        .try_global::<UpdateGlobalState>()
        .map(|s| s.http_client.clone())
    else {
        return;
    };

    if let Some(state) = cx.try_global::<UpdateGlobalState>() {
        state.set_status(UpdateStatus::Checking);
    }

    let keys = effective_public_keys();
    let app_bundle = current_app_bundle_path();
    let staging_base = util::paths::home_dir().join(".zed-kot/updates");

    cx.spawn(async move |cx| {
        let outcome = run_check_once(
            http_client.as_ref(),
            &manifest_url,
            &keys,
            app_bundle.as_deref(),
            &staging_base,
            allow_localhost,
        )
        .await;

        cx.update(|cx| {
            if let Some(state) = cx.try_global::<UpdateGlobalState>() {
                state.set_status(outcome);
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

async fn run_check_once(
    http_client: &dyn HttpClient,
    manifest_url: &str,
    keys: &[String],
    app_bundle: Option<&Path>,
    staging_base: &Path,
    allow_localhost: bool,
) -> UpdateStatus {
    let key_refs: Vec<&str> = keys.iter().map(String::as_str).collect();
    if key_refs.is_empty() {
        return UpdateStatus::Idle;
    }

    let mut resp = match http_client
        .get(manifest_url, http_client::AsyncBody::empty(), true)
        .await
    {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => return UpdateStatus::Failed(format!("HTTP {}", r.status())),
        Err(err) => return UpdateStatus::Failed(err.to_string()),
    };

    let mut raw = String::new();
    if let Err(err) = resp.body_mut().read_to_string(&mut raw).await {
        return UpdateStatus::Failed(err.to_string());
    }
    let manifest: ReleaseManifest = match serde_json::from_str(&raw) {
        Ok(m) => m,
        Err(err) => return UpdateStatus::Failed(format!("invalid latest.json: {err}")),
    };

    let asset_url = match check_manifest_upgrade(&manifest, KOT_VERSION, allow_localhost) {
        Ok(Some(asset)) => asset.url.clone(),
        Ok(None) => return UpdateStatus::UpToDate,
        Err(err) => return UpdateStatus::Failed(err.to_string()),
    };

    if let Err(err) = verify_manifest_signature(&manifest, &key_refs) {
        return UpdateStatus::Failed(err.to_string());
    }

    if let Some(app_path) = app_bundle
        && !is_app_dir_writable(app_path)
    {
        return UpdateStatus::ManualDownload {
            version: manifest.version,
            url: asset_url,
        };
    }

    let require_codesign = !allow_localhost;
    match download_and_verify_release(
        http_client,
        &manifest,
        KOT_VERSION,
        &key_refs,
        staging_base,
        allow_localhost,
        require_codesign,
    )
    .await
    {
        Ok((staged_app, staging_root)) => UpdateStatus::ReadyToInstall {
            version: manifest.version,
            staged_app,
            staging_root,
        },
        Err(err) => UpdateStatus::Failed(err.to_string()),
    }
}

fn apply_ready_update(cx: &mut App) {
    let Some(status) = cx.try_global::<UpdateGlobalState>().map(|s| s.status()) else {
        return;
    };
    match status {
        UpdateStatus::ReadyToInstall {
            staged_app,
            staging_root,
            ..
        } => {
            if let Some(installed_app) = current_app_bundle_path()
                && atomic_swap_app(&installed_app, &staged_app).is_ok()
            {
                let _ = std::fs::remove_dir_all(&staging_root);
                let _ = Command::new("open").arg("-n").arg(&installed_app).spawn();
                cx.quit();
            }
        }
        UpdateStatus::ManualDownload { url, .. } => {
            cx.open_url(&url);
        }
        _ => {}
    }
}

/// Unobtrusive status bar button that appears ONLY when a verified update is
/// ready to install (or requires manual download on non-writable `/Applications`).
pub struct UpdateStatusItem;

impl UpdateStatusItem {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self
    }
}

impl StatusItemView for UpdateStatusItem {
    fn set_active_pane_item(
        &mut self,
        _active_pane_item: Option<&dyn workspace::ItemHandle>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    fn hide_setting(&self, _cx: &App) -> Option<HideStatusItem> {
        None
    }
}

impl Render for UpdateStatusItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(status) = cx.try_global::<UpdateGlobalState>().map(|s| s.status()) else {
            return gpui::div().into_any_element();
        };

        let (label, color) = match status {
            UpdateStatus::ReadyToInstall { version, .. } => (
                SharedString::from(format!("Update v{version}")),
                Color::Accent,
            ),
            UpdateStatus::ManualDownload { version, .. } => (
                SharedString::from(format!("Download v{version}")),
                Color::Warning,
            ),
            _ => return gpui::div().into_any_element(),
        };

        Button::new("kot-update-ready-btn", label)
            .style(ButtonStyle::Filled)
            .label_size(LabelSize::XSmall)
            .color(color)
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(ApplyUpdate), cx);
            })
            .into_any_element()
    }
}
