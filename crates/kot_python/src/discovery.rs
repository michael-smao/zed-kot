//! Virtual environment discovery, `pyvenv.cfg` parsing, per-folder local
//! persistence (never writing into the repo), and post-RC zsh activation shims
//! that beat `pyenv init` (SPEC-07 REQ-07.1, REQ-07.2).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub const NO_PYTHON_ENVIRONMENT: &str = "none";

const SKIPPED_FOLDERS: &[&str] = &[
    "node_modules",
    "__pycache__",
    "site-packages",
    ".git",
    ".hg",
    ".svn",
    ".tox",
    ".nox",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
];

const PREFERRED_NAMES: &[&str] = &[".venv", "venv"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivationScripts {
    pub posix: bool,
    pub fish: bool,
    pub powershell: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonEnvironment {
    pub path: PathBuf,
    pub relative_path: String,
    pub version: Option<String>,
    pub activation: ActivationScripts,
}

impl PythonEnvironment {
    pub fn python_executable(&self) -> PathBuf {
        self.path.join("bin/python")
    }
}

/// Parses `version` or `version_info` from a `pyvenv.cfg` file (`python -m venv`
/// writes `version`, `uv venv` writes `version_info`).
pub fn parse_pyvenv_version(pyvenv_cfg: &str) -> Option<String> {
    let mut values: HashMap<String, String> = HashMap::new();
    for line in pyvenv_cfg.lines() {
        if let Some((key, val)) = line.split_once('=') {
            let k = key.trim().to_ascii_lowercase();
            let v = val.trim().to_string();
            if !k.is_empty() && !v.is_empty() {
                values.insert(k, v);
            }
        }
    }
    values
        .get("version")
        .or_else(|| values.get("version_info"))
        .cloned()
}

fn inspect_venv_dir(venv_dir: &Path, relative_path: String) -> Option<PythonEnvironment> {
    let cfg_path = venv_dir.join("pyvenv.cfg");
    let cfg = std::fs::read_to_string(&cfg_path).ok()?;
    let version = parse_pyvenv_version(&cfg);
    let bin = venv_dir.join("bin");
    let posix = bin.join("activate").is_file();
    let fish = bin.join("activate.fish").is_file();
    let powershell = if bin.join("Activate.ps1").is_file() {
        Some("Activate.ps1".to_string())
    } else if bin.join("activate.ps1").is_file() {
        Some("activate.ps1".to_string())
    } else {
        None
    };

    Some(PythonEnvironment {
        path: venv_dir.to_path_buf(),
        relative_path,
        version,
        activation: ActivationScripts {
            posix,
            fish,
            powershell,
        },
    })
}

fn rank_name(name: &str) -> (usize, &str) {
    let rank = PREFERRED_NAMES
        .iter()
        .position(|p| *p == name)
        .unwrap_or(PREFERRED_NAMES.len());
    (rank, name)
}

/// Discovers Python virtual environments in `workspace_root`:
/// 1. Any direct child directory containing `pyvenv.cfg` (preferring `.venv`, `venv`)
/// 2. `<child>/.venv` and `<child>/venv` inside non-hidden direct child directories
pub fn discover_python_environments(workspace_root: &Path) -> Vec<PythonEnvironment> {
    let skipped: HashSet<&str> = SKIPPED_FOLDERS.iter().copied().collect();
    let Ok(read_dir) = std::fs::read_dir(workspace_root) else {
        return Vec::new();
    };

    let mut dirs: Vec<String> = read_dir
        .flatten()
        .filter_map(|entry| {
            let file_type = entry.file_type().ok()?;
            if !file_type.is_dir() {
                return None;
            }
            let name = entry.file_name().to_str()?.to_string();
            if skipped.contains(name.as_str()) {
                return None;
            }
            Some(name)
        })
        .collect();

    dirs.sort_by(|a, b| rank_name(a).cmp(&rank_name(b)));

    let mut found = Vec::new();
    let mut top_level_venvs = HashSet::new();

    for name in &dirs {
        let candidate = workspace_root.join(name);
        if let Some(env) = inspect_venv_dir(&candidate, name.clone()) {
            top_level_venvs.insert(name.clone());
            found.push(env);
        }
    }

    for name in &dirs {
        if name.starts_with('.') || top_level_venvs.contains(name) {
            continue;
        }
        for nested in PREFERRED_NAMES {
            let candidate = workspace_root.join(name).join(nested);
            if let Some(env) = inspect_venv_dir(&candidate, format!("{name}/{nested}")) {
                found.push(env);
            }
        }
    }

    found
}

fn posix_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Builds a temporary `ZDOTDIR` wrapper that sources the user's real `~/.zshrc`
/// FIRST (including `pyenv init`) and THEN activates `venv_dir/bin/activate`,
/// so `.venv/bin/python` always wins over `pyenv`, `deactivate` works, and a
/// deleted venv fails silently.
pub fn build_post_rc_zsh_zdotdir(
    venv_dir: &Path,
    wrapper_dir: &Path,
) -> Result<HashMap<String, String>> {
    std::fs::create_dir_all(wrapper_dir)?;
    let activate_path = venv_dir.join("bin/activate");
    let quoted_activate = posix_single_quote(&activate_path.to_string_lossy());
    let orig_zdotdir = std::env::var("ZDOTDIR").unwrap_or_else(|_| {
        util::paths::home_dir().to_string_lossy().into_owned()
    });
    let quoted_orig = posix_single_quote(&orig_zdotdir);

    let zshrc = format!(
        r#"# Generated by zed-kot for post-RC Python virtualenv activation (SPEC-07)
ZDOTDIR={orig}
if [ -f "$ZDOTDIR/.zshrc" ]; then
  source "$ZDOTDIR/.zshrc"
fi
if [ -f {activate} ]; then
  source {activate}
fi
"#,
        orig = quoted_orig,
        activate = quoted_activate
    );
    std::fs::write(wrapper_dir.join(".zshrc"), zshrc)?;

    // Pass through .zshenv / .zprofile if present.
    for rc in [".zshenv", ".zprofile"] {
        let shim = format!(
            "if [ -f {orig}/{rc} ]; then source {orig}/{rc}; fi\n",
            orig = quoted_orig,
            rc = rc
        );
        std::fs::write(wrapper_dir.join(rc), shim)?;
    }

    let mut env_vars = HashMap::new();
    env_vars.insert(
        "ZDOTDIR".to_string(),
        wrapper_dir.to_string_lossy().into_owned(),
    );
    env_vars.insert(
        "KOT_PYTHON_VENV".to_string(),
        venv_dir.to_string_lossy().into_owned(),
    );
    Ok(env_vars)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PythonEnvSelection {
    Selected(String),
    None,
}

/// Persists per-workspace Python environment selections locally under
/// `~/.zed-kot/python-envs.json` (never writing into project repositories).
#[derive(Debug, Default)]
pub struct PythonSelectionStore {
    path: PathBuf,
    selections: HashMap<String, PythonEnvSelection>,
}

impl PythonSelectionStore {
    pub fn load(path: PathBuf) -> Self {
        let selections = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        Self { path, selections }
    }

    pub fn get(&self, workspace_root: &Path) -> Option<&PythonEnvSelection> {
        self.selections.get(&canonical_str(workspace_root))
    }

    pub fn set(&mut self, workspace_root: &Path, selection: PythonEnvSelection) {
        self.selections
            .insert(canonical_str(workspace_root), selection);
        self.save();
    }

    fn save(&self) {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.selections) {
            let _ = std::fs::write(&self.path, json);
        }
    }
}

fn canonical_str(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_venv_and_uv_pyvenv_versions() {
        assert_eq!(
            parse_pyvenv_version("home = /usr/bin\nversion = 3.12.4\n"),
            Some("3.12.4".to_string())
        );
        assert_eq!(
            parse_pyvenv_version("implementation = CPython\nversion_info = 3.13.1\n"),
            Some("3.13.1".to_string())
        );
        assert_eq!(parse_pyvenv_version("home = /usr/bin\n"), None);
    }

    #[test]
    fn discovers_top_level_and_nested_venvs_in_preference_order() {
        let root = std::env::temp_dir().join(format!(
            "zed-kot-py-disc-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);

        for (rel, cfg) in [
            ("custom_env", "version = 3.11.0\n"),
            (".venv", "version_info = 3.12.8\n"),
            ("backend/.venv", "version = 3.13.0\n"),
            ("node_modules/.venv", "version = 3.10.0\n"),
        ] {
            let dir = root.join(rel);
            std::fs::create_dir_all(dir.join("bin")).unwrap();
            std::fs::write(dir.join("pyvenv.cfg"), cfg).unwrap();
            std::fs::write(dir.join("bin/activate"), "# activate\n").unwrap();
        }

        let found = discover_python_environments(&root);
        let rels: Vec<&str> = found.iter().map(|e| e.relative_path.as_str()).collect();
        assert_eq!(rels, vec![".venv", "custom_env", "backend/.venv"]);
        assert_eq!(found[0].version.as_deref(), Some("3.12.8"));
        assert!(found[0].activation.posix);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn builds_post_rc_zsh_zdotdir_wrapper_after_user_zshrc() {
        let root = std::env::temp_dir().join(format!(
            "zed-kot-zdotdir-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let venv = root.join(".venv");
        let wrapper = root.join("hook");
        let env_vars = build_post_rc_zsh_zdotdir(&venv, &wrapper).unwrap();
        assert_eq!(env_vars.get("ZDOTDIR").unwrap(), &wrapper.to_string_lossy());
        let zshrc = std::fs::read_to_string(wrapper.join(".zshrc")).unwrap();
        let rc_pos = zshrc.find(".zshrc").unwrap();
        let act_pos = zshrc.find("bin/activate").unwrap();
        assert!(act_pos > rc_pos, "venv activation must execute after user .zshrc");

        let _ = std::fs::remove_dir_all(&root);
    }
}
