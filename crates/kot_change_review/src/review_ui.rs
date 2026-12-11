//! GPUI inline hunk-review blocks, quiet tints, Request Change modal, and
//! fixed-position status-bar review controls (SPEC-03).

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use buffer_diff::{DiffHunkSecondaryStatus, DiffHunkStatusKind};
use collections::HashSet;
use editor::{
    Anchor, Editor, RowHighlightOptions, SelectionEffects,
    display_map::{BlockPlacement, BlockProperties, BlockStyle, CustomBlockId},
    scroll::Autoscroll,
};
use gpui::{
    App, ClipboardItem, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Global, Hsla, InteractiveElement, IntoElement, ParentElement, PromptLevel, Render,
    SharedString, Styled, Window, div, px,
};
use language::Point;
use multi_buffer::{Event as MultiBufferEvent, MultiBufferRow, ToPoint as _};
use parking_lot::Mutex;
use theme::ActiveTheme;
use ui::{Button, ButtonStyle, Color, Label, LabelSize, prelude::*};
use util::ResultExt as _;
use workspace::{HideStatusItem, ModalView, StatusItemView, Workspace};

use crate::{
    ApproveChange, ApproveFile, ConnectClaudeCode, CopyRequests, NextChange, NextFile,
    PreviousChange, PreviousFile, RequestChange, ToggleReview, UndoRequest,
    claude_record::{ClaudeRecordStore, find_claude_entry},
    groups::{HunkSpan, ReviewGroup, group_close_hunks},
    requests::RequestStore,
};

struct KotReviewAddedHighlight;
struct KotReviewDeletedHighlight;

/// Snapshot of review progress exposed to the status bar and `kot_anydeck` (SPEC-05).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangeReviewSnapshot {
    pub enabled: bool,
    pub active_file_changes: usize,
    pub active_file_claude_changes: usize,
    pub total_files_pending: usize,
    pub open_requests: usize,
    pub claude_connected: bool,
    pub claude_stopped_pending: bool,
}

#[derive(Clone)]
struct ActiveGroupData {
    group: ReviewGroup,
    anchor_range: Range<Anchor>,
    is_claude: bool,
}

#[derive(Default)]
struct EditorReviewAttachment {
    block_ids: HashSet<CustomBlockId>,
    groups: Vec<ActiveGroupData>,
}

/// Process-wide review state shared across windows and queried by Anydeck.
pub struct ReviewGlobalState {
    pub enabled: bool,
    pub auto_reveal: bool,
    pub requests: RequestStore,
    pub claude: ClaudeRecordStore,
    attachments: Mutex<HashMap<gpui::EntityId, EditorReviewAttachment>>,
}

impl Global for ReviewGlobalState {}

impl ReviewGlobalState {
    fn new() -> Self {
        let home = util::paths::home_dir().to_path_buf();
        Self {
            enabled: true,
            auto_reveal: true,
            requests: RequestStore::default(),
            claude: ClaudeRecordStore::new(&home),
            attachments: Mutex::new(HashMap::new()),
        }
    }

    pub fn snapshot(&self, active_editor_id: Option<gpui::EntityId>) -> ChangeReviewSnapshot {
        let attachments = self.attachments.lock();
        let (active_file_changes, active_file_claude_changes) = active_editor_id
            .and_then(|id| attachments.get(&id))
            .map(|a| {
                (
                    a.groups.len(),
                    a.groups.iter().filter(|g| g.is_claude).count(),
                )
            })
            .unwrap_or((0, 0));
        let total_files_pending = attachments
            .values()
            .filter(|a| !a.groups.is_empty())
            .count();
        let claude_stopped_pending =
            self.claude.claude_stopped_at.is_some() && total_files_pending > 0;
        ChangeReviewSnapshot {
            enabled: self.enabled,
            active_file_changes,
            active_file_claude_changes,
            total_files_pending,
            open_requests: self.requests.len(),
            claude_connected: self.claude.connected,
            claude_stopped_pending,
        }
    }
}

pub fn init(cx: &mut App) {
    cx.set_global(ReviewGlobalState::new());

    // Attach inline change review blocks & tints to every full Editor.
    cx.observe_new(|editor: &mut Editor, window, cx: &mut Context<Editor>| {
        if !editor.mode().is_full() {
            return;
        }
        let Some(window) = window else {
            return;
        };

        let buffer = editor.buffer().clone();
        cx.subscribe_in(&buffer, window, |editor, _, event, window, cx| {
            if matches!(
                event,
                MultiBufferEvent::BuffersEdited { .. }
                    | MultiBufferEvent::DiffHunksToggled
                    | MultiBufferEvent::Edited { .. }
                    | MultiBufferEvent::Reloaded
            ) {
                refresh_editor_review(editor, window, cx);
            }
        })
        .detach();

        let editor_id = cx.entity_id();
        cx.on_release(move |_, cx| {
            if let Some(state) = cx.try_global::<ReviewGlobalState>() {
                state.attachments.lock().remove(&editor_id);
            }
        })
        .detach();

        refresh_editor_review(editor, window, cx);
    })
    .detach();

    // Register workspace actions for change review.
    cx.observe_new(
        |workspace: &mut Workspace, _window, _cx: &mut Context<Workspace>| {
            workspace
                .register_action(|workspace, _: &ApproveChange, window, cx| {
                    approve_current_group(workspace, window, cx);
                })
                .register_action(|workspace, _: &ApproveFile, window, cx| {
                    approve_active_file(workspace, window, cx);
                })
                .register_action(|workspace, _: &RequestChange, window, cx| {
                    open_request_change_modal(workspace, window, cx);
                })
                .register_action(|_workspace, _: &UndoRequest, _window, cx| {
                    if cx.has_global::<ReviewGlobalState>() {
                        cx.global_mut::<ReviewGlobalState>().requests.undo_last();
                    }
                })
                .register_action(|_workspace, _: &CopyRequests, _window, cx| {
                    let formatted = cx
                        .try_global::<ReviewGlobalState>()
                        .and_then(|s| s.requests.format_all_for_agent());
                    if let Some(text) = formatted {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                })
                .register_action(|workspace, _: &NextChange, window, cx| {
                    navigate_change(workspace, true, window, cx);
                })
                .register_action(|workspace, _: &PreviousChange, window, cx| {
                    navigate_change(workspace, false, window, cx);
                })
                .register_action(|workspace, _: &NextFile, window, cx| {
                    navigate_changed_file(workspace, true, window, cx);
                })
                .register_action(|workspace, _: &PreviousFile, window, cx| {
                    navigate_changed_file(workspace, false, window, cx);
                })
                .register_action(|workspace, _: &ToggleReview, window, cx| {
                    if cx.has_global::<ReviewGlobalState>() {
                        let state = cx.global_mut::<ReviewGlobalState>();
                        state.enabled = !state.enabled;
                    }
                    refresh_workspace_editors(workspace, window, cx);
                })
                .register_action(|_workspace, _: &ConnectClaudeCode, window, cx| {
                    prompt_connect_claude_code(window, cx);
                });
        },
    )
    .detach();
}

fn is_hunk_unreviewed(secondary: DiffHunkSecondaryStatus) -> bool {
    matches!(
        secondary,
        DiffHunkSecondaryStatus::HasSecondaryHunk
            | DiffHunkSecondaryStatus::OverlapsWithSecondaryHunk
            | DiffHunkSecondaryStatus::SecondaryHunkAdditionPending
    )
}

fn quiet_added_tint(cx: &App) -> Hsla {
    let mut color = cx.theme().status().created_background;
    color.a = color.a.min(0.18);
    color
}

fn quiet_deleted_tint(cx: &App) -> Hsla {
    let mut color = cx.theme().status().deleted_background;
    color.a = color.a.min(0.18);
    color
}

fn refresh_workspace_editors(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let editors: Vec<Entity<Editor>> = workspace.items_of_type::<Editor>(cx).collect();
    for editor in editors {
        editor.update(cx, |editor, cx| {
            refresh_editor_review(editor, window, cx);
        });
    }
}

fn refresh_editor_review(
    editor: &mut Editor,
    _window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let editor_id = cx.entity_id();
    let enabled = cx
        .try_global::<ReviewGlobalState>()
        .is_some_and(|s| s.enabled);

    // Clear previous review blocks and quiet tints first.
    let old_blocks = cx
        .try_global::<ReviewGlobalState>()
        .and_then(|s| s.attachments.lock().remove(&editor_id))
        .map(|a| a.block_ids)
        .unwrap_or_default();
    if !old_blocks.is_empty() {
        editor.remove_blocks(old_blocks, None, cx);
    }
    editor.clear_row_highlights::<KotReviewAddedHighlight>();
    editor.clear_row_highlights::<KotReviewDeletedHighlight>();

    if !enabled {
        return;
    }

    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(singleton) = snapshot.as_singleton() else {
        return;
    };

    let abs_path: Option<PathBuf> = singleton
        .file()
        .and_then(|f| f.as_local())
        .map(|local| local.abs_path(cx));

    // Collect unstaged hunks (working tree vs git index).
    let raw_hunks: Vec<_> = snapshot
        .diff_hunks()
        .filter(|h| is_hunk_unreviewed(h.status.secondary))
        .collect();

    if raw_hunks.is_empty() {
        if let Some(state) = cx.try_global::<ReviewGlobalState>() {
            state
                .attachments
                .lock()
                .insert(editor_id, EditorReviewAttachment::default());
        }
        return;
    }

    let spans: Vec<HunkSpan> = raw_hunks
        .iter()
        .enumerate()
        .map(|(idx, hunk)| HunkSpan {
            start_row: hunk.row_range.start.0,
            end_row_exclusive: hunk.row_range.end.0.max(hunk.row_range.start.0 + 1),
            hunk_index: idx,
        })
        .collect();

    let groups = group_close_hunks(&spans);
    let mut blocks_to_insert: Vec<BlockProperties<Anchor>> = Vec::with_capacity(groups.len());
    let mut active_groups: Vec<ActiveGroupData> = Vec::with_capacity(groups.len());

    let editor_weak = cx.entity().downgrade();

    for (group_ix, group) in groups.into_iter().enumerate() {
        let start_point = Point::new(group.start_row, 0);
        let end_row = group
            .end_row_exclusive
            .saturating_sub(1)
            .min(snapshot.max_row().0);
        let end_point = Point::new(end_row, snapshot.line_len(MultiBufferRow(end_row)));
        let start_anchor = snapshot.anchor_before(start_point);
        let end_anchor = snapshot.anchor_after(end_point);

        // Apply quiet row tints for each hunk inside the group.
        for &hunk_idx in &group.hunk_indices {
            let hunk = &raw_hunks[hunk_idx];
            match hunk.status.kind {
                DiffHunkStatusKind::Added | DiffHunkStatusKind::Modified => {
                    editor.highlight_rows::<KotReviewAddedHighlight>(
                        hunk.multi_buffer_range.clone(),
                        quiet_added_tint,
                        RowHighlightOptions::default(),
                        cx,
                    );
                }
                DiffHunkStatusKind::Deleted => {
                    editor.highlight_rows::<KotReviewDeletedHighlight>(
                        hunk.multi_buffer_range.clone(),
                        quiet_deleted_tint,
                        RowHighlightOptions::default(),
                        cx,
                    );
                }
            }
        }

        // Check Claude Code attribution for lines in this group.
        let added_text: String = snapshot
            .text_for_range(start_point..end_point)
            .collect();
        let added_lines: Vec<&str> = added_text.lines().collect();
        let is_claude = abs_path
            .as_deref()
            .and_then(|path| {
                cx.try_global::<ReviewGlobalState>().map(|state| {
                    find_claude_entry(state.claude.entries_for_path(path), &added_lines, &[])
                        .is_some()
                })
            })
            .unwrap_or(false);

        let group_range = start_anchor..end_anchor;
        let approve_editor = editor_weak.clone();
        let approve_range = group_range.clone();
        let request_editor = editor_weak.clone();

        blocks_to_insert.push(BlockProperties {
            placement: BlockPlacement::Above(start_anchor),
            height: Some(1),
            style: BlockStyle::Fixed,
            priority: 10,
            render: Arc::new(move |block_cx| {
                let border = block_cx.theme().colors().border_variant;
                let bg = block_cx.theme().colors().surface_background;
                let approve_editor = approve_editor.clone();
                let approve_range = approve_range.clone();
                let request_editor = request_editor.clone();

                h_flex()
                    .w_full()
                    .h_full()
                    .px_2()
                    .gap_2()
                    .items_center()
                    .bg(bg)
                    .border_t_1()
                    .border_color(border)
                    .when(is_claude, |row| {
                        row.child(
                            div()
                                .px_1p5()
                                .rounded(px(3.0))
                                .bg(block_cx.theme().status().info_background)
                                .child(
                                    Label::new("Claude")
                                        .size(LabelSize::XSmall)
                                        .color(Color::Accent),
                                ),
                        )
                    })
                    .child(
                        Button::new(("kot-approve", group_ix), "Approve (⌘Y)")
                            .style(ButtonStyle::Tinted(ui::TintColor::Accent))
                            .label_size(LabelSize::XSmall)
                            .on_click(move |_, window, cx| {
                                approve_editor
                                    .update(cx, |editor, cx| {
                                        editor.stage_or_unstage_diff_hunks(
                                            true,
                                            vec![approve_range.clone()],
                                            window,
                                            cx,
                                        );
                                    })
                                    .log_err();
                            }),
                    )
                    .child(
                        Button::new(("kot-request", group_ix), "Request Change (⌥⌘N)")
                            .style(ButtonStyle::Subtle)
                            .label_size(LabelSize::XSmall)
                            .on_click(move |_, window, cx| {
                                request_editor
                                    .update(cx, |editor, cx| {
                                        editor.change_selections(
                                            SelectionEffects::no_scroll(),
                                            window,
                                            cx,
                                            |s| s.select_ranges([start_anchor..start_anchor]),
                                        );
                                    })
                                    .log_err();
                                window.dispatch_action(Box::new(RequestChange), cx);
                            }),
                    )
                    .into_any_element()
            }),
        });

        active_groups.push(ActiveGroupData {
            group,
            anchor_range: group_range,
            is_claude,
        });
    }

    let inserted_ids: HashSet<CustomBlockId> = editor
        .insert_blocks(blocks_to_insert, None, cx)
        .into_iter()
        .collect();

    if let Some(state) = cx.try_global::<ReviewGlobalState>() {
        state.attachments.lock().insert(
            editor_id,
            EditorReviewAttachment {
                block_ids: inserted_ids,
                groups: active_groups,
            },
        );
    }
}

fn active_editor(workspace: &Workspace, cx: &App) -> Option<Entity<Editor>> {
    workspace
        .active_item(cx)
        .and_then(|item| item.downcast::<Editor>())
}

fn cursor_row_for_editor(editor: &Entity<Editor>, cx: &App) -> u32 {
    let ed = editor.read(cx);
    let snapshot = ed.buffer().read(cx).snapshot(cx);
    ed.selections.newest_anchor().head().to_point(&snapshot).row
}

fn current_group_for_editor(editor: &Entity<Editor>, cx: &App) -> Option<ActiveGroupData> {
    let editor_id = editor.entity_id();
    let cursor_row = cursor_row_for_editor(editor, cx);
    let state = cx.try_global::<ReviewGlobalState>()?;
    let attachments = state.attachments.lock();
    let att = attachments.get(&editor_id)?;
    att.groups
        .iter()
        .find(|g| cursor_row >= g.group.start_row && cursor_row < g.group.end_row_exclusive)
        .or_else(|| att.groups.first())
        .cloned()
}

fn approve_current_group(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = active_editor(workspace, cx) else {
        return;
    };
    let Some(group) = current_group_for_editor(&editor, cx) else {
        return;
    };
    let was_last_group = cx
        .try_global::<ReviewGlobalState>()
        .and_then(|s| s.attachments.lock().get(&editor.entity_id()).map(|a| a.groups.len()))
        .unwrap_or(0)
        <= 1;

    editor.update(cx, |editor, cx| {
        editor.stage_or_unstage_diff_hunks(true, vec![group.anchor_range], window, cx);
    });

    if was_last_group {
        navigate_changed_file(workspace, true, window, cx);
    }
}

fn approve_active_file(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = active_editor(workspace, cx) else {
        return;
    };
    let ranges: Vec<Range<Anchor>> = cx
        .try_global::<ReviewGlobalState>()
        .and_then(|s| {
            s.attachments
                .lock()
                .get(&editor.entity_id())
                .map(|a| a.groups.iter().map(|g| g.anchor_range.clone()).collect())
        })
        .unwrap_or_default();

    if ranges.is_empty() {
        return;
    }

    editor.update(cx, |editor, cx| {
        editor.stage_or_unstage_diff_hunks(true, ranges, window, cx);
    });
    navigate_changed_file(workspace, true, window, cx);
}

fn navigate_change(
    workspace: &mut Workspace,
    forward: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = active_editor(workspace, cx) else {
        return;
    };
    let cursor_row = cursor_row_for_editor(&editor, cx);

    let target = cx.try_global::<ReviewGlobalState>().and_then(|state| {
        let attachments = state.attachments.lock();
        let att = attachments.get(&editor.entity_id())?;
        if att.groups.is_empty() {
            return None;
        }
        if forward {
            att.groups
                .iter()
                .find(|g| g.group.start_row > cursor_row)
                .or_else(|| att.groups.first())
                .cloned()
        } else {
            att.groups
                .iter()
                .rev()
                .find(|g| g.group.start_row < cursor_row)
                .or_else(|| att.groups.last())
                .cloned()
        }
    });

    if let Some(group) = target {
        editor.update(cx, |editor, cx| {
            let start = group.anchor_range.start;
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::center()).unfold(),
                window,
                cx,
                |s| s.select_ranges([start..start]),
            );
        });
    } else {
        navigate_changed_file(workspace, forward, window, cx);
    }
}

fn navigate_changed_file(
    workspace: &mut Workspace,
    forward: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let project = workspace.project().clone();
    let current_path = active_editor(workspace, cx).and_then(|ed| {
        ed.read(cx)
            .buffer()
            .read(cx)
            .as_singleton()
            .and_then(|b| project::File::from_dyn(b.read(cx).file()))
            .map(|file| project::ProjectPath {
                worktree_id: file.worktree_id(cx),
                path: file.path.clone(),
            })
    });

    let mut changed_paths: Vec<project::ProjectPath> = Vec::new();
    let git_store = project.read(cx).git_store().read(cx);
    for repo in git_store.repositories().values() {
        let repo = repo.read(cx);
        for entry in repo.status() {
            if entry.status.has_changes()
                && !entry.status.staging().is_fully_staged()
                && let Some(project_path) = repo.repo_path_to_project_path(&entry.repo_path, cx)
            {
                changed_paths.push(project_path);
            }
        }
    }
    changed_paths.sort_by(|a, b| a.path.cmp(&b.path));
    changed_paths.dedup();

    if changed_paths.is_empty() {
        return;
    }

    let next_path = match current_path.and_then(|cur| changed_paths.iter().position(|p| p == &cur))
    {
        Some(ix) if forward => changed_paths[(ix + 1) % changed_paths.len()].clone(),
        Some(ix) => changed_paths[(ix + changed_paths.len() - 1) % changed_paths.len()].clone(),
        None => changed_paths[0].clone(),
    };

    workspace
        .open_path(next_path, None, true, window, cx)
        .detach_and_log_err(cx);
}

fn prompt_connect_claude_code(window: &mut Window, cx: &mut App) {
    let home = util::paths::home_dir().to_path_buf();
    let already_connected = cx
        .try_global::<ReviewGlobalState>()
        .is_some_and(|s| s.claude.connected);
    let message = if already_connected {
        "Claude Code hooks are already connected in ~/.claude/settings.json. Refresh hook script?"
    } else {
        "Connect Claude Code to zed-kot?"
    };
    let answer = window.prompt(
        PromptLevel::Info,
        message,
        Some("This adds PostToolUse and Stop hooks to ~/.claude/settings.json. Recorded tool summaries stay locally on your Mac."),
        &["Connect", "Cancel"],
        cx,
    );
    cx.spawn(async move |cx| {
        if let Ok(0) = answer.await {
            cx.update(|cx| {
                if cx.has_global::<ReviewGlobalState>() {
                    cx.global_mut::<ReviewGlobalState>()
                        .claude
                        .install_hooks(&home)
                        .log_err();
                }
            });
        }
    })
    .detach();
}

/// Modal prompt for typing a change request note (`⌥⌘N`), copying it to the
/// clipboard formatted for Claude Code.
struct RequestChangeModal {
    file_path: String,
    start_line: u32,
    end_line: u32,
    passage: String,
    note_editor: Entity<Editor>,
}

impl Focusable for RequestChangeModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.note_editor.focus_handle(cx)
    }
}

impl EventEmitter<DismissEvent> for RequestChangeModal {}
impl ModalView for RequestChangeModal {}

impl RequestChangeModal {
    fn new(
        file_path: String,
        start_line: u32,
        end_line: u32,
        passage: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let note_editor = cx.new(|cx| {
            let mut ed = Editor::single_line(window, cx);
            ed.set_placeholder_text("Describe the change you want the agent to make...", window, cx);
            ed
        });
        Self {
            file_path,
            start_line,
            end_line,
            passage,
            note_editor,
        }
    }

    fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let note = self.note_editor.read(cx).text(cx).trim().to_string();
        if note.is_empty() {
            cx.emit(DismissEvent);
            return;
        }
        let req = cx.update_global::<ReviewGlobalState, _>(|state, _| {
            state.requests.add(
                self.file_path.clone(),
                self.start_line,
                self.end_line,
                self.passage.clone(),
                note,
            )
        });
        cx.write_to_clipboard(ClipboardItem::new_string(req.format_for_agent()));
        cx.emit(DismissEvent);
    }
}

impl Render for RequestChangeModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().colors().elevated_surface_background;
        let border = cx.theme().colors().border;
        let header = format!(
            "Request Change — {} (lines {}-{})",
            self.file_path, self.start_line, self.end_line
        );

        v_flex()
            .w(px(520.0))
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
            .child(Label::new(header).size(LabelSize::Small).color(Color::Default))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(cx.theme().colors().border_focused)
                    .child(self.note_editor.clone()),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        Label::new("Enter copies prompt for agent · Esc cancels")
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(
                        Button::new("kot-submit-request", "Copy Request")
                            .style(ButtonStyle::Filled)
                            .label_size(LabelSize::XSmall)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit(window, cx);
                            })),
                    ),
            )
    }
}

fn open_request_change_modal(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = active_editor(workspace, cx) else {
        return;
    };
    let Some(group) = current_group_for_editor(&editor, cx) else {
        return;
    };

    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let file_path = snapshot
        .as_singleton()
        .and_then(|b| b.file())
        .map(|f| f.path().as_unix_str().to_string())
        .unwrap_or_else(|| "untitled".to_string());
    let start_row = group.group.start_row;
    let end_row = group
        .group
        .end_row_exclusive
        .saturating_sub(1)
        .min(snapshot.max_row().0);
    let passage: String = snapshot
        .text_for_range(
            Point::new(start_row, 0)..Point::new(end_row, snapshot.line_len(MultiBufferRow(end_row))),
        )
        .collect();

    workspace.toggle_modal(window, cx, move |window, cx| {
        RequestChangeModal::new(file_path, start_row + 1, end_row + 1, passage, window, cx)
    });
}

/// Fixed-position status bar review controls + Connect Claude Code indicator.
pub struct ChangeReviewStatusItem {
    active_editor_id: Option<gpui::EntityId>,
}

impl ChangeReviewStatusItem {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            active_editor_id: None,
        }
    }
}

impl StatusItemView for ChangeReviewStatusItem {
    fn set_active_pane_item(
        &mut self,
        active_pane_item: Option<&dyn workspace::ItemHandle>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_editor_id = active_pane_item
            .and_then(|item| item.downcast::<Editor>())
            .map(|ed| ed.entity_id());
        cx.notify();
    }

    fn hide_setting(&self, _cx: &App) -> Option<HideStatusItem> {
        None
    }
}

impl Render for ChangeReviewStatusItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = cx
            .try_global::<ReviewGlobalState>()
            .map(|s| s.snapshot(self.active_editor_id))
            .unwrap_or_default();

        let claude_label: SharedString = if snapshot.claude_connected {
            if snapshot.claude_stopped_pending {
                "Claude Ready".into()
            } else {
                "Claude ✓".into()
            }
        } else {
            "Connect Claude Code".into()
        };

        let claude_color = if snapshot.claude_stopped_pending {
            Color::Success
        } else if snapshot.claude_connected {
            Color::Accent
        } else {
            Color::Muted
        };

        h_flex()
            .gap_1()
            .items_center()
            // Fixed-position navigation arrows (do not shift across file switches)
            .child(
                Button::new("kot-rev-prev-file", "«")
                    .style(ButtonStyle::Subtle)
                    .label_size(LabelSize::XSmall)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(PreviousFile), cx);
                    }),
            )
            .child(
                Button::new("kot-rev-prev", "◀")
                    .style(ButtonStyle::Subtle)
                    .label_size(LabelSize::XSmall)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(PreviousChange), cx);
                    }),
            )
            .child(
                Button::new("kot-rev-next", "▶")
                    .style(ButtonStyle::Subtle)
                    .label_size(LabelSize::XSmall)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(NextChange), cx);
                    }),
            )
            .child(
                Button::new("kot-rev-next-file", "»")
                    .style(ButtonStyle::Subtle)
                    .label_size(LabelSize::XSmall)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(NextFile), cx);
                    }),
            )
            .child(
                Button::new(
                    "kot-rev-approve-file",
                    format!(
                        "✓ Review: {} ({}f)",
                        snapshot.active_file_changes, snapshot.total_files_pending
                    ),
                )
                .style(ButtonStyle::Subtle)
                .label_size(LabelSize::XSmall)
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(ApproveFile), cx);
                }),
            )
            .child(
                Button::new("kot-claude-connect", claude_label)
                    .style(ButtonStyle::Subtle)
                    .label_size(LabelSize::XSmall)
                    .color(claude_color)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(ConnectClaudeCode), cx);
                    }),
            )
    }
}
