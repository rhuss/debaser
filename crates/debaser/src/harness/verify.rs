//! Whether a harness call did its job (port of `src/harness/verify.ts`).

use std::path::Path;

use crate::core::errors::Result;
use crate::core::json::js_number_string;
use crate::git::git::{git, must, rev_parse};
use crate::git::merge::{conflict_in_progress, unmerged_files};
use crate::git::snapshot::{Snapshot, changed_since};
use crate::harness::invoke::Call;
use crate::run::leftover::Leftovers;

/// A call's verdict. A rejected call is `broken` when it exited non-zero (or
/// its stream reported a failure) without an acceptable result: a harness that
/// fails to start fails the same way on the next attempt, so its tries end at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Ok { files: Vec<String> },
    Rejected { reason: String, broken: bool },
}

impl Verdict {
    pub fn ok(&self) -> bool {
        matches!(self, Verdict::Ok { .. })
    }

    /// Why it was rejected; `""` for an accepted call.
    pub fn reason(&self) -> &str {
        match self {
            Verdict::Ok { .. } => "",
            Verdict::Rejected { reason, .. } => reason,
        }
    }

    pub fn broken(&self) -> bool {
        matches!(self, Verdict::Rejected { broken: true, .. })
    }

    /// The verdict as a recorded call's outcome: `ok`, and the reason of a rejection.
    pub fn outcome(&self) -> (bool, Option<String>) {
        match self {
            Verdict::Ok { .. } => (true, None),
            Verdict::Rejected { reason, .. } => (false, Some(reason.clone())),
        }
    }
}

pub const CHANGED_NOTHING: &str = "it changed nothing";
/// How a rejection for debaser's timeout starts (`it timed out after 900s`).
pub const TIMED_OUT: &str = "it timed out after ";
/// How a rejection for a failing exit starts (`it exited 1: <tail>`).
pub const EXITED: &str = "it exited ";
/// How a rebase stop's problem names a harness that failed to run.
pub const HARNESS_DOWN: &str = "the harness failed to run: ";

fn no(reason: impl Into<String>) -> Verdict {
    Verdict::Rejected {
        reason: reason.into(),
        broken: false,
    }
}

fn marker(line: &str) -> bool {
    line.starts_with("<<<<<<< ") || line.starts_with(">>>>>>> ") || line == "======="
}

/// Whether the harness resolved the conflict (FR-019, FR-035a): the merge or
/// rebase is still in progress, HEAD is unchanged, no markers remain and only
/// the conflicted files changed. On success the files are staged.
pub fn accept_conflict(
    repo: &Path,
    files: &[String],
    head: &str,
    before: &Snapshot,
    exclude: &[String],
) -> Result<Verdict> {
    if rev_parse(repo, "HEAD").as_deref() != Some(head) {
        return Ok(no("it committed"));
    }
    if !conflict_in_progress(repo) {
        return Ok(no("it ended the merge or rebase"));
    }
    let outside: Vec<String> = changed_since(repo, before, exclude)
        .into_iter()
        .filter(|p| !files.contains(p))
        .collect();
    if !outside.is_empty() {
        return Ok(no(format!(
            "it changed files outside the conflict: {}",
            outside.join(", ")
        )));
    }
    for file in files {
        let path = repo.join(file);
        if path.exists() && String::from_utf8_lossy(&std::fs::read(&path)?).split('\n').any(marker) {
            return Ok(no(format!("conflict markers remain in {file}")));
        }
    }
    let mut args = vec!["add", "-A", "--"];
    args.extend(files.iter().map(String::as_str));
    must(repo, &args)?;
    let left = unmerged_files(repo);
    if !left.is_empty() {
        return Ok(no(format!("still unmerged: {}", left.join(", "))));
    }
    Ok(Verdict::Ok { files: files.to_vec() })
}

/// Whether the harness changed anything for a fix (FR-020); a commit it made
/// is undone with its changes kept, so debaser commits them itself.
/// Temporary files of the build never count.
pub fn accept_fix(
    repo: &Path,
    head: &str,
    before: &Snapshot,
    exclude: &[String],
    leftovers: &Leftovers,
) -> Result<Verdict> {
    if rev_parse(repo, "HEAD").as_deref() != Some(head) {
        must(repo, &["reset", "--quiet", "--soft", head])?;
    }
    let changed: Vec<String> = changed_since(repo, before, exclude)
        .into_iter()
        .filter(|p| !leftovers.matches(p))
        .collect();
    // An untracked file the harness deleted is gone without a trace in git:
    // `git add` refuses its path, and there is nothing to commit for it.
    let indexed: Vec<String> = if changed.is_empty() {
        Vec::new()
    } else {
        let mut args = vec!["ls-files", "-z", "--"];
        args.extend(changed.iter().map(String::as_str));
        // `must` trims, which only ever drops whitespace no path ends with here.
        must(repo, &args)?.split('\0').map(String::from).collect()
    };
    let files: Vec<String> = changed
        .into_iter()
        .filter(|p| repo.join(p).exists() || indexed.contains(p))
        .collect();
    Ok(if files.is_empty() {
        no(CHANGED_NOTHING)
    } else {
        Verdict::Ok { files }
    })
}

/// The verdict on a finished call: a timeout, or `accept`'s verdict on what
/// it left. A rejected call that exited non-zero, or whose stream reported a
/// failure, is reported by that instead and is `broken`.
pub fn judge(call: &Call, timeout_seconds: f64, accept: impl FnOnce() -> Result<Verdict>) -> Result<Verdict> {
    if call.timed_out {
        return Ok(no(format!("{TIMED_OUT}{}s", js_number_string(timeout_seconds))));
    }
    let verdict = accept()?;
    if verdict.ok() {
        return Ok(verdict);
    }
    if let Some(code) = call.code.filter(|c| *c != 0) {
        let tail = if call.tail.is_empty() {
            String::new()
        } else {
            format!(": {}", call.tail)
        };
        return Ok(Verdict::Rejected {
            reason: format!("{EXITED}{code}{tail}"),
            broken: true,
        });
    }
    if let Some(failed) = call.failed.as_ref().filter(|f| !f.is_empty()) {
        return Ok(Verdict::Rejected {
            reason: failed.clone(),
            broken: true,
        });
    }
    Ok(verdict)
}

/// Undoes what a rejected attempt changed: back to `head`, without files it created.
pub fn discard(repo: &Path, head: &str, before: &Snapshot, exclude: &[String]) -> Result<()> {
    let created: Vec<String> = changed_since(repo, before, exclude)
        .into_iter()
        .filter(|p| !before.contains_key(p))
        .collect();
    git(repo, &["merge", "--abort"]);
    must(repo, &["reset", "--quiet", "--hard", head])?;
    for path in created {
        if !git(repo, &["cat-file", "-e", &format!("HEAD:{path}")]).success() {
            let _ = std::fs::remove_file(repo.join(&path));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::head;
    use crate::git::git::tests::Repo;
    use crate::git::snapshot::snapshot;

    fn repo(tag: &str) -> Repo {
        let repo = Repo::new(tag);
        repo.write("a.txt", "a\n");
        repo.run(&["add", "."]);
        repo.run(&["commit", "-q", "-m", "init"]);
        repo
    }

    fn fix(repo: &Repo, h: &str, before: &Snapshot) -> Verdict {
        accept_fix(&repo.dir, h, before, &[], &Leftovers::default()).unwrap()
    }

    #[test]
    fn a_fix_that_deletes_an_untracked_file_leaves_that_file_out_of_what_is_staged() {
        let repo = repo("verify-untracked");
        repo.write("leftover.json", "{}\n");
        let h = head(&repo.dir).unwrap();
        let before = snapshot(&repo.dir);
        // The harness deletes the untracked file and fixes a tracked one.
        std::fs::remove_file(repo.dir.join("leftover.json")).unwrap();
        repo.write("a.txt", "fixed\n");
        let verdict = fix(&repo, &h, &before);
        assert_eq!(
            verdict,
            Verdict::Ok {
                files: vec!["a.txt".into()]
            }
        );
        must(&repo.dir, &["add", "-A", "--", "a.txt"]).unwrap();
    }

    #[test]
    fn a_fix_that_only_deletes_an_untracked_file_changed_nothing() {
        let repo = repo("verify-nothing");
        repo.write("leftover.json", "{}\n");
        let h = head(&repo.dir).unwrap();
        let before = snapshot(&repo.dir);
        std::fs::remove_file(repo.dir.join("leftover.json")).unwrap();
        assert_eq!(fix(&repo, &h, &before), no("it changed nothing"));
    }

    #[test]
    fn a_file_the_harness_committed_and_then_deleted_still_has_its_deletion_staged() {
        let repo = repo("verify-committed");
        let h = head(&repo.dir).unwrap();
        let before = snapshot(&repo.dir);
        repo.write("new.txt", "new\n");
        repo.run(&["add", "new.txt"]);
        repo.run(&["commit", "-q", "-m", "harness commit"]);
        std::fs::remove_file(repo.dir.join("new.txt")).unwrap();
        let verdict = fix(&repo, &h, &before);
        assert_eq!(
            verdict,
            Verdict::Ok {
                files: vec!["new.txt".into()]
            }
        );
        must(&repo.dir, &["add", "-A", "--", "new.txt"]).unwrap();
        assert_eq!(must(&repo.dir, &["diff", "--cached", "--name-only"]).unwrap(), "");
    }

    #[test]
    fn temporary_build_files_are_never_part_of_a_fix() {
        let repo = repo("verify-leftover");
        let h = head(&repo.dir).unwrap();
        let before = snapshot(&repo.dir);
        repo.write(".f00.bun-build", "x");
        repo.write("out.tmp", "x");
        let leftovers = Leftovers::new(&["*.tmp".to_string()]);
        assert_eq!(
            accept_fix(&repo.dir, &h, &before, &[], &leftovers).unwrap(),
            no("it changed nothing")
        );
    }

    fn conflict(repo: &Repo) -> Vec<String> {
        repo.run(&["checkout", "-q", "-b", "side"]);
        repo.write("a.txt", "side\n");
        repo.run(&["commit", "-q", "-am", "side"]);
        repo.run(&["checkout", "-q", "-"]);
        repo.write("a.txt", "main\n");
        repo.run(&["commit", "-q", "-am", "main"]);
        git(&repo.dir, &["merge", "--no-edit", "side"]);
        unmerged_files(&repo.dir)
    }

    #[test]
    fn a_conflict_resolution_is_accepted_only_without_markers_commits_or_files_outside() {
        let repo = repo("verify-conflict");
        let files = conflict(&repo);
        assert_eq!(files, vec!["a.txt".to_string()]);
        let h = head(&repo.dir).unwrap();
        let before = snapshot(&repo.dir);
        let accept = || accept_conflict(&repo.dir, &files, &h, &before, &[]).unwrap();
        assert_eq!(accept(), no("conflict markers remain in a.txt"));
        repo.write("b.txt", "extra\n");
        assert_eq!(accept(), no("it changed files outside the conflict: b.txt"));
        std::fs::remove_file(repo.dir.join("b.txt")).unwrap();
        repo.write("a.txt", "both\n");
        assert_eq!(
            accept(),
            Verdict::Ok {
                files: vec!["a.txt".into()]
            }
        );
        assert!(unmerged_files(&repo.dir).is_empty());
        repo.run(&["commit", "-q", "--no-edit"]);
        assert_eq!(
            accept_conflict(&repo.dir, &files, &h, &before, &[]).unwrap(),
            no("it committed")
        );
    }

    #[test]
    fn a_rejected_attempt_is_discarded_back_to_the_head_without_its_new_files() {
        let repo = repo("verify-discard");
        let files = conflict(&repo);
        let h = head(&repo.dir).unwrap();
        let before = snapshot(&repo.dir);
        repo.write("a.txt", "half\n");
        repo.write("scratch.txt", "new\n");
        discard(&repo.dir, &h, &before, &[]).unwrap();
        assert_eq!(head(&repo.dir).unwrap(), h);
        assert!(!repo.dir.join("scratch.txt").exists());
        assert_eq!(std::fs::read_to_string(repo.dir.join("a.txt")).unwrap(), "main\n");
        assert!(!conflict_in_progress(&repo.dir));
        let _ = files;
    }

    fn call(timed_out: bool, code: Option<i32>, tail: &str, failed: Option<&str>) -> Call {
        Call {
            timed_out,
            code,
            tail: tail.into(),
            log: "log".into(),
            usage: None,
            failed: failed.map(String::from),
            not_executable: false,
        }
    }

    #[test]
    fn a_timeout_or_a_broken_call_decides_the_verdict_over_what_it_left() {
        let nothing = || Ok(no(CHANGED_NOTHING));
        let fine = || {
            Ok(Verdict::Ok {
                files: vec!["a".into()],
            })
        };
        assert_eq!(
            judge(&call(true, None, "", None), 900.0, fine).unwrap(),
            no("it timed out after 900s")
        );
        assert!(judge(&call(false, Some(1), "x", None), 900.0, fine).unwrap().ok());
        assert_eq!(
            judge(&call(false, Some(127), "not found", None), 1.5, nothing).unwrap(),
            Verdict::Rejected {
                reason: "it exited 127: not found".into(),
                broken: true
            }
        );
        assert_eq!(
            judge(&call(false, Some(2), "", None), 1.5, nothing).unwrap().reason(),
            "it exited 2"
        );
        assert_eq!(
            judge(&call(false, Some(0), "", Some("stopReason: error")), 1.5, nothing).unwrap(),
            Verdict::Rejected {
                reason: "stopReason: error".into(),
                broken: true
            }
        );
        assert_eq!(
            judge(&call(false, None, "not executable", None), 1.5, nothing).unwrap(),
            no(CHANGED_NOTHING)
        );
    }
}
