//! GPUI worktree switcher modal, create-worktree modal, and status bar item (SPEC-06).

use std::path::PathBuf;
use std::sync::Arc;

use editor::Editor;
use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement, Render, SharedString, Styled, Task, WeakEntity, Window, div, px, rems,
};
use kot_team::DEFAULT_WORKTREE_INCLUDE_FILES;
use picker::{Picker, PickerDelegate};
use theme::ActiveTheme;
use ui::{Button, ButtonStyle, Color, Label, LabelSize, ListItem, ListItemSpacing, prelude::*};
use util::ResultExt as _;
use workspace::{HideStatusItem, ModalView, OpenOptions, StatusItemView, Workspace};

use crate::{
    CreateWorktree, SwitchWorktree,
    git_worktrees::{WorktreeEntry, create_claude_worktree, list_worktrees, seed_worktree_files},
};

pub fn init(cx: &mut App) {
    cx.observe_new(
        |workspace: &mut Workspace, _window, _cx: &mut Context<Workspace>| {
            workspace
                .register_action(|workspace, _: &SwitchWorktree, window, cx| {
                    open_worktree_switcher(workspace, window, cx);
                })
                .register_action(|workspace, _: &CreateWorktree, window, cx| {
                    open_create_worktree_modal(workspace, window, cx);
                });
        },
    )
    .detach();
}

fn primary_root(workspace: &Workspace, cx: &App) -> Option<PathBuf> {
    workspace
        .worktrees(cx)
        .next()
        .map(|wt| wt.read(cx).abs_path().to_path_buf())
}

fn open_worktree_switcher(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(root) = primary_root(workspace, cx) else {
        return;
    };
    let entries = list_worktrees(&root).unwrap_or_default();
    let main_root = entries
        .iter()
        .find(|e| e.is_main)
        .map(|e| e.path.clone())
        .unwrap_or_else(|| root.clone());
    let workspace_handle = cx.weak_entity();
    workspace.toggle_modal(window, cx, move |window, cx| {
        WorktreeSwitcherModal::new(workspace_handle, root, main_root, entries, window, cx)
    });
}

fn open_create_worktree_modal(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(root) = primary_root(workspace, cx) else {
        return;
    };
    let main_root = list_worktrees(&root)
        .ok()
        .and_then(|list| list.into_iter().find(|e| e.is_main).map(|e| e.path))
        .unwrap_or(root);
    let workspace_handle = cx.weak_entity();
    workspace.toggle_modal(window, cx, move |window, cx| {
        CreateWorktreeModal::new(workspace_handle, main_root, window, cx)
    });
}

struct WorktreeSwitcherModal {
    picker: Entity<Picker<WorktreePickerDelegate>>,
}

impl Focusable for WorktreeSwitcherModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl EventEmitter<DismissEvent> for WorktreeSwitcherModal {}
impl ModalView for WorktreeSwitcherModal {}

impl WorktreeSwitcherModal {
    fn new(
        workspace: WeakEntity<Workspace>,
        current_root: PathBuf,
        main_root: PathBuf,
        entries: Vec<WorktreeEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let delegate = WorktreePickerDelegate {
            workspace,
            current_root,
            main_root,
            all_entries: entries.clone(),
            filtered: entries,
            selected_index: 0,
        };
        let picker = cx.new(|cx| {
            Picker::uniform_list(delegate, window, cx)
                .initial_width(rems(38.0))
                .show_scrollbar(true)
        });
        cx.subscribe(&picker, |_, _, _: &DismissEvent, cx| {
            cx.emit(DismissEvent);
        })
        .detach();
        Self { picker }
    }
}

impl Render for WorktreeSwitcherModal {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.picker.clone()
    }
}

struct WorktreePickerDelegate {
    workspace: WeakEntity<Workspace>,
    current_root: PathBuf,
    main_root: PathBuf,
    all_entries: Vec<WorktreeEntry>,
    filtered: Vec<WorktreeEntry>,
    selected_index: usize,
}

impl PickerDelegate for WorktreePickerDelegate {
    type ListItem = ListItem;

    fn name() -> &'static str {
        "worktree switcher"
    }

    fn placeholder_text(&self, _window: &mut Window, _cx: &mut App) -> Arc<str> {
        "Switch Git Worktree (↵ open · ⌥↵ new window)...".into()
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
            self.all_entries.clone()
        } else {
            self.all_entries
                .iter()
                .filter(|e| {
                    e.name.to_lowercase().contains(&q)
                        || e.branch
                            .as_deref()
                            .is_some_and(|b| b.to_lowercase().contains(&q))
                })
                .cloned()
                .collect()
        };
        self.selected_index = 0;
        cx.notify();
        Task::ready(())
    }

    fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(entry) = self.filtered.get(self.selected_index).cloned() else {
            return;
        };
        if !entry.is_main {
            let _ = seed_worktree_files(&self.main_root, &entry.path, DEFAULT_WORKTREE_INCLUDE_FILES);
        }
        let target_path = entry.path;
        let workspace = self.workspace.clone();
        workspace
            .update(cx, |workspace, cx| {
                let mut options = OpenOptions::default();
                if secondary {
                    options.add_dirs_to_sidebar = false;
                }
                workspace
                    .open_paths(vec![target_path], options, None, window, cx)
                    .detach();
            })
            .log_err();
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
        let entry = self.filtered.get(ix)?;
        let is_current = entry.path == self.current_root;
        let branch = entry.branch.as_deref().unwrap_or("(detached)");
        let badge = if entry.is_main {
            "main"
        } else if is_current {
            "current"
        } else {
            "worktree"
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
                        .child(
                            h_flex()
                                .gap_2()
                                .child(Label::new(entry.name.clone()))
                                .child(
                                    Label::new(branch.to_string())
                                        .size(LabelSize::XSmall)
                                        .color(Color::Accent),
                                ),
                        )
                        .child(
                            Label::new(badge)
                                .size(LabelSize::XSmall)
                                .color(if is_current {
                                    Color::Success
                                } else {
                                    Color::Muted
                                }),
                        ),
                ),
        )
    }
}

struct CreateWorktreeModal {
    workspace: WeakEntity<Workspace>,
    main_root: PathBuf,
    branch_editor: Entity<Editor>,
    error: Option<String>,
}

impl Focusable for CreateWorktreeModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.branch_editor.focus_handle(cx)
    }
}

impl EventEmitter<DismissEvent> for CreateWorktreeModal {}
impl ModalView for CreateWorktreeModal {}

impl CreateWorktreeModal {
    fn new(
        workspace: WeakEntity<Workspace>,
        main_root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let branch_editor = cx.new(|cx| {
            let mut ed = Editor::single_line(window, cx);
            ed.set_placeholder_text("Branch name (existing or new)...", window, cx);
            ed
        });
        Self {
            workspace,
            main_root,
            branch_editor,
            error: None,
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let branch = self.branch_editor.read(cx).text(cx).trim().to_string();
        if branch.is_empty() {
            cx.emit(DismissEvent);
            return;
        }
        match create_claude_worktree(&self.main_root, &branch) {
            Ok(target_path) => {
                self.workspace
                    .update(cx, |workspace, cx| {
                        workspace
                            .open_paths(vec![target_path], OpenOptions::default(), None, window, cx)
                            .detach();
                    })
                    .log_err();
                cx.emit(DismissEvent);
            }
            Err(err) => {
                self.error = Some(err.to_string());
                cx.notify();
            }
        }
    }
}

impl Render for CreateWorktreeModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().colors().elevated_surface_background;
        let border = cx.theme().colors().border;
        v_flex()
            .w(px(460.0))
            .p_3()
            .gap_2()
            .bg(bg)
            .border_1()
            .border_color(border)
            .rounded(px(8.0))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                this.submit(window, cx);
            }))
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| {
                cx.emit(DismissEvent);
            }))
            .child(Label::new("Create Git Worktree (.claude/worktrees/)").size(LabelSize::Small))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(cx.theme().colors().border_focused)
                    .child(self.branch_editor.clone()),
            )
            .when_some(self.error.clone(), |el, err| {
                el.child(Label::new(err).size(LabelSize::XSmall).color(Color::Error))
            })
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        Label::new("Seeds .env / .dev.vars / CLAUDE.local.md automatically")
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(
                        Button::new("kot-create-wt", "Create")
                            .style(ButtonStyle::Filled)
                            .label_size(LabelSize::XSmall)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit(window, cx);
                            })),
                    ),
            )
    }
}

/// Compact status bar indicator to switch/create worktrees.
pub struct WorktreeStatusItem {
    workspace: WeakEntity<Workspace>,
    label: SharedString,
}

impl WorktreeStatusItem {
    pub fn new(workspace: &Workspace, cx: &mut Context<Self>) -> Self {
        let label = Self::compute_label(workspace, cx);
        let project = workspace.project().clone();
        cx.subscribe(&project, |this, _, event, cx| {
            if matches!(
                event,
                project::Event::WorktreeAdded(_) | project::Event::WorktreeRemoved(_)
            ) {
                if let Some(ws) = this.workspace.upgrade() {
                    this.label = Self::compute_label(ws.read(cx), cx);
                    cx.notify();
                }
            }
        })
        .detach();
        Self {
            workspace: workspace.weak_handle(),
            label,
        }
    }

    fn compute_label(workspace: &Workspace, cx: &App) -> SharedString {
        let label = primary_root(workspace, cx)
            .and_then(|r| {
                list_worktrees(&r).ok().map(|list| {
                    if list.len() > 1 {
                        format!("WT ({})", list.len())
                    } else {
                        "Worktrees".to_string()
                    }
                })
            })
            .unwrap_or_else(|| "Worktrees".to_string());
        SharedString::from(label)
    }
}

impl StatusItemView for WorktreeStatusItem {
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

impl Render for WorktreeStatusItem {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("kot-worktrees-btn", self.label.clone())
            .style(ButtonStyle::Subtle)
            .label_size(LabelSize::XSmall)
            .color(Color::Muted)
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(SwitchWorktree), cx);
            })
    }
}
