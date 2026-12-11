//! Git worktree discovery, `.claude/worktrees/` creation, `.git/info/exclude`
//! protection, and git-ignored runtime file seeding (SPEC-06).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result};
use globset::{Glob, GlobSet, GlobSetBuilder};
use kot_team::DEFAULT_WORKTREE_INCLUDE_FILES;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    pub name: String,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub is_main: bool,
    pub is_bare: bool,
    pub lock_reason: Option<String>,
    pub is_prunable: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SeedReport {
    pub copied: Vec<String>,
    pub skipped_existing: Vec<String>,
}

/// Parses the output of `git worktree list --porcelain` (with or without `-z`).
pub fn parse_worktree_porcelain(output: &str) -> Vec<WorktreeEntry> {
    let delimiter = if output.contains('\0') { '\0' } else { '\n' };
    let mut entries: Vec<WorktreeEntry> = Vec::new();
    let mut current: Option<WorktreeEntry> = None;

    for raw in output.split(delimiter) {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            continue;
        }
        let (field, value) = match line.split_once(' ') {
            Some((f, v)) => (f, Some(v)),
            None => (line, None),
        };
        if field == "worktree" {
            if let Some(prev) = current.take() {
                entries.push(prev);
            }
            if let Some(val) = value {
                let path = PathBuf::from(val);
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| val.to_string());
                current = Some(WorktreeEntry {
                    path,
                    name,
                    head: None,
                    branch: None,
                    is_main: entries.is_empty(),
                    is_bare: false,
                    lock_reason: None,
                    is_prunable: false,
                });
            }
        } else if let Some(entry) = current.as_mut() {
            match field {
                "HEAD" => entry.head = value.map(str::to_string),
                "branch" => {
                    entry.branch = value
                        .map(|v| v.strip_prefix("refs/heads/").unwrap_or(v).to_string());
                }
                "bare" => entry.is_bare = true,
                "locked" => entry.lock_reason = Some(value.unwrap_or_default().to_string()),
                "prunable" => entry.is_prunable = true,
                _ => {}
            }
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    entries
}

pub fn list_worktrees(repo_dir: &Path) -> Result<Vec<WorktreeEntry>> {
    let out = Command::new("git")
        .args(["worktree", "list", "--porcelain", "-z"])
        .current_dir(repo_dir)
        .output()
        .context("running git worktree list")?;
    if !out.status.success() {
        anyhow::bail!(
            "git worktree list failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(parse_worktree_porcelain(&String::from_utf8_lossy(
        &out.stdout,
    )))
}

/// Converts a branch name like `feat/my-branch` into a safe folder name under
/// `.claude/worktrees/`.
pub fn sanitize_worktree_name(branch: &str) -> String {
    let mut name = String::with_capacity(branch.len());
    for ch in branch.trim().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            name.push(ch);
        } else {
            name.push('-');
        }
    }
    let trimmed = name.trim_matches(['-', '.']);
    if trimmed.is_empty() {
        "worktree".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Ensures `.claude/worktrees/` is ignored via `<git-common-dir>/info/exclude`
/// if git does not already ignore it.
pub fn ensure_worktrees_excluded(main_root: &Path) -> Result<bool> {
    let already_ignored = Command::new("git")
        .args(["check-ignore", "-q", ".claude/worktrees/"])
        .current_dir(main_root)
        .status()
        .is_ok_and(|s| s.success());
    if already_ignored {
        return Ok(false);
    }

    let common_dir_out = Command::new("git")
        .args(["rev-parse", "--git-common-dir"])
        .current_dir(main_root)
        .output()
        .context("resolving git-common-dir")?;
    if !common_dir_out.status.success() {
        anyhow::bail!("could not locate git common dir");
    }
    let raw_common = String::from_utf8_lossy(&common_dir_out.stdout)
        .trim()
        .to_string();
    let common_dir = if Path::new(&raw_common).is_absolute() {
        PathBuf::from(raw_common)
    } else {
        main_root.join(raw_common)
    };
    let exclude_path = common_dir.join("info/exclude");
    if let Some(parent) = exclude_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let existing = std::fs::read_to_string(&exclude_path).unwrap_or_default();
    if existing
        .lines()
        .any(|l| l.trim() == ".claude/worktrees/" || l.trim() == ".claude/worktrees")
    {
        return Ok(false);
    }

    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(".claude/worktrees/\n");
    std::fs::write(&exclude_path, updated)?;
    Ok(true)
}

fn compile_include_exclude_globs(
    main_root: &Path,
    patterns: &[&str],
) -> Result<(GlobSet, GlobSet)> {
    let mut all_patterns: Vec<String> = patterns.iter().map(|s| (*s).to_string()).collect();

    // Also read project `.worktreeinclude` (same convention as Claude Code & vs-kot).
    let worktreeinclude = main_root.join(".worktreeinclude");
    if let Ok(content) = std::fs::read_to_string(&worktreeinclude) {
        for line in content.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                all_patterns.push(trimmed.to_string());
            }
        }
    }

    let mut inc = GlobSetBuilder::new();
    let mut exc = GlobSetBuilder::new();
    for pat in all_patterns {
        if let Some(neg) = pat.strip_prefix('!') {
            if let Some(dir) = neg.strip_suffix('/') {
                // Trailing `/` excludes only directories and paths inside them,
                // never a regular file with the same basename (e.g. `!.env/`
                // excludes `.env/pyvenv.cfg` without excluding the `.env` file).
                if let Ok(g) = Glob::new(&format!("{dir}/**")) {
                    exc.add(g);
                }
                if let Ok(g) = Glob::new(&format!("**/{dir}/**")) {
                    exc.add(g);
                }
            } else {
                if let Ok(g) = Glob::new(neg) {
                    exc.add(g);
                }
                if let Ok(g) = Glob::new(&format!("**/{neg}")) {
                    exc.add(g);
                }
            }
        } else {
            if let Ok(g) = Glob::new(&pat) {
                inc.add(g);
            }
            if !pat.contains('/')
                && let Ok(g) = Glob::new(&format!("**/{pat}"))
            {
                inc.add(g);
            }
        }
    }
    Ok((inc.build()?, exc.build()?))
}

/// Copies git-ignored runtime files (`.env`, `.env.*`, `.dev.vars`,
/// `CLAUDE.local.md`, plus `.worktreeinclude`) from `main_root` into
/// `target_root` without copying directories (`node_modules`, `.env/` Python
/// venvs) or overwriting files that already exist in `target_root`.
pub fn seed_worktree_files(
    main_root: &Path,
    target_root: &Path,
    patterns: &[&str],
) -> Result<SeedReport> {
    let (include_set, exclude_set) = compile_include_exclude_globs(main_root, patterns)?;
    let mut report = SeedReport::default();

    // Ask git for untracked ignored files only (fast, never traverses `.git`,
    // never includes tracked files).
    let out = Command::new("git")
        .args([
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
        ])
        .current_dir(main_root)
        .output()
        .context("listing git-ignored files for worktree seeding")?;
    if !out.status.success() {
        return Ok(report);
    }

    for rel_str in String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
    {
        // Never recurse into node_modules, .claude/worktrees, or Python venvs.
        if rel_str.starts_with(".claude/worktrees/")
            || rel_str.contains("/node_modules/")
            || rel_str.starts_with("node_modules/")
            || rel_str.contains("/.venv/")
            || rel_str.starts_with(".venv/")
        {
            continue;
        }
        let rel_path = Path::new(rel_str);
        if !include_set.is_match(rel_path) || exclude_set.is_match(rel_path) {
            continue;
        }
        let src = main_root.join(rel_path);
        // Strictly copy regular files only (never directories or Python venvs named `.env/`).
        let Ok(meta) = std::fs::symlink_metadata(&src) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        // Guard against any file inside a Python venv directory (contains pyvenv.cfg).
        if src
            .parent()
            .is_some_and(|p| p != main_root && p.join("pyvenv.cfg").is_file())
        {
            continue;
        }

        let dst = target_root.join(rel_path);
        if dst.exists() {
            report.skipped_existing.push(rel_str.to_string());
            continue;
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&src, &dst)?;
        report.copied.push(rel_str.to_string());
    }

    Ok(report)
}

/// Creates a new worktree under `<main_root>/.claude/worktrees/<branch>`,
/// ensures `.claude/worktrees/` is excluded from git, and seeds `.env` files.
pub fn create_claude_worktree(main_root: &Path, branch: &str) -> Result<PathBuf> {
    let branch = branch.trim();
    if branch.is_empty() {
        anyhow::bail!("branch name cannot be empty");
    }
    ensure_worktrees_excluded(main_root)?;

    let dir_name = sanitize_worktree_name(branch);
    let target = main_root.join(".claude/worktrees").join(&dir_name);
    if target.exists() {
        anyhow::bail!("worktree directory already exists: {}", target.display());
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let local_branch_exists = Command::new("git")
        .args(["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")])
        .current_dir(main_root)
        .status()
        .is_ok_and(|s| s.success());

    let remote_branch_exists = !local_branch_exists
        && Command::new("git")
            .args([
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/remotes/origin/{branch}"),
            ])
            .current_dir(main_root)
            .status()
            .is_ok_and(|s| s.success());

    let mut cmd = Command::new("git");
    cmd.current_dir(main_root).args(["worktree", "add"]);
    if local_branch_exists {
        cmd.arg(&target).arg(branch);
    } else if remote_branch_exists {
        cmd.args(["--track", "-b", branch])
            .arg(&target)
            .arg(format!("origin/{branch}"));
    } else {
        cmd.args(["-b", branch]).arg(&target);
    }

    let out = cmd.output().context("running git worktree add")?;
    if !out.status.success() {
        anyhow::bail!(
            "git worktree add failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }

    let _ = seed_worktree_files(main_root, &target, DEFAULT_WORKTREE_INCLUDE_FILES);
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_git_worktree_porcelain_output() {
        let sample = concat!(
            "worktree /repo\nHEAD 111111\nbranch refs/heads/main\n\n",
            "worktree /repo/.claude/worktrees/feat-x\nHEAD 222222\nbranch refs/heads/feat/x\nlocked reason here\n\n",
        );
        let entries = parse_worktree_porcelain(sample);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_main);
        assert_eq!(entries[0].branch.as_deref(), Some("main"));
        assert!(!entries[1].is_main);
        assert_eq!(entries[1].name, "feat-x");
        assert_eq!(entries[1].branch.as_deref(), Some("feat/x"));
        assert_eq!(entries[1].lock_reason.as_deref(), Some("reason here"));
    }

    #[test]
    fn creates_claude_worktree_excludes_folder_and_seeds_env_only() {
        let root = std::env::temp_dir().join(format!(
            "zed-kot-wt-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let run = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .args(args)
                    .current_dir(&root)
                    .env("GIT_AUTHOR_NAME", "test")
                    .env("GIT_AUTHOR_EMAIL", "test@test")
                    .env("GIT_COMMITTER_NAME", "test")
                    .env("GIT_COMMITTER_EMAIL", "test@test")
                    .status()
                    .unwrap()
                    .success(),
                "git {:?} failed",
                args
            );
        };

        run(&["init", "-b", "main"]);
        std::fs::write(root.join(".gitignore"), ".env\n.env.*\n.env_venv/\nnode_modules/\n").unwrap();
        std::fs::write(root.join("README.md"), "hello\n").unwrap();
        run(&["add", ".gitignore", "README.md"]);
        run(&["commit", "-m", "initial"]);

        // Ignored runtime file to seed + ignored directories (incl. a Python venv named `.env.venv/`) to skip
        std::fs::write(root.join(".env"), "SECRET=123\n").unwrap();
        std::fs::create_dir_all(root.join("backend")).unwrap();
        std::fs::write(root.join("backend/.env.local"), "PORT=8000\n").unwrap();
        std::fs::create_dir_all(root.join(".env.venv/bin")).unwrap();
        std::fs::write(root.join(".env.venv/pyvenv.cfg"), "version = 3.12\n").unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::write(root.join("node_modules/pkg/index.js"), "x").unwrap();

        let wt_path = create_claude_worktree(&root, "feat/demo").unwrap();
        assert!(wt_path.ends_with(".claude/worktrees/feat-demo"));
        assert_eq!(
            std::fs::read_to_string(wt_path.join(".env")).unwrap(),
            "SECRET=123\n"
        );
        assert_eq!(
            std::fs::read_to_string(wt_path.join("backend/.env.local")).unwrap(),
            "PORT=8000\n"
        );
        assert!(!wt_path.join(".env.venv").exists());
        assert!(!wt_path.join("node_modules").exists());

        // Verify .claude/worktrees/ was added to .git/info/exclude
        let exclude = std::fs::read_to_string(root.join(".git/info/exclude")).unwrap();
        assert!(exclude.contains(".claude/worktrees/"));

        // Re-seeding does not overwrite existing .env in worktree
        std::fs::write(wt_path.join(".env"), "CUSTOM=999\n").unwrap();
        let report = seed_worktree_files(&root, &wt_path, DEFAULT_WORKTREE_INCLUDE_FILES).unwrap();
        assert!(report.copied.is_empty());
        assert!(report.skipped_existing.contains(&".env".to_string()));
        assert_eq!(
            std::fs::read_to_string(wt_path.join(".env")).unwrap(),
            "CUSTOM=999\n"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
