//! When the dependency step runs (port of `src/steps/install.ts`; format v2
//! calls 0.1.2's `[install]` table `[dependencies]` and its `triggers`
//! `when_changed`).

use std::path::{Path, PathBuf};

use crate::core::errors::Result;
use crate::git::git::{git, must};
use crate::recipes::resolve::EffectiveRecipe;

/// The stamp a dependency step that passed leaves in the worktree's own git
/// directory, so a worktree that never had one (a new build directory) is
/// known to have nothing installed, whatever happened to the run that created
/// it (FR-010).
fn stamp(tree: &Path) -> Result<PathBuf> {
    Ok(PathBuf::from(must(tree, &["rev-parse", "--absolute-git-dir"])?).join("debaser-installed"))
}

/// Records that the dependency step passed in `tree`.
pub fn mark_installed(tree: &Path) -> Result<()> {
    std::fs::write(stamp(tree)?, "")?;
    Ok(())
}

/// Whether the dependency step must run in `tree`: nothing is installed yet
/// (its marker is missing, or without a marker, no install ever passed in this
/// worktree), or a `when_changed` file changed since `since`.
pub fn install_needed(tree: &Path, recipe: &EffectiveRecipe, since: &str) -> Result<bool> {
    let Some(install) = &recipe.dependencies else {
        return Ok(false);
    };
    if let Some(marker) = &install.marker
        && !tree.join(marker).exists()
    {
        return Ok(true);
    }
    if install.when_changed.is_empty() {
        return Ok(install.marker.is_none());
    }
    if install.marker.is_none() && !stamp(tree)?.exists() {
        return Ok(true);
    }
    let mut args = vec!["diff", "--quiet", since, "HEAD", "--"];
    args.extend(install.when_changed.iter().map(String::as_str));
    Ok(!git(tree, &args).success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;
    use crate::recipes::resolve::EffectiveDependencies;

    fn repo(tag: &str) -> Repo {
        let repo = Repo::new(tag);
        repo.run(&["commit", "-q", "--allow-empty", "-m", "base"]);
        repo.write("package.json", "{}\n");
        repo.run(&["add", "."]);
        repo.run(&["commit", "-q", "-m", "pkg"]);
        repo
    }

    fn recipe(marker: Option<&str>) -> EffectiveRecipe {
        EffectiveRecipe {
            dependencies: Some(EffectiveDependencies {
                step: "install".into(),
                when_changed: vec!["package.json".into()],
                marker: marker.map(String::from),
            }),
            ..EffectiveRecipe::default()
        }
    }

    #[test]
    fn install_runs_when_nothing_is_installed_yet_even_with_unchanged_manifests() {
        let repo = repo("install-marker");
        let r = recipe(Some("node_modules"));
        assert!(install_needed(&repo.dir, &r, "HEAD").unwrap());
        std::fs::create_dir(repo.dir.join("node_modules")).unwrap();
        assert!(!install_needed(&repo.dir, &r, "HEAD").unwrap());
        assert!(install_needed(&repo.dir, &r, "HEAD~1").unwrap());
        assert!(!install_needed(&repo.dir, &EffectiveRecipe::default(), "HEAD~1").unwrap());
    }

    #[test]
    fn without_a_marker_install_runs_until_one_passed_in_this_worktree_then_only_on_a_trigger_change() {
        let repo = repo("install-stamp");
        let r = recipe(None);
        assert!(install_needed(&repo.dir, &r, "HEAD").unwrap());
        mark_installed(&repo.dir).unwrap();
        assert!(!install_needed(&repo.dir, &r, "HEAD").unwrap());
        assert!(install_needed(&repo.dir, &r, "HEAD~1").unwrap());
    }

    #[test]
    fn without_trigger_files_install_runs_always_unless_a_marker_is_there() {
        let repo = repo("install-no-triggers");
        let mut r = recipe(None);
        r.dependencies.as_mut().unwrap().when_changed.clear();
        assert!(install_needed(&repo.dir, &r, "HEAD").unwrap());
        mark_installed(&repo.dir).unwrap();
        assert!(install_needed(&repo.dir, &r, "HEAD").unwrap());
        r.dependencies.as_mut().unwrap().marker = Some("package.json".into());
        assert!(!install_needed(&repo.dir, &r, "HEAD").unwrap());
    }
}
