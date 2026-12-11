//! Local Ollama tab completion with KV-cache read-ahead, cross-file context,
//! strict secret exclusion (`NEVER_SHARE`), and local usage statistics (SPEC-04).

pub mod prompt;
mod provider;
pub mod server;
pub mod usage;

use gpui::{App, actions};

pub use prompt::{
    ContextSnippet, MAX_PREFIX_CHARS, MAX_SUFFIX_CHARS, PREFIX_STEP_CHARS, READ_AHEAD_MIN_CHARS,
    READ_AHEAD_STEP_CHARS, build_qwen_fim_prompt, collect_similar_snippets, compute_prefix_start,
    compute_read_ahead_chunks, should_suggest_at_cursor,
};
pub use provider::{
    CompletionGlobalState, CompletionStatusItem, KotEditPredictionDelegate, TabCompletionModal,
};
pub use server::{
    CompletionHealth, CompletionState, CompletionStatus, DEFAULT_MODEL, LARGER_MODEL,
    ManagedOllamaConfig, OLLAMA_SHA256, OLLAMA_VERSION,
};
pub use usage::{UsageCounts, UsageRecord, UsageReport, UsageStore};

actions!(
    kot_completion,
    [
        /// Opens the Tab Completion status, model picker, and usage panel.
        OpenPanel,
        /// Downloads/installs managed Ollama + default model after user action.
        SetUp,
        /// Toggles tab completion on or off.
        Toggle,
        /// Stops the managed local Ollama server.
        StopServer,
        /// Switches to Qwen2.5-Coder 1.5B Base (fast default).
        SelectSmallModel,
        /// Switches to Qwen2.5-Coder 7B Base (16 GB+ RAM).
        SelectLargeModel,
        /// Resets local tab completion usage statistics to zero.
        ResetUsage,
        /// Manually triggers a completion at the cursor.
        Suggest,
    ]
);

pub fn init(http_client: std::sync::Arc<dyn http_client::HttpClient>, cx: &mut App) {
    provider::init(http_client, cx);
}
