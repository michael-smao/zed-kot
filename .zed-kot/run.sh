#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

EXTRA_FEATURES=()
if ! xcrun -f metal >/dev/null 2>&1; then
  echo "[zed-kot] Full Xcode metal compiler not found; enabling gpui runtime_shaders for dev build"
  EXTRA_FEATURES+=(--features runtime_shaders)
fi

exec cargo run -p zed --bin zed-kot "${EXTRA_FEATURES[@]}" -- "$@"
