# zed-kot Specification (Locked)

- **Repository:** `/Users/michael/Documents/GitHub/zed-kot`
- **Upstream base:** `zed-industries/zed` `v1.32.0` (`53049128656d3c46bf910399794d8d3f59` → commit `53049128656d3c46bf910399794d78b2ae83c10e`)
- **Platform:** macOS Apple Silicon (`aarch64-apple-darwin`)
- **Distribution:** Internal team use, open-source (GPLv3, inheriting Zed's license)
- **Reference baseline:** `vs-kot` v0.6.0

## Locked Decisions

| # | Decision | Choice |
|---|---|---|
| 1 | Name & repo path | `zed-kot` at `/Users/michael/Documents/GitHub/zed-kot` (`com.zed-kot.app`, `~/.config/zed-kot`, `~/Library/Application Support/zed-kot`) |
| 2 | IntelliJ vs review shortcuts | Contextual `F7`/`⇧F7` (Debugger Step Into when debug session is active; Next/Prev Review Change otherwise; `⌃⌥⇧↓`/`⌃⌥⇧↑` always works), `⌘Y`/`⇧⌘Y` Approve Change/File, `⌥⌘N` Request Change |
| 3 | Models & Anydeck bridge paths | Adopt/reuse existing `~/.vs-kot/tab-completion` model downloads if present (otherwise store in `~/.zed-kot/tab-completion`); dedicated `~/.zed-kot/bridge` socket folder + updated Anydeck extension |
| 4 | Upstream update cadence | Quarterly `upstream-snapshots` rebases (same single-snapshot workflow as `vs-kot`) |

## Fork Discipline

1. `upstream-snapshots` holds one commit per upstream Zed stable release. `main` sits cleanly on top.
2. All custom domain logic lives in `crates/kot_*` workspace crates.
3. Minimal edits in upstream crates carry a `// kot:` marker comment so `.zed-kot/kot-diff.sh` (`git grep "kot:"`) lists every divergence.

---

## Module Specifications

### SPEC-01: Fork Bootstrap, Branding, Quiet Mode & In-Memory Secrets (`crates/kot_team`)
- **REQ-01.1:** Independent app identity (`zed-kot`, `com.zed-kot.app`), isolated config/data dirs (`~/.config/zed-kot`, `~/Library/Application Support/zed-kot`), and custom icon pipeline.
- **REQ-01.2:** Quiet mode: built-in AI chat, agent panel, inline assistant, and Copilot chat disabled and hidden; `edit_prediction` pipeline preserved exclusively for local `kot_completion`.
- **REQ-01.3:** Zero Zed cloud / zero telemetry: telemetry metrics/diagnostics/crash uploads hard-disabled; Zed sign-in, Collab panel, and `zed.dev` cloud connections disabled.
- **REQ-01.4:** In-memory secrets: replace macOS Keychain & plaintext dev credential files with `kot_team::InMemoryCredentialsProvider` so ad-hoc signed updates never trigger macOS Keychain prompts.

### SPEC-02: IntelliJ Look, Feel, Keymap & Navigation (`crates/kot_intellij`)
- **REQ-02.1:** Darcula / IntelliJ Islands Dark default theme, JetBrains Mono default font, IntelliJ tool-window docks (`⌘1` Project, `⌘0` Git, `⌘5` Debug, `⌘6` Problems, `⌘7` Structure, `⌘9` Git History, `⌥F12` Terminal).
- **REQ-02.2:** Default `base_keymap: "JetBrains"` with contextual `F7`/`⇧F7` and `⌥⌘N` Request Change.
- **REQ-02.3:** Unified **Search Everywhere (`⇧⇧`)** 6-tab modal (`All | Classes | Files | Symbols | Actions | Text`) with preview split.
- **REQ-02.4:** **Go to Class (`⌘O`)** filtered to classes/structs/interfaces/enums/types/traits/components (LSP + `tree-sitter` fallback), and **Go to Symbol (`⌥⌘O`)** supporting qualified `Class.member` queries.
- **REQ-02.5:** **File Structure (`⌘F12`)** modal searching hierarchical members/contents of the open class/file.
- **REQ-02.6:** IntelliJ Git UX (side-by-side diff, 3-way conflict view, `git_graph` on `⌘9`, `git_panel` on `⌘0`) and LSP refactorings (`⌥↩`, `⇧F6`, `⌥⌘L`, `⌃⌥O`).

### SPEC-03: Inline Change Review & Claude Code Attribution (`crates/kot_change_review`)
- **REQ-03.1:** Unstaged git diff = unreviewed; quiet red/green tints (no word highlights on rewritten lines); nearby hunks separated by `<= 10` unchanged lines merge into one review group with inline `Approve` / `Request Change` block widgets (`editor::insert_blocks`).
- **REQ-03.2:** `Approve` (`⌘Y`) stages that hunk group and saves (running formatter; formatter edits need no approval); `Approve File` (`⇧⌘Y`) stages/saves all groups and jumps to next unreviewed file; `Request Change` (`⌥⌘N`) records note, copies formatted prompt to clipboard, supports undo & `Copy All Requests`.
- **REQ-03.3:** Floating review bar with fixed arrow positions across file switches; `change_review.enabled` and `change_review.auto_reveal` settings.
- **REQ-03.4:** Reviewer's own edits, symlink writes outside repo, and pre-git writes need no approval.
- **REQ-03.5:** Opt-in **Connect Claude Code** installs post-tool hook in `~/.claude/settings.json`; hashes whitespace-trimmed added/removed lines for `Edit`, `Write`, `Bash` (including deletions), marks Claude's changes, and keeps changes Claude staged or committed under review (across worktrees too).

### SPEC-04: Local Ollama Tab Completion, Read-Ahead & Usage (`crates/kot_completion`)
- **REQ-04.1:** Managed macOS Ollama tarball (pinned SHA-256) on loopback `127.0.0.1:11535`, reusing `~/.vs-kot/tab-completion` if present else `~/.zed-kot/tab-completion`; `CONTEXT_TOKENS = 8192`, `KEEP_ALIVE = 30m`, 25m keep-warm reload, optional external `tab_completion.endpoint`.
- **REQ-04.2:** Default model `qwen2.5-coder:1.5b-base`; optional `qwen2.5-coder:7b-base` on Macs with `>= 16 GB` RAM.
- **REQ-04.3:** KV-cache-friendly prefix stepping (`4800` max / `1200` step), `800` suffix, single in-flight request, `300ms` overtaken debounce, progressive `1000`-char chunked read-ahead after `400ms` cursor rest within 2 min of typing, `4000`-char cross-file import + open-file context reused for `20s` / `15 lines`.
- **REQ-04.4:** Strict `NEVER_SHARE` regex excluding `.env*`, `secrets/`, `.ssh/`, `.aws/`, `.gnupg/`, `.kube/`, keys, `.npmrc`, `.netrc`, `.git-credentials`, `*.tfvars`, etc.
- **REQ-04.5:** Status panel + health indicator (green/red/neutral) + local-only usage stats (today, 7-day, all-time) with reset; accept all (`Tab`), word, line, dismiss, manual trigger.

### SPEC-05: Anydeck Keypad Bridge (`crates/kot_anydeck`)
- **REQ-05.1:** Per-window user-only (`0600`) Unix socket under `~/.zed-kot/bridge/<window>.sock`, line-delimited JSON RPC Protocol v1 (`state`, `run`, `recent`, `open`), gated by `bridge.enabled`.
- **REQ-05.2:** Full action parity (`approve-change`, `approve-file`, `request-change`, `next-change`, `previous-change`, `next-file`, `previous-file`, `undo-request`, `copy-requests`, `toggle-review`, `accept-suggestion`, `accept-word`, `accept-line`, `dismiss-suggestion`, `suggest`, `toggle-tab-completion`, `format-project`, `focus`).
- **REQ-05.3:** `< 10ms` `state` payload for Anydeck displays + bundled updated `.anydeck-actionsource` and `Install Anydeck Extension` command.

### SPEC-06: Git Worktrees & Untracked File Seeding (`crates/kot_worktrees`)
- **REQ-06.1:** Switch in-window (or new window) between main checkout and any worktree (`git worktree list --porcelain -z`), create worktrees under `<main>/.claude/worktrees/<name>`, add `.claude/worktrees/` to `.git/info/exclude` if not already ignored.
- **REQ-06.2:** Copy git-ignored runtime files (`.env`, `.env.*`, `.dev.vars`, `.dev.vars.*`, `CLAUDE.local.md`, plus `.worktreeinclude`) from main checkout before opening, skipping existing files and skipping directories (`node_modules`, `.env/` venvs).
- **REQ-06.3:** Hide `**/.claude/worktrees` from file tree, file finder, search, and watchers in the main checkout.

### SPEC-07: Python Environments & Terminal Restore (`crates/kot_python`)
- **REQ-07.1:** Discover `pyvenv.cfg` in top-level children and `<child>/.venv` / `<child>/venv`, store selection per-folder locally (zero repo mutations), handle create/delete/recreate cleanly.
- **REQ-07.2:** Post-RC shell activation in every terminal (beating `pyenv init`), wire active venv to `ruff` (venv wins over bundled) and `basedpyright`.
- **REQ-07.3:** Restore split layout, cwd, and scrollback of typed-in terminals across Close Window and Quit (without restarting running processes or keeping untouched terminals).

### SPEC-08: Team Defaults, Locked Settings, Bundled Tools & Debugging (`crates/kot_team`)
- **REQ-08.1:** Locked settings: `format_on_save: true`, `tab_size: 4`, `hard_tabs: false`, Prettier 4-space non-tab formatting.
- **REQ-08.2:** Bundled pinned `darwin-arm64` tools: Prettier, Ruff, BasedPyright (`standard`, inlay hints off), `vtsls`.
- **REQ-08.3:** Pre-wired `debugger_ui` for Python (`debugpy`) and Node/TypeScript with IntelliJ debug shortcuts.

### SPEC-09: Signed Packaging & Self-Updates (`crates/kot_update`)
- **REQ-09.1:** Self-contained `zed-kot.app` + release zip with build-machine paths stripped (`--remap-path-prefix`) and Anydeck extension bundled.
- **REQ-09.2:** Offline Ed25519 signing key (never on GitHub), embedded public key verification + SHA-256 + bundle/version check against GitHub Releases `latest.json`, clean aborted-download cleanup.

### SPEC-10: Spec-Driven Verification & Release Check Harness
- **REQ-10.1:** Unit tests (`cargo test -p kot_*`) for all domain crates.
- **REQ-10.2:** Headless GPUI tests (`#[gpui::test]`) for all UI panels/modals/inline review blocks.
- **REQ-10.3:** Packaged-app `release-check` suite verifying zero cloud/keychain traffic, IntelliJ navigation, change review + Claude hooks, Ollama tab completion, Anydeck bridge, worktrees, Python venv + terminal restore, and signed auto-update.

---

## Phased Delivery Roadmap

- **Phase 0 (Complete):** Bootstrap repo, locked spec, `SPEC-01` (branding, quiet mode, zero cloud/telemetry, in-memory secrets), local Apple Silicon build + verification.
- **Phase 1 (Complete):** `SPEC-02` + `SPEC-08` core (IntelliJ Islands Dark/Light theme, JetBrains keymap & docks, `⇧⇧` Search Everywhere, `⌘O`, `⌥⌘O`, `⌘F12`, Ruff/BasedPyright/`vtsls`/Prettier + DAP debugger).
- **Phase 2 (Complete):** `SPEC-03` (`kot_change_review` + Claude hooks) + `SPEC-04` (`kot_completion` managed Ollama + read-ahead + stats).
- **Phase 3 (Complete):** `SPEC-05` (`kot_anydeck`), `SPEC-06` (`kot_worktrees`), `SPEC-07` (`kot_python` + post-RC zsh activation + terminal restore).
- **Phase 4 (Complete):** `SPEC-08` managed/locked settings & bundled tools, `SPEC-09` Ed25519-signed packaging/updater (`kot_update`), `SPEC-10` automated packaged-app `release-check` harness.
