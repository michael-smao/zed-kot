#!/bin/sh
# zed-kot: offline Ed25519 signing for releases built by .zed-kot/package.sh (SPEC-09 REQ-09.2).
#
#   .zed-kot/sign-release.sh             sign latest.json in ../zed-kot-darwin-arm64
#   .zed-kot/sign-release.sh --new-key   create a 0600 private key on this Mac and print its SPKI public key
#
# The private key lives ONLY on the publisher's Mac (default: ~/.zed-kot-release/signing-key.pem)
# and must NEVER be committed or uploaded to GitHub Secrets.
#
#   ZED_KOT_SIGNING_KEY   override private key path
#   ZED_KOT_OUT_DIR       override build output directory (default: ../zed-kot-darwin-arm64)
set -e
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${ZED_KOT_OUT_DIR:-$(dirname "$ROOT")/zed-kot-darwin-arm64}"
ZIP="$OUT/zed-kot-darwin-arm64.zip"
MANIFEST="$OUT/latest.json"
APP_META="$OUT/zed-kot.app/Contents/Resources/kot-manifest.json"
KEY="${ZED_KOT_SIGNING_KEY:-$HOME/.zed-kot-release/signing-key.pem}"

if [ "$1" = "--new-key" ]; then
	if [ -e "$KEY" ]; then
		echo "A signing key already exists at $KEY. Leaving it untouched."
	else
		mkdir -p "$(dirname "$KEY")"
		chmod 700 "$(dirname "$KEY")"
		node -e '
const fs = require("fs"), crypto = require("crypto");
const { privateKey } = crypto.generateKeyPairSync("ed25519");
fs.writeFileSync(process.argv[1], privateKey.export({ format: "pem", type: "pkcs8" }), { mode: 0o600, flag: "wx" });
' "$KEY"
		echo "Created release signing key at $KEY (mode 0600). Back it up offline securely."
	fi
	echo "SPKI public key for KOT_UPDATE_PUBLIC_KEYS in crates/kot_team/src/policy.rs:"
	node -e '
const fs = require("fs"), crypto = require("crypto");
console.log(crypto.createPublicKey(crypto.createPrivateKey(fs.readFileSync(process.argv[1]))).export({ format: "der", type: "spki" }).toString("base64"));
' "$KEY"
	exit 0
fi

if [ ! -f "$ZIP" ] || [ ! -f "$MANIFEST" ]; then
	echo "Nothing to sign: run .zed-kot/package.sh first."
	exit 1
fi
if [ ! -f "$KEY" ]; then
	echo "Release signing key not found at $KEY. Sign on the publisher Mac or set ZED_KOT_SIGNING_KEY."
	exit 1
fi

SHA="$(shasum -a 256 "$ZIP" | cut -d' ' -f1)"
node -e '
const fs = require("fs"), crypto = require("crypto");
const [manifestPath, appMetaPath, keyPath, sha256] = process.argv.slice(1);
const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
const asset = manifest.assets["darwin-arm64"];
if (!asset || asset.sha256 !== sha256) {
	console.error("Zip SHA-256 does not match latest.json. Run .zed-kot/package.sh again.");
	process.exit(1);
}
const key = crypto.createPrivateKey(fs.readFileSync(keyPath));
const publicHalf = crypto.createPublicKey(key).export({ format: "der", type: "spki" }).toString("base64");
if (fs.existsSync(appMetaPath) && !process.env.ZED_KOT_ALLOW_UNEMBEDDED_KEY) {
	const known = JSON.parse(fs.readFileSync(appMetaPath, "utf8")).updatePublicKeys || [];
	if (known.length > 0 && !known.includes(publicHalf)) {
		console.error("Signing key is not listed in KOT_UPDATE_PUBLIC_KEYS embedded in the built app.");
		process.exit(1);
	}
}
const statement = `zed-kot release\n${manifest.version}\ndarwin-arm64\n${sha256}\n`;
asset.signature = crypto.sign(null, Buffer.from(statement, "utf8"), key).toString("base64");
fs.writeFileSync(manifestPath, JSON.stringify(manifest, null, "\t") + "\n");
console.log(`Signed latest.json for zed-kot ${manifest.version}`);
' "$MANIFEST" "$APP_META" "$KEY" "$SHA"
