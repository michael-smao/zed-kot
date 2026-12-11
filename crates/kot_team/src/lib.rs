//! Core product identity, privacy/quiet-mode policies, team defaults,
//! secret-path filtering, and in-memory credential storage for zed-kot.
//!
//! Implements SPEC-01 and shared constants used across `crates/kot_*`.

mod credentials;
mod policy;
mod secrets;

pub use credentials::InMemoryCredentialsProvider;
pub use policy::{
    AGENT_CHAT_ENABLED, APP_NAME, BRIDGE_DIR_NAME, BUNDLE_ID, BUNDLE_ID_DEV, COMPLETION_DIR_NAME,
    DEFAULT_COMPLETION_MODEL, DEFAULT_OLLAMA_PORT, DEFAULT_WORKTREE_EXCLUDE_PATTERNS,
    DEFAULT_WORKTREE_INCLUDE_FILES, DISPLAY_NAME, DISPLAY_NAME_DEV, KOT_VERSION,
    LARGER_COMPLETION_MODEL, LEGACY_COMPLETION_DIRS, MANAGED_FORMAT_ON_SAVE, MANAGED_HARD_TABS,
    MANAGED_TAB_SIZE, SECRETS_IN_MEMORY, TELEMETRY_ENABLED, UPSTREAM_AUTO_UPDATE_ENABLED,
    URL_SCHEME, ZED_CLOUD_ENABLED, resolve_completion_storage_dir,
};
pub use secrets::is_never_shared_path;
