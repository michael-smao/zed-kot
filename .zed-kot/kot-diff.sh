#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

echo "=== Files changed vs upstream-snapshots ==="
git diff --stat upstream-snapshots..HEAD

echo ""
echo "=== Upstream touchpoints marked with 'kot:' (excluding crates/kot_*, docs/specs, .zed-kot, README.md) ==="
git grep -n "kot:" -- . ':!crates/kot_*' ':!docs/specs/*' ':!.zed-kot/*' ':!README.md' || true
