//! Claude Code tool-call recording, line-hash attribution, deletion detection,
//! staged/committed hold tracking, and `~/.claude/settings.json` hook management
//! (SPEC-03 REQ-03.5 — faithful Rust port of `vs-kot`'s `claudeRecord.ts`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Marker substring identifying the zed-kot Claude Code hook command in
/// `~/.claude/settings.json`.
pub const CLAUDE_HOOK_MARKER: &str = "zed-kot-claude-hook";

const MAX_GONE_FILES: usize = 500;

/// One file modified or deleted by a single Claude Code tool invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaudeRecordEntry {
    pub path: String,
    pub time: u64,
    #[serde(default)]
    pub session: String,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub added: Vec<u64>,
    #[serde(default)]
    pub removed: Vec<u64>,
    #[serde(default, rename = "isWithoutLines")]
    pub is_without_lines: bool,
    #[serde(default, rename = "isDeletion")]
    pub is_deletion: bool,
}

/// Tracks a file that Claude Code staged or committed so it stays under review
/// until explicitly approved by a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaudeHold {
    pub path: String,
    pub base_ref: String,
    pub time: u64,
    pub is_deletion: bool,
}

/// Deterministic FNV-1a 64-bit hash of a whitespace-trimmed line.
///
/// Re-indented lines keep the same hash; empty/whitespace-only lines carry no
/// attribution signal and return `None`.
pub fn hash_claude_line(line: &str) -> Option<u64> {
    let text = line.trim();
    if text.is_empty() {
        return None;
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    Some(hash)
}

fn hash_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> HashSet<u64> {
    lines.into_iter().filter_map(hash_claude_line).collect()
}

fn is_significant_line(line: &str) -> bool {
    line.chars().any(|c| c.is_alphanumeric())
}

#[derive(Default)]
struct LineChanges {
    added: Vec<u64>,
    removed: Vec<u64>,
    is_without_lines: bool,
}

fn without_lines() -> LineChanges {
    LineChanges {
        added: Vec::new(),
        removed: Vec::new(),
        is_without_lines: true,
    }
}

fn get_replacement(old_lines: &[&str], new_lines: &[&str]) -> LineChanges {
    let old_hashes = hash_lines(old_lines.iter().copied());
    let new_hashes = hash_lines(new_lines.iter().copied());
    let mut added: Vec<u64> = new_hashes
        .iter()
        .copied()
        .filter(|h| !old_hashes.contains(h))
        .collect();
    let removed: Vec<u64> = old_hashes
        .iter()
        .copied()
        .filter(|h| !new_hashes.contains(h))
        .collect();
    if added.is_empty() && removed.is_empty() {
        added = new_hashes.into_iter().collect();
    }
    if added.is_empty() && removed.is_empty() {
        without_lines()
    } else {
        LineChanges {
            added,
            removed,
            is_without_lines: false,
        }
    }
}

fn get_patch_changes(hunks: Option<&Value>) -> Option<LineChanges> {
    let hunks = hunks?.as_array()?;
    let mut added: Vec<&str> = Vec::new();
    let mut removed: Vec<&str> = Vec::new();
    for hunk in hunks {
        if let Some(lines) = hunk.get("lines").and_then(Value::as_array) {
            for line in lines.iter().filter_map(Value::as_str) {
                if let Some(rest) = line.strip_prefix('+') {
                    added.push(rest);
                } else if let Some(rest) = line.strip_prefix('-') {
                    removed.push(rest);
                }
            }
        }
    }
    let added_hashes: Vec<u64> = hash_lines(added).into_iter().collect();
    let removed_hashes: Vec<u64> = hash_lines(removed).into_iter().collect();
    if added_hashes.is_empty() && removed_hashes.is_empty() {
        None
    } else {
        Some(LineChanges {
            added: added_hashes,
            removed: removed_hashes,
            is_without_lines: false,
        })
    }
}

fn resolve_path(path: &str, cwd: Option<&str>) -> String {
    let p = Path::new(path);
    if p.is_absolute() {
        return path.to_string();
    }
    match cwd {
        Some(base) if !base.is_empty() => Path::new(base).join(p).to_string_lossy().into_owned(),
        _ => path.to_string(),
    }
}

/// Converts a Claude Code `PostToolUse` JSON payload into per-file attribution
/// entries (`Edit`, `MultiEdit`, `Write`, `NotebookEdit`, `Bash`).
pub fn digest_claude_hook_input(input: &Value, time: u64) -> Vec<ClaudeRecordEntry> {
    let Some(obj) = input.as_object() else {
        return Vec::new();
    };
    let Some(tool) = obj.get("tool_name").and_then(Value::as_str) else {
        return Vec::new();
    };
    let session = obj
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let cwd = obj.get("cwd").and_then(Value::as_str);
    let tool_input = obj.get("tool_input").and_then(Value::as_object);
    let tool_response = obj.get("tool_response").and_then(Value::as_object);

    let make_entry = |path: &str, changes: LineChanges| ClaudeRecordEntry {
        path: resolve_path(path, cwd),
        time,
        session: session.clone(),
        tool: tool.to_string(),
        added: changes.added,
        removed: changes.removed,
        is_without_lines: changes.is_without_lines,
        is_deletion: false,
    };

    match tool {
        "Edit" | "MultiEdit" => {
            let Some(path) = tool_input
                .and_then(|i| i.get("file_path"))
                .and_then(Value::as_str)
            else {
                return Vec::new();
            };
            let patch = get_patch_changes(tool_response.and_then(|r| r.get("structuredPatch")));
            let changes = patch.unwrap_or_else(|| {
                let edits: Vec<&serde_json::Map<String, Value>> = if tool == "MultiEdit" {
                    tool_input
                        .and_then(|i| i.get("edits"))
                        .and_then(Value::as_array)
                        .map(|arr| arr.iter().filter_map(Value::as_object).collect())
                        .unwrap_or_default()
                } else {
                    tool_input.into_iter().collect()
                };
                let old_lines: Vec<&str> = edits
                    .iter()
                    .filter_map(|e| e.get("old_string").and_then(Value::as_str))
                    .flat_map(str::lines)
                    .collect();
                let new_lines: Vec<&str> = edits
                    .iter()
                    .filter_map(|e| e.get("new_string").and_then(Value::as_str))
                    .flat_map(str::lines)
                    .collect();
                get_replacement(&old_lines, &new_lines)
            });
            vec![make_entry(path, changes)]
        }
        "Write" => {
            let Some(path) = tool_input
                .and_then(|i| i.get("file_path"))
                .and_then(Value::as_str)
            else {
                return Vec::new();
            };
            let Some(content) = tool_input
                .and_then(|i| i.get("content"))
                .and_then(Value::as_str)
            else {
                return Vec::new();
            };
            let patch = get_patch_changes(tool_response.and_then(|r| r.get("structuredPatch")));
            let changes = patch.unwrap_or_else(|| {
                let original = tool_response
                    .and_then(|r| r.get("originalFile"))
                    .and_then(Value::as_str);
                let old_lines: Vec<&str> = original.map(|o| o.lines().collect()).unwrap_or_default();
                let new_lines: Vec<&str> = content.lines().collect();
                get_replacement(&old_lines, &new_lines)
            });
            vec![make_entry(path, changes)]
        }
        "NotebookEdit" => {
            let Some(path) = tool_input
                .and_then(|i| i.get("notebook_path"))
                .and_then(Value::as_str)
            else {
                return Vec::new();
            };
            vec![make_entry(path, without_lines())]
        }
        "Bash" => {
            let Some(diff) = tool_response
                .and_then(|r| r.get("bashEditDiff"))
                .and_then(Value::as_object)
            else {
                return Vec::new();
            };
            let mut entries = Vec::new();
            let mut seen = HashSet::new();
            if let Some(files) = diff.get("files").and_then(Value::as_array) {
                for file in files.iter().filter_map(Value::as_object) {
                    if let Some(path) = file.get("filePath").and_then(Value::as_str)
                        && seen.insert(path.to_string())
                    {
                        let changes =
                            get_patch_changes(file.get("hunks")).unwrap_or_else(without_lines);
                        entries.push(make_entry(path, changes));
                    }
                }
            }
            if let Some(changed) = diff.get("changedFiles").and_then(Value::as_array) {
                for path in changed.iter().filter_map(Value::as_str) {
                    if seen.insert(path.to_string()) {
                        entries.push(make_entry(path, without_lines()));
                    }
                }
            }
            entries
        }
        _ => Vec::new(),
    }
}

/// Parses a `vs-kot gone 1` or `zed-kot gone 1` deletion record emitted after a
/// Claude Code shell command removes tracked files.
pub fn digest_claude_gone_event(text: &str, time: u64) -> Vec<ClaudeRecordEntry> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(header) = lines.first().copied() else {
        return Vec::new();
    };
    if header != "vs-kot gone 1" && header != "zed-kot gone 1" {
        return Vec::new();
    }
    let Some(list_start) = lines.iter().position(|line| *line == "[gone]") else {
        return Vec::new();
    };

    let mut meta = HashMap::new();
    for line in &lines[1..list_start] {
        if let Some((k, v)) = line.split_once(' ') {
            meta.insert(k, v);
        }
    }
    let Some(top) = meta.get("top").copied() else {
        return Vec::new();
    };
    let session = meta.get("session").copied().unwrap_or_default().to_string();

    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for raw_path in lines[list_start + 1..]
        .iter()
        .copied()
        .filter(|l| !l.is_empty())
        .take(MAX_GONE_FILES)
    {
        let unquoted = raw_path.trim_matches('"');
        if seen.insert(unquoted.to_string()) {
            entries.push(ClaudeRecordEntry {
                path: Path::new(top).join(unquoted).to_string_lossy().into_owned(),
                time,
                session: session.clone(),
                tool: "Bash".to_string(),
                added: Vec::new(),
                removed: Vec::new(),
                is_without_lines: false,
                is_deletion: true,
            });
        }
    }
    entries
}

/// Determines whether Claude Code authored a change group by matching at least
/// 50% of significant added lines (or removed lines for pure deletions),
/// falling back to `is_without_lines` entries.
pub fn find_claude_entry<'a>(
    entries: &'a [ClaudeRecordEntry],
    added_lines: &[&str],
    removed_lines: &[&str],
) -> Option<&'a ClaudeRecordEntry> {
    if entries.is_empty() {
        return None;
    }
    let has_added = added_lines.iter().any(|l| !l.trim().is_empty());
    let candidate_lines = if has_added {
        added_lines
    } else {
        removed_lines
    };
    let significant: Vec<&str> = candidate_lines
        .iter()
        .copied()
        .filter(|l| is_significant_line(l))
        .collect();
    let target_hashes = if significant.is_empty() {
        hash_lines(candidate_lines.iter().copied())
    } else {
        hash_lines(significant)
    };

    if !target_hashes.is_empty() {
        let mut matched = HashSet::new();
        let mut latest: Option<&ClaudeRecordEntry> = None;
        for entry in entries {
            let entry_hashes = if has_added {
                &entry.added
            } else {
                &entry.removed
            };
            let mut hit = false;
            for h in entry_hashes {
                if target_hashes.contains(h) {
                    matched.insert(*h);
                    hit = true;
                }
            }
            if hit && latest.is_none_or(|prev| entry.time > prev.time) {
                latest = Some(entry);
            }
        }
        if matched.len() * 2 >= target_hashes.len() {
            return latest;
        }
    }

    entries
        .iter()
        .filter(|entry| entry.is_without_lines)
        .max_by_key(|entry| entry.time)
}

/// Determines whether a deleted file was removed by Claude Code.
pub fn find_claude_deletion<'a>(
    entries: &'a [ClaudeRecordEntry],
    hold: Option<&ClaudeHold>,
) -> Option<&'a ClaudeRecordEntry> {
    let latest = entries.iter().max_by_key(|e| e.time);
    if let Some(entry) = latest
        && entry.is_deletion
    {
        return Some(entry);
    }
    if hold.is_some_and(|h| h.is_deletion) {
        return entries
            .iter()
            .filter(|e| e.is_deletion)
            .max_by_key(|e| e.time)
            .or(latest);
    }
    None
}

/// Checks whether `~/.claude/settings.json` already contains our hook marker.
pub fn is_claude_hooks_installed_in_json(settings_json: &str) -> bool {
    settings_json.contains(CLAUDE_HOOK_MARKER)
}

/// Inserts `PostToolUse` and `Stop` hooks for `zed-kot` into a Claude Code
/// `settings.json` payload without clobbering existing user hooks or keys.
pub fn install_claude_hooks_in_json(settings_json: &str, hook_script_path: &Path) -> Result<String> {
    let mut root: Value = if settings_json.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(settings_json)?
    };
    let Some(obj) = root.as_object_mut() else {
        anyhow::bail!("~/.claude/settings.json root must be a JSON object");
    };

    let hooks = obj
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("hooks field in settings.json must be an object"))?;

    let post_cmd = format!(
        "\"{}\" post-tool # {}",
        hook_script_path.display(),
        CLAUDE_HOOK_MARKER
    );
    let stop_cmd = format!(
        "\"{}\" stop # {}",
        hook_script_path.display(),
        CLAUDE_HOOK_MARKER
    );

    let post_entries = hooks
        .entry("PostToolUse")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| anyhow::anyhow!("hooks.PostToolUse must be an array"))?;
    if !post_entries
        .iter()
        .any(|v| v.to_string().contains(CLAUDE_HOOK_MARKER))
    {
        post_entries.push(json!({
            "matcher": "Edit|MultiEdit|Write|NotebookEdit|Bash",
            "hooks": [{ "type": "command", "command": post_cmd }]
        }));
    }

    let stop_entries = hooks
        .entry("Stop")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| anyhow::anyhow!("hooks.Stop must be an array"))?;
    if !stop_entries
        .iter()
        .any(|v| v.to_string().contains(CLAUDE_HOOK_MARKER))
    {
        stop_entries.push(json!({
            "hooks": [{ "type": "command", "command": stop_cmd }]
        }));
    }

    Ok(serde_json::to_string_pretty(&root)?)
}

/// Small shell hook installed into `~/.zed-kot/claude-record/hook.sh` when the
/// user clicks **Connect Claude Code**.
pub fn claude_hook_script_source(record_dir: &Path) -> String {
    format!(
        r#"#!/usr/bin/env bash
# {marker}
set -euo pipefail
RECORD_DIR="{dir}"
mkdir -p "$RECORD_DIR"
MODE="${{1:-post-tool}}"
TS="$(date +%s)000"
if [ "$MODE" = "stop" ]; then
  printf '%s\n' "$TS" > "$RECORD_DIR/stopped.ts"
  exit 0
fi
cat > "$RECORD_DIR/event-$TS-$$.json"
"#,
        marker = CLAUDE_HOOK_MARKER,
        dir = record_dir.display()
    )
}

/// In-memory index of recorded Claude Code edits, holds, and stop timestamp.
#[derive(Default)]
pub struct ClaudeRecordStore {
    pub record_dirs: Vec<PathBuf>,
    entries_by_path: HashMap<String, Vec<ClaudeRecordEntry>>,
    holds_by_path: HashMap<String, ClaudeHold>,
    pub claude_stopped_at: Option<u64>,
    pub connected: bool,
}

impl ClaudeRecordStore {
    pub fn new(home: &Path) -> Self {
        let primary = home.join(".zed-kot/claude-record");
        let legacy = home.join(".vs-kot/claude-record");
        let settings_path = home.join(".claude/settings.json");
        let connected = std::fs::read_to_string(&settings_path)
            .map(|txt| is_claude_hooks_installed_in_json(&txt))
            .unwrap_or(false);
        let mut store = Self {
            record_dirs: vec![primary, legacy],
            entries_by_path: HashMap::new(),
            holds_by_path: HashMap::new(),
            claude_stopped_at: None,
            connected,
        };
        store.reload_from_disk();
        store
    }

    pub fn reload_from_disk(&mut self) {
        self.entries_by_path.clear();
        let dirs = self.record_dirs.clone();
        for dir in &dirs {
            let Ok(read_dir) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in read_dir.flatten() {
                let path = entry.path();
                if path.file_name().and_then(|n| n.to_str()) == Some("stopped.ts") {
                    if let Ok(raw) = std::fs::read_to_string(&path)
                        && let Ok(ts) = raw.trim().parse::<u64>()
                    {
                        self.claude_stopped_at =
                            Some(self.claude_stopped_at.map_or(ts, |prev| prev.max(ts)));
                    }
                    continue;
                }
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                let Ok(raw) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let mtime_ms = entry
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                if ext == "json" {
                    if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                        for rec in digest_claude_hook_input(&val, mtime_ms) {
                            self.insert_entry(rec);
                        }
                    }
                } else if ext == "gone" {
                    for rec in digest_claude_gone_event(&raw, mtime_ms) {
                        self.insert_entry(rec);
                    }
                }
            }
        }
    }

    pub fn insert_entry(&mut self, entry: ClaudeRecordEntry) {
        let key = canonical_key(&entry.path);
        self.entries_by_path.entry(key).or_default().push(entry);
    }

    pub fn entries_for_path(&self, abs_path: &Path) -> &[ClaudeRecordEntry] {
        let key = canonical_key(&abs_path.to_string_lossy());
        self.entries_by_path
            .get(&key)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn hold_for_path(&self, abs_path: &Path) -> Option<&ClaudeHold> {
        let key = canonical_key(&abs_path.to_string_lossy());
        self.holds_by_path.get(&key)
    }

    pub fn add_hold(&mut self, hold: ClaudeHold) {
        let key = canonical_key(&hold.path);
        self.holds_by_path.insert(key, hold);
    }

    pub fn clear_hold(&mut self, abs_path: &Path) {
        let key = canonical_key(&abs_path.to_string_lossy());
        self.holds_by_path.remove(&key);
    }

    pub fn install_hooks(&mut self, home: &Path) -> Result<()> {
        let record_dir = home.join(".zed-kot/claude-record");
        std::fs::create_dir_all(&record_dir)?;
        let script_path = record_dir.join("hook.sh");
        std::fs::write(&script_path, claude_hook_script_source(&record_dir))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&script_path)?.permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&script_path, perms)?;
        }

        let claude_dir = home.join(".claude");
        std::fs::create_dir_all(&claude_dir)?;
        let settings_path = claude_dir.join("settings.json");
        let existing = std::fs::read_to_string(&settings_path).unwrap_or_default();
        let updated = install_claude_hooks_in_json(&existing, &script_path)?;
        std::fs::write(&settings_path, updated)?;
        self.connected = true;
        Ok(())
    }
}

fn canonical_key(path: &str) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| PathBuf::from(path))
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_lines_ignoring_indentation_and_skipping_blank_lines() {
        assert_eq!(hash_claude_line("   "), None);
        assert_eq!(
            hash_claude_line("    let x = compute();"),
            hash_claude_line("let x = compute();   ")
        );
        assert_ne!(hash_claude_line("let x = 1;"), hash_claude_line("let x = 2;"));
    }

    #[test]
    fn digests_edit_and_attributes_with_fifty_percent_threshold() {
        let payload = json!({
            "session_id": "sess-1",
            "tool_name": "Edit",
            "tool_input": {
                "file_path": "/repo/app.py",
                "old_string": "old_call()",
                "new_string": "new_call()\nverify_result()"
            }
        });
        let entries = digest_claude_hook_input(&payload, 1000);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "/repo/app.py");

        // Even with a reformatted indent and one extra reviewer line, 2/3 >= 50% matches Claude
        let hit = find_claude_entry(
            &entries,
            &["    new_call()", "    verify_result()", "    extra_note()"],
            &[],
        );
        assert!(hit.is_some());

        // Completely unrelated lines do not match
        let miss = find_claude_entry(&entries, &["unrelated_a()", "unrelated_b()"], &[]);
        assert!(miss.is_none());
    }

    #[test]
    fn digests_gone_deletion_events() {
        let gone = "zed-kot gone 1\ntop /repo\nsession s1\n[gone]\nsrc/old.py\n\"src/two.py\"\n";
        let entries = digest_claude_gone_event(gone, 2000);
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| e.is_deletion));
        assert!(find_claude_deletion(&entries[..1], None).is_some());
    }

    #[test]
    fn installs_hooks_preserving_existing_claude_settings() {
        let existing = r#"{"theme": "dark", "hooks": {"PostToolUse": [{"matcher": "Other"}]}}"#;
        let updated =
            install_claude_hooks_in_json(existing, Path::new("/Users/me/.zed-kot/hook.sh"))
                .unwrap();
        assert!(is_claude_hooks_installed_in_json(&updated));
        let parsed: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(parsed["theme"], "dark");
        assert_eq!(parsed["hooks"]["PostToolUse"].as_array().unwrap().len(), 2);
        assert_eq!(parsed["hooks"]["Stop"].as_array().unwrap().len(), 1);

        // Idempotent second call does not duplicate entries
        let second =
            install_claude_hooks_in_json(&updated, Path::new("/Users/me/.zed-kot/hook.sh"))
                .unwrap();
        let parsed2: Value = serde_json::from_str(&second).unwrap();
        assert_eq!(parsed2["hooks"]["PostToolUse"].as_array().unwrap().len(), 2);
    }
}
