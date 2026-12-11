# Security Policy

## Privacy & Security Architecture

`zed-kot` is built for internal engineering teams handling proprietary source code:

- **Zero cloud / zero telemetry by default:** Zed cloud sign-in, collaboration, telemetry metrics/diagnostics, crash uploads, cold-start `zed.dev` extension auto-installs, and external ACP agent registry fetches are disabled in code and locked in managed settings.
- **In-memory secrets:** Credentials never touch macOS Keychain (`SecItem*`) or plaintext files on disk; they live in process memory only (`crates/kot_team/src/credentials.rs`).
- **Local-only AI completion:** Tab completion binds exclusively to loopback (`127.0.0.1:11535`), verifies managed Ollama downloads against a pinned SHA-256 digest, and strictly filters sensitive files (`.env*`, `.ssh/`, `.aws/`, private keys, `*.tfvars`, etc.) via `NEVER_SHARE`.
- **Per-user IPC sockets:** Anydeck bridge sockets under `~/.zed-kot/bridge/` are created with `0600` permissions inside a `0700` directory and expose only the allowlisted Protocol v1 actions.
- **Offline Ed25519-signed updates:** The release signing private key lives **only** on the publisher's Mac (`~/.zed-kot-release/signing-key.pem`, mode `0600`) and is never committed or stored in GitHub Secrets. Every installed `zed-kot` verifies:
  1. Ed25519 signature over `zed-kot release\n<version>\ndarwin-arm64\n<sha256>\n` against embedded `KOT_UPDATE_PUBLIC_KEYS` (`ring`),
  2. Streaming SHA-256 digest of `zed-kot-darwin-arm64.zip`,
  3. Exact `CFBundleIdentifier` (`com.zed-kot.app`), exact `CFBundleShortVersionString`, and `codesign --verify --deep --strict`,
  4. Reproducible path stripping via `.zed-kot/strip-build-paths.sh` so no build-machine `$HOME` paths ship in release artifacts.

## Reporting a Vulnerability

Please do **not** open a public issue for security vulnerabilities. Report vulnerabilities privately via [GitHub Security Advisories](https://github.com/michael-smao/zed-kot/security/advisories/new) or contact the repository maintainer directly.
