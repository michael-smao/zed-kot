//! Secret-file exclusion rules carried over from vs-kot (SPEC-04 REQ-04.4).
//!
//! Files matching `NEVER_SHARE` are never sent to any completion model,
//! whether running locally on loopback or on a custom endpoint.

use std::sync::LazyLock;

use regex::Regex;

static NEVER_SHARE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)",
        // Secret-bearing folders anywhere in the path
        r"(^|/)(secrets?|\.ssh|\.aws|\.gnupg|\.kube)/",
        r"|",
        // Environment files: .env, .env.local, .env-production, prod.env, .envrc, .dev.vars*
        r"(^|/)(\.env([.-][^/]*)?|\.envrc|[^/]*\.env|\.dev\.vars([.-][^/]*)?)$",
        r"|",
        // Private keys and key stores
        r"(^|/)([^/]*\.(pem|key|p12|pfx|keystore|jks)|id_(rsa|dsa|ecdsa|ed25519))$",
        r"|",
        // Tool credential files and Terraform vars
        r"(^|/)(\.npmrc|\.netrc|\.pypirc|\.pgpass|\.git-credentials|credentials(\.[^/]*)?|secrets?(\.[^/]*)?|[^/]*\.tfvars)$"
    ))
    .expect("NEVER_SHARE regex must be valid")
});

/// Returns `true` if `path` matches a secret-bearing file or directory that
/// must never be shared with a model.
pub fn is_never_shared_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    NEVER_SHARE.is_match(&normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_sensitive_files_and_directories() {
        let blocked = [
            ".env",
            "/repo/.env.local",
            "/repo/.env-production",
            "prod.env",
            ".envrc",
            ".dev.vars",
            ".dev.vars.local",
            "/repo/secrets/api.json",
            "/Users/alice/.ssh/config",
            "/Users/alice/.aws/credentials",
            "/repo/certs/server.pem",
            "/repo/tls/private.key",
            "/Users/alice/id_ed25519",
            "/repo/.npmrc",
            "/repo/.netrc",
            "/repo/.git-credentials",
            "/repo/credentials.json",
            "/repo/secrets.yml",
            "/repo/infra/prod.tfvars",
        ];

        for path in blocked {
            assert!(
                is_never_shared_path(path),
                "expected secret path to be blocked: {path}"
            );
        }
    }

    #[test]
    fn allows_normal_source_files() {
        let allowed = [
            "/repo/src/main.rs",
            "/repo/src/env_config.ts",
            "/repo/src/key_handler.py",
            "/repo/components/SecretBanner.tsx",
            "/repo/pyproject.toml",
            "/repo/package.json",
        ];

        for path in allowed {
            assert!(
                !is_never_shared_path(path),
                "expected normal source path to be allowed: {path}"
            );
        }
    }
}
