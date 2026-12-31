//! The build directory (spec 002; port of `src/core/tree.ts`): the one
//! worktree per project that holds the integration branch. `build`, `continue`
//! and `rollback` work there, never in the checkout debaser was started from.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::patchlist;
use crate::core::paths::{Paths, resolve};
use crate::core::runstate::RunState;
use crate::git::git::{current_branch, modified_files, must};
use crate::git::query::RepoSnapshot;
use crate::git::worktree::{realpath, remove_worktree, same_path};
use crate::steps::commands::word;

/// The build directory's state, read only. Serialized with 0.1.2's key names,
/// as `list --json` and `status --json` print it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildDirectory {
    /// Absolute, resolved against the main worktree.
    pub path: PathBuf,
    /// The path came from `patches.json`; false: the default, not recorded yet.
    pub recorded: bool,
    pub exists: bool,
    /// It is a worktree of this repository (its top level, sharing this repository's git directory).
    pub ours: bool,
    /// It is the main worktree itself (US5).
    pub in_place: bool,
    /// The branch checked out there; `None` when detached, missing or foreign.
    pub branch: Option<String>,
    /// Modified tracked files there.
    pub modified: Vec<String>,
}

/// The default build directory, relative to the main worktree.
pub(crate) fn default_tree(main: &Path) -> String {
    let name = main
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("../{name}-debaser")
}

/// The repository's main worktree (the first `git worktree list` entry), realpath'd.
pub(crate) fn main_worktree(snap: &RepoSnapshot) -> Result<PathBuf> {
    let first = snap
        .worktrees()
        .first()
        .ok_or_else(|| Error::msg("git worktree list named no worktree"))?;
    Ok(realpath(&first.path))
}

/// Where the build directory is: `tree` from the patch list, else beside the
/// main worktree; and whether the path was recorded.
pub fn tree_path(ctx: &Context, snap: &RepoSnapshot) -> Result<(PathBuf, bool)> {
    let main = main_worktree(snap)?;
    let recorded = ctx.list.as_ref().and_then(|l| l.tree.clone());
    let path = resolve(&main, Path::new(recorded.as_deref().unwrap_or(&default_tree(&main))));
    Ok((path, recorded.is_some()))
}

/// The git directory a worktree's `.git` names: the directory itself, or the
/// one a `gitdir:` file points to (relative to the worktree).
fn git_dir_at(path: &Path) -> Option<PathBuf> {
    let dot_git = path.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    Some(resolve(path, Path::new(target)))
}

/// Whether `path` is the top level of a worktree of this repository: a
/// worktree registered there whose `.git` names this repository's git
/// directory (the main worktree) or its admin directory under `worktrees/`.
/// 0.1.2 asked `rev-parse --show-toplevel` and `--git-common-dir` there; the
/// listing and one file read answer the same without a process (R16).
fn is_ours(snap: &RepoSnapshot, path: &Path) -> bool {
    if snap.worktree_at(path).is_none() {
        return false;
    }
    let Some(dir) = git_dir_at(path) else {
        return false;
    };
    let (dir, common) = (realpath(&dir), realpath(snap.common_dir()));
    dir == common || dir.parent() == Some(common.join("worktrees").as_path())
}

/// The build directory's state, read only (for `status`, `list` and the refusals).
pub fn inspect(ctx: &Context, snap: &RepoSnapshot) -> Result<BuildDirectory> {
    let (path, recorded) = tree_path(ctx, snap)?;
    let exists = path.exists();
    let ours = exists && is_ours(snap, &path);
    Ok(BuildDirectory {
        recorded,
        exists,
        ours,
        in_place: exists && realpath(&path) == main_worktree(snap)?,
        branch: if ours {
            snap.worktree_at(&path).and_then(|w| w.branch.clone())
        } else {
            None
        },
        modified: if ours { modified_files(&path)? } else { Vec::new() },
        path,
    })
}

/// Up to ten files, then how many more.
fn listed(files: &[String]) -> String {
    if files.len() > 10 {
        format!("{} and {} more", files[..10].join(", "), files.len() - 10)
    } else {
        files.join(", ")
    }
}

/// A worktree other than `tree` that has `branch` checked out (live or stale).
fn held_elsewhere(snap: &RepoSnapshot, tree: &Path, branch: &str) -> Option<String> {
    snap.worktrees()
        .iter()
        .find(|w| w.branch.as_deref() == Some(branch) && !same_path(&w.path, tree))
        .map(|w| w.path.display().to_string())
}

/// Refuses when the integration branch is checked out in a worktree other than `tree` (FR-007, FR-016).
fn refuse_held_elsewhere(ctx: &Context, snap: &RepoSnapshot, tree: &Path) -> Result<()> {
    let list = ctx.list_of()?;
    let Some(elsewhere) = held_elsewhere(snap, tree, &list.branch) else {
        return Ok(());
    };
    let main = main_worktree(snap)?;
    if same_path(Path::new(&elsewhere), &main) {
        let shown = main.display().to_string();
        return Err(Error::msg(format!(
            "the main checkout ({shown}) has {} checked out; switch it away first: git -C {} switch {}",
            list.branch,
            word(&shown),
            word(&list.upstream.branch)
        )));
    }
    Err(Error::msg(format!(
        "{} is checked out in another worktree ({elsewhere}); switch it away first",
        list.branch
    )))
}

/// Checks a stopped run's build directory before rollback resets it (FR-007).
/// The modified-files check doesn't apply: a stopped run's changes are its own.
/// Built in place, the checkout was the run's and goes back to the integration
/// branch as before; a separate build directory never switches branches on its own.
pub fn refuse_rollback_in(ctx: &Context, at: &Path) -> Result<()> {
    let list = ctx.list_of()?;
    let snap = ctx.snapshot()?.fresh();
    refuse_held_elsewhere(ctx, &snap, at)?;
    if same_path(at, &main_worktree(&snap)?) {
        return Ok(());
    }
    let current = current_branch(at);
    if current.as_deref() != Some(list.branch.as_str()) {
        return Err(Error::msg(format!(
            "the build directory {} has {} checked out, not {}; switch it back first, or set another path as \"tree\" in {}",
            at.display(),
            current.as_deref().unwrap_or("a detached HEAD"),
            list.branch,
            Paths::new(&ctx.dir).patch_list().display()
        )));
    }
    Ok(())
}

/// Records the default build directory in the patch list.
fn record_default(ctx: &mut Context, main: &Path) -> Result<()> {
    let Some(list) = ctx.list.as_mut() else {
        return Ok(());
    };
    let tree = default_tree(main);
    patchlist::save_tree(&ctx.dir, &tree)?;
    list.tree = Some(tree);
    Ok(())
}

/// Checks the build directory before a run changes the integration branch and
/// creates it when it is missing (FR-003, FR-007, FR-009); returns its realpath.
/// Every refusal leaves everything as it was.
pub fn prepare(ctx: &mut Context) -> Result<PathBuf> {
    let list = ctx.list_of()?.clone();
    // Read before anything changes; the worktree added below is not read back.
    let snap = ctx.snapshot()?.fresh();
    let main = main_worktree(&snap)?;
    let d = inspect(ctx, &snap)?;
    let patch_list = Paths::new(&ctx.dir).patch_list();
    let shown = d.path.display().to_string();
    if d.exists && !d.ours {
        return Err(Error::msg(format!(
            "{shown} is not a worktree of this repository; set another path as \"tree\" in {}",
            patch_list.display()
        )));
    }
    refuse_held_elsewhere(ctx, &snap, &d.path)?;
    if d.exists
        && !d.in_place
        && d.branch.as_deref() != Some(list.branch.as_str())
        && (d.branch.is_some() || snap.branch_exists(&list.branch))
    {
        return Err(Error::msg(format!(
            "the build directory {shown} has {} checked out, not {}; switch it back first, or set another path as \"tree\" in {}",
            d.branch.as_deref().unwrap_or("a detached HEAD"),
            list.branch,
            patch_list.display()
        )));
    }
    if !d.modified.is_empty() {
        return Err(Error::msg(format!(
            "the build directory {shown} has uncommitted changes in: {}; commit, stash or discard them first",
            listed(&d.modified)
        )));
    }
    if d.exists {
        // The default, created by a build that was cut short before recording it (FR-003).
        if !d.recorded {
            record_default(ctx, &main)?;
        }
        return Ok(realpath(&d.path));
    }
    // A directory deleted by hand leaves its registration behind: drop only that one.
    let registered = snap.worktree_at(&d.path);
    // A locked one is away on purpose (an unmounted volume): never dropped (FR-008).
    if registered.is_some_and(|r| r.locked) {
        return Err(Error::msg(format!(
            "the build directory {shown} is a locked worktree that is not there; bring it back, or unlock it: git worktree unlock {}",
            word(&shown)
        )));
    }
    let stale = registered.is_some();
    // A directory debaser created (its default recorded, or still registered) was deleted by hand: say so (FR-009).
    let is_default = list.tree.as_deref() == Some(default_tree(&main).as_str());
    let missing = if stale || (d.recorded && is_default) {
        " (it was missing)"
    } else {
        ""
    };
    if stale {
        remove_worktree(&ctx.home, &d.path)?;
    }
    if snap.branch_exists(&list.branch) {
        ctx.progress(&format!(
            "creating the build directory {shown} from {}{missing}",
            list.branch
        ));
        must(&ctx.home, &["worktree", "add", "--quiet", &shown, &list.branch])?;
    } else {
        let remote = ctx.upstream_remote()?;
        let upstream = snap.commit(&format!("refs/remotes/{remote}/{}", list.upstream.branch));
        let from = match &upstream {
            Some(_) => format!("{remote}/{}", list.upstream.branch),
            None => "HEAD".into(),
        };
        ctx.progress(&format!("creating the build directory {shown} from {from}{missing}"));
        let commit = upstream.as_deref().unwrap_or("HEAD");
        must(&ctx.home, &["worktree", "add", "--quiet", "--detach", &shown, commit])?;
    }
    if !d.recorded {
        record_default(ctx, &main)?;
    }
    Ok(realpath(&d.path))
}

/// The checkout a stopped build run works in: its build directory (`None` when
/// it is gone), or for a run from before the build directory, the worktree that
/// has the integration branch checked out (FR-014).
pub fn run_tree(ctx: &Context, run: &RunState) -> Result<Option<PathBuf>> {
    if let Some(tree) = &run.start.tree {
        let tree = PathBuf::from(tree);
        if !tree.exists() {
            return Ok(None);
        }
        // Something else in its place is never written to (FR-008).
        if !is_ours(&ctx.snapshot()?.fresh(), &tree) {
            return Err(Error::msg(format!(
                "{} is no longer a worktree of this repository; move it away, then undo the run with `debaser rollback`",
                tree.display()
            )));
        }
        return Ok(Some(tree));
    }
    let list = ctx.list_of()?;
    // A registered worktree whose directory is gone holds the branch only on paper.
    let snap = ctx.snapshot()?.fresh();
    match snap.checked_out_in(&list.branch) {
        Some(held) if held.path.exists() => Ok(Some(PathBuf::from(&held.path))),
        _ => Err(Error::msg(format!(
            "no worktree has {} checked out; check it out again where the run was started",
            list.branch
        ))),
    }
}

/// Where builds are published (spec 009), the remote resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PublishInfo {
    pub remote: String,
    pub branch: String,
}

/// Where debaser's configuration lives, as paths only (FR-017, FR-021).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigInfo {
    pub dir: PathBuf,
    pub patch_list: PathBuf,
    /// The local recipe, when there is one.
    pub local_recipe: Option<PathBuf>,
    pub tree: BuildDirectory,
    /// The publish target, when the patch list sets one (FR-003); left out otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publish: Option<PublishInfo>,
}

pub fn config_info(ctx: &Context, snap: &RepoSnapshot) -> Result<ConfigInfo> {
    let paths = Paths::new(&ctx.dir);
    let local = paths.local_recipe();
    Ok(ConfigInfo {
        dir: ctx.dir.clone(),
        patch_list: paths.patch_list(),
        local_recipe: local.exists().then_some(local),
        tree: inspect(ctx, snap)?,
        publish: ctx.list.as_ref().and_then(|l| l.publish.as_ref()).map(|p| PublishInfo {
            remote: p.remote().to_string(),
            branch: p.branch.clone(),
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::{Captured, Output};
    use crate::core::patchlist::{Upstream, create};
    use crate::core::paths::Env;
    use crate::git::git::tests::Repo;
    use std::sync::{Arc, Mutex};

    /// A repository with one commit and a patch list; its default build
    /// directory is `../<name>-debaser`, removed on drop.
    struct World {
        repo: Repo,
    }
    impl World {
        fn new(tag: &str) -> World {
            let repo = Repo::new(tag);
            repo.write("a.txt", "a\n");
            repo.run(&["add", "-A"]);
            repo.run(&["commit", "-q", "-m", "seed"]);
            World { repo }
        }
        fn context(&self) -> (Context, Arc<Mutex<Captured>>) {
            let (out, buf) = Output::capture();
            let home = realpath(&self.repo.dir);
            let mut ctx = Context::new(
                home.clone(),
                home.join(".git/debaser"),
                Env::new(),
                out,
                Box::new(NoTerminalAsker {
                    offers_trust_recipe: false,
                }),
            );
            ctx.list = Some(create(Upstream {
                repo: "acme/widget".into(),
                remote: "upstream".into(),
                branch: "main".into(),
                pin: None,
            }));
            // As every command finds it: the list in memory is the one on disk.
            patchlist::save(&ctx.dir, ctx.list.as_ref().unwrap()).unwrap();
            (ctx, buf)
        }
        fn default_path(&self) -> PathBuf {
            let home = realpath(&self.repo.dir);
            home.parent()
                .unwrap()
                .join(format!("{}-debaser", home.file_name().unwrap().to_string_lossy()))
        }
    }
    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.default_path());
        }
    }

    #[test]
    fn the_first_build_creates_the_build_directory_beside_the_main_checkout_and_records_it() {
        let w = World::new("tree-create");
        let (mut ctx, buf) = w.context();
        let before = inspect(&ctx, &ctx.snapshot().unwrap().fresh()).unwrap();
        assert_eq!((before.exists, before.recorded), (false, false));
        assert_eq!(before.path, w.default_path());
        let at = prepare(&mut ctx).unwrap();
        assert_eq!(at, realpath(&w.default_path()));
        assert_eq!(
            buf.lock().unwrap().stderr_text(),
            format!(
                "debaser: creating the build directory {} from HEAD\n",
                w.default_path().display()
            )
        );
        let name = w.default_path().file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            ctx.list.as_ref().unwrap().tree.as_deref(),
            Some(format!("../{name}").as_str())
        );
        let saved = patchlist::load(&ctx.dir).unwrap().unwrap();
        assert_eq!(saved.tree, ctx.list.as_ref().unwrap().tree);
        let after = inspect(&ctx, &ctx.snapshot().unwrap().fresh()).unwrap();
        assert_eq!(
            (after.exists, after.ours, after.in_place, after.recorded),
            (true, true, false, true)
        );
        assert_eq!(after.branch, None);
    }

    #[test]
    fn a_build_directory_with_uncommitted_changes_is_refused() {
        let w = World::new("tree-dirty");
        let (mut ctx, _) = w.context();
        let at = prepare(&mut ctx).unwrap();
        std::fs::write(at.join("a.txt"), "changed\n").unwrap();
        let err = prepare(&mut ctx).unwrap_err().to_string();
        assert_eq!(
            err,
            format!(
                "the build directory {} has uncommitted changes in: a.txt; commit, stash or discard them first",
                w.default_path().display()
            )
        );
    }

    #[test]
    fn the_main_checkout_holding_the_integration_branch_is_refused() {
        let w = World::new("tree-held");
        w.repo.run(&["switch", "-q", "-c", "debaser"]);
        let (mut ctx, _) = w.context();
        let main = realpath(&w.repo.dir).display().to_string();
        assert_eq!(
            prepare(&mut ctx).unwrap_err().to_string(),
            format!(
                "the main checkout ({main}) has debaser checked out; switch it away first: git -C {} switch main",
                word(&main)
            )
        );
    }

    #[test]
    fn a_directory_that_is_not_a_worktree_of_this_repository_is_refused() {
        let w = World::new("tree-foreign");
        std::fs::create_dir_all(w.default_path()).unwrap();
        let (mut ctx, _) = w.context();
        let d = inspect(&ctx, &ctx.snapshot().unwrap().fresh()).unwrap();
        assert_eq!((d.exists, d.ours), (true, false));
        assert_eq!(
            prepare(&mut ctx).unwrap_err().to_string(),
            format!(
                "{} is not a worktree of this repository; set another path as \"tree\" in {}",
                d.path.display(),
                Paths::new(&ctx.dir).patch_list().display()
            )
        );
    }

    #[test]
    fn building_in_place_is_the_main_worktree_itself() {
        let w = World::new("tree-in-place");
        let (mut ctx, _) = w.context();
        ctx.list.as_mut().unwrap().tree = Some(".".into());
        let d = inspect(&ctx, &ctx.snapshot().unwrap().fresh()).unwrap();
        assert_eq!((d.exists, d.ours, d.in_place, d.recorded), (true, true, true, true));
        assert_eq!(d.branch.as_deref(), Some("main"));
        let info = config_info(&ctx, &ctx.snapshot().unwrap().fresh()).unwrap();
        assert_eq!(info.local_recipe, None);
        assert_eq!(info.patch_list, ctx.dir.join("patches.json"));
    }

    #[test]
    fn a_stopped_run_s_build_directory_is_found_or_reported_gone() {
        let w = World::new("tree-run");
        let (mut ctx, _) = w.context();
        let at = prepare(&mut ctx).unwrap();
        let mut run = RunState::new(
            crate::timings::Command::Build,
            "2026-12-01T00:00:00.000Z".into(),
            Default::default(),
            Default::default(),
            crate::core::runstate::Phase::Merge { cursor: 0 },
        );
        run.start.tree = Some(at.display().to_string());
        assert_eq!(run_tree(&ctx, &run).unwrap(), Some(at.clone()));
        run.start.tree = Some("/nonexistent/build".into());
        assert_eq!(run_tree(&ctx, &run).unwrap(), None);
        run.start.tree = None;
        assert_eq!(
            run_tree(&ctx, &run).unwrap_err().to_string(),
            "no worktree has debaser checked out; check it out again where the run was started"
        );
    }

    #[test]
    fn long_file_lists_are_cut_after_ten() {
        let files: Vec<String> = (1..=12).map(|i| format!("f{i}")).collect();
        assert_eq!(listed(&files[..2]), "f1, f2");
        assert_eq!(listed(&files), "f1, f2, f3, f4, f5, f6, f7, f8, f9, f10 and 2 more");
    }
}
