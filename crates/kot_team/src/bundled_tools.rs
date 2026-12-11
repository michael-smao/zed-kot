//! Bundled `darwin-arm64` toolchain locator for zero-setup first launch
//! (SPEC-08 REQ-08.2: Ruff, BasedPyright, Prettier, vtsls).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BundledToolSpec {
    pub name: &'static str,
    pub binary_name: &'static str,
    pub pinned_version: &'static str,
    pub role: &'static str,
}

/// Pinned toolchain versions bundled by `.zed-kot/fetch-tools.sh` into
/// `zed-kot.app/Contents/Resources/tools/bin/`.
pub const BUNDLED_TOOLS: &[BundledToolSpec] = &[
    BundledToolSpec {
        name: "ruff",
        binary_name: "ruff",
        pinned_version: "0.11.4",
        role: "Python linter and formatter",
    },
    BundledToolSpec {
        name: "basedpyright",
        binary_name: "basedpyright-langserver",
        pinned_version: "1.28.5",
        role: "Python type checker (standard mode)",
    },
    BundledToolSpec {
        name: "prettier",
        binary_name: "prettier",
        pinned_version: "3.5.3",
        role: "TypeScript/JavaScript/JSON/CSS/Markdown formatter",
    },
    BundledToolSpec {
        name: "vtsls",
        binary_name: "vtsls",
        pinned_version: "0.2.9",
        role: "TypeScript/React language server",
    },
];

/// Resolves the bundled tools `bin/` directory if present inside the running
/// macOS `.app` bundle (`Contents/Resources/tools/bin`) or a repo checkout
/// (`.zed-kot/tools/bin`).
pub fn locate_bundled_tools_bin_dir(current_exe: &Path) -> Option<PathBuf> {
    // 1. Packaged app: <App>.app/Contents/MacOS/zed-kot -> Contents/Resources/tools/bin
    if let Some(contents_dir) = current_exe.parent().and_then(Path::parent) {
        let bundled = contents_dir.join("Resources/tools/bin");
        if bundled.is_dir() {
            return Some(bundled);
        }
    }

    // 2. Dev build from target/{debug,release}/zed-kot -> <repo>/.zed-kot/tools/bin
    if let Some(repo_root) = current_exe
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
    {
        let dev_tools = repo_root.join(".zed-kot/tools/bin");
        if dev_tools.is_dir() {
            return Some(dev_tools);
        }
    }

    None
}

/// Appends the bundled tools `bin/` directory to the process `PATH` (if found
/// and not already present).
///
/// Appending rather than prepending guarantees SPEC-07 REQ-07.2: a project's
/// active Python `.venv/bin/ruff` or `node_modules/.bin/prettier` always takes
/// precedence over the bundled fallback, while a clean Mac still gets every
/// tool out of the box with zero manual setup.
pub fn append_bundled_tools_to_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let tools_bin = locate_bundled_tools_bin_dir(&exe)?;
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let mut entries: Vec<PathBuf> = std::env::split_paths(&existing).collect();
    if !entries.iter().any(|p| p == &tools_bin) {
        entries.push(tools_bin.clone());
        if let Ok(joined) = std::env::join_paths(entries) {
            // SAFETY: called once at single-threaded process startup in `main()`
            // before worker threads are spawned.
            unsafe {
                std::env::set_var("PATH", OsString::from(joined));
            }
        }
    }
    Some(tools_bin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_bundled_tools_inside_app_resources() {
        let root = std::env::temp_dir().join(format!("zed-kot-tools-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let exe = root.join("zed-kot.app/Contents/MacOS/zed-kot");
        let tools_bin = root.join("zed-kot.app/Contents/Resources/tools/bin");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&tools_bin).unwrap();

        assert_eq!(locate_bundled_tools_bin_dir(&exe), Some(tools_bin));
        assert_eq!(BUNDLED_TOOLS.len(), 4);

        let _ = std::fs::remove_dir_all(&root);
    }
}
