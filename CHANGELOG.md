# Changelog

All notable changes to `zed-kot` are documented in this file.

## [0.1.5] - 2026-12-11

### Window Title Bar Fix

- Restored `title_bar::init(cx)` directly in `crates/zed/src/main.rs` (previously only invoked indirectly via `collab_ui::init`), fixing macOS traffic light buttons overlapping the top-left of the Project panel while keeping Zed Collaboration, Sign-In, and Agent layout chrome disabled.

## [0.1.4] - 2026-12-11

### Typography & Quiet UX Polish

- Lowered default font sizes from Zed's oversized `16px` UI / `15px` editor (`comfortable` line height) to crisp IntelliJ-density defaults: `ui_font_size: 13`, `buffer_font_size: 13`, and `buffer_line_height: "standard"`.
- Locked `suggest_extensions: false` in `MANAGED_SETTINGS_JSON` so noisy upstream extension popups (Emmet / recommended file extensions) never interrupt editing.

## [0.1.3] - 2026-12-11

### IntelliJ Layout Defaults

- Defaulted the Project file-tree panel (`project_panel.dock`) to the **left** side (matching IntelliJ IDEA) instead of upstream Zed's right-docked default.
- Updated `initial_user_settings.json` so fresh installs start in **IntelliJ Islands Dark / Light** instead of upstream One Dark / Light.

## [0.1.2] - 2026-12-11

### Complete Sign-In, Agent & Collaboration Lockdown

- Hard-blocked `Client::sign_in` and `Client::sign_in_with_optional_connect` in `crates/client` and unregistered Zed cloud `SignIn`/`SignOut`/`Reconnect` actions.
- Permanently hid the title-bar **Sign In** button and **Panel Layout (Agent)** submenu in `crates/title_bar`.
- Removed the **AI** (Zed Agent / External Agents / cloud models) and **Collaboration** pages from Settings UI (`crates/settings_ui`).
- Skipped `agent_ui::init` and `collab_ui::init` in `crates/zed/src/main.rs` so no built-in agent, inline assistant, ACP agent registry, or collab commands exist in quiet mode.

## [0.1.1] - 2026-12-11

### Privacy & Quiet-Mode Hardening

- Removed the upstream **anonymous usage data** and **crash reports** toggles from the onboarding page (`crates/onboarding`) and removed the **Privacy (Telemetry / Crash Diagnostics / Anthropic Retention)** and upstream **Auto Update** sections from the Settings UI (`crates/settings_ui`), making it impossible to enable Zed telemetry or crash uploads via the UI.
- Removed the upstream **Agent Setup / Zed Sign-In** section from onboarding and disabled onboarding `SignIn` / `OpenAccount` handlers.
- Rebranded onboarding headline to **Welcome to zed-kot**.
- Hard-locked `Telemetry::metrics_enabled`, `Telemetry::diagnostics_enabled`, and crash-handler installation to `false` in `crates/client` and `crates/zed`.

## [0.1.0] - 2026-12-11

Initial public release of `zed-kot` for macOS Apple Silicon (`aarch64-apple-darwin`), based on upstream Zed `v1.32.0`.

### Highlights

- **Quiet & private baseline (`SPEC-01`):** Independent branding (`com.zed-kot.app`, `~/.config/zed-kot`, `~/Library/Application Support/zed-kot`), built-in AI chat/agent/collab/telemetry disabled, zero cold-start external network calls, and process-local in-memory secrets (zero macOS Keychain prompts).
- **IntelliJ look, feel & navigation (`SPEC-02`):** Custom **IntelliJ Islands Dark** & **Light** themes, default JetBrains keymap & tool-window docks, unified **Search Everywhere (`⇧⇧`)** 6-tab modal with preview split, **Go to Class (`⌘O`)**, **Go to Symbol (`⌥⌘O`)** with qualified `Class.member` lookup, **File Structure (`⌘F12`)**, Git History (`⌘9`), and contextual `F7` / `⇧F7`.
- **Inline change review & Claude Code hooks (`SPEC-03`):** Close-hunk grouping (`<= 10` lines), quiet row tints, inline **Approve (`⌘Y`)** / **Request Change (`⌥⌘N`)** actions, `Approve File` (`⇧⌘Y`), floating status bar navigation, and opt-in **Connect Claude Code** hook installer (`~/.claude/settings.json`) attributing edits, staged/committed changes, and deletions.
- **Local Ollama tab completion (`SPEC-04`):** Managed loopback Ollama (`127.0.0.1:11535`, pinned SHA-256, adopts existing `~/.vs-kot/tab-completion` downloads), Qwen2.5-Coder `1.5b-base` / `7b-base`, KV-aligned FIM prompts, chunked read-ahead, cross-file snippets, strict `NEVER_SHARE` secret filtering, and local-only usage stats.
- **Anydeck keypad bridge (`SPEC-05`):** Per-window `0600` Unix socket under `~/.zed-kot/bridge/*.sock`, Protocol v1 JSON-RPC across all 18 actions + `format-project`, and bundled `zed-kot.anydeck-actionsource` extension.
- **Git worktrees & `.env` seeding (`SPEC-06`):** Worktree switcher, `.claude/worktrees/<branch>` creator, `.git/info/exclude` protection, `.env`/`.dev.vars`/`CLAUDE.local.md`/`.worktreeinclude` seeder (skipping directories & venvs), and main-checkout isolation.
- **Python environments & post-RC zsh activation (`SPEC-07`):** `pyvenv.cfg` discovery, per-folder local persistence (`~/.zed-kot/python-envs.json`), `Toolchain` activation for BasedPyright & Ruff, post-RC `ZDOTDIR` zsh activation beating `pyenv init`, and typed-in terminal session persistence.
- **Team defaults, bundled tools & signed updates (`SPEC-08`, `SPEC-09`, `SPEC-10`):** Managed locked formatting settings (4 spaces, format on save, Prettier), bundled `darwin-arm64` Ruff/BasedPyright/Prettier/`vtsls`, offline Ed25519-signed self-updater (`kot_update`), macOS packaging + path stripping + `install.sh`, and automated packaged-app `release-check`.
