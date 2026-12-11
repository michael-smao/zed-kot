#!/bin/sh
# zed-kot: install or update zed-kot on Apple Silicon macOS (SPEC-09).
#
#   curl -fsSL https://raw.githubusercontent.com/michael-smao/zed-kot/main/.zed-kot/install.sh | sh
#
#   ZED_KOT_INSTALL_DIR   override target Applications directory
#   ZED_KOT_MANIFEST_URL  override latest.json URL (for local staging/testing)
set -e
MANIFEST_URL="${ZED_KOT_MANIFEST_URL:-https://github.com/michael-smao/zed-kot/releases/latest/download/latest.json}"

if [ "$(uname -s)" != "Darwin" ] || [ "$(uname -m)" != "arm64" ]; then
	echo "zed-kot is built for Apple Silicon Macs (arm64) only."
	exit 1
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Checking latest zed-kot release..."
curl -fsSL "$MANIFEST_URL" -o "$TMP/latest.json"
VERSION="$(plutil -extract version raw -o - "$TMP/latest.json")"
URL="$(plutil -extract assets.darwin-arm64.url raw -o - "$TMP/latest.json")"
SHA="$(plutil -extract assets.darwin-arm64.sha256 raw -o - "$TMP/latest.json")"
case "$URL" in
	https://* | http://127.0.0.1:* | http://localhost:*) ;;
	*) echo "Refusing non-HTTPS download URL: $URL"; exit 1 ;;
esac

echo "Downloading zed-kot $VERSION..."
curl -fL --progress-bar "$URL" -o "$TMP/zed-kot.zip"
if [ "$(shasum -a 256 "$TMP/zed-kot.zip" | cut -d' ' -f1)" != "$SHA" ]; then
	echo "SHA-256 mismatch against latest.json. Aborting install."
	exit 1
fi

ditto -x -k "$TMP/zed-kot.zip" "$TMP/unpacked"
NEW="$(find "$TMP/unpacked" -maxdepth 1 -name '*.app' | head -1)"
if [ -z "$NEW" ] || ! codesign --verify --deep --strict "$NEW"; then
	echo "Downloaded archive does not contain a valid signed .app bundle. Aborting install."
	exit 1
fi

if [ -n "$ZED_KOT_INSTALL_DIR" ]; then
	DIR="$ZED_KOT_INSTALL_DIR"
elif [ -d "$HOME/Applications/$(basename "$NEW")" ] || [ ! -w /Applications ]; then
	DIR="$HOME/Applications"
else
	DIR="/Applications"
fi
APP="$DIR/$(basename "$NEW")"

case "$(ps -axww -o command=)" in
	*"$APP/Contents/MacOS/"*) echo "zed-kot is running. Quit it first and re-run install.sh."; exit 1 ;;
esac

mkdir -p "$DIR"
rm -rf "$APP.old"
if [ -e "$APP" ]; then
	mv "$APP" "$APP.old"
fi
if ! mv "$NEW" "$APP"; then
	if [ -e "$APP.old" ]; then
		mv "$APP.old" "$APP"
	fi
	echo "Could not write to $DIR. Nothing was changed."
	exit 1
fi
rm -rf "$APP.old"
touch "$APP" || true

echo "zed-kot $VERSION installed in $DIR."
if [ -z "${ZED_KOT_NO_OPEN:-}" ]; then
	open "$APP"
fi
