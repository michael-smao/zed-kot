# zed-kot

**zed-kot** is a pure-Rust, GPU-rendered team IDE forked from [Zed](https://github.com/zed-industries/zed) (`v1.32.0`), shaped to look and feel like IntelliJ IDEA and carry our team's agent-review workflows from `vs-kot`.

Built for internal team use on macOS Apple Silicon (`aarch64-apple-darwin`). Independent project, not affiliated with or endorsed by Zed Industries, JetBrains, or Anthropic.

## What makes zed-kot different from upstream Zed

- **Quiet & private by default:** Built-in AI chat/agent panels, Zed cloud sign-in, collaboration, and telemetry are switched off. Secrets stay in memory and never touch macOS Keychain.
- **IntelliJ feel & navigation:** Default JetBrains keymap, Darcula / Islands Dark styling, IntelliJ tool-window docks, unified Search Everywhere (`⇧⇧`), Go to Class (`⌘O`), Go to Symbol (`⌥⌘O`), File Structure (`⌘F12`), Git diff/log, and integrated DAP debugging.
- **Team review & local completion workflows (see [`docs/specs/SPEC.md`](docs/specs/SPEC.md)):**
  - Inline git-hunk change review (`⌘Y` approve, `⌥⌘N` request change) with Claude Code hook attribution
  - Local Ollama tab completion (`qwen2.5-coder:1.5b-base` / `7b-base`, read-ahead, `.env`/secret blocklist, local usage stats)
  - Anydeck keypad Unix socket bridge (`~/.zed-kot/bridge`)
  - Git worktree switcher (`.claude/worktrees/` + `.env`/`.worktreeinclude` seeding)
  - Python `.venv` auto-discovery, post-RC terminal activation, and terminal session restore
  - Locked team formatting defaults (4-space indent, format on save, Prettier, Ruff, BasedPyright) and Ed25519-signed updates

## Fork organisation

- `upstream-snapshots` holds one squashed commit per pinned upstream Zed release (`v1.32.0`). `main` sits on top and rebases onto new snapshots quarterly.
- All custom logic lives in isolated `crates/kot_*` workspace crates.
- Minimal edits to upstream crates carry a `// kot:` marker comment; run `.zed-kot/kot-diff.sh` to audit every divergence from upstream.

## Build & run locally (macOS Apple Silicon)

```bash
# Run unit tests for custom crates
cargo test -p kot_team

# Build and launch zed-kot (automatically enables gpui runtime_shaders if full Xcode isn't installed)
.zed-kot/run.sh /path/to/project
```

> Full release packaging with precompiled `.metallib` shaders requires Xcode (`xcrun metal`). For local development with Command Line Tools only, `.zed-kot/run.sh` automatically builds with `--features runtime_shaders`.

## License

Licensed under the [GNU General Public License v3.0](LICENSE-GPL) (with individual crates under Apache-2.0 / MIT as inherited from upstream Zed). See upstream license files for full notices.
