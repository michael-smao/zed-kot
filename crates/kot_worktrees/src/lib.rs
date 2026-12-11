//! Git worktree switcher, `.claude/worktrees/` creator, and untracked runtime
//! file (`.env` / `.worktreeinclude`) seeder for zed-kot (SPEC-06).

pub mod git_worktrees;
mod ui_modal;

use gpui::{App, actions};

pub use git_worktrees::{
    SeedReport, WorktreeEntry, create_claude_worktree, ensure_worktrees_excluded, list_worktrees,
    parse_worktree_porcelain, sanitize_worktree_name, seed_worktree_files,
};
pub use ui_modal::WorktreeStatusItem;

actions!(
    kot_worktrees,
    [
        /// Opens the Git worktree switcher modal (`main` + `.claude/worktrees/*`).
        SwitchWorktree,
        /// Prompts for a branch name, creates a worktree under `.claude/worktrees/`, seeds `.env`, and opens it.
        CreateWorktree,
    ]
);

pub fn init(cx: &mut App) {
    ui_modal::init(cx);
}
