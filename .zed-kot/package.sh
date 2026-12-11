#!/bin/sh
# zed-kot: build self-contained Apple Silicon zed-kot.app + release archive + latest.json (SPEC-09).
#
# Usage:
#   .zed-kot/package.sh            optimized release build (strips build paths)
#   .zed-kot/package.sh --debug    fast local debug bundle (for release-check / local testing)
#
# Output: ../zed-kot-darwin-arm64/{zed-kot.app, zed-kot-darwin-arm64.zip, latest.json}
set -e
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${ZED_KOT_OUT_DIR:-$(dirname "$ROOT")/zed-kot-darwin-arm64}"
APP="$OUT/zed-kot.app"
ZIP="$OUT/zed-kot-darwin-arm64.zip"
PROFILE="release"
SKIP_BUILD=0

for arg in "$@"; do
	case "$arg" in
		--debug) PROFILE="debug" ;;
		--skip-build) SKIP_BUILD=1 ;;
		*) echo "Unknown argument: $arg"; exit 2 ;;
	esac
done

cd "$ROOT"

case "$(ps -axww -o command=)" in
	*"$OUT/"*) echo "An app is running from $OUT. Quit it first."; exit 1 ;;
esac

# Extract version and embedded public keys from crates/kot_team/src/policy.rs
VERSION="$(sed -n 's/^pub const KOT_VERSION: &str = "\([^"]*\)";/\1/p' "$ROOT/crates/kot_team/src/policy.rs" | head -1)"
UPDATE_URL="$(sed -n '/^pub const KOT_UPDATE_MANIFEST_URL/,/;/{ s/.*"\(https:[^"]*\)".*/\1/p; }' "$ROOT/crates/kot_team/src/policy.rs" | head -1)"
COMMIT="$(git -C "$ROOT" rev-parse HEAD)"
BUILD_DATE="$(date -u +"%Y-%m-%dT%H:%M:%SZ")"

if [ -z "$VERSION" ]; then
	echo "Failed to read KOT_VERSION from crates/kot_team/src/policy.rs"
	exit 1
fi

# 1. Build binary (auto-enabling runtime_shaders when full Xcode Metal compiler is absent)
FEATURES=""
if ! xcrun -f metal >/dev/null 2>&1; then
	FEATURES="--features runtime_shaders"
fi

HOME_REAL="$(cd "$HOME" && pwd -P)"
if [ "$SKIP_BUILD" -eq 0 ]; then
	if [ "$PROFILE" = "release" ]; then
		echo "Building zed-kot (release, remapped paths)..."
		RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME_REAL=/src --remap-path-prefix=$ROOT=/src/zed-kot" \
			cargo build -p zed --bin zed-kot --release $FEATURES
	else
		echo "Building zed-kot (debug)..."
		cargo build -p zed --bin zed-kot $FEATURES
	fi
fi

BIN="$ROOT/target/$PROFILE/zed-kot"
if [ ! -x "$BIN" ]; then
	echo "Missing built binary at $BIN"
	exit 1
fi

# 2. Assemble fresh .app bundle
rm -rf "$OUT"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/zed-kot"
chmod 755 "$APP/Contents/MacOS/zed-kot"

# 3. Generate macOS .icns icon from .zed-kot/icon/icon-1024.png
if [ -f "$ROOT/.zed-kot/icon/icon-1024.png" ] && command -v iconutil >/dev/null 2>&1; then
	ICONSET="$OUT/zed-kot.iconset"
	mkdir -p "$ICONSET"
	for sz in 16 32 128 256 512; do
		sips -z "$sz" "$sz" "$ROOT/.zed-kot/icon/icon-1024.png" --out "$ICONSET/icon_${sz}x${sz}.png" >/dev/null
		dbl=$((sz * 2))
		sips -z "$dbl" "$dbl" "$ROOT/.zed-kot/icon/icon-1024.png" --out "$ICONSET/icon_${sz}x${sz}@2x.png" >/dev/null
	done
	iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/zed-kot.icns"
	rm -rf "$ICONSET"
fi

# 4. Pack bundled Anydeck extension (.anydeck-actionsource)
if [ -d "$ROOT/.zed-kot/anydeck" ]; then
	(cd "$ROOT/.zed-kot/anydeck" && zip -q -r -X "$APP/Contents/Resources/zed-kot.anydeck-actionsource" manifest.json icon.png source translations -x '*__pycache__*')
fi

# 5. Copy bundled toolchain (Ruff, BasedPyright, Prettier, vtsls) if staged via .zed-kot/fetch-tools.sh
if [ -d "$ROOT/.zed-kot/tools/bin" ]; then
	cp -R "$ROOT/.zed-kot/tools" "$APP/Contents/Resources/tools"
fi

# 6. Write Info.plist
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>zed-kot</string>
	<key>CFBundleExecutable</key>
	<string>zed-kot</string>
	<key>CFBundleIconFile</key>
	<string>zed-kot</string>
	<key>CFBundleIdentifier</key>
	<string>com.zed-kot.app</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>zed-kot</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>${VERSION}</string>
	<key>CFBundleVersion</key>
	<string>${VERSION}</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.developer-tools</string>
	<key>LSMinimumSystemVersion</key>
	<string>12.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSSupportsAutomaticGraphicsSwitching</key>
	<true/>
	<key>CFBundleURLTypes</key>
	<array>
		<dict>
			<key>CFBundleURLName</key>
			<string>zed-kot URL</string>
			<key>CFBundleURLSchemes</key>
			<array>
				<string>zed-kot</string>
			</array>
		</dict>
	</array>
</dict>
</plist>
EOF

# 7. Write kot-manifest.json inside app Resources for sign-release.sh & release.sh
python3 - "$ROOT/crates/kot_team/src/policy.rs" "$APP/Contents/Resources/kot-manifest.json" "$VERSION" "$COMMIT" "$BUILD_DATE" "$UPDATE_URL" <<'PY'
import json, re, sys
policy_path, out_path, version, commit, build_date, update_url = sys.argv[1:]
text = open(policy_path, encoding="utf-8").read()
m = re.search(r"pub const KOT_UPDATE_PUBLIC_KEYS:\s*&\[&str\]\s*=\s*&\[(.*?)\];", text, re.S)
keys = re.findall(r'"([^"]+)"', m.group(1)) if m else []
meta = {
    "version": version,
    "commit": commit,
    "date": build_date,
    "updateUrl": update_url,
    "updatePublicKeys": keys,
}
with open(out_path, "w", encoding="utf-8") as f:
    json.dump(meta, f, indent=2)
    f.write("\n")
PY

# 8. Strip debug symbols & audit for leaked $HOME paths
if [ "$PROFILE" = "release" ]; then
	"$ROOT/.zed-kot/strip-build-paths.sh" "$APP"
else
	strip -S "$APP/Contents/MacOS/zed-kot" || true
fi

# 9. Ad-hoc sign & strictly verify
codesign --force --deep --sign - "$APP"
codesign --verify --deep --strict "$APP"

# 10. Create release zip & latest.json
ditto -c -k --sequesterRsrc --keepParent "$APP" "$ZIP"
SHA="$(shasum -a 256 "$ZIP" | cut -d' ' -f1)"
RELEASES_BASE="$(printf '%s' "$UPDATE_URL" | sed 's#/latest/download/latest\.json$##')"
cat > "$OUT/latest.json" <<EOF
{
	"version": "${VERSION}",
	"commit": "${COMMIT}",
	"date": "${BUILD_DATE}",
	"assets": {
		"darwin-arm64": {
			"url": "${RELEASES_BASE}/download/v${VERSION}/zed-kot-darwin-arm64.zip",
			"sha256": "${SHA}"
		}
	}
}
EOF

# 11. Sign if offline publisher key exists on this Mac
if [ -f "${ZED_KOT_SIGNING_KEY:-$HOME/.zed-kot-release/signing-key.pem}" ]; then
	ZED_KOT_OUT_DIR="$OUT" "$ROOT/.zed-kot/sign-release.sh"
else
	echo "Note: unsigned (no key at ${ZED_KOT_SIGNING_KEY:-$HOME/.zed-kot-release/signing-key.pem}). Run .zed-kot/sign-release.sh on the publisher Mac before publishing."
fi

du -sh "$APP" "$ZIP"
echo "Packaged zed-kot $VERSION ($PROFILE) in $OUT"
