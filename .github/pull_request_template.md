## Summary

- Explain what changed and which spec (`SPEC-01`–`SPEC-10`) it affects.

## Fork Hygiene Checklist

- [ ] New domain logic lives in `crates/kot_*`
- [ ] Upstream crate edits are minimal and marked with `// kot:` (checked via `.zed-kot/kot-diff.sh`)
- [ ] Zero cold-start external network calls, zero telemetry, zero Keychain usage
- [ ] `cargo test -p kot_team -p kot_intellij -p kot_change_review -p kot_completion -p kot_anydeck -p kot_worktrees -p kot_python -p kot_update -p settings --lib` passes
- [ ] Packaged-app `.zed-kot/release-check/run.py` passes (for release-impacting changes)
