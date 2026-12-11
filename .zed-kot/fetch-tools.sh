#!/bin/sh
# zed-kot: fetch pinned darwin-arm64 toolchain binaries (Ruff, BasedPyright,
# Prettier, vtsls) into .zed-kot/tools/bin for zero-setup bundling inside
# zed-kot.app/Contents/Resources/tools/ (SPEC-08 REQ-08.2).
set -e
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TOOLS_DIR="$ROOT/.zed-kot/tools"
BIN_DIR="$TOOLS_DIR/bin"

RUFF_VERSION="0.11.4"
PRETTIER_VERSION="3.5.3"
VTSLS_VERSION="0.2.9"
BASEDPYRIGHT_VERSION="1.28.5"

mkdir -p "$BIN_DIR" "$TOOLS_DIR/node"

echo "1/3 Fetching pinned Ruff $RUFF_VERSION (aarch64-apple-darwin)..."
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
curl -fsSL "https://github.com/astral-sh/ruff/releases/download/${RUFF_VERSION}/ruff-aarch64-apple-darwin.tar.gz" -o "$TMP/ruff.tar.gz"
tar -xzf "$TMP/ruff.tar.gz" -C "$TMP"
cp "$TMP/ruff-aarch64-apple-darwin/ruff" "$BIN_DIR/ruff"
chmod +x "$BIN_DIR/ruff"

echo "2/3 Installing pinned Prettier ($PRETTIER_VERSION), vtsls ($VTSLS_VERSION), and basedpyright ($BASEDPYRIGHT_VERSION)..."
npm --prefix "$TOOLS_DIR/node" install --no-audit --no-fund --save-exact \
	"prettier@${PRETTIER_VERSION}" \
	"@vtsls/language-server@${VTSLS_VERSION}" \
	"basedpyright@${BASEDPYRIGHT_VERSION}"

for tool in prettier vtsls basedpyright-langserver; do
	cat > "$BIN_DIR/$tool" <<EOF
#!/bin/sh
DIR="\$(cd "\$(dirname "\$0")/.." && pwd)"
exec "\$DIR/node/node_modules/.bin/$tool" "\$@"
EOF
	chmod +x "$BIN_DIR/$tool"
done

echo "3/3 Verifying bundled tool versions:"
"$BIN_DIR/ruff" --version
"$BIN_DIR/prettier" --version
echo "Bundled tools staged in $BIN_DIR"
