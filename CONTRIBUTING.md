# Contributing to zed-kot

Thanks for your interest in `zed-kot`! This repository is an opinionated team fork of [Zed](https://github.com/zed-industries/zed) (`v1.32.0`) maintained for macOS Apple Silicon.

## Fork Discipline

To keep quarterly rebases onto upstream Zed releases painless:

1. **Keep custom code in `crates/kot_*`:** New features belong in `crates/kot_team`, `crates/kot_intellij`, `crates/kot_change_review`, `crates/kot_completion`, `crates/kot_anydeck`, `crates/kot_worktrees`, `crates/kot_python`, or `crates/kot_update`.
2. **Mark every upstream edit with `// kot:` (or `# kot:`):** Every touchpoint inside upstream Zed crates must carry a `kot:` comment explaining the spec requirement. Run `.zed-kot/kot-diff.sh` to verify all divergences are minimal and clearly annotated.
3. **Preserve privacy guarantees:** Never introduce cold-start external network calls, telemetry, `zed.dev` cloud calls, or macOS Keychain usage.
4. **Never commit secrets or signing keys:** Release private keys stay offline on the publisher's Mac (`~/.zed-kot-release/signing-key.pem`).

## Verification Before Opening a PR

```bash
# 1. Run all custom crate & settings tests
cargo test -p kot_team -p kot_intellij -p kot_change_review -p kot_completion \
  -p kot_anydeck -p kot_worktrees -p kot_python -p kot_update -p settings --lib

# 2. Build locally and audit upstream diff
cargo build -p zed --bin zed-kot --features runtime_shaders
.zed-kot/kot-diff.sh

# 3. For release-impacting changes, package and run SPEC-10 release-check
.zed-kot/package.sh --debug
.zed-kot/release-check/run.py
```

See [docs/specs/SPEC.md](docs/specs/SPEC.md) for the full module specification.
