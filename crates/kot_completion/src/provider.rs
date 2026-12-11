//! Zed `EditPredictionDelegate` implementation backed by `kot_completion`
//! (single-in-flight local Ollama FIM + progressive read-ahead + usage tracking)
//! plus the Status Bar health indicator and Tab Completion control modal.

use std::process::Child;
use std::sync::Arc;
use std::time::{Duration, Instant};

use edit_prediction_types::{
    EditPrediction, EditPredictionDelegate, EditPredictionDiscardReason, EditPredictionIconSet,
    EditPredictionRequestTrigger, SuggestionDisplayType,
};
use futures::AsyncReadExt as _;
use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString, Styled, Task, Window,
    div, px,
};
use http_client::{AsyncBody, HttpClient, Method, Request};
use icons::IconName;
use kot_team::is_never_shared_path;
use language::{Anchor, Buffer, ToOffset as _};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use theme::ActiveTheme;
use ui::{Button, ButtonStyle, Color, Label, LabelSize, prelude::*};
use workspace::{HideStatusItem, ModalView, StatusItemView, Workspace};

use crate::{
    OpenPanel, ResetUsage, SelectLargeModel, SelectSmallModel, SetUp, StopServer, Suggest, Toggle,
    prompt::{
        MAX_SUFFIX_CHARS, QWEN_FIM_STOP_TOKENS, build_qwen_fim_prompt, compute_prefix_start,
        compute_read_ahead_chunks, should_suggest_at_cursor,
    },
    server::{
        CONTEXT_TOKENS, CompletionHealth, CompletionState, CompletionStatus, DEFAULT_MODEL,
        KEEP_ALIVE, LARGER_MODEL, ManagedOllamaConfig, can_offer_larger_model,
        install_managed_ollama_blocking, pull_model_blocking, spawn_managed_ollama,
    },
    usage::{UsageReport, UsageStore},
};

const BACKOFF_DURATION: Duration = Duration::from_secs(15);
const OVERTAKEN_PAUSE: Duration = Duration::from_millis(300);
const CURSOR_REST_READ_AHEAD: Duration = Duration::from_millis(400);
const READ_AHEAD_WINDOW: Duration = Duration::from_secs(120);

#[derive(Serialize)]
struct OllamaGenerateRequest<'a> {
    model: &'a str,
    prompt: &'a str,
    raw: bool,
    stream: bool,
    keep_alive: &'a str,
    options: OllamaOptions,
}

#[derive(Serialize)]
struct OllamaOptions {
    num_ctx: u32,
    num_predict: u32,
    temperature: f32,
    stop: Vec<&'static str>,
}

#[derive(Deserialize)]
struct OllamaGenerateResponse {
    response: String,
}

/// Shared process-wide completion state queried by editors, the status bar,
/// and `kot_anydeck` (SPEC-05).
pub struct CompletionGlobalState {
    pub enabled: bool,
    pub config: ManagedOllamaConfig,
    pub state: CompletionState,
    pub message: Option<String>,
    pub can_offer_larger: bool,
    pub http_client: Arc<dyn HttpClient>,
    pub usage: Mutex<UsageStore>,
    child: Mutex<Option<Child>>,
    backoff_until: Mutex<Option<Instant>>,
    in_flight: Mutex<bool>,
    last_typing_at: Mutex<Option<Instant>>,
    cached_prefix_len: Mutex<usize>,
}

impl Global for CompletionGlobalState {}

impl CompletionGlobalState {
    fn new(http_client: Arc<dyn HttpClient>) -> Self {
        let home = util::paths::home_dir().to_path_buf();
        let config = ManagedOllamaConfig::from_home(&home);
        let usage_path = config.usage_file_path();
        let initial_state = if config.is_managed() {
            if config.is_installed() {
                CompletionState::Stopped
            } else {
                CompletionState::NeedsSetup
            }
        } else {
            CompletionState::Starting
        };

        Self {
            enabled: true,
            config,
            state: initial_state,
            message: None,
            can_offer_larger: can_offer_larger_model(),
            http_client,
            usage: Mutex::new(UsageStore::load(usage_path)),
            child: Mutex::new(None),
            backoff_until: Mutex::new(None),
            in_flight: Mutex::new(false),
            last_typing_at: Mutex::new(None),
            cached_prefix_len: Mutex::new(0),
        }
    }

    pub fn status(&self) -> CompletionStatus {
        CompletionStatus {
            enabled: self.enabled,
            managed: self.config.is_managed(),
            state: self.state,
            message: self.message.clone(),
            endpoint: self.config.endpoint_url(),
            model: self.config.model.clone(),
            can_offer_larger_model: self.can_offer_larger,
        }
    }

    pub fn usage_report(&self) -> UsageReport {
        self.usage.lock().report()
    }

    pub fn stop_managed_server(&mut self) {
        if let Some(mut child) = self.child.lock().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if self.config.is_managed() && self.config.is_installed() {
            self.state = CompletionState::Stopped;
            self.message = Some("Server stopped".to_string());
        }
    }
}

pub fn init(http_client: Arc<dyn HttpClient>, cx: &mut App) {
    cx.set_global(CompletionGlobalState::new(http_client));

    // Probe whether an already-running local Ollama server is listening on :11535.
    probe_server_health(cx);

    cx.observe_new(
        |workspace: &mut Workspace, _window, _cx: &mut Context<Workspace>| {
            workspace
                .register_action(|workspace, _: &OpenPanel, window, cx| {
                    workspace.toggle_modal(window, cx, |window, cx| {
                        TabCompletionModal::new(window, cx)
                    });
                })
                .register_action(|_workspace, _: &Toggle, _window, cx| {
                    if cx.has_global::<CompletionGlobalState>() {
                        let state = cx.global_mut::<CompletionGlobalState>();
                        state.enabled = !state.enabled;
                    }
                })
                .register_action(|_workspace, _: &SetUp, _window, cx| {
                    start_setup_or_launch(cx);
                })
                .register_action(|_workspace, _: &StopServer, _window, cx| {
                    if cx.has_global::<CompletionGlobalState>() {
                        cx.global_mut::<CompletionGlobalState>()
                            .stop_managed_server();
                    }
                })
                .register_action(|_workspace, _: &SelectSmallModel, _window, cx| {
                    select_model(DEFAULT_MODEL, cx);
                })
                .register_action(|_workspace, _: &SelectLargeModel, _window, cx| {
                    if cx
                        .try_global::<CompletionGlobalState>()
                        .is_some_and(|s| s.can_offer_larger)
                    {
                        select_model(LARGER_MODEL, cx);
                    }
                })
                .register_action(|_workspace, _: &ResetUsage, _window, cx| {
                    if let Some(state) = cx.try_global::<CompletionGlobalState>() {
                        state.usage.lock().reset();
                    }
                })
                .register_action(|_workspace, _: &Suggest, window, cx| {
                    window.dispatch_action(Box::new(editor::actions::ShowEditPrediction), cx);
                });
        },
    )
    .detach();
}

fn select_model(model: &str, cx: &mut App) {
    let model = model.to_string();
    if cx.has_global::<CompletionGlobalState>() {
        let state = cx.global_mut::<CompletionGlobalState>();
        state.config.model = model;
        *state.cached_prefix_len.lock() = 0;
    }
    start_setup_or_launch(cx);
}

fn probe_server_health(cx: &mut App) {
    let Some((http, endpoint)) = cx
        .try_global::<CompletionGlobalState>()
        .map(|s| (s.http_client.clone(), s.config.endpoint_url()))
    else {
        return;
    };
    cx.spawn(async move |cx| {
        let Ok(req) = Request::builder()
            .method(Method::GET)
            .uri(format!("{endpoint}/api/tags"))
            .body(AsyncBody::empty())
        else {
            return;
        };
        let reachable = http
            .send(req)
            .await
            .is_ok_and(|resp| resp.status().is_success());
        cx.update(|cx| {
            if cx.has_global::<CompletionGlobalState>() && reachable {
                let state = cx.global_mut::<CompletionGlobalState>();
                state.state = CompletionState::Ready;
                state.message = None;
            }
        });
    })
    .detach();
}

fn start_setup_or_launch(cx: &mut App) {
    if !cx.has_global::<CompletionGlobalState>() {
        return;
    }
    let config = {
        let state = cx.global_mut::<CompletionGlobalState>();
        state.state = if state.config.is_installed() {
            CompletionState::Starting
        } else {
            CompletionState::SettingUp
        };
        state.message = Some("Preparing local Ollama model server...".to_string());
        state.config.clone()
    };

    cx.spawn(async move |cx| {
        let model = config.model.clone();
        let bg_config = config.clone();
        let result = cx
            .background_executor()
            .spawn(async move {
                if !bg_config.is_installed() {
                    install_managed_ollama_blocking(&bg_config)?;
                }
                let child = spawn_managed_ollama(&bg_config)?;
                smol::Timer::after(Duration::from_millis(800)).await;
                pull_model_blocking(&bg_config, &model)?;
                anyhow::Ok(child)
            })
            .await;

        cx.update(|cx| {
            if cx.has_global::<CompletionGlobalState>() {
                let state = cx.global_mut::<CompletionGlobalState>();
                match result {
                    Ok(child) => {
                        *state.child.lock() = Some(child);
                        state.state = CompletionState::Ready;
                        state.message = None;
                        *state.backoff_until.lock() = None;
                    }
                    Err(err) => {
                        state.state = CompletionState::Failed;
                        state.message = Some(err.to_string());
                    }
                }
            }
        });
    })
    .detach();
}

struct CachedSuggestion {
    buffer_id: language::BufferId,
    cursor: Anchor,
    text: Arc<str>,
}

/// Zed `EditPredictionDelegate` wired to `kot_completion`'s local loopback
/// Ollama FIM runtime with KV-cache read-ahead and `NEVER_SHARE` enforcement.
pub struct KotEditPredictionDelegate {
    pending_task: Option<Task<()>>,
    read_ahead_task: Option<Task<()>>,
    suggestion: Option<CachedSuggestion>,
    is_refreshing: bool,
}

impl KotEditPredictionDelegate {
    pub fn new() -> Self {
        Self {
            pending_task: None,
            read_ahead_task: None,
            suggestion: None,
            is_refreshing: false,
        }
    }

    fn buffer_path(buffer: &Entity<Buffer>, cx: &App) -> Option<String> {
        buffer
            .read(cx)
            .file()
            .map(|f| f.path().as_unix_str().to_string())
    }
}

impl Default for KotEditPredictionDelegate {
    fn default() -> Self {
        Self::new()
    }
}

impl EditPredictionDelegate for KotEditPredictionDelegate {
    fn name() -> &'static str {
        "kot_completion"
    }

    fn display_name() -> &'static str {
        "Local Tab Completion"
    }

    fn show_predictions_in_menu() -> bool {
        true
    }

    fn supports_jump_to_edit() -> bool {
        false
    }

    fn icons(&self, _cx: &App) -> EditPredictionIconSet {
        EditPredictionIconSet::new(IconName::Sparkle)
    }

    fn is_enabled(&self, buffer: &Entity<Buffer>, _cursor: Anchor, cx: &App) -> bool {
        let Some(state) = cx.try_global::<CompletionGlobalState>() else {
            return false;
        };
        if !state.enabled || state.state != CompletionState::Ready {
            return false;
        }
        // SPEC-04 REQ-04.4: NEVER send secret-bearing files to any model.
        if let Some(path) = Self::buffer_path(buffer, cx)
            && is_never_shared_path(&path)
        {
            return false;
        }
        true
    }

    fn is_refreshing(&self, _cx: &App) -> bool {
        self.is_refreshing
    }

    fn refresh(
        &mut self,
        buffer: Entity<Buffer>,
        cursor_position: Anchor,
        debounce_duration: Duration,
        trigger: EditPredictionRequestTrigger,
        cx: &mut Context<Self>,
    ) {
        if !self.is_enabled(&buffer, cursor_position, cx) {
            self.suggestion = None;
            return;
        }

        let Some((http, endpoint, model, managed, in_backoff, already_in_flight, prev_cached)) =
            cx.try_global::<CompletionGlobalState>().map(|s| {
                let in_backoff = s
                    .backoff_until
                    .lock()
                    .is_some_and(|until| Instant::now() < until);
                let in_flight = *s.in_flight.lock();
                let cached = *s.cached_prefix_len.lock();
                if matches!(trigger, EditPredictionRequestTrigger::BufferEdit) {
                    *s.last_typing_at.lock() = Some(Instant::now());
                }
                (
                    s.http_client.clone(),
                    s.config.endpoint_url(),
                    s.config.model.clone(),
                    s.config.is_managed(),
                    in_backoff,
                    in_flight,
                    cached,
                )
            })
        else {
            return;
        };

        if in_backoff {
            return;
        }

        let snapshot = buffer.read(cx).snapshot();
        let cursor_offset = cursor_position.to_offset(&snapshot);
        let point = snapshot.offset_to_point(cursor_offset);
        let line_end = language::Point::new(point.row, snapshot.line_len(point.row));
        let line_after: String = snapshot.text_for_range(point..line_end).collect();
        if !should_suggest_at_cursor(&line_after)
            && !matches!(trigger, EditPredictionRequestTrigger::Explicit)
        {
            self.suggestion = None;
            return;
        }

        let full_before: String = snapshot.text_for_range(0..cursor_offset).collect();
        let before_chars: Vec<char> = full_before.chars().collect();
        let prefix_start = compute_prefix_start(before_chars.len());
        let prefix: String = before_chars[prefix_start..].iter().collect();

        let suffix_end = (cursor_offset + MAX_SUFFIX_CHARS * 4).min(snapshot.len());
        let suffix: String = snapshot
            .text_for_range(cursor_offset..suffix_end)
            .collect::<String>()
            .chars()
            .take(MAX_SUFFIX_CHARS)
            .collect();

        let rel_path = Self::buffer_path(&buffer, cx).unwrap_or_else(|| "file".to_string());
        let prompt = build_qwen_fim_prompt("workspace", &rel_path, &[], &prefix, &suffix);
        let prefix_len = prefix.chars().count();
        let buffer_id = snapshot.remote_id();

        // Schedule progressive chunked read-ahead when cursor rests after typing (managed server only).
        if managed {
            let ra_http = http.clone();
            let ra_endpoint = endpoint.clone();
            let ra_model = model.clone();
            let ra_prefix = prefix.clone();
            self.read_ahead_task = Some(cx.spawn(async move |_, cx| {
                cx.background_executor().timer(CURSOR_REST_READ_AHEAD).await;
                let should_warm = cx.update(|cx| {
                    cx.try_global::<CompletionGlobalState>().is_some_and(|s| {
                        !*s.in_flight.lock()
                            && s.last_typing_at
                                .lock()
                                .is_some_and(|t| t.elapsed() <= READ_AHEAD_WINDOW)
                    })
                });
                if !should_warm {
                    return;
                }
                for chunk in compute_read_ahead_chunks(&ra_prefix, prev_cached) {
                    let body = serde_json::to_string(&OllamaGenerateRequest {
                        model: &ra_model,
                        prompt: &format!("<|fim_prefix|>{chunk}"),
                        raw: true,
                        stream: false,
                        keep_alive: KEEP_ALIVE,
                        options: OllamaOptions {
                            num_ctx: CONTEXT_TOKENS,
                            num_predict: 1,
                            temperature: 0.0,
                            stop: QWEN_FIM_STOP_TOKENS.to_vec(),
                        },
                    });
                    let Ok(body) = body else { break };
                    let Ok(req) = Request::builder()
                        .method(Method::POST)
                        .uri(format!("{ra_endpoint}/api/generate"))
                        .header("Content-Type", "application/json")
                        .body(AsyncBody::from(body))
                    else {
                        break;
                    };
                    if ra_http.send(req).await.is_err() {
                        break;
                    }
                    let chunk_len = chunk.chars().count();
                    let _ = cx.update(|cx| {
                        if let Some(s) = cx.try_global::<CompletionGlobalState>() {
                            *s.cached_prefix_len.lock() = chunk_len;
                        }
                    });
                }
            }));
        }

        let effective_delay = if already_in_flight {
            debounce_duration.max(OVERTAKEN_PAUSE)
        } else {
            debounce_duration
        };

        self.is_refreshing = true;
        self.pending_task = Some(cx.spawn(async move |this, cx| {
            if !effective_delay.is_zero() {
                cx.background_executor().timer(effective_delay).await;
            }

            // Strictly one completion request in flight at the model server.
            let acquired = cx.update(|cx| {
                cx.try_global::<CompletionGlobalState>().is_some_and(|s| {
                    let mut flag = s.in_flight.lock();
                    if *flag {
                        false
                    } else {
                        *flag = true;
                        true
                    }
                })
            });
            if !acquired {
                let _ = this.update(cx, |this, cx| {
                    this.is_refreshing = false;
                    cx.notify();
                });
                return;
            }

            let response_text = async {
                let req_body = serde_json::to_string(&OllamaGenerateRequest {
                    model: &model,
                    prompt: &prompt,
                    raw: true,
                    stream: false,
                    keep_alive: KEEP_ALIVE,
                    options: OllamaOptions {
                        num_ctx: CONTEXT_TOKENS,
                        num_predict: 64,
                        temperature: 0.1,
                        stop: QWEN_FIM_STOP_TOKENS.to_vec(),
                    },
                })?;
                let req = Request::builder()
                    .method(Method::POST)
                    .uri(format!("{endpoint}/api/generate"))
                    .header("Content-Type", "application/json")
                    .body(AsyncBody::from(req_body))?;
                let mut resp = http.send(req).await?;
                let mut body = String::new();
                resp.body_mut().read_to_string(&mut body).await?;
                if !resp.status().is_success() {
                    anyhow::bail!("Ollama HTTP {}: {}", resp.status(), body);
                }
                let parsed: OllamaGenerateResponse = serde_json::from_str(&body)?;
                anyhow::Ok(parsed.response)
            }
            .await;

            cx.update(|cx| {
                if cx.has_global::<CompletionGlobalState>() {
                    let s = cx.global_mut::<CompletionGlobalState>();
                    *s.in_flight.lock() = false;
                    match &response_text {
                        Ok(_) => {
                            *s.cached_prefix_len.lock() = prefix_len;
                            *s.backoff_until.lock() = None;
                        }
                        Err(err) => {
                            *s.backoff_until.lock() = Some(Instant::now() + BACKOFF_DURATION);
                            s.message = Some(err.to_string());
                        }
                    }
                }
            });

            let _ = this.update(cx, |this, cx| {
                this.is_refreshing = false;
                if let Ok(text) = response_text
                    && !text.is_empty()
                {
                    this.suggestion = Some(CachedSuggestion {
                        buffer_id,
                        cursor: cursor_position,
                        text: Arc::from(text),
                    });
                } else {
                    this.suggestion = None;
                }
                cx.notify();
            });
        }));
    }

    fn did_show(&mut self, _display_type: SuggestionDisplayType, cx: &mut Context<Self>) {
        if let Some(state) = cx.try_global::<CompletionGlobalState>() {
            state.usage.lock().record_shown();
        }
    }

    fn accept(&mut self, cx: &mut Context<Self>) {
        if let Some(suggestion) = self.suggestion.take()
            && let Some(state) = cx.try_global::<CompletionGlobalState>()
        {
            state.usage.lock().record_accepted(&suggestion.text);
        }
    }

    fn discard(&mut self, _reason: EditPredictionDiscardReason, _cx: &mut Context<Self>) {
        self.suggestion = None;
    }

    fn suggest(
        &mut self,
        buffer: &Entity<Buffer>,
        cursor_position: Anchor,
        cx: &mut Context<Self>,
    ) -> Option<EditPrediction> {
        let cached = self.suggestion.as_ref()?;
        let snapshot = buffer.read(cx).snapshot();
        if cached.buffer_id != snapshot.remote_id() {
            return None;
        }
        if cached.cursor.to_offset(&snapshot) != cursor_position.to_offset(&snapshot) {
            return None;
        }
        Some(EditPrediction::Local {
            id: None,
            edits: vec![(cursor_position..cursor_position, cached.text.clone())],
            cursor_position: None,
            edit_preview: None,
        })
    }
}

/// Right-hand status bar indicator for Local Tab Completion (green/red/neutral).
pub struct CompletionStatusItem;

impl CompletionStatusItem {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self
    }
}

impl StatusItemView for CompletionStatusItem {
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

impl Render for CompletionStatusItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = cx
            .try_global::<CompletionGlobalState>()
            .map(CompletionGlobalState::status);
        let (label, color) = match status {
            Some(s) => {
                let color = match s.state.health(s.enabled) {
                    CompletionHealth::Good => Color::Success,
                    CompletionHealth::Problem => Color::Error,
                    CompletionHealth::Neutral => Color::Muted,
                };
                let short_model = if s.model.contains("7b") {
                    "7B"
                } else if s.model.contains("1.5b") {
                    "1.5B"
                } else {
                    "Local"
                };
                let text = if !s.enabled {
                    "Tab: Off".to_string()
                } else if s.state == CompletionState::Ready {
                    format!("Tab: {short_model}")
                } else {
                    format!("Tab: {}", s.state.label())
                };
                (SharedString::from(text), color)
            }
            None => (SharedString::from("Tab: Off"), Color::Muted),
        };

        Button::new("kot-tab-completion-status", label)
            .style(ButtonStyle::Subtle)
            .label_size(LabelSize::XSmall)
            .color(color)
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(OpenPanel), cx);
            })
    }
}

/// Modal view for managing local Ollama, switching 1.5B/7B models, and viewing
/// local-only daily / 7-day / all-time usage stats.
pub struct TabCompletionModal {
    focus_handle: FocusHandle,
}

impl Focusable for TabCompletionModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<DismissEvent> for TabCompletionModal {}
impl ModalView for TabCompletionModal {}

impl TabCompletionModal {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
        }
    }
}

impl Render for TabCompletionModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((status, usage)) = cx
            .try_global::<CompletionGlobalState>()
            .map(|s| (s.status(), s.usage_report()))
        else {
            return div().into_any_element();
        };

        let bg = cx.theme().colors().elevated_surface_background;
        let border = cx.theme().colors().border;
        let health_color = match status.state.health(status.enabled) {
            CompletionHealth::Good => Color::Success,
            CompletionHealth::Problem => Color::Error,
            CompletionHealth::Neutral => Color::Muted,
        };

        let row = |label: &'static str, c: crate::usage::UsageCounts| {
            h_flex()
                .w_full()
                .justify_between()
                .child(Label::new(label).size(LabelSize::XSmall).color(Color::Muted))
                .child(
                    Label::new(format!(
                        "{} / {} ({}%) · {} lines · {} chars",
                        c.accepted,
                        c.shown,
                        c.acceptance_rate_percent(),
                        c.lines,
                        c.characters
                    ))
                    .size(LabelSize::XSmall),
                )
        };

        v_flex()
            .track_focus(&self.focus_handle)
            .w(px(500.0))
            .p_4()
            .gap_3()
            .bg(bg)
            .border_1()
            .border_color(border)
            .rounded(px(8.0))
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| {
                cx.emit(DismissEvent);
            }))
            .child(
                h_flex()
                    .justify_between()
                    .child(Label::new("Local Tab Completion").size(LabelSize::Default))
                    .child(
                        Label::new(status.state.label())
                            .size(LabelSize::Small)
                            .color(health_color),
                    ),
            )
            .child(
                Label::new(format!("{} · {}", status.model, status.endpoint))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .when_some(status.message.clone(), |el, msg| {
                el.child(Label::new(msg).size(LabelSize::XSmall).color(Color::Warning))
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("kot-tc-setup", "Set Up / Start")
                            .style(ButtonStyle::Filled)
                            .label_size(LabelSize::XSmall)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(SetUp), cx);
                            }),
                    )
                    .child(
                        Button::new("kot-tc-stop", "Stop Server")
                            .style(ButtonStyle::Subtle)
                            .label_size(LabelSize::XSmall)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(StopServer), cx);
                            }),
                    )
                    .child(
                        Button::new(
                            "kot-tc-toggle",
                            if status.enabled { "Disable" } else { "Enable" },
                        )
                        .style(ButtonStyle::Subtle)
                        .label_size(LabelSize::XSmall)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(Toggle), cx);
                        }),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("kot-tc-1.5b", "Qwen2.5-Coder 1.5B (Fast)")
                            .style(if status.model == DEFAULT_MODEL {
                                ButtonStyle::Tinted(ui::TintColor::Accent)
                            } else {
                                ButtonStyle::Subtle
                            })
                            .label_size(LabelSize::XSmall)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(SelectSmallModel), cx);
                            }),
                    )
                    .when(status.can_offer_larger_model, |el| {
                        el.child(
                            Button::new("kot-tc-7b", "Qwen2.5-Coder 7B (16 GB+)")
                                .style(if status.model == LARGER_MODEL {
                                    ButtonStyle::Tinted(ui::TintColor::Accent)
                                } else {
                                    ButtonStyle::Subtle
                                })
                                .label_size(LabelSize::XSmall)
                                .on_click(|_, window, cx| {
                                    window.dispatch_action(Box::new(SelectLargeModel), cx);
                                }),
                        )
                    }),
            )
            .child(
                v_flex()
                    .gap_1()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().colors().border_variant)
                    .child(
                        h_flex()
                            .justify_between()
                            .child(
                                Label::new(format!("Usage (local only, since {})", usage.since))
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .child(
                                Button::new("kot-tc-reset", "Reset Statistics")
                                    .style(ButtonStyle::Subtle)
                                    .label_size(LabelSize::XSmall)
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(Box::new(ResetUsage), cx);
                                    }),
                            ),
                    )
                    .child(row("Today", usage.today))
                    .child(row("Last 7 days", usage.week))
                    .child(row("All time", usage.total)),
            )
            .into_any_element()
    }
}
