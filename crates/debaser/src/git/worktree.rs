//! Worktrees (port of `src/git/worktree.ts`).

use std::path::{Path, PathBuf};

use crate::core::errors::{Error, Result};
use crate::core::paths::{common_dir_of, normalize};
use crate::git::git::{git, must};

pub fn add_worktree(cwd: &Path, path: &Path, commit: &str) -> Result<()> {
    let p = path.to_string_lossy();
    must(cwd, &["worktree", "add", "--quiet", "--detach", "--force", &p, commit]).map(|_| ())
}

/// macOS reports temporary paths with and without `/private`.
fn without_private(p: &str) -> &str {
    p.strip_prefix("/private")
        .filter(|rest| rest.starts_with('/'))
        .unwrap_or(p)
}

/// Removes the worktree at `path`; when its directory is already gone, only its
/// own registration is dropped, never other worktrees'.
pub fn remove_worktree(cwd: &Path, path: &Path) -> Result<()> {
    if git(cwd, &["worktree", "remove", "--force", &path.to_string_lossy()]).success() {
        return Ok(());
    }
    let admin = common_dir_of(cwd)?.join("worktrees");
    let Ok(entries) = std::fs::read_dir(&admin) else {
        return Ok(());
    };
    let wanted = normalize(&path.join(".git"));
    for entry in entries.flatten() {
        let entry = entry.path();
        let Ok(target) = std::fs::read_to_string(entry.join("gitdir")) else {
            continue;
        };
        let target = target.trim();
        // A locked entry (its directory on a volume that is away) or one whose
        // directory still exists is never dropped here; git refused it for a reason.
        if entry.join("locked").exists() || Path::new(target).exists() {
            continue;
        }
        if without_private(target) == without_private(&wanted.to_string_lossy()) {
            let _ = std::fs::remove_dir_all(&entry);
        }
    }
    Ok(())
}

/// One entry of `git worktree list --porcelain`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: String,
    pub branch: Option<String>,
    pub locked: bool,
}

/// The entries of `git worktree list --porcelain`.
pub fn list(cwd: &Path) -> Vec<WorktreeEntry> {
    let mut all: Vec<WorktreeEntry> = Vec::new();
    for line in git(cwd, &["worktree", "list", "--porcelain"]).stdout_text().split('\n') {
        if let Some(path) = line.strip_prefix("worktree ") {
            all.push(WorktreeEntry {
                path: path.to_string(),
                ..WorktreeEntry::default()
            });
        } else if let Some(entry) = all.last_mut() {
            if let Some(branch) = line.strip_prefix("branch refs/heads/") {
                entry.branch = Some(branch.to_string());
            } else if line == "locked" || line.starts_with("locked ") {
                entry.locked = true;
            }
        }
    }
    all
}

/// The worktree, the current one included, that has `branch` checked out.
pub fn checked_out_in(cwd: &Path, branch: &str) -> Option<String> {
    list(cwd)
        .into_iter()
        .find(|w| w.branch.as_deref() == Some(branch))
        .map(|w| w.path)
}

/// The repository's main worktree (the first `git worktree list` entry), realpath'd.
pub fn main_worktree(cwd: &Path) -> Result<PathBuf> {
    let first = list(cwd)
        .into_iter()
        .next()
        .ok_or_else(|| Error::msg("git worktree list named no worktree"))?;
    Ok(realpath(Path::new(&first.path)))
}

/// The registered worktree at `path` (live or stale), with its branch (`None`
/// when detached) and whether it is locked, or `None` when none is registered there.
pub fn worktree_at(cwd: &Path, path: &Path) -> Option<WorktreeEntry> {
    list(cwd).into_iter().find(|w| same_path(Path::new(&w.path), path))
}

/// Whether two paths name the same place: realpath'd, and tolerant of macOS's
/// `/private` prefix for paths that no longer exist.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| without_private(&realpath(p).to_string_lossy()).to_string();
    norm(a) == norm(b)
}

/// The canonical path, or the path itself when it can't be resolved.
pub fn realpath(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;

    #[test]
    fn worktrees_are_added_found_and_removed_even_when_their_directory_is_gone() {
        let r = Repo::new("wt");
        r.write("a", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        let main = realpath(&r.dir);
        assert_eq!(main_worktree(&r.dir).unwrap(), main);
        assert_eq!(checked_out_in(&r.dir, "main").map(PathBuf::from), Some(main.clone()));
        let place = r.dir.with_extension("wt");
        add_worktree(&r.dir, &place, "HEAD").unwrap();
        let found = worktree_at(&r.dir, &place).unwrap();
        assert_eq!(found.branch, None);
        assert!(!found.locked);
        assert!(same_path(&place, Path::new(&found.path)));
        // The directory vanishes: only the registration is dropped.
        std::fs::remove_dir_all(&place).unwrap();
        remove_worktree(&r.dir, &place).unwrap();
        assert!(worktree_at(&r.dir, &place).is_none());
        assert_eq!(list(&r.dir).len(), 1);
    }

    #[test]
    fn the_private_prefix_of_macos_temporary_paths_does_not_count() {
        assert_eq!(without_private("/private/var/x"), "/var/x");
        assert_eq!(without_private("/privateer"), "/privateer");
        assert!(same_path(
            Path::new("/private/nonexistent/x"),
            Path::new("/nonexistent/x")
        ));
    }
}
