//! Product identity, privacy/quiet-mode policy flags, and team-locked constants.

use std::path::{Path, PathBuf};

/// Semantic release number of the zed-kot fork.
pub const KOT_VERSION: &str = "0.1.4";

/// Programmatic application name (also used for `~/.config/zed-kot` and
/// `~/Library/Application Support/zed-kot`).
pub const APP_NAME: &str = "zed-kot";

/// User-visible application names.
pub const DISPLAY_NAME: &str = "zed-kot";
pub const DISPLAY_NAME_DEV: &str = "zed-kot Dev";

/// macOS bundle identifiers.
pub const BUNDLE_ID: &str = "com.zed-kot.app";
pub const BUNDLE_ID_DEV: &str = "com.zed-kot.app.dev";

/// Custom URL protocol registered by the app.
pub const URL_SCHEME: &str = "zed-kot";

/// SPEC-01 REQ-01.2: Quiet mode disables built-in AI chat, agent panel, inline
/// assistant, and Copilot chat while preserving the edit-prediction pipeline
/// exclusively for local `kot_completion`.
pub const AGENT_CHAT_ENABLED: bool = false;

/// SPEC-01 REQ-01.3: Hard-disable all Zed telemetry metrics, diagnostics, and
/// crash report uploads.
pub const TELEMETRY_ENABLED: bool = false;

/// SPEC-01 REQ-01.3: Hard-disable Zed cloud sign-in, collab, and zed.dev calls.
pub const ZED_CLOUD_ENABLED: bool = false;

/// SPEC-09: Disable upstream Zed auto-updater until replaced by Ed25519-signed
/// `kot_update`.
pub const UPSTREAM_AUTO_UPDATE_ENABLED: bool = false;

/// SPEC-01 REQ-01.4: Keep secrets strictly in memory until process exit and
/// never read from or write to macOS Keychain.
pub const SECRETS_IN_MEMORY: bool = true;

/// SPEC-04: Local completion runtime defaults.
pub const DEFAULT_OLLAMA_PORT: u16 = 11535;
pub const DEFAULT_COMPLETION_MODEL: &str = "qwen2.5-coder:1.5b-base";
pub const LARGER_COMPLETION_MODEL: &str = "qwen2.5-coder:7b-base";

/// Primary storage directory relative to `$HOME` for managed Ollama & models.
pub const COMPLETION_DIR_NAME: &str = ".zed-kot/tab-completion";

/// Existing `vs-kot` / legacy model directories adopted if present so teammates
/// do not re-download 1-5 GB of Ollama binaries and Qwen models.
pub const LEGACY_COMPLETION_DIRS: &[&str] =
    &[".vs-kot/tab-completion", ".vs-claude/tab-completion"];

/// Dedicated per-window Anydeck Unix socket directory relative to `$HOME`.
pub const BRIDGE_DIR_NAME: &str = ".zed-kot/bridge";

/// SPEC-08 REQ-08.1: Team-managed formatting settings.
pub const MANAGED_FORMAT_ON_SAVE: bool = true;
pub const MANAGED_TAB_SIZE: u32 = 4;
pub const MANAGED_HARD_TABS: bool = false;

/// SPEC-08 REQ-08.1 + SPEC-01 REQ-01.2/01.3: Team-locked settings overlay
/// merged on top of user and project settings by `SettingsStore::set_managed_settings`.
pub const MANAGED_SETTINGS_JSON: &str = r#"{
  "format_on_save": "on",
  "tab_size": 4,
  "hard_tabs": false,
  "prettier": {
    "tabWidth": 4,
    "useTabs": false
  },
  "telemetry": {
    "metrics": false,
    "diagnostics": false
  },
  "auto_update": false,
  "suggest_extensions": false,
  "agent": {
    "enabled": false
  }
}"#;

/// SPEC-09 REQ-09.2: GitHub Releases `latest.json` endpoint and embedded
/// offline Ed25519 SPKI public keys (populated via `.zed-kot/sign-release.sh --new-key`).
pub const KOT_UPDATE_MANIFEST_URL: &str =
    "https://github.com/michael-smao/zed-kot/releases/latest/download/latest.json";
pub const KOT_UPDATE_PUBLIC_KEYS: &[&str] = &[
    "MCowBQYDK2VwAyEAIm5Y3Q1i2lFqHPOpdlABlzpMwXSZ+BfFA7EIMOZFGWA=",
];

/// SPEC-06 REQ-06.2: Untracked git-ignored files copied into newly opened worktrees.
pub const DEFAULT_WORKTREE_INCLUDE_FILES: &[&str] = &[
    ".env",
    ".env.*",
    ".dev.vars",
    ".dev.vars.*",
    "CLAUDE.local.md",
    "!.env/",
    "!.env.*/",
    "!.dev.vars/",
    "!.dev.vars.*/",
];

/// SPEC-06 REQ-06.3: Paths excluded from main checkout search and file tree.
pub const DEFAULT_WORKTREE_EXCLUDE_PATTERNS: &[&str] = &["**/.claude/worktrees"];

/// Resolves the tab-completion storage directory under `home`.
///
/// If the primary `.zed-kot/tab-completion` directory does not yet exist,
/// adopts an existing legacy `.vs-kot/tab-completion` (or `.vs-claude/...`)
/// directory so teammates reuse already-downloaded models.
pub fn resolve_completion_storage_dir(home: &Path) -> PathBuf {
    let primary = home.join(COMPLETION_DIR_NAME);
    if primary.exists() {
        return primary;
    }
    for legacy in LEGACY_COMPLETION_DIRS {
        let candidate = home.join(legacy);
        if candidate.exists() {
            return candidate;
        }
    }
    primary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_defaults_enforce_quiet_private_mode() {
        assert!(!AGENT_CHAT_ENABLED);
        assert!(!TELEMETRY_ENABLED);
        assert!(!ZED_CLOUD_ENABLED);
        assert!(!UPSTREAM_AUTO_UPDATE_ENABLED);
        assert!(SECRETS_IN_MEMORY);
        assert!(MANAGED_FORMAT_ON_SAVE);
        assert_eq!(MANAGED_TAB_SIZE, 4);
        assert!(!MANAGED_HARD_TABS);
    }

    #[test]
    fn adopts_existing_vs_kot_completion_dir_when_primary_absent() {
        let root = std::env::temp_dir().join(format!(
            "zed-kot-policy-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let legacy = root.join(".vs-kot/tab-completion");
        std::fs::create_dir_all(&legacy).unwrap();

        assert_eq!(resolve_completion_storage_dir(&root), legacy);

        let primary = root.join(".zed-kot/tab-completion");
        std::fs::create_dir_all(&primary).unwrap();
        assert_eq!(resolve_completion_storage_dir(&root), primary);

        let _ = std::fs::remove_dir_all(&root);
    }
}
