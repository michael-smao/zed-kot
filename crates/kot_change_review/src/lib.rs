//! Inline git-hunk change review and Claude Code attribution for zed-kot (SPEC-03).
//!
//! Unstaged git hunks (and changes Claude Code staged/committed while held)
//! are grouped when separated by `<= 10` unchanged lines, highlighted with
//! quiet tints, and given inline `Approve` (`⌘Y`) / `Request Change` (`⌥⌘N`)
//! controls plus fixed-position navigation in the status bar.

pub mod claude_record;
pub mod groups;
pub mod requests;
mod review_ui;

use gpui::{App, actions};

pub use claude_record::{
    CLAUDE_HOOK_MARKER, ClaudeHold, ClaudeRecordEntry, ClaudeRecordStore,
    digest_claude_gone_event, digest_claude_hook_input, find_claude_deletion, find_claude_entry,
    hash_claude_line, install_claude_hooks_in_json, is_claude_hooks_installed_in_json,
};
pub use groups::{HunkSpan, MAX_UNCHANGED_LINES_INSIDE_CHANGE, ReviewGroup, group_close_hunks};
pub use requests::{ChangeRequest, RequestStore};
pub use review_ui::{ChangeReviewSnapshot, ChangeReviewStatusItem, ReviewGlobalState};

actions!(
    kot_change_review,
    [
        /// Approves (stages + saves) the unreviewed change group at the cursor (`⌘Y`).
        ApproveChange,
        /// Approves (stages + saves) all unreviewed changes in the active file (`⇧⌘Y`).
        ApproveFile,
        /// Opens the inline note prompt to request a change on the current group (`⌥⌘N`).
        RequestChange,
        /// Removes the most recently recorded change request.
        UndoRequest,
        /// Copies all open change requests to the clipboard, formatted for the agent.
        CopyRequests,
        /// Jumps to the next unreviewed change group (`F7` when not debugging).
        NextChange,
        /// Jumps to the previous unreviewed change group (`⇧F7` when not debugging).
        PreviousChange,
        /// Opens the next file with unreviewed changes (`⌥F7`).
        NextFile,
        /// Opens the previous file with unreviewed changes (`⇧⌥F7`).
        PreviousFile,
        /// Toggles inline change review on or off.
        ToggleReview,
        /// Connects or checks Claude Code hooks in `~/.claude/settings.json`.
        ConnectClaudeCode,
    ]
);

pub fn init(cx: &mut App) {
    review_ui::init(cx);
}
