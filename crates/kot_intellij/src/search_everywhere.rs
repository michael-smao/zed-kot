//! Unified 6-tab IntelliJ Search Everywhere modal (`⇧⇧`), Go to Class (`⌘O`),
//! Go to Symbol (`⌥⌘O`), Files, Actions, and Text search with live previews.

use std::cmp::Reverse;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{self, AtomicBool},
};

use command_palette_hooks::CommandPaletteFilter;
use editor::{Bias, Editor, SelectionEffects, scroll::Autoscroll, styled_runs_for_code_label};
use fuzzy::{StringMatch, StringMatchCandidate};
use gpui::{
    Action, AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    HighlightStyle, InteractiveElement, IntoElement, ParentElement, Render, Styled, StyledText,
    Task, TextStyle, WeakEntity, Window, div, px, relative, rems,
};
use language::{Anchor, Buffer, HighlightedText, ToOffset as _};
use ordered_float::OrderedFloat;
use picker::{MatchLocation, Picker, PickerDelegate, PreviewUpdate};
use project::{
    Candidates, PathMatchCandidateSet, Project, ProjectPath, Symbol,
    lsp_store::SymbolLocation,
    search::{SearchQuery, SearchResult},
};
use settings::Settings;
use theme::ActiveTheme;
use theme_settings::ThemeSettings;
use ui::{HighlightedLabel, Label, LabelLike, ListItem, ListItemSpacing, prelude::*};
use util::{ResultExt as _, paths::PathMatcher, rel_path::RelPath};
use workspace::{ModalView, Workspace};
use worktree::WorktreeId;

use crate::{
    GoToAction, GoToClass, GoToFile, GoToSymbol, NextTab, PrevTab, SearchEverywhere,
    query::{
        QualifiedSymbolQuery, SearchTab, humanize_action_name, is_class_symbol_kind,
        symbol_kind_badge,
    },
};

const MAX_RESULTS_PER_CATEGORY: usize = 80;
const MAX_ALL_TAB_RESULTS: usize = 100;
const MAX_TEXT_RESULTS: usize = 100;

struct AvailableAction {
    name: SharedString,
    raw_name: &'static str,
    action: Box<dyn Action>,
}

#[derive(Clone)]
struct FileEntry {
    worktree_id: WorktreeId,
    rel_path: Arc<RelPath>,
    display_path: String,
    file_name: String,
    abs_path: Option<PathBuf>,
    positions: Vec<usize>,
    score: f64,
}

#[derive(Clone)]
struct SymbolEntry {
    symbol: Symbol,
    display_path: String,
    line_number: u32,
    positions: Vec<usize>,
    score: f64,
}

#[derive(Clone)]
struct TextEntry {
    buffer: Entity<Buffer>,
    display_path: String,
    line_number: u32,
    line_text: String,
    anchor_range: std::ops::Range<Anchor>,
    byte_range: std::ops::Range<usize>,
}

#[derive(Clone)]
struct ActionEntry {
    index: usize,
    name: SharedString,
    raw_name: &'static str,
    positions: Vec<usize>,
    score: f64,
}

#[derive(Clone)]
enum SearchItem {
    Class(SymbolEntry),
    Symbol(SymbolEntry),
    File(FileEntry),
    Action(ActionEntry),
    Text(TextEntry),
}

impl SearchItem {
    fn score(&self) -> f64 {
        match self {
            Self::Class(s) => s.score + 0.15,
            Self::File(f) => f.score + 0.10,
            Self::Symbol(s) => s.score,
            Self::Action(a) => a.score - 0.05,
            Self::Text(_) => 0.0,
        }
    }
}

pub struct SearchEverywhereModal {
    picker: Entity<Picker<SearchEverywhereDelegate>>,
}

impl Focusable for SearchEverywhereModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl EventEmitter<DismissEvent> for SearchEverywhereModal {}
impl ModalView for SearchEverywhereModal {}

impl SearchEverywhereModal {
    /// Opens Search Everywhere on `tab`.
    ///
    /// If the modal is already open:
    /// - When `cycle_if_open` is `true` (e.g. pressing `⇧⇧` again), advances to the next tab.
    /// - Otherwise, switches to `tab` (or dismisses if already on `tab`).
    pub fn toggle_or_cycle(
        workspace: &mut Workspace,
        tab: SearchTab,
        cycle_if_open: bool,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        if let Some(existing) = workspace.active_modal::<Self>(cx) {
            let current_tab = existing.read(cx).active_tab(cx);
            if cycle_if_open {
                existing.update(cx, |modal, cx| modal.switch_tab(current_tab.next(), window, cx));
            } else if current_tab == tab {
                workspace.hide_modal(window, cx);
            } else {
                existing.update(cx, |modal, cx| modal.switch_tab(tab, window, cx));
            }
            return;
        }

        if workspace.has_active_modal(window, cx) && !workspace.hide_modal(window, cx) {
            return;
        }

        let previous_focus = window.focused(cx);
        let project = workspace.project().clone();
        let workspace_handle = cx.weak_entity();
        let actions = collect_available_actions(window, cx);

        workspace.toggle_modal(window, cx, move |window, cx| {
            Self::new(workspace_handle, project, tab, actions, previous_focus, window, cx)
        });
    }

    fn new(
        workspace: WeakEntity<Workspace>,
        project: Entity<Project>,
        initial_tab: SearchTab,
        actions: Vec<AvailableAction>,
        previous_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let delegate = SearchEverywhereDelegate::new(
            workspace,
            project.clone(),
            initial_tab,
            actions,
            previous_focus,
        );
        let preview = picker_preview::editor_preview(project, window, cx);
        let picker = cx.new(|cx| {
            Picker::uniform_list_with_preview(delegate, preview, window, cx)
                .initial_width(rems(46.0))
                .show_scrollbar(true)
        });
        cx.subscribe(&picker, |_, _, _: &DismissEvent, cx| {
            cx.emit(DismissEvent);
        })
        .detach();
        Self { picker }
    }

    pub fn active_tab(&self, cx: &App) -> SearchTab {
        self.picker.read(cx).delegate.active_tab
    }

    pub fn switch_tab(&mut self, tab: SearchTab, window: &mut Window, cx: &mut Context<Self>) {
        self.picker.update(cx, |picker, cx| {
            if picker.delegate.active_tab == tab {
                return;
            }
            picker.delegate.active_tab = tab;
            picker.delegate.selected_index = 0;
            picker.refresh_placeholder(window, cx);
            picker.refresh(window, cx);
        });
    }
}

impl Render for SearchEverywhereModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("SearchEverywhere")
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                let next = this.active_tab(cx).next();
                this.switch_tab(next, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| {
                let prev = this.active_tab(cx).prev();
                this.switch_tab(prev, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SearchEverywhere, window, cx| {
                let next = this.active_tab(cx).next();
                this.switch_tab(next, window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoToClass, window, cx| {
                if this.active_tab(cx) == SearchTab::Classes {
                    cx.emit(DismissEvent);
                } else {
                    this.switch_tab(SearchTab::Classes, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &GoToSymbol, window, cx| {
                if this.active_tab(cx) == SearchTab::Symbols {
                    cx.emit(DismissEvent);
                } else {
                    this.switch_tab(SearchTab::Symbols, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &GoToFile, window, cx| {
                if this.active_tab(cx) == SearchTab::Files {
                    cx.emit(DismissEvent);
                } else {
                    this.switch_tab(SearchTab::Files, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &GoToAction, window, cx| {
                if this.active_tab(cx) == SearchTab::Actions {
                    cx.emit(DismissEvent);
                } else {
                    this.switch_tab(SearchTab::Actions, window, cx);
                }
            }))
            .child(self.picker.clone())
    }
}

fn collect_available_actions(window: &mut Window, cx: &mut App) -> Vec<AvailableAction> {
    let filter = CommandPaletteFilter::try_global(cx);
    window
        .available_actions(cx)
        .into_iter()
        .filter_map(|action| {
            if filter.is_some_and(|filter| filter.is_hidden(&*action)) {
                return None;
            }
            let raw_name = action.name();
            if !kot_team::AGENT_CHAT_ENABLED
                && (raw_name.starts_with("agent::")
                    || raw_name.starts_with("assistant::")
                    || raw_name.starts_with("inline_assistant::"))
            {
                return None;
            }
            if !kot_team::ZED_CLOUD_ENABLED
                && (raw_name.starts_with("collab::")
                    || raw_name.starts_with("collab_panel::")
                    || raw_name.starts_with("client::SignIn"))
            {
                return None;
            }
            Some(AvailableAction {
                name: SharedString::from(humanize_action_name(raw_name)),
                raw_name,
                action,
            })
        })
        .collect()
}

pub struct SearchEverywhereDelegate {
    workspace: WeakEntity<Workspace>,
    project: Entity<Project>,
    active_tab: SearchTab,
    actions: Vec<AvailableAction>,
    action_candidates: Vec<StringMatchCandidate>,
    previous_focus: Option<FocusHandle>,
    matches: Vec<SearchItem>,
    selected_index: usize,
    cancel_flag: Arc<AtomicBool>,
}

impl SearchEverywhereDelegate {
    fn new(
        workspace: WeakEntity<Workspace>,
        project: Entity<Project>,
        active_tab: SearchTab,
        actions: Vec<AvailableAction>,
        previous_focus: Option<FocusHandle>,
    ) -> Self {
        let action_candidates = actions
            .iter()
            .enumerate()
            .map(|(ix, cmd)| StringMatchCandidate::new(ix, &cmd.name))
            .collect();
        Self {
            workspace,
            project,
            active_tab,
            actions,
            action_candidates,
            previous_focus,
            matches: Vec::new(),
            selected_index: 0,
            cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    fn build_symbol_entries(
        symbols: Vec<Symbol>,
        tab: SearchTab,
        parsed: &QualifiedSymbolQuery,
        project: &Project,
        show_root_name: bool,
        cx: &App,
    ) -> Vec<SymbolEntry> {
        let path_style = project.path_style(cx);
        let mut filtered: Vec<(Symbol, String, u32)> = Vec::new();
        for symbol in symbols {
            if tab == SearchTab::Classes && !is_class_symbol_kind(symbol.kind) {
                continue;
            }
            let display_path = match &symbol.path {
                SymbolLocation::InProject(project_path) => {
                    let mut path = project_path.path.to_rel_path_buf();
                    if show_root_name
                        && let Some(worktree) = project.worktree_for_id(project_path.worktree_id, cx)
                    {
                        path = worktree.read(cx).root_name().join(&path);
                    }
                    path.display(path_style).into_owned()
                }
                SymbolLocation::OutsideProject { abs_path, .. } => {
                    abs_path.to_string_lossy().into_owned()
                }
            };
            if !parsed.matches_container(symbol.container_name.as_deref(), &display_path) {
                continue;
            }
            let line_number = symbol.range.start.0.row + 1;
            filtered.push((symbol, display_path, line_number));
        }

        let candidates: Vec<StringMatchCandidate> = filtered
            .iter()
            .enumerate()
            .map(|(ix, (sym, _, _))| StringMatchCandidate::new(ix, sym.label.filter_text()))
            .collect();

        let string_matches: Vec<StringMatch> = if parsed.member.is_empty() {
            (0..filtered.len().min(MAX_RESULTS_PER_CATEGORY))
                .map(|ix| StringMatch {
                    candidate_id: ix,
                    score: 1.0,
                    positions: Vec::new(),
                    string: filtered[ix].0.label.filter_text().to_string(),
                })
                .collect()
        } else {
            cx.foreground_executor().block_on(fuzzy::match_strings(
                &candidates,
                &parsed.member,
                false,
                true,
                MAX_RESULTS_PER_CATEGORY,
                &Default::default(),
                cx.background_executor().clone(),
            ))
        };

        let mut results: Vec<SymbolEntry> = string_matches
            .into_iter()
            .map(|mut mat| {
                let (symbol, display_path, line_number) = &filtered[mat.candidate_id];
                let filter_start = symbol.label.filter_range.start;
                for pos in &mut mat.positions {
                    *pos += filter_start;
                }
                SymbolEntry {
                    symbol: symbol.clone(),
                    display_path: display_path.clone(),
                    line_number: *line_number,
                    positions: mat.positions,
                    score: mat.score,
                }
            })
            .collect();

        results.sort_by_key(|entry| Reverse(OrderedFloat(entry.score)));
        results
    }

    fn match_actions(&self, query: &str, cx: &App) -> Vec<ActionEntry> {
        if query.trim().is_empty() {
            return self
                .actions
                .iter()
                .enumerate()
                .take(40)
                .map(|(index, cmd)| ActionEntry {
                    index,
                    name: cmd.name.clone(),
                    raw_name: cmd.raw_name,
                    positions: Vec::new(),
                    score: 0.1,
                })
                .collect();
        }
        let matches = cx.foreground_executor().block_on(fuzzy::match_strings(
            &self.action_candidates,
            query,
            false,
            true,
            MAX_RESULTS_PER_CATEGORY,
            &Default::default(),
            cx.background_executor().clone(),
        ));
        matches
            .into_iter()
            .map(|mat| {
                let cmd = &self.actions[mat.candidate_id];
                ActionEntry {
                    index: mat.candidate_id,
                    name: cmd.name.clone(),
                    raw_name: cmd.raw_name,
                    positions: mat.positions,
                    score: mat.score,
                }
            })
            .collect()
    }
}

impl PickerDelegate for SearchEverywhereDelegate {
    type ListItem = ListItem;

    fn name() -> &'static str {
        "search everywhere"
    }

    fn placeholder_text(&self, _window: &mut Window, _cx: &mut App) -> Arc<str> {
        self.active_tab.placeholder().into()
    }

    fn no_matches_text(&self, _window: &mut Window, _cx: &mut App) -> Option<SharedString> {
        Some(match self.active_tab {
            SearchTab::Classes => {
                "No classes found (type to search workspace LSP symbols)".into()
            }
            SearchTab::Symbols => {
                "No symbols found (try Name or Class.member)".into()
            }
            SearchTab::Text => "Type at least 2 characters to search text across files".into(),
            _ => "No matching results".into(),
        })
    }

    fn match_count(&self) -> usize {
        self.matches.len()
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

    fn render_header(
        &self,
        _window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        let active_tab = self.active_tab;
        let accent = cx.theme().colors().border_focused;
        let border = cx.theme().colors().border_variant;
        let text_active = cx.theme().colors().text;
        let text_muted = cx.theme().colors().text_muted;

        let tabs = SearchTab::ALL.into_iter().map(|tab| {
            let is_active = tab == active_tab;
            div()
                .id(("kot-se-tab", tab as usize))
                .px_2p5()
                .py_1()
                .cursor_pointer()
                .text_xs()
                .border_b_2()
                .border_color(if is_active {
                    accent
                } else {
                    gpui::transparent_black()
                })
                .text_color(if is_active { text_active } else { text_muted })
                .on_click(cx.listener(move |picker, _event, window, cx| {
                    picker.delegate.active_tab = tab;
                    picker.delegate.selected_index = 0;
                    picker.refresh_placeholder(window, cx);
                    picker.refresh(window, cx);
                }))
                .child(tab.label())
        });

        Some(
            h_flex()
                .w_full()
                .px_2()
                .gap_1()
                .border_b_1()
                .border_color(border)
                .children(tabs)
                .into_any_element(),
        )
    }

    fn render_footer(
        &self,
        _window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        let border = cx.theme().colors().border_variant;
        Some(
            h_flex()
                .w_full()
                .px_3()
                .py_1()
                .justify_between()
                .border_t_1()
                .border_color(border)
                .child(
                    Label::new("Tab / ⇧Tab switch tab · ⇧⇧ cycle · ↵ open · ⌥↵ split")
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
                .child(
                    Label::new(format!("{} results", self.matches.len()))
                        .size(LabelSize::XSmall)
                        .color(Color::Placeholder),
                )
                .into_any_element(),
        )
    }

    fn try_get_preview_data_for_match(&self, _cx: &App) -> Option<PreviewUpdate> {
        match self.matches.get(self.selected_index)? {
            SearchItem::File(file) => file
                .abs_path
                .clone()
                .map(PreviewUpdate::from_path),
            SearchItem::Class(sym) | SearchItem::Symbol(sym) => {
                Some(PreviewUpdate::from_symbol(sym.symbol.clone()))
            }
            SearchItem::Text(hit) => Some(PreviewUpdate::from_buffer(
                hit.buffer.clone(),
                MatchLocation {
                    anchor_range: hit.anchor_range.clone(),
                    range: hit.byte_range.clone(),
                },
            )),
            SearchItem::Action(act) => Some(PreviewUpdate::message(HighlightedText {
                text: format!("Action: {}\n({})", act.name, act.raw_name).into(),
                highlights: Vec::new(),
            })),
        }
    }

    fn update_matches(
        &mut self,
        query: String,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        let tab = self.active_tab;
        self.cancel_flag.store(true, atomic::Ordering::Release);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_flag = cancel_flag.clone();

        match tab {
            SearchTab::Actions => {
                let items = self
                    .match_actions(&query, cx)
                    .into_iter()
                    .map(SearchItem::Action)
                    .collect();
                self.matches = items;
                self.selected_index = 0;
                cx.notify();
                Task::ready(())
            }
            SearchTab::Files => {
                let project = self.project.read(cx);
                let path_style = project.path_style(cx);
                let worktrees: Vec<_> = project.visible_worktrees(cx).collect();
                let include_root_name = worktrees.len() > 1;
                let candidate_sets: Vec<PathMatchCandidateSet> = worktrees
                    .iter()
                    .map(|wt| {
                        let wt = wt.read(cx);
                        PathMatchCandidateSet {
                            snapshot: wt.snapshot(),
                            include_ignored: wt.root_entry().is_some_and(|e| e.is_ignored),
                            include_root_name,
                            candidates: Candidates::Files,
                        }
                    })
                    .collect();

                let project_entity = self.project.clone();
                let bg = cx.background_executor().clone();
                cx.spawn_in(window, async move |picker, cx| {
                    let path_matches = fuzzy_nucleo::match_path_sets(
                        candidate_sets.as_slice(),
                        &query,
                        &None,
                        fuzzy_nucleo::PathMatchOptions {
                            max_results: fuzzy_nucleo::MaxResults::limit::<MAX_RESULTS_PER_CATEGORY>(),
                            cancel_flag: Some(&cancel_flag),
                            ..Default::default()
                        },
                        bg,
                    )
                    .await;

                    if cancel_flag.load(atomic::Ordering::Acquire) {
                        return;
                    }

                    picker
                        .update_in(cx, |picker, _window, cx| {
                            let project = project_entity.read(cx);
                            picker.delegate.matches = path_matches
                                .into_iter()
                                .map(|pm| {
                                    let wt_id = WorktreeId::from_usize(pm.worktree_id);
                                    let abs_path = project
                                        .worktree_for_id(wt_id, cx)
                                        .map(|wt| wt.read(cx).absolutize(&pm.path));
                                    let display_path = pm.path.display(path_style).into_owned();
                                    let file_name = pm
                                        .path
                                        .file_name()
                                        .unwrap_or(&display_path)
                                        .to_string();
                                    SearchItem::File(FileEntry {
                                        worktree_id: wt_id,
                                        rel_path: pm.path,
                                        display_path,
                                        file_name,
                                        abs_path,
                                        positions: pm.positions,
                                        score: pm.score,
                                    })
                                })
                                .collect();
                            picker.delegate.selected_index = 0;
                            cx.notify();
                        })
                        .log_err();
                })
            }
            SearchTab::Classes | SearchTab::Symbols => {
                let parsed = QualifiedSymbolQuery::parse(&query);
                let show_root_name = self.project.read(cx).visible_worktrees(cx).count() > 1;
                let symbols_task = self
                    .project
                    .update(cx, |project, cx| project.symbols(&parsed.lsp_query, cx));
                let project_entity = self.project.clone();

                cx.spawn_in(window, async move |picker, cx| {
                    let Some(symbols) = symbols_task.await.log_err() else {
                        return;
                    };
                    if cancel_flag.load(atomic::Ordering::Acquire) {
                        return;
                    }
                    picker
                        .update_in(cx, |picker, _window, cx| {
                            let entries = SearchEverywhereDelegate::build_symbol_entries(
                                symbols,
                                tab,
                                &parsed,
                                project_entity.read(cx),
                                show_root_name,
                                cx,
                            );
                            picker.delegate.matches = entries
                                .into_iter()
                                .map(|entry| {
                                    if is_class_symbol_kind(entry.symbol.kind) {
                                        SearchItem::Class(entry)
                                    } else {
                                        SearchItem::Symbol(entry)
                                    }
                                })
                                .collect();
                            picker.delegate.selected_index = 0;
                            cx.notify();
                        })
                        .log_err();
                })
            }
            SearchTab::Text => {
                let trimmed = query.trim().to_string();
                if trimmed.len() < 2 {
                    self.matches.clear();
                    self.selected_index = 0;
                    cx.notify();
                    return Task::ready(());
                }
                let Ok(search_query) = SearchQuery::text(
                    trimmed,
                    false,
                    false,
                    false,
                    PathMatcher::default(),
                    PathMatcher::default(),
                    false,
                    None,
                ) else {
                    self.matches.clear();
                    self.selected_index = 0;
                    cx.notify();
                    return Task::ready(());
                };

                let results = self
                    .project
                    .update(cx, |project, cx| project.search(search_query, cx));
                let project_entity = self.project.clone();

                cx.spawn_in(window, async move |picker, cx| {
                    let _search_task = results.task_handle;
                    let mut collected: Vec<TextEntry> = Vec::new();
                    while let Ok(result) = results.rx.recv().await {
                        if cancel_flag.load(atomic::Ordering::Acquire) {
                            return;
                        }
                        if let SearchResult::Buffer { buffer, ranges } = result {
                            let remaining = MAX_TEXT_RESULTS.saturating_sub(collected.len());
                            if remaining == 0 {
                                break;
                            }
                            let extracted = cx.update(|_window, cx| {
                                let snapshot = buffer.read(cx).snapshot();
                                let path_style = project_entity.read(cx).path_style(cx);
                                let display_path = buffer
                                    .read(cx)
                                    .file()
                                    .map(|f| f.path().display(path_style).into_owned())
                                    .unwrap_or_else(|| "untitled".to_string());
                                let mut hits = Vec::new();
                                for range in ranges.into_iter().take(remaining) {
                                    let start_off = range.start.to_offset(&snapshot);
                                    let end_off = range.end.to_offset(&snapshot);
                                    let point = snapshot.offset_to_point(start_off);
                                    let row_start = language::Point::new(point.row, 0);
                                    let row_end = language::Point::new(
                                        point.row,
                                        snapshot.line_len(point.row),
                                    );
                                    let line_text = snapshot
                                        .text_for_range(row_start..row_end)
                                        .collect::<String>()
                                        .trim()
                                        .chars()
                                        .take(140)
                                        .collect::<String>();
                                    hits.push(TextEntry {
                                        buffer: buffer.clone(),
                                        display_path: display_path.clone(),
                                        line_number: point.row + 1,
                                        line_text,
                                        anchor_range: range,
                                        byte_range: start_off..end_off,
                                    });
                                }
                                hits
                            });
                            if let Ok(hits) = extracted {
                                collected.extend(hits);
                            }
                            if collected.len() >= MAX_TEXT_RESULTS {
                                break;
                            }
                        }
                    }

                    if cancel_flag.load(atomic::Ordering::Acquire) {
                        return;
                    }
                    picker
                        .update_in(cx, |picker, _window, cx| {
                            picker.delegate.matches =
                                collected.into_iter().map(SearchItem::Text).collect();
                            picker.delegate.selected_index = 0;
                            cx.notify();
                        })
                        .log_err();
                })
            }
            SearchTab::All => {
                let parsed = QualifiedSymbolQuery::parse(&query);
                let action_entries: Vec<SearchItem> = self
                    .match_actions(&query, cx)
                    .into_iter()
                    .take(15)
                    .map(SearchItem::Action)
                    .collect();

                let project = self.project.read(cx);
                let path_style = project.path_style(cx);
                let worktrees: Vec<_> = project.visible_worktrees(cx).collect();
                let include_root_name = worktrees.len() > 1;
                let candidate_sets: Vec<PathMatchCandidateSet> = worktrees
                    .iter()
                    .map(|wt| {
                        let wt = wt.read(cx);
                        PathMatchCandidateSet {
                            snapshot: wt.snapshot(),
                            include_ignored: wt.root_entry().is_some_and(|e| e.is_ignored),
                            include_root_name,
                            candidates: Candidates::Files,
                        }
                    })
                    .collect();

                let symbols_task = if !parsed.lsp_query.is_empty() {
                    Some(
                        self.project
                            .update(cx, |project, cx| project.symbols(&parsed.lsp_query, cx)),
                    )
                } else {
                    None
                };
                let project_entity = self.project.clone();
                let bg = cx.background_executor().clone();

                cx.spawn_in(window, async move |picker, cx| {
                    let path_matches = fuzzy_nucleo::match_path_sets(
                        candidate_sets.as_slice(),
                        &query,
                        &None,
                        fuzzy_nucleo::PathMatchOptions {
                            max_results: fuzzy_nucleo::MaxResults::limit::<40>(),
                            cancel_flag: Some(&cancel_flag),
                            ..Default::default()
                        },
                        bg,
                    )
                    .await;

                    let symbols = match symbols_task {
                        Some(task) => task.await.log_err().unwrap_or_default(),
                        None => Vec::new(),
                    };

                    if cancel_flag.load(atomic::Ordering::Acquire) {
                        return;
                    }

                    picker
                        .update_in(cx, |picker, _window, cx| {
                            let project = project_entity.read(cx);
                            let mut combined: Vec<SearchItem> = Vec::new();

                            let sym_entries = SearchEverywhereDelegate::build_symbol_entries(
                                symbols,
                                SearchTab::Symbols,
                                &parsed,
                                project,
                                include_root_name,
                                cx,
                            );
                            for entry in sym_entries.into_iter().take(40) {
                                if is_class_symbol_kind(entry.symbol.kind) {
                                    combined.push(SearchItem::Class(entry));
                                } else {
                                    combined.push(SearchItem::Symbol(entry));
                                }
                            }

                            for pm in path_matches {
                                let wt_id = WorktreeId::from_usize(pm.worktree_id);
                                let abs_path = project
                                    .worktree_for_id(wt_id, cx)
                                    .map(|wt| wt.read(cx).absolutize(&pm.path));
                                let display_path = pm.path.display(path_style).into_owned();
                                let file_name = pm
                                    .path
                                    .file_name()
                                    .unwrap_or(&display_path)
                                    .to_string();
                                combined.push(SearchItem::File(FileEntry {
                                    worktree_id: wt_id,
                                    rel_path: pm.path,
                                    display_path,
                                    file_name,
                                    abs_path,
                                    positions: pm.positions,
                                    score: pm.score,
                                }));
                            }

                            combined.extend(action_entries);
                            combined.sort_by_key(|item| Reverse(OrderedFloat(item.score())));
                            combined.truncate(MAX_ALL_TAB_RESULTS);

                            picker.delegate.matches = combined;
                            picker.delegate.selected_index = 0;
                            cx.notify();
                        })
                        .log_err();
                })
            }
        }
    }

    fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(item) = self.matches.get(self.selected_index).cloned() else {
            return;
        };
        let workspace = self.workspace.clone();

        match item {
            SearchItem::File(file) => {
                let project_path = ProjectPath {
                    worktree_id: file.worktree_id,
                    path: file.rel_path,
                };
                workspace
                    .update(cx, |workspace, cx| {
                        let pane = if secondary {
                            Some(workspace.adjacent_pane(window, cx).downgrade())
                        } else {
                            None
                        };
                        workspace
                            .open_path(project_path, pane, true, window, cx)
                            .detach_and_log_err(cx);
                    })
                    .log_err();
                cx.emit(DismissEvent);
            }
            SearchItem::Class(sym) | SearchItem::Symbol(sym) => {
                let symbol = sym.symbol;
                let buffer_task = self
                    .project
                    .update(cx, |project, cx| project.open_buffer_for_symbol(&symbol, cx));
                cx.spawn_in(window, async move |_, cx| {
                    let buffer = buffer_task.await?;
                    workspace.update_in(cx, |workspace, window, cx| {
                        let position = buffer
                            .read(cx)
                            .clip_point_utf16(symbol.range.start, Bias::Left);
                        let pane = if secondary {
                            Some(workspace.adjacent_pane(window, cx))
                        } else {
                            None
                        };
                        let editor = workspace.open_project_item::<Editor>(
                            pane, buffer, true, true, true, true, window, cx,
                        );
                        editor.update(cx, |editor, cx| {
                            let multibuffer_snapshot = editor.buffer().read(cx).snapshot(cx);
                            let Some(buffer_snapshot) = multibuffer_snapshot.as_singleton() else {
                                return;
                            };
                            let text_anchor = buffer_snapshot.anchor_before(position);
                            let Some(anchor) = multibuffer_snapshot.anchor_in_buffer(text_anchor)
                            else {
                                return;
                            };
                            editor.change_selections(
                                SelectionEffects::scroll(Autoscroll::center()).unfold(),
                                window,
                                cx,
                                |s| s.select_ranges([anchor..anchor]),
                            );
                        });
                    })?;
                    anyhow::Ok(())
                })
                .detach_and_log_err(cx);
                cx.emit(DismissEvent);
            }
            SearchItem::Text(hit) => {
                workspace
                    .update(cx, |workspace, cx| {
                        let pane = if secondary {
                            Some(workspace.adjacent_pane(window, cx))
                        } else {
                            None
                        };
                        let editor = workspace.open_project_item::<Editor>(
                            pane,
                            hit.buffer.clone(),
                            true,
                            true,
                            true,
                            true,
                            window,
                            cx,
                        );
                        editor.update(cx, |editor, cx| {
                            let multibuffer_snapshot = editor.buffer().read(cx).snapshot(cx);
                            let Some(start) =
                                multibuffer_snapshot.anchor_in_buffer(hit.anchor_range.start)
                            else {
                                return;
                            };
                            let end = multibuffer_snapshot
                                .anchor_in_buffer(hit.anchor_range.end)
                                .unwrap_or(start);
                            editor.change_selections(
                                SelectionEffects::scroll(Autoscroll::center()).unfold(),
                                window,
                                cx,
                                |s| s.select_ranges([start..end]),
                            );
                        });
                    })
                    .log_err();
                cx.emit(DismissEvent);
            }
            SearchItem::Action(act) => {
                if let Some(cmd) = self.actions.get(act.index) {
                    let action = cmd.action.boxed_clone();
                    if let Some(focus) = &self.previous_focus {
                        window.focus(focus, cx);
                    }
                    cx.emit(DismissEvent);
                    window.dispatch_action(action, cx);
                }
            }
        }
    }

    fn dismissed(&mut self, _window: &mut Window, _cx: &mut Context<Picker<Self>>) {
        self.cancel_flag.store(true, atomic::Ordering::Release);
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        let item = self.matches.get(ix)?;
        let show_category_tag = self.active_tab == SearchTab::All;

        let content = match item {
            SearchItem::File(file) => {
                let badge = render_badge("F", Color::Muted, cx);
                let parent_dir = file
                    .display_path
                    .strip_suffix(&file.file_name)
                    .map(|p| p.trim_end_matches(['/', '\\']))
                    .unwrap_or("");
                let name_offset = file.display_path.len().saturating_sub(file.file_name.len());
                let name_positions: Vec<usize> = file
                    .positions
                    .iter()
                    .filter_map(|pos| pos.checked_sub(name_offset))
                    .collect();

                h_flex()
                    .w_full()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(badge)
                            .child(
                                HighlightedLabel::new(file.file_name.clone(), name_positions)
                                    .truncate(),
                            )
                            .when(!parent_dir.is_empty(), |row| {
                                row.child(
                                    Label::new(parent_dir.to_string())
                                        .size(LabelSize::XSmall)
                                        .color(Color::Muted)
                                        .truncate(),
                                )
                            }),
                    )
                    .when(show_category_tag, |row| {
                        row.child(Label::new("File").size(LabelSize::XSmall).color(Color::Placeholder))
                    })
            }
            SearchItem::Class(sym) | SearchItem::Symbol(sym) => {
                let (tag, color) = symbol_kind_badge(sym.symbol.kind);
                let theme = cx.theme();
                let local_player = theme.players().local();
                let syntax_runs =
                    styled_runs_for_code_label(&sym.symbol.label, theme.syntax(), &local_player);
                let settings = ThemeSettings::get_global(cx);
                let text_style = TextStyle {
                    color: cx.theme().colors().text,
                    font_family: settings.buffer_font.family.clone(),
                    font_features: settings.buffer_font.features.clone(),
                    font_fallbacks: settings.buffer_font.fallbacks.clone(),
                    font_size: settings.buffer_font_size(cx).into(),
                    font_weight: settings.buffer_font.weight,
                    line_height: relative(1.1),
                    ..Default::default()
                };
                let highlight_style = HighlightStyle {
                    background_color: Some(cx.theme().colors().text_accent.alpha(0.3)),
                    ..Default::default()
                };
                let label = sym.symbol.label.text.clone();
                let custom_highlights = sym
                    .positions
                    .iter()
                    .filter(|pos| **pos < label.len())
                    .map(|pos| (*pos..label.ceil_char_boundary(*pos + 1), highlight_style));
                let highlights = gpui::combine_highlights(custom_highlights, syntax_runs);

                let location = match &sym.symbol.container_name {
                    Some(container) if !container.is_empty() => {
                        format!("{} · {}:{}", container, sym.display_path, sym.line_number)
                    }
                    _ => format!("{}:{}", sym.display_path, sym.line_number),
                };

                h_flex()
                    .w_full()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(render_badge(tag, color, cx))
                            .child(
                                LabelLike::new().child(
                                    StyledText::new(&label)
                                        .with_default_highlights(&text_style, highlights),
                                ),
                            ),
                    )
                    .child(
                        Label::new(location)
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
            }
            SearchItem::Text(hit) => h_flex()
                .w_full()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .min_w_0()
                        .child(render_badge("T", Color::Muted, cx))
                        .child(Label::new(hit.line_text.clone()).truncate()),
                )
                .child(
                    Label::new(format!("{}:{}", hit.display_path, hit.line_number))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                ),
            SearchItem::Action(act) => h_flex()
                .w_full()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .min_w_0()
                        .child(render_badge("A", Color::Accent, cx))
                        .child(HighlightedLabel::new(
                            act.name.clone(),
                            act.positions.clone(),
                        )),
                )
                .when(show_category_tag, |row| {
                    row.child(Label::new("Action").size(LabelSize::XSmall).color(Color::Placeholder))
                }),
        };

        Some(
            ListItem::new(ix)
                .inset(true)
                .spacing(ListItemSpacing::Sparse)
                .toggle_state(selected)
                .child(content),
        )
    }
}

fn render_badge(letter: &'static str, color: Color, cx: &App) -> impl IntoElement {
    div()
        .w(px(18.0))
        .h(px(18.0))
        .rounded(px(4.0))
        .bg(cx.theme().colors().element_background)
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(Label::new(letter).size(LabelSize::XSmall).color(color))
}
