//! KV-cache-aligned FIM prompting, chunked read-ahead, cross-file similarity
//! snippets, and cursor gating carried over from `vs-kot` (`provider.ts`, `context.ts`).

use std::collections::HashSet;

use kot_team::is_never_shared_path;

pub const MAX_PREFIX_CHARS: usize = 4800;
pub const MAX_SUFFIX_CHARS: usize = 800;
pub const PREFIX_STEP_CHARS: usize = 1200;
pub const MIN_PREFIX_CHARS: usize = 600;
pub const READ_AHEAD_MIN_CHARS: usize = 600;
pub const READ_AHEAD_STEP_CHARS: usize = 1000;
pub const TOTAL_CONTEXT_BUDGET_CHARS: usize = 4000;
pub const OPEN_FILE_WINDOW_LINES: usize = 40;
pub const MIN_SIMILARITY: f64 = 0.08;

/// Stop tokens for Qwen2.5-Coder FIM base models.
pub const QWEN_FIM_STOP_TOKENS: &[&str] = &[
    "<|endoftext|>",
    "<|file_sep|>",
    "<|fim_pad|>",
    "<|im_end|>",
    "<|repo_name|>",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextSnippet {
    pub path: String,
    pub text: String,
}

/// Aligns prefix start on `PREFIX_STEP_CHARS` (1200-char) boundaries so the
/// local Ollama / llama.cpp KV cache stays warm across sequential keystrokes.
pub fn compute_prefix_start(cursor_char_idx: usize) -> usize {
    if cursor_char_idx <= MAX_PREFIX_CHARS {
        return 0;
    }
    let ideal_start = cursor_char_idx - MAX_PREFIX_CHARS;
    let stepped = ideal_start.div_ceil(PREFIX_STEP_CHARS) * PREFIX_STEP_CHARS;
    let max_start = cursor_char_idx.saturating_sub(MIN_PREFIX_CHARS);
    stepped.min(max_start)
}

/// Returns `true` if the remaining text on the current line after the cursor
/// consists only of whitespace and closing punctuation (`ONLY_CLOSERS`).
pub fn should_suggest_at_cursor(line_after_cursor: &str) -> bool {
    line_after_cursor.chars().all(|c| {
        c.is_whitespace() || matches!(c, ')' | ']' | '}' | '>' | '\'' | '"' | '`' | ';' | ',')
    })
}

/// Builds a Qwen2.5-Coder repo-level FIM prompt, excluding any context snippet
/// whose path matches `NEVER_SHARE`.
pub fn build_qwen_fim_prompt(
    repo_name: &str,
    rel_path: &str,
    snippets: &[ContextSnippet],
    prefix: &str,
    suffix: &str,
) -> String {
    let mut prompt = String::with_capacity(prefix.len() + suffix.len() + 512);
    if !snippets.is_empty() {
        prompt.push_str("<|repo_name|>");
        prompt.push_str(repo_name);
        prompt.push('\n');
        for snippet in snippets {
            if is_never_shared_path(&snippet.path) {
                continue;
            }
            prompt.push_str("<|file_sep|>");
            prompt.push_str(&snippet.path);
            prompt.push('\n');
            prompt.push_str(&snippet.text);
            if !snippet.text.ends_with('\n') {
                prompt.push('\n');
            }
        }
        prompt.push_str("<|file_sep|>");
        prompt.push_str(rel_path);
        prompt.push('\n');
    }
    prompt.push_str("<|fim_prefix|>");
    prompt.push_str(prefix);
    prompt.push_str("<|fim_suffix|>");
    prompt.push_str(suffix);
    prompt.push_str("<|fim_middle|>");
    prompt
}

/// Breaks an unread prefix into progressive `READ_AHEAD_STEP_CHARS` chunks so
/// the local server warms its KV cache without blocking a real typing request
/// for more than one small step (~30ms).
pub fn compute_read_ahead_chunks(prefix: &str, already_cached_chars: usize) -> Vec<String> {
    let chars: Vec<char> = prefix.chars().collect();
    let total = chars.len();
    if total.saturating_sub(already_cached_chars) < READ_AHEAD_MIN_CHARS {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut end = (already_cached_chars + READ_AHEAD_STEP_CHARS).min(total);
    loop {
        let slice: String = chars[..end].iter().collect();
        chunks.push(slice);
        if end >= total {
            break;
        }
        end = (end + READ_AHEAD_STEP_CHARS).min(total);
    }
    chunks
}

fn extract_identifiers(text: &str) -> HashSet<String> {
    const IGNORED: &[&str] = &[
        "const", "function", "return", "import", "export", "from", "class", "interface", "type",
        "async", "await", "public", "private", "readonly", "static", "string", "number", "boolean",
        "void", "null", "undefined", "true", "false", "this", "self", "def", "for", "while",
        "else", "elif", "new", "let", "var", "not", "and", "with", "None", "True", "False",
        "print", "pub", "fn", "use", "mod", "impl", "struct", "enum", "match",
    ];
    let ignored: HashSet<&str> = IGNORED.iter().copied().collect();
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|tok| tok.len() >= 3 && !ignored.contains(tok))
        .map(str::to_string)
        .collect()
}

fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count();
    let union = a.len() + b.len() - inter;
    if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    }
}

/// Finds the most relevant code windows from other open files while strictly
/// skipping any secret-bearing path (`is_never_shared_path`) and staying within
/// `TOTAL_CONTEXT_BUDGET_CHARS`.
pub fn collect_similar_snippets(
    cursor_context: &str,
    current_path: &str,
    open_files: &[(String, String)],
) -> Vec<ContextSnippet> {
    let query_tokens = extract_identifiers(cursor_context);
    if query_tokens.is_empty() {
        return Vec::new();
    }

    let mut scored: Vec<(f64, ContextSnippet)> = Vec::new();
    for (path, content) in open_files {
        if path == current_path || is_never_shared_path(path) {
            continue;
        }
        let lines: Vec<&str> = content.lines().collect();
        if lines.is_empty() {
            continue;
        }
        let step = (OPEN_FILE_WINDOW_LINES / 2).max(1);
        let mut best_score = 0.0f64;
        let mut best_window = String::new();
        let mut start = 0;
        while start < lines.len() {
            let end = (start + OPEN_FILE_WINDOW_LINES).min(lines.len());
            let chunk = lines[start..end].join("\n");
            let sim = jaccard(&query_tokens, &extract_identifiers(&chunk));
            if sim > best_score {
                best_score = sim;
                best_window = chunk;
            }
            if end == lines.len() {
                break;
            }
            start += step;
        }
        if best_score >= MIN_SIMILARITY && !best_window.is_empty() {
            scored.push((
                best_score,
                ContextSnippet {
                    path: path.clone(),
                    text: best_window,
                },
            ));
        }
    }

    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut budget = TOTAL_CONTEXT_BUDGET_CHARS;
    let mut out = Vec::new();
    for (_, snippet) in scored {
        if snippet.text.len() > budget {
            continue;
        }
        budget -= snippet.text.len();
        out.push(snippet);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_start_steps_in_1200_char_increments_for_kv_stability() {
        assert_eq!(compute_prefix_start(1000), 0);
        assert_eq!(compute_prefix_start(4800), 0);
        // 4801 -> ideal=1 -> ceil to 1200; stays pinned at 1200 up to 6000!
        assert_eq!(compute_prefix_start(4801), 1200);
        assert_eq!(compute_prefix_start(5999), 1200);
        assert_eq!(compute_prefix_start(6000), 1200);
        assert_eq!(compute_prefix_start(6001), 2400);
    }

    #[test]
    fn cursor_gating_allows_only_closers_after_cursor() {
        assert!(should_suggest_at_cursor(""));
        assert!(should_suggest_at_cursor("  ));"));
        assert!(should_suggest_at_cursor("}\""));
        assert!(!should_suggest_at_cursor("foo()"));
        assert!(!should_suggest_at_cursor(" + 1"));
    }

    #[test]
    fn read_ahead_chunks_unread_prefix_progressively() {
        let short = "a".repeat(500);
        assert!(compute_read_ahead_chunks(&short, 0).is_empty());

        let long = "a".repeat(2500);
        let chunks = compute_read_ahead_chunks(&long, 0);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].len(), 1000);
        assert_eq!(chunks[1].len(), 2000);
        assert_eq!(chunks[2].len(), 2500);
    }

    #[test]
    fn similar_snippets_skip_never_shared_secret_files() {
        let cursor = "fn verify_billing_invoice(invoice_id: InvoiceId) -> BillingResult";
        let files = vec![
            (
                ".env.local".to_string(),
                "verify_billing_invoice=invoice_id BillingResult InvoiceId".to_string(),
            ),
            (
                "src/billing.rs".to_string(),
                "pub struct InvoiceId(u64);\npub type BillingResult = Result<(), InvoiceId>;"
                    .to_string(),
            ),
        ];
        let snippets = collect_similar_snippets(cursor, "src/handler.rs", &files);
        assert_eq!(snippets.len(), 1);
        assert_eq!(snippets[0].path, "src/billing.rs");
    }

    #[test]
    fn qwen_fim_prompt_drops_secret_snippets_and_uses_fim_tokens() {
        let snippets = vec![
            ContextSnippet {
                path: ".env".into(),
                text: "API_KEY=supersecret".into(),
            },
            ContextSnippet {
                path: "src/types.ts".into(),
                text: "export interface User { id: string }".into(),
            },
        ];
        let prompt = build_qwen_fim_prompt("my-app", "src/app.ts", &snippets, "const u: ", ";");
        assert!(!prompt.contains("supersecret"));
        assert!(prompt.contains("<|repo_name|>my-app"));
        assert!(prompt.contains("<|file_sep|>src/types.ts"));
        assert!(prompt.contains("<|fim_prefix|>const u: <|fim_suffix|>;<|fim_middle|>"));
    }
}
