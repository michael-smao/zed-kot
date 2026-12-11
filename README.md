<p align="center">
  <img src=".zed-kot/icon/icon-1024.png" width="128" alt="zed-kot icon">
</p>

<h1 align="center">zed-kot</h1>

<p align="center">
  A quiet, native Rust IDE shaped like IntelliJ IDEA — built for reading, questioning, and signing off changes from a coding agent, one change at a time.
</p>

<p align="center">
  <a href="https://github.com/michael-smao/zed-kot/releases/latest"><img src="https://img.shields.io/github/v/release/michael-smao/zed-kot?style=flat-square&color=3574F0" alt="Latest Release"></a>
  <a href="https://github.com/michael-smao/zed-kot/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/michael-smao/zed-kot/ci.yml?branch=main&style=flat-square" alt="CI"></a>
  <img src="https://img.shields.io/badge/platform-macOS%20Apple%20Silicon-black?style=flat-square" alt="macOS Apple Silicon">
  <a href="LICENSE-GPL"><img src="https://img.shields.io/badge/license-GPLv3-blue?style=flat-square" alt="GPLv3 License"></a>
</p>

---

**zed-kot** is a pure-Rust, GPU-rendered team IDE forked from [Zed](https://github.com/zed-industries/zed) (`v1.32.0`), carrying forward our workflows from [vs-kot](https://github.com/michael-smao/vs-kot) with an IntelliJ IDEA look, feel, and navigation experience.

It is an independent project, not affiliated with or endorsed by Zed Industries, JetBrains, or Anthropic.

## Why

We write most of our code with a standalone coding agent ([Claude Code](https://claude.com/claude-code)). Typing is no longer the bottleneck — **reading, navigating, and verifying changes** is.

Most AI editors put the chat panel inside the editor. We want the opposite split: the agent works in its own terminal/app, and the editor is a fast, quiet, distraction-free workbench built for navigating large codebases (like IntelliJ IDEA) and approving every change inline against git.

- **Native Rust & GPU-rendered.** Instant startup, crisp 120 Hz GPUI rendering, low memory footprint.
- **IntelliJ feel out of the box.** Islands Dark & Light themes, JetBrains keymap, tool-window docks, unified Search Everywhere (`⇧⇧`), Go to Class (`⌘O`), Go to Symbol (`⌥⌘O`), File Structure (`⌘F12`), and integrated DAP debugging.
- **Inline change review first.** Unstaged git hunks stay marked inline until approved with one key (`⌘Y`), with optional Claude Code hook attribution so even edits Claude staged or committed stay under review.
- **Quiet & private by default.** Built-in AI chat, agent panel, inline assistant, Zed cloud sign-in, collaboration, telemetry, and macOS Keychain prompts are completely off. Cold start makes **zero external network calls**.
- **Local tab completion.** Managed loopback Ollama (`127.0.0.1:11535`) with Qwen2.5-Coder (`1.5b-base` / `7b-base`), KV-cache-friendly read-ahead, strict `.env`/key blocklist, and local-only usage stats.
- **Consistent across the team.** Locked 4-space formatting defaults, bundled `darwin-arm64` tools (Ruff, BasedPyright, Prettier, `vtsls`), Anydeck keypad bridge, Git worktree switcher with `.env` seeding, Python `.venv` post-RC activation, and offline Ed25519-signed self-updates.

---

## Install (macOS Apple Silicon)

```bash
curl -fsSL https://raw.githubusercontent.com/michael-smao/zed-kot/main/.zed-kot/install.sh | sh
```

The installer reads `latest.json` from the latest GitHub Release, verifies the SHA-256 digest and `codesign` integrity, and installs `zed-kot.app` into `/Applications` (or `~/Applications` if `/Applications` is not writable). Once installed, `zed-kot` checks for offline-signed updates automatically.

To install manually instead, download `zed-kot-darwin-arm64.zip` from [Releases](https://github.com/michael-smao/zed-kot/releases/latest), unzip it, move `zed-kot.app` to `/Applications`, and run `xattr -cr /Applications/zed-kot.app` if macOS quarantines the ad-hoc signed bundle.

---

## Key Features

### IntelliJ Look, Feel & Navigation (`crates/kot_intellij`)

- **Themes & docks:** Custom **IntelliJ Islands Dark** (default) and **IntelliJ Islands Light** themes, JetBrains Mono font, and IntelliJ tool-window docks (`⌘1` Project, `⌘0` Git, `⌘5` Debug, `⌘6` Problems, `⌘7` Structure, `⌘9` Git History, `⌥F12` Terminal).
- **Search Everywhere (`⇧⇧`):** Unified 6-tab modal (`All | Classes | Files | Symbols | Actions | Text`) with live preview split and `Tab` / `⇧Tab` switching.
- **Go to Class (`⌘O`) & Go to Symbol (`⌥⌘O`):** Class/struct/interface/enum/type filtering plus qualified `Class.member` / `Class#method` lookups.
- **File Structure (`⌘F12`):** Instant searchable member outline for the active file.
- **Contextual shortcuts:** `F7` / `⇧F7` steps into the debugger when a debug session is active, and navigates review changes otherwise (`⌃⌥F7` / `⌃⌥⇧F7` jump between changed files, preserving IntelliJ's `⌥F7` Find Usages).

### Inline Change Review & Claude Code Attribution (`crates/kot_change_review`)

- Every unstaged git diff shows quiet inline red/green tints (no noisy word-level highlights) with nearby hunks (`<= 10` unchanged lines apart) merged into one review group and inline **Approve (`⌘Y`)** / **Request Change (`⌥⌘N`)** actions.
- **Approve (`⌘Y`)** stages that hunk group and saves (running the formatter; formatter edits need no approval). **Approve File (`⇧⌘Y`)** stages the file and jumps to the next unreviewed file.
- **Request Change (`⌥⌘N`)** records your note, copies a clean file + line + snippet prompt to the clipboard for your agent, and supports undo & **Copy All Requests**.
- **Connect Claude Code** (opt-in status bar button) installs a local hook in `~/.claude/settings.json` so changes Claude made — even ones it staged, committed, or deleted — stay clearly tagged and under review.

### Local Ollama Tab Completion (`crates/kot_completion`)

- Managed macOS Ollama runtime bound strictly to `127.0.0.1:11535` (pinned SHA-256 download). Automatically adopts existing `~/.vs-kot/tab-completion` downloads if present, otherwise stores in `~/.zed-kot/tab-completion`.
- Default model `qwen2.5-coder:1.5b-base` (~1 GB, fast), with optional `qwen2.5-coder:7b-base` on Macs with `>= 16 GB` RAM, or any custom endpoint via `tab_completion.endpoint`.
- KV-cache-aligned FIM prompts (`1200`-char prefix steps), progressive `1000`-char read-ahead, cross-file import snippets, strict `NEVER_SHARE` secret filtering (`.env*`, `.ssh/`, `.aws/`, keys, `*.tfvars`, etc.), and local-only today / 7-day / all-time stats.

### Anydeck Keypad Bridge (`crates/kot_anydeck` + `.zed-kot/anydeck`)

- Per-window user-only (`0600`) Unix socket under `~/.zed-kot/bridge/*.sock` speaking Protocol v1 JSON-RPC (`state`, `run`, `recent`, `open`) across all 18 actions including `format-project`.
- Ships with the updated bundled Anydeck extension (`com.zed-kot.anydeck`) inside `zed-kot.app/Contents/Resources/zed-kot.anydeck-actionsource` while preserving existing `vskot.*` action/value names so keypad layouts carry over seamlessly.

### Git Worktrees & `.env` Seeding (`crates/kot_worktrees`)

- Switch between the main checkout and any Git worktree (including Claude Code's `.claude/worktrees/*`) from the status bar or command palette.
- **Create Worktree** creates `.claude/worktrees/<branch>`, automatically adds `.claude/worktrees/` to `.git/info/exclude`, and seeds git-ignored runtime files (`.env`, `.env.*`, `.dev.vars`, `CLAUDE.local.md`, plus `.worktreeinclude`) without copying `node_modules` or Python virtualenvs or overwriting existing files.
- Hides `**/.claude/worktrees` from the main checkout file tree and search.

### Python Environments & Post-RC Zsh Activation (`crates/kot_python`)

- Discovers `pyvenv.cfg` environments (`.venv`, `venv`, nested sub-projects) and persists per-folder selections locally in `~/.zed-kot/python-envs.json` (zero files written into project repos).
- Activates the chosen `.venv` in Zed's `Toolchain` store for **BasedPyright** and **Ruff** (venv `ruff` takes priority over bundled `ruff`).
- Uses a post-RC `ZDOTDIR` wrapper for interactive `zsh` terminals so `.venv/bin/python` activates **after** `~/.zshrc` (`pyenv init`) without echoing `source ...` into the terminal.

### Team Defaults, Bundled Tools & Signed Updates (`crates/kot_team`, `crates/kot_update`)

- Team-managed locked settings enforced on top of user and project settings: `format_on_save: "on"`, `tab_size: 4`, `hard_tabs: false`, Prettier 4-space non-tab, telemetry/cloud/agent off.
- Bundles pinned `darwin-arm64` **Ruff**, **BasedPyright**, **Prettier**, and **`vtsls`** inside `zed-kot.app/Contents/Resources/tools/` for zero-setup first launch.
- Self-updater verifies **offline Ed25519 signature + SHA-256 + bundle ID/version + `codesign`** before atomic `.app` swap. See [SECURITY.md](SECURITY.md) for the trust model.

---

## Building & Testing Locally

Requirements: macOS on Apple Silicon (`aarch64-apple-darwin`), Rust (auto-installed via `rust-toolchain.toml`), `cmake`, and `node` (for offline signing script / bundled Node tools).

```bash
# Run all custom crate & settings unit tests
cargo test -p kot_team -p kot_intellij -p kot_change_review -p kot_completion \
  -p kot_anydeck -p kot_worktrees -p kot_python -p kot_update -p settings --lib

# Build and launch locally (auto-enables gpui runtime_shaders if full Xcode isn't installed)
.zed-kot/run.sh /path/to/project

# Audit every divergence from upstream Zed
.zed-kot/kot-diff.sh

# Optional: stage pinned Ruff, BasedPyright, Prettier, and vtsls for offline bundling
.zed-kot/fetch-tools.sh

# Package zed-kot.app + zed-kot-darwin-arm64.zip + latest.json
.zed-kot/package.sh            # optimized stripped release
.zed-kot/package.sh --debug    # fast local debug bundle

# Run the SPEC-10 packaged-app verification harness
.zed-kot/release-check/run.py
```

## Architecture & Upstream Sync

See [docs/specs/SPEC.md](docs/specs/SPEC.md) and [CONTRIBUTING.md](CONTRIBUTING.md):

- `upstream-snapshots` tracks one squashed commit per pinned upstream Zed release (`v1.32.0`); `main` sits cleanly on top for quarterly rebases.
- All custom logic lives in isolated `crates/kot_*` crates (`kot_team`, `kot_intellij`, `kot_change_review`, `kot_completion`, `kot_anydeck`, `kot_worktrees`, `kot_python`, `kot_update`).
- Minimal upstream touchpoints carry a `// kot:` marker so `.zed-kot/kot-diff.sh` audits every divergence in seconds.

## License

Licensed under the [GNU General Public License v3.0](LICENSE-GPL) (with individual crates under Apache-2.0 / MIT as inherited from upstream [Zed](https://github.com/zed-industries/zed)). See [LICENSE-GPL](LICENSE-GPL) and [LICENSE-APACHE](LICENSE-APACHE) for full notices.
