//! git-level rebase helpers (port of `src/git/rebase.ts`).

use std::path::Path;
use std::time::Duration;

use crate::core::errors::Result;
use crate::core::paths::resolve;
use crate::git::git::{GitOpts, git, git_with, must, rev_parse};
use crate::proc::{Cmd, ProcOutput, interrupt, run};

/// Settings that would change what a rebase replays, or move the user's
/// branches behind debaser's back, pinned to git's defaults.
const PINNED: [&str; 10] = [
    "-c",
    "rebase.abbreviateCommands=false",
    "-c",
    "rebase.missingCommitsCheck=ignore",
    "-c",
    "rebase.autoSquash=false",
    "-c",
    "rebase.updateRefs=false",
    "-c",
    "rebase.rebaseMerges=false",
];

fn rebase_git(cwd: &Path, args: &[&str], env: &[(&str, String)]) -> ProcOutput {
    let mut all: Vec<&str> = PINNED.to_vec();
    all.extend_from_slice(args);
    let mut vars = vec![("GIT_EDITOR".to_string(), "true".to_string())];
    vars.extend(env.iter().map(|(k, v)| (k.to_string(), v.clone())));
    git_with(
        cwd,
        &all,
        &GitOpts {
            rerere: true,
            env: vars,
            stdin: None,
        },
    )
}

/// A path quoted for `sh`.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Rebases `branch` onto `onto` with the commits git picks against `upstream`
/// (cherry-picked ones left out, as in the first rebase), minus `drop`: the
/// commits already replayed into `onto`. `editor` is a script that turns the
/// `pick` lines of the commits in `$DEBASER_DROP` into drops.
pub fn rebase_keeping_todo(
    cwd: &Path,
    onto: &str,
    upstream: &str,
    branch: &str,
    drop: &[String],
    editor: &Path,
) -> ProcOutput {
    rebase_git(
        cwd,
        &[
            "rebase",
            "-i",
            "--no-autosquash",
            "--no-update-refs",
            "--no-rebase-merges",
            "--empty=drop",
            "--onto",
            onto,
            upstream,
            branch,
        ],
        &[
            (
                "GIT_SEQUENCE_EDITOR",
                format!("sh {}", sh_quote(&editor.to_string_lossy())),
            ),
            ("DEBASER_DROP", drop.join(" ")),
        ],
    )
}

/// Starts rebasing the commits of the checkout at `cwd` after `cut` onto
/// `onto` (`git rebase --onto <onto> <cut>`; spec 014, research R3); check
/// [`rebase_in_progress`] for a stop.
pub fn rebase_onto(cwd: &Path, onto: &str, cut: &str) -> ProcOutput {
    rebase_git(
        cwd,
        &["rebase", "--no-update-refs", "--no-rebase-merges", "--onto", onto, cut],
        &[],
    )
}

/// Starts rebasing the checkout at `cwd` onto `onto`; check
/// [`rebase_in_progress`] for a stop.
pub fn rebase(cwd: &Path, onto: &str) -> ProcOutput {
    rebase_git(cwd, &["rebase", "--no-update-refs", "--no-rebase-merges", onto], &[])
}

pub fn rebase_continue(cwd: &Path) -> ProcOutput {
    rebase_git(cwd, &["rebase", "--continue"], &[])
}

pub fn rebase_abort(cwd: &Path) {
    git(cwd, &["rebase", "--abort"]);
}

/// A path `git rev-parse --git-path` names, absolute.
fn git_path(cwd: &Path, name: &str) -> Option<std::path::PathBuf> {
    let out = git(cwd, &["rev-parse", "--git-path", name]);
    if !out.success() {
        return None;
    }
    let p = out.stdout_text().trim().to_string();
    (!p.is_empty()).then(|| resolve(cwd, Path::new(&p)))
}

pub fn rebase_in_progress(cwd: &Path) -> bool {
    ["rebase-merge", "rebase-apply"]
        .iter()
        .any(|name| git_path(cwd, name).is_some_and(|p| p.exists()))
}

/// The branch a rebase in progress at `cwd` is rebasing; `None` for a
/// detached one or none.
pub fn rebasing_branch(cwd: &Path) -> Option<String> {
    for dir in ["rebase-merge", "rebase-apply"] {
        let Some(file) = git_path(cwd, &format!("{dir}/head-name")) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        return text.trim().strip_prefix("refs/heads/").map(str::to_string);
    }
    None
}

/// Whether a rebase in progress at `cwd` also rewrites `branch` below the one
/// it rebases (`--update-refs`, or `rebase.updateRefs`): `rebase-merge/update-refs`
/// lists each such ref with its old and new commit, three lines per ref.
pub fn rebase_updates_branch(cwd: &Path, branch: &str) -> bool {
    let Some(file) = git_path(cwd, "rebase-merge/update-refs") else {
        return false;
    };
    let Ok(text) = std::fs::read_to_string(file) else {
        return false;
    };
    let name = format!("refs/heads/{branch}");
    text.lines().step_by(3).any(|l| l == name)
}

/// The branch a bisect in progress at `cwd` started from, as `BISECT_START`
/// holds it (its short name); `None` without a bisect, or for one started
/// from a detached HEAD, where the file holds a commit id.
pub fn bisecting_branch(cwd: &Path) -> Option<String> {
    let file = git_path(cwd, "BISECT_START")?;
    let text = std::fs::read_to_string(file).ok()?;
    let name = text.trim();
    let commit = matches!(name.len(), 40 | 64) && name.chars().all(|c| c.is_ascii_hexdigit());
    (!name.is_empty() && !commit).then(|| name.to_string())
}

/// The commit a stopped rebase is replaying, as `<sha>` and `<short sha> <subject>`.
pub fn rebase_stopped_at(cwd: &Path) -> Result<Option<(String, String)>> {
    match rev_parse(cwd, "REBASE_HEAD") {
        Some(commit) => {
            let line = must(cwd, &["log", "-1", "--format=%h %s", &commit])?;
            Ok(Some((commit, line)))
        }
        None => Ok(None),
    }
}

/// The host an SSH alias stands for (`Host` entries in the SSH config), else the alias.
pub fn ssh_hostname(alias: &str) -> String {
    let Ok(out) = run(&Cmd::new("ssh").args(["-G", alias]).timeout(Duration::from_secs(5))) else {
        return alias.to_string();
    };
    let _ = interrupt::stop_if_interrupted(&out);
    if !out.success() {
        return alias.to_string();
    }
    out.stdout_text()
        .split('\n')
        .find_map(|l| l.strip_prefix("hostname "))
        .map(|h| h.trim().to_lowercase())
        .unwrap_or_else(|| alias.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;

    #[test]
    fn a_conflicting_rebase_stops_and_tells_where() {
        let r = Repo::new("rebase");
        r.write("a.txt", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        r.run(&["checkout", "-q", "-b", "topic"]);
        r.write("a.txt", "topic\n");
        r.run(&["commit", "-q", "-am", "topic change"]);
        r.run(&["checkout", "-q", "main"]);
        r.write("a.txt", "main\n");
        r.run(&["commit", "-q", "-am", "main change"]);
        r.run(&["checkout", "-q", "topic"]);
        assert!(!rebase_in_progress(&r.dir));
        let out = rebase(&r.dir, "main");
        assert!(!out.success());
        assert!(rebase_in_progress(&r.dir));
        assert_eq!(rebasing_branch(&r.dir).as_deref(), Some("topic"));
        let (commit, line) = rebase_stopped_at(&r.dir).unwrap().unwrap();
        assert_eq!(line, format!("{} topic change", &commit[..7]));
        rebase_abort(&r.dir);
        assert!(!rebase_in_progress(&r.dir));
        assert_eq!(rebase_stopped_at(&r.dir).unwrap(), None);
    }

    #[test]
    fn a_stacked_rebase_names_the_branches_it_rewrites_below_its_own() {
        let r = Repo::new("update-refs");
        r.write("a.txt", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        r.run(&["checkout", "-q", "-b", "low"]);
        r.write("l.txt", "l\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "low"]);
        r.run(&["checkout", "-q", "-b", "top"]);
        r.write("a.txt", "top\n");
        r.run(&["commit", "-q", "-am", "top"]);
        r.run(&["checkout", "-q", "main"]);
        r.write("a.txt", "main\n");
        r.run(&["commit", "-q", "-am", "clash"]);
        r.run(&["checkout", "-q", "top"]);
        assert!(!rebase_updates_branch(&r.dir, "low"));
        let out = std::process::Command::new("git")
            .args(["-C", r.dir.to_str().unwrap(), "rebase", "--update-refs", "main"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "stops at the clash");
        assert!(rebase_updates_branch(&r.dir, "low"));
        assert!(!rebase_updates_branch(&r.dir, "top"));
        assert!(!rebase_updates_branch(&r.dir, "lo"));
        r.run(&["rebase", "--abort"]);
        assert!(!rebase_updates_branch(&r.dir, "low"));
    }

    #[test]
    fn a_bisect_names_the_branch_it_started_from_and_none_when_detached() {
        let r = Repo::new("bisect");
        r.write("a.txt", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        r.write("a.txt", "b\n");
        r.run(&["commit", "-q", "-am", "two"]);
        r.run(&["checkout", "-q", "-b", "topic"]);
        assert_eq!(bisecting_branch(&r.dir), None);
        r.run(&["bisect", "start", "HEAD", "HEAD~1"]);
        assert_eq!(bisecting_branch(&r.dir).as_deref(), Some("topic"));
        r.run(&["bisect", "reset"]);
        assert_eq!(bisecting_branch(&r.dir), None);
        r.run(&["checkout", "-q", "--detach", "HEAD"]);
        r.run(&["bisect", "start", "HEAD", "HEAD~1"]);
        assert_eq!(bisecting_branch(&r.dir), None);
        r.run(&["bisect", "reset"]);
    }

    #[test]
    fn an_editor_path_is_quoted_for_sh() {
        assert_eq!(sh_quote("/a b/it's.sh"), "'/a b/it'\\''s.sh'");
    }

    #[test]
    fn an_unknown_ssh_alias_stays_itself_or_resolves_to_a_hostname() {
        // `ssh -G` echoes unknown hosts back; without ssh the alias is kept.
        assert_eq!(
            ssh_hostname("debaser-no-such-alias.invalid"),
            "debaser-no-such-alias.invalid"
        );
    }
}
