//! Core product identity, privacy/quiet-mode policies, team defaults,
//! secret-path filtering, and in-memory credential storage for zed-kot.
//!
//! Implements SPEC-01 and shared constants used across `crates/kot_*`.

mod bundled_tools;
mod credentials;
mod policy;
mod secrets;

pub use bundled_tools::{
    BUNDLED_TOOLS, BundledToolSpec, append_bundled_tools_to_path, locate_bundled_tools_bin_dir,
};
pub use credentials::InMemoryCredentialsProvider;
pub use policy::{
    AGENT_CHAT_ENABLED, APP_NAME, BRIDGE_DIR_NAME, BUNDLE_ID, BUNDLE_ID_DEV, COMPLETION_DIR_NAME,
    DEFAULT_COMPLETION_MODEL, DEFAULT_OLLAMA_PORT, DEFAULT_WORKTREE_EXCLUDE_PATTERNS,
    DEFAULT_WORKTREE_INCLUDE_FILES, DISPLAY_NAME, DISPLAY_NAME_DEV, KOT_UPDATE_MANIFEST_URL,
    KOT_UPDATE_PUBLIC_KEYS, KOT_VERSION, LARGER_COMPLETION_MODEL, LEGACY_COMPLETION_DIRS,
    MANAGED_FORMAT_ON_SAVE, MANAGED_HARD_TABS, MANAGED_SETTINGS_JSON, MANAGED_TAB_SIZE,
    SECRETS_IN_MEMORY, TELEMETRY_ENABLED, UPSTREAM_AUTO_UPDATE_ENABLED, URL_SCHEME,
    ZED_CLOUD_ENABLED, resolve_completion_storage_dir,
};
pub use secrets::is_never_shared_path;
