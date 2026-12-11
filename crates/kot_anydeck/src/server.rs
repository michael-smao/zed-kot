//! Per-window Unix domain socket listener (`~/.zed-kot/bridge/*.sock`) and
//! GPUI workspace action dispatcher (SPEC-05).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use editor::Editor;
use futures::channel::oneshot;
use gpui::{App, AppContext, Context, Global, WeakEntity, Window};
use kot_change_review::ReviewGlobalState;
use kot_completion::CompletionGlobalState;
use kot_team::BRIDGE_DIR_NAME;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use smol::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use smol::net::unix::UnixListener;
use util::ResultExt as _;
use workspace::Workspace;

use crate::{
    InstallAnydeckExtension, ToggleBridge,
    protocol::{
        BridgeAction, BridgeRequest, BridgeResponse, ClaudeStatePayload, CompletionStatePayload,
        CompletionTodayPayload, FormattingStatePayload, PROTOCOL_VERSION, ReviewStatePayload,
        WindowStatePayload, parse_request_line, serialize_response_line,
    },
};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecentFolder {
    path: String,
    name: String,
}

pub struct BridgeGlobalState {
    pub enabled: bool,
    pub bridge_dir: PathBuf,
    pub formatting_running: Arc<AtomicBool>,
    recent: Mutex<Vec<RecentFolder>>,
}

impl Global for BridgeGlobalState {}

impl BridgeGlobalState {
    fn new(home: &Path) -> Self {
        let bridge_dir = home.join(BRIDGE_DIR_NAME);
        let recent_path = bridge_dir.join("recent.json");
        let recent = std::fs::read_to_string(&recent_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<RecentFolder>>(&raw).ok())
            .unwrap_or_default();
        Self {
            enabled: true,
            bridge_dir,
            formatting_running: Arc::new(AtomicBool::new(false)),
            recent: Mutex::new(recent),
        }
    }

    pub fn record_recent_folder(&self, path: &Path) {
        let path_str = path.to_string_lossy().into_owned();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path_str.clone());
        let mut recent = self.recent.lock();
        recent.retain(|f| f.path != path_str);
        recent.insert(
            0,
            RecentFolder {
                path: path_str,
                name,
            },
        );
        recent.truncate(20);
        let _ = std::fs::create_dir_all(&self.bridge_dir);
        if let Ok(json) = serde_json::to_string_pretty(&*recent) {
            let _ = std::fs::write(self.bridge_dir.join("recent.json"), json);
        }
    }

    fn recent_folders(&self) -> Vec<RecentFolder> {
        self.recent.lock().clone()
    }
}

struct PendingBridgeCall {
    request: BridgeRequest,
    reply: oneshot::Sender<BridgeResponse>,
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn init(cx: &mut App) {
    let home = util::paths::home_dir().to_path_buf();
    cx.set_global(BridgeGlobalState::new(&home));

    cx.observe_new(|workspace: &mut Workspace, window, cx: &mut Context<Workspace>| {
        workspace
            .register_action(|_workspace, _: &ToggleBridge, _window, cx| {
                if cx.has_global::<BridgeGlobalState>() {
                    let state = cx.global_mut::<BridgeGlobalState>();
                    state.enabled = !state.enabled;
                }
            })
            .register_action(|_workspace, _: &InstallAnydeckExtension, _window, _cx| {
                install_bundled_anydeck_extension().log_err();
            });

        let Some(window) = window else {
            return;
        };

        let enabled = cx
            .try_global::<BridgeGlobalState>()
            .is_some_and(|s| s.enabled);
        if !enabled {
            return;
        }

        // Record currently opened folders into recent list, and observe future openings.
        if let Some(state) = cx.try_global::<BridgeGlobalState>() {
            for wt in workspace.worktrees(cx) {
                state.record_recent_folder(&wt.read(cx).abs_path());
            }
        }
        let project = workspace.project().clone();
        cx.subscribe(&project, |workspace, _, event, cx| {
            if matches!(event, project::Event::WorktreeAdded(_))
                && let Some(state) = cx.try_global::<BridgeGlobalState>()
            {
                for wt in workspace.worktrees(cx) {
                    state.record_recent_folder(&wt.read(cx).abs_path());
                }
            }
        })
        .detach();

        let Some(bridge_dir) = cx
            .try_global::<BridgeGlobalState>()
            .map(|s| s.bridge_dir.clone())
        else {
            return;
        };
        if std::fs::create_dir_all(&bridge_dir).is_err() {
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&bridge_dir, std::fs::Permissions::from_mode(0o700));
        }

        let sock_path = bridge_dir.join(format!(
            "{}-{}.sock",
            std::process::id(),
            cx.entity_id().as_u64()
        ));
        let _ = std::fs::remove_file(&sock_path);

        let shutdown = Arc::new(AtomicBool::new(false));
        let last_focused = Arc::new(AtomicU64::new(now_millis()));
        let (tx, rx) = smol::channel::unbounded::<PendingBridgeCall>();

        // Clean up socket on workspace drop.
        let cleanup_path = sock_path.clone();
        let cleanup_flag = shutdown.clone();
        cx.on_release(move |_, _| {
            cleanup_flag.store(true, Ordering::Release);
            let _ = std::fs::remove_file(&cleanup_path);
        })
        .detach();

        // Track focus timestamp.
        let focus_ts = last_focused.clone();
        cx.observe_window_activation(window, move |_, window, _| {
            if window.is_window_active() {
                focus_ts.store(now_millis(), Ordering::Relaxed);
            }
        })
        .detach();

        // Spawn background Unix socket accept loop.
        let bg_sock = sock_path.clone();
        let bg_shutdown = shutdown.clone();
        cx.background_spawn(async move {
            let Ok(listener) = UnixListener::bind(&bg_sock) else {
                return;
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&bg_sock, std::fs::Permissions::from_mode(0o600));
            }
            while !bg_shutdown.load(Ordering::Acquire) {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let tx = tx.clone();
                smol::spawn(async move {
                    handle_connection(stream, tx).await;
                })
                .detach();
            }
            let _ = std::fs::remove_file(&bg_sock);
        })
        .detach();

        // Foreground request processor bound to this window/workspace.
        let workspace_weak = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            while let Ok(call) = rx.recv().await {
                let id = call.request.id.clone();
                let is_format_project = call.request.method == "run"
                    && call
                        .request
                        .params
                        .as_ref()
                        .and_then(|p| p.get("action"))
                        .and_then(Value::as_str)
                        == Some("format-project");
                if is_format_project {
                    let root_and_state = cx
                        .update(|_, cx| {
                            let state = cx.try_global::<BridgeGlobalState>();
                            let enabled = state.is_some_and(|s| s.enabled);
                            let flag = state.map(|s| s.formatting_running.clone());
                            let root = workspace_weak.upgrade().and_then(|ws| {
                                ws.read(cx)
                                    .worktrees(cx)
                                    .next()
                                    .map(|wt| wt.read(cx).abs_path().to_path_buf())
                            });
                            (enabled, flag, root)
                        })
                        .ok();
                    let resp = match root_and_state {
                        None => BridgeResponse::err(id, "closed", "window is no longer available"),
                        Some((false, _, _)) => {
                            BridgeResponse::err(id, "disabled", "Anydeck bridge is disabled")
                        }
                        Some((true, flag, Some(root))) => {
                            if let Some(ref f) = flag {
                                f.store(true, Ordering::Release);
                            }
                            let result = cx
                                .background_executor()
                                .spawn(async move { format_project_clean_files(&root) })
                                .await;
                            if let Some(ref f) = flag {
                                f.store(false, Ordering::Release);
                            }
                            BridgeResponse::ok(id, result)
                        }
                        Some((true, _, None)) => BridgeResponse::ok(
                            id,
                            json!({ "formatted": 0, "checked": 0, "skipped": 0 }),
                        ),
                    };
                    let _ = call.reply.send(resp);
                    continue;
                }
                let resp = cx
                    .update(|window, cx| {
                        let enabled = cx
                            .try_global::<BridgeGlobalState>()
                            .is_some_and(|s| s.enabled);
                        if !enabled {
                            return BridgeResponse::err(
                                id.clone(),
                                "disabled",
                                "Anydeck bridge is disabled",
                            );
                        }
                        dispatch_bridge_request(
                            &workspace_weak,
                            call.request,
                            last_focused.load(Ordering::Relaxed),
                            window,
                            cx,
                        )
                    })
                    .unwrap_or_else(|_| {
                        BridgeResponse::err(id, "closed", "window is no longer available")
                    });
                let _ = call.reply.send(resp);
            }
        })
        .detach();
    })
    .detach();
}

async fn handle_connection(
    mut stream: smol::net::unix::UnixStream,
    tx: smol::channel::Sender<PendingBridgeCall>,
) {
    let mut reader = BufReader::new(stream.clone());
    let mut line = String::new();
    let Ok(bytes) = reader.read_line(&mut line).await else {
        return;
    };
    if bytes == 0 {
        return;
    }

    let response = match parse_request_line(&line) {
        Ok(request) => {
            let id = request.id.clone();
            let (reply_tx, reply_rx) = oneshot::channel();
            if tx
                .send(PendingBridgeCall {
                    request,
                    reply: reply_tx,
                })
                .await
                .is_err()
            {
                BridgeResponse::err(id, "closed", "zed-kot window closed")
            } else {
                reply_rx.await.unwrap_or_else(|_| {
                    BridgeResponse::err(id, "closed", "zed-kot window closed before replying")
                })
            }
        }
        Err(err) => BridgeResponse::err(Value::Null, "invalid_request", err.to_string()),
    };

    let wire = serialize_response_line(&response);
    let _ = stream.write_all(wire.as_bytes()).await;
    let _ = stream.flush().await;
}

fn dispatch_bridge_request(
    workspace_weak: &WeakEntity<Workspace>,
    request: BridgeRequest,
    last_focused: u64,
    window: &mut Window,
    cx: &mut App,
) -> BridgeResponse {
    let id = request.id.clone();
    let Some(workspace) = workspace_weak.upgrade() else {
        return BridgeResponse::err(id, "closed", "workspace no longer exists");
    };

    match request.method.as_str() {
        "state" => {
            let folders: Vec<String> = workspace
                .read(cx)
                .worktrees(cx)
                .map(|wt| wt.read(cx).abs_path().to_string_lossy().into_owned())
                .collect();
            let name = folders
                .first()
                .and_then(|f| Path::new(f).file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();

            let active_editor = workspace
                .read(cx)
                .active_item(cx)
                .and_then(|item| item.downcast::<Editor>());
            let active_editor_id = active_editor.as_ref().map(|ed| ed.entity_id());
            let active_file = active_editor.and_then(|ed| {
                ed.read(cx)
                    .buffer()
                    .read(cx)
                    .as_singleton()
                    .and_then(|b| b.read(cx).file())
                    .map(|f| f.path().as_unix_str().to_string())
            });

            let rev = cx
                .try_global::<ReviewGlobalState>()
                .map(|s| s.snapshot(active_editor_id))
                .unwrap_or_default();

            let (comp_enabled, comp_healthy, comp_state, comp_model, accepted_today, lines_today, shown_today) = cx
                .try_global::<CompletionGlobalState>()
                .map(|s| {
                    let st = s.status();
                    let u = s.usage_report();
                    let label = st.state.label().to_lowercase();
                    let healthy = matches!(label.as_str(), "ready" | "active");
                    (
                        st.enabled,
                        healthy,
                        label,
                        st.model,
                        u.today.accepted,
                        u.today.lines,
                        u.today.shown,
                    )
                })
                .unwrap_or((false, false, "stopped".into(), String::new(), 0, 0, 0));

            let formatting_running = cx
                .try_global::<BridgeGlobalState>()
                .is_some_and(|s| s.formatting_running.load(Ordering::Acquire));

            let payload = WindowStatePayload {
                protocol: PROTOCOL_VERSION,
                folders,
                name,
                focused: window.is_window_active(),
                last_focused,
                review: ReviewStatePayload {
                    enabled: rev.enabled,
                    files: rev.total_files_pending,
                    pending: rev.total_files_pending.max(rev.active_file_changes),
                    claude: rev.active_file_claude_changes,
                    requests: rev.open_requests,
                    file: active_file,
                },
                claude: ClaudeStatePayload {
                    connected: rev.claude_connected,
                    last_heard: None,
                },
                tab_completion: CompletionStatePayload {
                    enabled: comp_enabled,
                    healthy: comp_healthy,
                    state: comp_state,
                    model: comp_model,
                    today: CompletionTodayPayload {
                        accepted: accepted_today,
                        lines: lines_today,
                        shown: shown_today,
                    },
                },
                formatting: FormattingStatePayload {
                    running: formatting_running,
                },
            };
            BridgeResponse::ok(id, serde_json::to_value(payload).unwrap_or(Value::Null))
        }
        "recent" => {
            let folders = cx
                .try_global::<BridgeGlobalState>()
                .map(BridgeGlobalState::recent_folders)
                .unwrap_or_default();
            BridgeResponse::ok(id, serde_json::to_value(folders).unwrap_or(json!([])))
        }
        "open" => {
            let Some(path) = request
                .params
                .as_ref()
                .and_then(|p| p.get("path"))
                .and_then(Value::as_str)
            else {
                return BridgeResponse::err(id, "invalid_params", "missing params.path");
            };
            let abs = PathBuf::from(path);
            let _ = workspace.update(cx, |workspace, cx| {
                workspace
                    .open_paths(vec![abs], workspace::OpenOptions::default(), None, window, cx)
                    .detach();
            });
            BridgeResponse::ok(id, json!({ "opened": path }))
        }
        "run" => {
            let Some(action_name) = request
                .params
                .as_ref()
                .and_then(|p| p.get("action"))
                .and_then(Value::as_str)
            else {
                return BridgeResponse::err(id, "invalid_params", "missing params.action");
            };
            let Some(action) = BridgeAction::from_wire_name(action_name) else {
                return BridgeResponse::err(
                    id,
                    "unknown_action",
                    format!("unsupported bridge action: {action_name}"),
                );
            };
            let result = execute_bridge_action(&workspace, action, window, cx);
            BridgeResponse::ok(id, result)
        }
        other => BridgeResponse::err(
            id,
            "unknown_method",
            format!("unsupported bridge method: {other}"),
        ),
    }
}

fn execute_bridge_action(
    workspace: &gpui::Entity<Workspace>,
    action: BridgeAction,
    window: &mut Window,
    cx: &mut App,
) -> Value {
    match action {
        BridgeAction::ApproveChange => {
            window.dispatch_action(Box::new(kot_change_review::ApproveChange), cx);
        }
        BridgeAction::ApproveFile => {
            window.dispatch_action(Box::new(kot_change_review::ApproveFile), cx);
        }
        BridgeAction::RequestChange => {
            window.activate_window();
            window.dispatch_action(Box::new(kot_change_review::RequestChange), cx);
        }
        BridgeAction::NextChange => {
            window.dispatch_action(Box::new(kot_change_review::NextChange), cx);
        }
        BridgeAction::PreviousChange => {
            window.dispatch_action(Box::new(kot_change_review::PreviousChange), cx);
        }
        BridgeAction::NextFile => {
            window.dispatch_action(Box::new(kot_change_review::NextFile), cx);
        }
        BridgeAction::PreviousFile => {
            window.dispatch_action(Box::new(kot_change_review::PreviousFile), cx);
        }
        BridgeAction::UndoRequest => {
            window.dispatch_action(Box::new(kot_change_review::UndoRequest), cx);
        }
        BridgeAction::CopyRequests => {
            window.dispatch_action(Box::new(kot_change_review::CopyRequests), cx);
        }
        BridgeAction::ToggleReview => {
            window.dispatch_action(Box::new(kot_change_review::ToggleReview), cx);
        }
        BridgeAction::AcceptSuggestion => {
            window.dispatch_action(Box::new(editor::actions::AcceptEditPrediction), cx);
        }
        BridgeAction::AcceptWord => {
            window.dispatch_action(Box::new(editor::actions::AcceptNextWordEditPrediction), cx);
        }
        BridgeAction::AcceptLine => {
            window.dispatch_action(Box::new(editor::actions::AcceptNextLineEditPrediction), cx);
        }
        BridgeAction::DismissSuggestion => {
            window.dispatch_action(Box::new(menu::Cancel), cx);
        }
        BridgeAction::Suggest => {
            window.dispatch_action(Box::new(kot_completion::Suggest), cx);
        }
        BridgeAction::ToggleTabCompletion => {
            window.dispatch_action(Box::new(kot_completion::Toggle), cx);
        }
        BridgeAction::Focus => {
            window.activate_window();
        }
        BridgeAction::FormatProject => {
            if let Some(root) = workspace
                .read(cx)
                .worktrees(cx)
                .next()
                .map(|wt| wt.read(cx).abs_path().to_path_buf())
            {
                return format_project_clean_files(&root);
            }
            return json!({ "formatted": 0, "checked": 0, "skipped": 0 });
        }
    }
    json!({ "ok": true })
}

/// Formats clean, non-reviewed tracked files using Prettier (4 spaces, no tabs)
/// and stages any formatting diffs, skipping files with unstaged changes under review.
fn format_project_clean_files(root: &Path) -> Value {
    let status_out = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(root)
        .output();
    let dirty_files: std::collections::HashSet<String> = status_out
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| l.get(3..).map(|p| p.trim().to_string()))
                .collect()
        })
        .unwrap_or_default();

    let ls_out = Command::new("git")
        .args(["ls-files"])
        .current_dir(root)
        .output();
    let Ok(ls_out) = ls_out else {
        return json!({ "formatted": 0, "checked": 0, "skipped": 0 });
    };
    let tracked: Vec<String> = String::from_utf8_lossy(&ls_out.stdout)
        .lines()
        .map(str::to_string)
        .collect();

    let mut checked = 0usize;
    let mut skipped = 0usize;
    let mut candidates = Vec::new();
    for rel in tracked {
        let is_prettier_target = rel.ends_with(".ts")
            || rel.ends_with(".tsx")
            || rel.ends_with(".js")
            || rel.ends_with(".jsx")
            || rel.ends_with(".json")
            || rel.ends_with(".css");
        if !is_prettier_target {
            continue;
        }
        checked += 1;
        if dirty_files.contains(&rel) {
            skipped += 1;
            continue;
        }
        candidates.push(rel);
    }

    let mut formatted = 0usize;
    if !candidates.is_empty()
        && Command::new("npx")
            .args([
                "--no-install",
                "prettier",
                "--write",
                "--tab-width",
                "4",
                "--no-use-tabs",
            ])
            .args(&candidates)
            .current_dir(root)
            .status()
            .is_ok_and(|s| s.success())
        && let Ok(diff_out) = Command::new("git")
            .args(["diff", "--name-only"])
            .current_dir(root)
            .output()
    {
        let changed: Vec<String> = String::from_utf8_lossy(&diff_out.stdout)
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        formatted = changed.len();
        if !changed.is_empty() {
            let _ = Command::new("git")
                .arg("add")
                .args(&changed)
                .current_dir(root)
                .status();
        }
    }

    json!({
        "formatted": formatted,
        "checked": checked,
        "skipped": skipped,
    })
}

fn install_bundled_anydeck_extension() -> Result<()> {
    let exe = std::env::current_exe()?;
    // Look next to app Resources or repo `.zed-kot/anydeck`
    let candidates = [
        exe.parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("Resources/zed-kot.anydeck-actionsource")),
        Some(PathBuf::from(".zed-kot/zed-kot.anydeck-actionsource")),
    ];
    for candidate in candidates.into_iter().flatten() {
        if candidate.exists() {
            Command::new("open").arg(&candidate).status()?;
            return Ok(());
        }
    }
    anyhow::bail!("zed-kot.anydeck-actionsource bundle not found; run .zed-kot/package.sh first")
}
