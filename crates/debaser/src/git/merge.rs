//! Merges (port of `src/git/merge.ts`).

use std::path::Path;

use crate::core::errors::{Error, Result};
use crate::git::git::{GitOpts, git, git_with, lines, must_with, rev_parse};
use crate::proc::ProcOutput;

fn rerere() -> GitOpts {
    GitOpts {
        rerere: true,
        ..GitOpts::default()
    }
}

pub fn merge_no_ff(cwd: &Path, commit: &str, message: &str) -> ProcOutput {
    git_with(
        cwd,
        &["merge", "--no-ff", "--no-edit", "-m", message, commit],
        &rerere(),
    )
}

pub fn merge_in_progress(cwd: &Path) -> bool {
    rev_parse(cwd, "MERGE_HEAD").is_some()
}

pub fn unmerged_files(cwd: &Path) -> Vec<String> {
    lines(&git(cwd, &["diff", "--name-only", "--diff-filter=U"]).stdout_text())
}

/// Concludes the merge in progress, letting rerere record its resolution.
pub fn commit_merge(cwd: &Path, message: &str) -> Result<String> {
    must_with(cwd, &["commit", "--no-verify", "-m", message], &rerere())?;
    must_with(cwd, &["rev-parse", "HEAD"], &GitOpts::default())
}

/// `refs` merged onto `base` in the object database only: whether it is
/// clean, the conflicted files, and the result tree.
fn merge_tree(cwd: &Path, base: &str, r#ref: &str) -> Result<(bool, Vec<String>, String)> {
    let out = git(
        cwd,
        &[
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            base,
            r#ref,
        ],
    );
    if out.code != Some(0) && out.code != Some(1) {
        return Err(Error::msg(format!(
            "git merge-tree failed: {}",
            out.stderr_text().trim()
        )));
    }
    // The first line is the tree; the conflicted files follow.
    let mut all = lines(&out.stdout_text()).into_iter();
    let tree = all.next().unwrap_or_default();
    let clean = out.success();
    let mut files: Vec<String> = Vec::new();
    if !clean {
        for f in all {
            if !files.contains(&f) {
                files.push(f);
            }
        }
    }
    Ok((clean, files, tree))
}

/// The result of a merge in the object database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeResult {
    pub clean: bool,
    pub files: Vec<String>,
    /// The merge commit, for a clean result of [`merge_onto`].
    pub commit: Option<String>,
}

/// Whether `ref` merges cleanly onto `base`, without touching the working tree.
pub fn merge_tree_check(cwd: &Path, base: &str, r#ref: &str) -> Result<MergeResult> {
    let (clean, files, _) = merge_tree(cwd, base, r#ref)?;
    Ok(MergeResult {
        clean,
        files,
        commit: None,
    })
}

/// `ref` merged onto `base` without a working tree, index or ref change (spec
/// 003, FR-013): a clean result becomes an unreachable commit later merges can
/// build on, made with a fixed identity so no configured user is needed.
pub fn merge_onto(cwd: &Path, base: &str, r#ref: &str) -> Result<MergeResult> {
    let (clean, files, tree) = merge_tree(cwd, base, r#ref)?;
    if !clean {
        return Ok(MergeResult {
            clean,
            files,
            commit: None,
        });
    }
    let env = [
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
    ]
    .map(|k| (k.to_string(), "debaser".to_string()))
    .to_vec();
    let o = GitOpts {
        env,
        ..GitOpts::default()
    };
    let commit = must_with(
        cwd,
        &["commit-tree", &tree, "-p", base, "-p", r#ref, "-m", "debaser propose"],
        &o,
    )?;
    Ok(MergeResult {
        clean,
        files,
        commit: Some(commit),
    })
}

pub fn files_touched_by_merge(cwd: &Path, merge: &str) -> Vec<String> {
    lines(&git(cwd, &["diff", "--name-only", &format!("{merge}^1"), merge]).stdout_text())
}

/// Redoes a merge whose resolution was rejected: conflict markers back in
/// `files`, and anything rerere recorded for them forgotten so it never replays.
pub fn remerge(cwd: &Path, commit: &str, message: &str, files: &[String]) {
    git(
        cwd,
        &[
            "-c",
            "rerere.enabled=true",
            "-c",
            "rerere.autoUpdate=false",
            "merge",
            "--no-ff",
            "--no-edit",
            "-m",
            message,
            commit,
        ],
    );
    if !merge_in_progress(cwd) {
        return;
    }
    git(
        cwd,
        &with_files(&["-c", "rerere.enabled=true", "rerere", "forget", "--"], files),
    );
    git(cwd, &with_files(&["checkout", "-m", "--"], files));
    // Paths rerere replayed in the first merge were staged by autoUpdate; this
    // merge replays them without staging, so stage them again or every later
    // attempt is rejected as still unmerged.
    let replayed: Vec<String> = unmerged_files(cwd).into_iter().filter(|p| !files.contains(p)).collect();
    if !replayed.is_empty() {
        let mut args = vec!["add", "--"];
        args.extend(replayed.iter().map(String::as_str));
        git(cwd, &args);
    }
}

/// `head` followed by `files`, as git arguments.
fn with_files<'a>(head: &[&'a str], files: &'a [String]) -> Vec<&'a str> {
    head.iter().copied().chain(files.iter().map(String::as_str)).collect()
}

/// A merge or a rebase stopped at a conflict.
pub fn conflict_in_progress(cwd: &Path) -> bool {
    merge_in_progress(cwd) || rev_parse(cwd, "REBASE_HEAD").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;

    #[test]
    fn merge_onto_merges_in_the_object_database_only_clean_results_become_unreachable_commits_refs_stay() {
        let r = Repo::new("merge");
        r.write("a.txt", "a\n");
        r.write("b.txt", "b\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        let branch = |name: &str, file: &str, text: &str| {
            r.run(&["checkout", "-q", "-b", name, "main"]);
            r.write(file, text);
            r.run(&["commit", "-q", "-am", name]);
        };
        branch("one", "a.txt", "one\n");
        branch("two", "b.txt", "two\n");
        branch("clash", "a.txt", "clash\n");
        r.run(&["checkout", "-q", "main"]);
        // No identity: commit-tree must not need one.
        r.run(&["config", "--unset", "user.name"]);
        r.run(&["config", "--unset", "user.email"]);
        let refs = r.run(&["for-each-ref"]);
        let status = r.run(&["status", "--porcelain"]);
        let one = merge_onto(&r.dir, "main", "one").unwrap();
        assert!(one.clean);
        let commit = one.commit.clone().unwrap();
        assert_eq!(commit.len(), 40);
        assert!(commit.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(
            r.run(&["rev-parse", &format!("{commit}^1"), &format!("{commit}^2")]),
            format!("{}\n{}", r.run(&["rev-parse", "main"]), r.run(&["rev-parse", "one"]))
        );
        // Later merges build on the result.
        let both = merge_onto(&r.dir, &commit, "two").unwrap();
        assert!(both.clean);
        let c2 = both.commit.unwrap();
        assert_eq!(
            r.run(&["show", &format!("{c2}:a.txt"), &format!("{c2}:b.txt")]),
            "one\ntwo"
        );
        assert_eq!(
            merge_onto(&r.dir, &commit, "clash").unwrap(),
            MergeResult {
                clean: false,
                files: vec!["a.txt".into()],
                commit: None
            }
        );
        assert_eq!(r.run(&["for-each-ref"]), refs);
        assert_eq!(r.run(&["status", "--porcelain"]), status);
    }
}
