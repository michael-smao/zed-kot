//! Terminal session persistence across Close Window and Quit (SPEC-07 REQ-07.3).
//!
//! Stores layout, working directories, and scrollback tail for terminals the
//! user actually typed into (untouched terminals are dropped, and running
//! processes are never re-executed on restore).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const MAX_SCROLLBACK_CHARS: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTerminal {
    pub cwd: PathBuf,
    pub title: String,
    pub scrollback_tail: String,
    pub was_typed_in: bool,
    pub split_index: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceTerminalSnapshot {
    pub workspace_root: PathBuf,
    pub terminals: Vec<SavedTerminal>,
}

/// Persistent store of typed-in terminal layouts keyed by workspace root.
#[derive(Debug, Default)]
pub struct TerminalSessionStore {
    path: PathBuf,
    snapshots: HashMap<String, WorkspaceTerminalSnapshot>,
}

impl TerminalSessionStore {
    pub fn load(path: PathBuf) -> Self {
        let snapshots = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        Self { path, snapshots }
    }

    /// Saves only terminals where `was_typed_in == true`, truncating scrollback
    /// to `MAX_SCROLLBACK_CHARS` from the end.
    pub fn save_workspace(&mut self, workspace_root: &Path, terminals: Vec<SavedTerminal>) {
        let kept: Vec<SavedTerminal> = terminals
            .into_iter()
            .filter(|t| t.was_typed_in)
            .map(|mut t| {
                let len = t.scrollback_tail.len();
                if len > MAX_SCROLLBACK_CHARS {
                    let start = t.scrollback_tail.ceil_char_boundary(len - MAX_SCROLLBACK_CHARS);
                    t.scrollback_tail = t.scrollback_tail[start..].to_string();
                }
                t
            })
            .collect();

        let key = workspace_root.to_string_lossy().into_owned();
        if kept.is_empty() {
            self.snapshots.remove(&key);
        } else {
            self.snapshots.insert(
                key,
                WorkspaceTerminalSnapshot {
                    workspace_root: workspace_root.to_path_buf(),
                    terminals: kept,
                },
            );
        }
        self.flush();
    }

    pub fn load_workspace(&self, workspace_root: &Path) -> Option<&WorkspaceTerminalSnapshot> {
        let key = workspace_root.to_string_lossy();
        self.snapshots.get(key.as_ref())
    }

    fn flush(&self) {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.snapshots) {
            let _ = std::fs::write(&self.path, json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_only_typed_in_terminals_preserving_split_order() {
        let file = std::env::temp_dir().join(format!(
            "zed-kot-term-store-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&file);

        let mut store = TerminalSessionStore::load(file.clone());
        let root = PathBuf::from("/repo");
        store.save_workspace(
            &root,
            vec![
                SavedTerminal {
                    cwd: PathBuf::from("/repo/backend"),
                    title: "zsh".into(),
                    scrollback_tail: "$ pytest\n3 passed\n".into(),
                    was_typed_in: true,
                    split_index: 0,
                },
                SavedTerminal {
                    cwd: PathBuf::from("/repo"),
                    title: "untouched".into(),
                    scrollback_tail: String::new(),
                    was_typed_in: false,
                    split_index: 1,
                },
                SavedTerminal {
                    cwd: PathBuf::from("/repo/frontend"),
                    title: "zsh".into(),
                    scrollback_tail: "$ pnpm test\nok\n".into(),
                    was_typed_in: true,
                    split_index: 2,
                },
            ],
        );

        let reloaded = TerminalSessionStore::load(file.clone());
        let snap = reloaded.load_workspace(&root).unwrap();
        assert_eq!(snap.terminals.len(), 2);
        assert_eq!(snap.terminals[0].cwd, PathBuf::from("/repo/backend"));
        assert_eq!(snap.terminals[1].cwd, PathBuf::from("/repo/frontend"));

        let _ = std::fs::remove_file(&file);
    }
}
