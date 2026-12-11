//! GPUI Python environment selector modal, Zed `Toolchain` activation for
//! Ruff/BasedPyright, and status bar indicator (SPEC-07).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Global, IntoElement,
    ParentElement, Render, SharedString, Styled, Task, WeakEntity, Window, rems,
};
use language::{LanguageName, Toolchain};
use parking_lot::Mutex;
use picker::{Picker, PickerDelegate};
use project::ProjectPath;
use ui::{Button, ButtonStyle, Color, Label, LabelSize, ListItem, ListItemSpacing, prelude::*};
use util::{ResultExt as _, rel_path::RelPath};
use workspace::{HideStatusItem, ModalView, StatusItemView, Workspace};

use crate::{
    SelectEnvironment,
    discovery::{
        PythonEnvSelection, PythonEnvironment, PythonSelectionStore, build_post_rc_zsh_zdotdir,
        discover_python_environments,
    },
    terminal_sessions::TerminalSessionStore,
};

pub struct PythonGlobalState {
    pub selections: Mutex<PythonSelectionStore>,
    pub terminal_sessions: Mutex<TerminalSessionStore>,
    pub hook_base_dir: PathBuf,
}

impl Global for PythonGlobalState {}

impl PythonGlobalState {
    fn new(home: &Path) -> Self {
        let base = home.join(".zed-kot");
        Self {
            selections: Mutex::new(PythonSelectionStore::load(base.join("python-envs.json"))),
            terminal_sessions: Mutex::new(TerminalSessionStore::load(
                base.join("terminal-sessions.json"),
            )),
            hook_base_dir: base.join("shell-hooks"),
        }
    }

    pub fn active_env_for(&self, workspace_root: &Path) -> ActiveEnvStatus {
        let discovered = discover_python_environments(workspace_root);
        let stored = self.selections.lock().get(workspace_root).cloned();
        match stored {
            Some(PythonEnvSelection::None) => ActiveEnvStatus::Disabled,
            Some(PythonEnvSelection::Selected(rel)) => {
                if let Some(env) = discovered.into_iter().find(|e| e.relative_path == rel) {
                    ActiveEnvStatus::Active(env)
                } else {
                    ActiveEnvStatus::Missing(rel)
                }
            }
            None => {
                if let Some(first) = discovered.into_iter().next() {
                    ActiveEnvStatus::AutoDetected(first)
                } else {
                    ActiveEnvStatus::NoneFound
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum ActiveEnvStatus {
    Active(PythonEnvironment),
    AutoDetected(PythonEnvironment),
    Missing(String),
    Disabled,
    NoneFound,
}

pub fn init(cx: &mut App) {
    let home = util::paths::home_dir().to_path_buf();
    cx.set_global(PythonGlobalState::new(&home));

    cx.observe_new(|workspace: &mut Workspace, _window, cx: &mut Context<Workspace>| {
        workspace.register_action(|workspace, _: &SelectEnvironment, window, cx| {
            open_selector_modal(workspace, window, cx);
        });

        // Auto-wire active Python venv into Zed's ToolchainStore (Ruff + BasedPyright)
        // and prepare post-RC zsh activation hook.
        sync_workspace_python_env(workspace, cx);

        let project = workspace.project().clone();
        cx.subscribe(&project, |workspace, _, event, cx| {
            if matches!(
                event,
                project::Event::WorktreeAdded(_) | project::Event::WorktreeRemoved(_)
            ) {
                sync_workspace_python_env(workspace, cx);
            }
        })
        .detach();
    })
    .detach();
}

fn sync_workspace_python_env(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    if let Some((wt_id, root)) = primary_worktree(workspace, cx)
        && let Some(status) = cx
            .try_global::<PythonGlobalState>()
            .map(|s| s.active_env_for(&root))
    {
        match status {
            ActiveEnvStatus::Active(env) | ActiveEnvStatus::AutoDetected(env) => {
                apply_python_env_to_workspace(workspace, wt_id, &root, &env, cx);
            }
            ActiveEnvStatus::Disabled => {
                clear_zsh_hook(wt_id, cx);
            }
            _ => {}
        }
    }
}

fn clear_zsh_hook(worktree_id: worktree::WorktreeId, cx: &App) {
    if let Some(state) = cx.try_global::<PythonGlobalState>() {
        let hook_dir = state
            .hook_base_dir
            .join(format!("wt-{}", worktree_id.to_usize()));
        let _ = std::fs::remove_dir_all(&hook_dir);
    }
}

fn primary_worktree(workspace: &Workspace, cx: &App) -> Option<(worktree::WorktreeId, PathBuf)> {
    let wt = workspace.worktrees(cx).next()?;
    let read = wt.read(cx);
    Some((read.id(), read.abs_path().to_path_buf()))
}

fn apply_python_env_to_workspace(
    workspace: &mut Workspace,
    worktree_id: worktree::WorktreeId,
    workspace_root: &Path,
    env: &PythonEnvironment,
    cx: &mut Context<Workspace>,
) {
    if let Some(state) = cx.try_global::<PythonGlobalState>() {
        let hook_dir = state.hook_base_dir.join(format!("wt-{}", worktree_id.to_usize()));
        let _ = build_post_rc_zsh_zdotdir(&env.path, &hook_dir);
    }

    let label = match &env.version {
        Some(ver) => format!("{} (Python {})", env.relative_path, ver),
        None => env.relative_path.clone(),
    };
    let python_exe = env.python_executable().to_string_lossy().into_owned();
    let mut activation_scripts = serde_json::Map::new();
    let posix_activate = env.path.join("bin/activate");
    if posix_activate.is_file() {
        activation_scripts.insert(
            "Posix".to_string(),
            serde_json::json!(posix_activate),
        );
    }
    let fish_activate = env.path.join("bin/activate.fish");
    if fish_activate.is_file() {
        activation_scripts.insert(
            "Fish".to_string(),
            serde_json::json!(fish_activate),
        );
    }
    let toolchain = Toolchain {
        name: SharedString::from(label.clone()),
        path: SharedString::from(python_exe.clone()),
        language_name: LanguageName::new("Python"),
        as_json: serde_json::json!({
            "name": env.relative_path,
            "kind": "Venv",
            "executable": python_exe,
            "version": env.version,
            "prefix": env.path,
            "arch": serde_json::Value::Null,
            "displayName": label,
            "project": workspace_root,
            "symlinks": serde_json::Value::Null,
            "manager": serde_json::Value::Null,
            "activation_scripts": activation_scripts,
        }),
    };
    workspace.project().update(cx, |project, cx| {
        project
            .activate_toolchain(
                ProjectPath {
                    worktree_id,
                    path: RelPath::empty().into(),
                },
                toolchain,
                cx,
            )
            .detach();
    });
}

fn open_selector_modal(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some((wt_id, root)) = primary_worktree(workspace, cx) else {
        return;
    };
    let discovered = discover_python_environments(&root);
    let workspace_handle = cx.weak_entity();
    workspace.toggle_modal(window, cx, move |window, cx| {
        SelectPythonEnvModal::new(workspace_handle, wt_id, root, discovered, window, cx)
    });
}

#[derive(Clone)]
enum EnvChoice {
    Venv(PythonEnvironment),
    None,
}

struct SelectPythonEnvModal {
    picker: Entity<Picker<PythonEnvPickerDelegate>>,
}

impl Focusable for SelectPythonEnvModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl EventEmitter<DismissEvent> for SelectPythonEnvModal {}
impl ModalView for SelectPythonEnvModal {}

impl SelectPythonEnvModal {
    fn new(
        workspace: WeakEntity<Workspace>,
        worktree_id: worktree::WorktreeId,
        workspace_root: PathBuf,
        envs: Vec<PythonEnvironment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut choices: Vec<EnvChoice> = envs.into_iter().map(EnvChoice::Venv).collect();
        choices.push(EnvChoice::None);
        let delegate = PythonEnvPickerDelegate {
            workspace,
            worktree_id,
            workspace_root,
            all_choices: choices.clone(),
            filtered: choices,
            selected_index: 0,
        };
        let picker = cx.new(|cx| {
            Picker::uniform_list(delegate, window, cx)
                .initial_width(rems(34.0))
                .show_scrollbar(true)
        });
        cx.subscribe(&picker, |_, _, _: &DismissEvent, cx| {
            cx.emit(DismissEvent);
        })
        .detach();
        Self { picker }
    }
}

impl Render for SelectPythonEnvModal {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.picker.clone()
    }
}

struct PythonEnvPickerDelegate {
    workspace: WeakEntity<Workspace>,
    worktree_id: worktree::WorktreeId,
    workspace_root: PathBuf,
    all_choices: Vec<EnvChoice>,
    filtered: Vec<EnvChoice>,
    selected_index: usize,
}

impl PickerDelegate for PythonEnvPickerDelegate {
    type ListItem = ListItem;

    fn name() -> &'static str {
        "python environment selector"
    }

    fn placeholder_text(&self, _window: &mut Window, _cx: &mut App) -> Arc<str> {
        "Select Python Virtual Environment...".into()
    }

    fn match_count(&self) -> usize {
        self.filtered.len()
    }

    fn selected_index(&self) -> usize {
        self.selected_index
    }

    fn set_selected_index(
        &mut self,
        ix: usize,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) {
        self.selected_index = ix;
    }

    fn update_matches(
        &mut self,
        query: String,
        _window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        let q = query.trim().to_lowercase();
        self.filtered = if q.is_empty() {
            self.all_choices.clone()
        } else {
            self.all_choices
                .iter()
                .filter(|choice| match choice {
                    EnvChoice::Venv(env) => env.relative_path.to_lowercase().contains(&q),
                    EnvChoice::None => "none".contains(&q),
                })
                .cloned()
                .collect()
        };
        self.selected_index = 0;
        cx.notify();
        Task::ready(())
    }

    fn confirm(&mut self, _secondary: bool, _window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(choice) = self.filtered.get(self.selected_index).cloned() else {
            return;
        };
        match choice {
            EnvChoice::Venv(env) => {
                if let Some(state) = cx.try_global::<PythonGlobalState>() {
                    state.selections.lock().set(
                        &self.workspace_root,
                        PythonEnvSelection::Selected(env.relative_path.clone()),
                    );
                }
                let wt_id = self.worktree_id;
                let root = self.workspace_root.clone();
                self.workspace
                    .update(cx, |workspace, cx| {
                        apply_python_env_to_workspace(workspace, wt_id, &root, &env, cx);
                    })
                    .log_err();
            }
            EnvChoice::None => {
                if let Some(state) = cx.try_global::<PythonGlobalState>() {
                    state
                        .selections
                        .lock()
                        .set(&self.workspace_root, PythonEnvSelection::None);
                }
                clear_zsh_hook(self.worktree_id, cx);
            }
        }
        cx.refresh_windows();
        cx.emit(DismissEvent);
    }

    fn dismissed(&mut self, _window: &mut Window, _cx: &mut Context<Picker<Self>>) {}

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        let choice = self.filtered.get(ix)?;
        let (title, detail) = match choice {
            EnvChoice::Venv(env) => (
                env.relative_path.clone(),
                env.version
                    .as_deref()
                    .map(|v| format!("Python {v}"))
                    .unwrap_or_else(|| "virtualenv".to_string()),
            ),
            EnvChoice::None => (
                "No Python Environment".to_string(),
                "Do not activate a venv for this folder".to_string(),
            ),
        };
        Some(
            ListItem::new(ix)
                .inset(true)
                .spacing(ListItemSpacing::Sparse)
                .toggle_state(selected)
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .gap_2()
                        .child(Label::new(title))
                        .child(Label::new(detail).size(LabelSize::XSmall).color(Color::Muted)),
                ),
        )
    }
}

/// Status bar indicator showing the active Python virtual environment.
pub struct PythonEnvStatusItem {
    workspace: WeakEntity<Workspace>,
    workspace_root: Option<PathBuf>,
}

impl PythonEnvStatusItem {
    pub fn new(workspace: &Workspace, cx: &mut Context<Self>) -> Self {
        let workspace_root = primary_worktree(workspace, cx).map(|(_, p)| p);
        let project = workspace.project().clone();
        cx.subscribe(&project, |this, _, event, cx| {
            if matches!(
                event,
                project::Event::WorktreeAdded(_) | project::Event::WorktreeRemoved(_)
            ) {
                this.workspace_root = this
                    .workspace
                    .upgrade()
                    .and_then(|ws| primary_worktree(ws.read(cx), cx))
                    .map(|(_, p)| p);
                cx.notify();
            }
        })
        .detach();
        Self {
            workspace: workspace.weak_handle(),
            workspace_root,
        }
    }
}

impl StatusItemView for PythonEnvStatusItem {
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

impl Render for PythonEnvStatusItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, color) = match (&self.workspace_root, cx.try_global::<PythonGlobalState>()) {
            (Some(root), Some(state)) => match state.active_env_for(root) {
                ActiveEnvStatus::Active(env) | ActiveEnvStatus::AutoDetected(env) => {
                    let ver = env
                        .version
                        .as_deref()
                        .map(|v| format!(" ({v})"))
                        .unwrap_or_default();
                    (
                        SharedString::from(format!("Py: {}{}", env.relative_path, ver)),
                        Color::Accent,
                    )
                }
                ActiveEnvStatus::Missing(rel) => (
                    SharedString::from(format!("Py: {rel} (missing)")),
                    Color::Warning,
                ),
                ActiveEnvStatus::Disabled => (SharedString::from("Py: None"), Color::Muted),
                ActiveEnvStatus::NoneFound => return gpui::div().into_any_element(),
            },
            _ => return gpui::div().into_any_element(),
        };

        Button::new("kot-python-env-btn", label)
            .style(ButtonStyle::Subtle)
            .label_size(LabelSize::XSmall)
            .color(color)
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(SelectEnvironment), cx);
            })
            .into_any_element()
    }
}
