//! Managed local Ollama runtime lifecycle, SHA-256 verification, model
//! selection (1.5B default / 7B on 16 GB+ Macs), and loopback server control
//! (SPEC-04 REQ-04.1, REQ-04.2).

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use anyhow::{Context as _, Result};
use kot_team::{
    DEFAULT_COMPLETION_MODEL, DEFAULT_OLLAMA_PORT, LARGER_COMPLETION_MODEL,
    resolve_completion_storage_dir,
};
use sha2::{Digest, Sha256};

pub const OLLAMA_VERSION: &str = "0.40.16";
pub const OLLAMA_DOWNLOAD_URL: &str =
    "https://github.com/ollama/ollama/releases/download/v0.40.16/ollama-darwin.tgz";
pub const OLLAMA_SHA256: &str =
    "a743717494315da7cd352982b805f6b992d4b4452ca117fd5fbf86c4ee46fca0";
pub const DEFAULT_MODEL: &str = DEFAULT_COMPLETION_MODEL;
pub const LARGER_MODEL: &str = LARGER_COMPLETION_MODEL;
pub const CONTEXT_TOKENS: u32 = 8192;
pub const KEEP_ALIVE: &str = "30m";
pub const SMALL_MEMORY_BYTES: u64 = 16 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionState {
    Unsupported,
    NeedsSetup,
    SettingUp,
    Starting,
    Ready,
    Stopped,
    Failed,
    Unreachable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionHealth {
    Good,
    Problem,
    Neutral,
}

impl CompletionState {
    pub fn health(self, enabled: bool) -> CompletionHealth {
        if !enabled {
            return CompletionHealth::Neutral;
        }
        match self {
            Self::Ready => CompletionHealth::Good,
            Self::Failed | Self::Unreachable | Self::Unsupported => CompletionHealth::Problem,
            Self::NeedsSetup | Self::SettingUp | Self::Starting | Self::Stopped => {
                CompletionHealth::Neutral
            }
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Unsupported => "Unsupported",
            Self::NeedsSetup => "Needs Setup",
            Self::SettingUp => "Setting Up",
            Self::Starting => "Starting",
            Self::Ready => "Ready",
            Self::Stopped => "Stopped",
            Self::Failed => "Failed",
            Self::Unreachable => "Unreachable",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompletionStatus {
    pub enabled: bool,
    pub managed: bool,
    pub state: CompletionState,
    pub message: Option<String>,
    pub endpoint: String,
    pub model: String,
    pub can_offer_larger_model: bool,
}

#[derive(Debug, Clone)]
pub struct ManagedOllamaConfig {
    pub storage_dir: PathBuf,
    pub port: u16,
    pub model: String,
    pub custom_endpoint: Option<String>,
}

impl ManagedOllamaConfig {
    pub fn from_home(home: &Path) -> Self {
        Self {
            storage_dir: resolve_completion_storage_dir(home),
            port: DEFAULT_OLLAMA_PORT,
            model: DEFAULT_MODEL.to_string(),
            custom_endpoint: None,
        }
    }

    pub fn endpoint_url(&self) -> String {
        self.custom_endpoint
            .clone()
            .unwrap_or_else(|| format!("http://127.0.0.1:{}", self.port))
    }

    pub fn is_managed(&self) -> bool {
        self.custom_endpoint.is_none()
    }

    pub fn binary_path(&self) -> PathBuf {
        self.storage_dir.join("runtime/ollama")
    }

    pub fn models_dir(&self) -> PathBuf {
        self.storage_dir.join("models")
    }

    pub fn usage_file_path(&self) -> PathBuf {
        self.storage_dir.join("usage.json")
    }

    pub fn is_installed(&self) -> bool {
        self.binary_path().is_file()
    }
}

/// Detects total physical RAM on macOS (`sysctl -n hw.memsize`) to determine
/// whether the 7B model (`>= 16 GB`) should be offered.
pub fn system_memory_bytes() -> u64 {
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = Command::new("sysctl").args(["-n", "hw.memsize"]).output()
            && output.status.success()
            && let Ok(val) = String::from_utf8_lossy(&output.stdout).trim().parse::<u64>()
        {
            return val;
        }
    }
    0
}

pub fn can_offer_larger_model() -> bool {
    system_memory_bytes() >= SMALL_MEMORY_BYTES
}

/// Verifies a downloaded archive matches the pinned SHA-256 hex digest.
pub fn verify_sha256_bytes(bytes: &[u8], expected_hex: &str) -> Result<()> {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual = format!("{:x}", hasher.finalize());
    if !actual.eq_ignore_ascii_case(expected_hex) {
        anyhow::bail!(
            "SHA-256 mismatch for Ollama archive: expected {expected_hex}, got {actual}"
        );
    }
    Ok(())
}

/// Spawns the managed loopback-only Ollama server process (`127.0.0.1:11535`).
pub fn spawn_managed_ollama(config: &ManagedOllamaConfig) -> Result<Child> {
    let binary = config.binary_path();
    if !binary.is_file() {
        anyhow::bail!(
            "managed Ollama binary not found at {}; run Tab Completion Set Up first",
            binary.display()
        );
    }
    std::fs::create_dir_all(config.models_dir())?;
    let host = format!("127.0.0.1:{}", config.port);
    let log_path = config.storage_dir.join("ollama.log");
    // Cap log file at 8 MB (matching vs-kot)
    if std::fs::metadata(&log_path).is_ok_and(|m| m.len() > 8 * 1024 * 1024) {
        let _ = std::fs::write(&log_path, b"");
    }
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .context("opening ollama.log")?;
    let log_err = log_file.try_clone()?;

    Command::new(&binary)
        .arg("serve")
        .env("OLLAMA_HOST", &host)
        .env("OLLAMA_MODELS", config.models_dir())
        .env("OLLAMA_KEEP_ALIVE", KEEP_ALIVE)
        .env("OLLAMA_NUM_PARALLEL", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(log_err))
        .spawn()
        .with_context(|| format!("starting managed Ollama on {host}"))
}

/// Downloads and verifies the pinned Ollama macOS archive into `storage_dir/runtime`.
pub fn install_managed_ollama_blocking(config: &ManagedOllamaConfig) -> Result<()> {
    let runtime_dir = config.storage_dir.join("runtime");
    std::fs::create_dir_all(&runtime_dir)?;
    std::fs::create_dir_all(config.models_dir())?;

    let archive_path = config.storage_dir.join("ollama-darwin.tgz");
    let status = Command::new("curl")
        .args([
            "-fsSL",
            "--output",
            &archive_path.to_string_lossy(),
            OLLAMA_DOWNLOAD_URL,
        ])
        .status()
        .context("running curl to download Ollama runtime")?;
    if !status.success() {
        let _ = std::fs::remove_file(&archive_path);
        anyhow::bail!("failed to download Ollama v{OLLAMA_VERSION}");
    }

    let bytes = std::fs::read(&archive_path)?;
    if let Err(err) = verify_sha256_bytes(&bytes, OLLAMA_SHA256) {
        let _ = std::fs::remove_file(&archive_path);
        return Err(err);
    }

    let extract = Command::new("tar")
        .args([
            "-xzf",
            &archive_path.to_string_lossy(),
            "-C",
            &runtime_dir.to_string_lossy(),
        ])
        .status()
        .context("extracting Ollama archive")?;
    let _ = std::fs::remove_file(&archive_path);
    if !extract.success() {
        anyhow::bail!("failed to extract Ollama archive");
    }
    Ok(())
}

/// Pulls `model` into the managed loopback Ollama instance.
pub fn pull_model_blocking(config: &ManagedOllamaConfig, model: &str) -> Result<()> {
    let binary = config.binary_path();
    let host = format!("127.0.0.1:{}", config.port);
    let status = Command::new(&binary)
        .args(["pull", model])
        .env("OLLAMA_HOST", &host)
        .env("OLLAMA_MODELS", config.models_dir())
        .status()
        .with_context(|| format!("pulling {model}"))?;
    if !status.success() {
        anyhow::bail!("ollama pull {model} failed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_sha256_digests_strictly() {
        let hello_sha256 = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        assert!(verify_sha256_bytes(b"hello", hello_sha256).is_ok());
        assert!(verify_sha256_bytes(b"tampered", hello_sha256).is_err());
    }

    #[test]
    fn health_maps_ready_failed_and_disabled_states() {
        assert_eq!(CompletionState::Ready.health(true), CompletionHealth::Good);
        assert_eq!(
            CompletionState::Ready.health(false),
            CompletionHealth::Neutral
        );
        assert_eq!(
            CompletionState::Unreachable.health(true),
            CompletionHealth::Problem
        );
        assert_eq!(
            CompletionState::NeedsSetup.health(true),
            CompletionHealth::Neutral
        );
    }
}
