#!/bin/sh
# zed-kot: publish a signed release built by .zed-kot/package.sh to GitHub Releases (SPEC-09).
# Usage: .zed-kot/release.sh <release-notes-file>
set -e
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${ZED_KOT_OUT_DIR:-$(dirname "$ROOT")/zed-kot-darwin-arm64}"
ZIP="$OUT/zed-kot-darwin-arm64.zip"
MANIFEST="$OUT/latest.json"
APP_META="$OUT/zed-kot.app/Contents/Resources/kot-manifest.json"
NOTES="$1"

if [ ! -f "$NOTES" ]; then
	echo "usage: .zed-kot/release.sh <release-notes-file>"
	exit 2
fi
if [ ! -f "$ZIP" ] || [ ! -f "$MANIFEST" ] || [ ! -f "$APP_META" ]; then
	echo "Nothing to release: run .zed-kot/package.sh first."
	exit 1
fi

VERSION="$(plutil -extract version raw -o - "$MANIFEST")"
COMMIT="$(plutil -extract commit raw -o - "$MANIFEST")"
URL="$(plutil -extract assets.darwin-arm64.url raw -o - "$MANIFEST")"
WANTED="$(plutil -extract assets.darwin-arm64.sha256 raw -o - "$MANIFEST")"
REPO="$(printf '%s' "$URL" | sed -E 's#^https://github.com/([^/]+/[^/]+)/releases/.*$#\1#')"

if [ "$(shasum -a 256 "$ZIP" | cut -d' ' -f1)" != "$WANTED" ]; then
	echo "Zip SHA-256 mismatch against latest.json. Run .zed-kot/package.sh again."
	exit 1
fi

node -e '
const fs = require("fs"), crypto = require("crypto");
const [manifestPath, appMetaPath] = process.argv.slice(1);
const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
const keys = JSON.parse(fs.readFileSync(appMetaPath, "utf8")).updatePublicKeys || [];
const asset = manifest.assets["darwin-arm64"];
const statement = `zed-kot release\n${manifest.version}\ndarwin-arm64\n${asset.sha256}\n`;
const signed = typeof asset.signature === "string" && keys.some(key => {
	try {
		return crypto.verify(
			null,
			Buffer.from(statement, "utf8"),
			crypto.createPublicKey({ key: Buffer.from(key, "base64"), format: "der", type: "spki" }),
			Buffer.from(asset.signature, "base64")
		);
	} catch {
		return false;
	}
});
if (!signed) {
	console.error("latest.json is not validly signed with an embedded KOT_UPDATE_PUBLIC_KEYS key.");
	process.exit(1);
}
' "$MANIFEST" "$APP_META"

git -C "$ROOT" fetch --quiet origin main
if ! git -C "$ROOT" merge-base --is-ancestor "$COMMIT" origin/main; then
	echo "Commit $COMMIT is not on origin/main. Push first or rebuild from main."
	exit 1
fi

gh release create "v$VERSION" --repo "$REPO" --target "$COMMIT" --title "zed-kot $VERSION" --notes-file "$NOTES" "$ZIP" "$MANIFEST"
echo "Released zed-kot $VERSION."
