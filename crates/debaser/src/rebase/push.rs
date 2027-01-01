//! Lease-protected pushes of rebased branches and the lines that report them
//! (port of `push`, `lines` and `pushCommand` in
//! `src/rebase/rebase.ts`, re-exported by `src/rebase/push.ts`; FR-033): a
//! refused push keeps the remote copy and its log, a branch not pushed yet
//! stays pending and is offered again.

use std::path::Path;

use crate::core::errors::Result;
use crate::core::patchlist::{PatchList, Substitution};
use crate::core::runstate::{BranchPush, PushOutcome, RebaseHow, RebaseOutcome, RebaseResult};
use crate::git::git::{delete_ref, git, rev_parse};
use crate::git::refs::{self, Old, RefUpdate, update_refs};
use crate::git::remotes::{push_with_lease, without_credentials};
use crate::plugins::sources::github::slug;
use crate::plugins::sources::parse::display;
use crate::rebase::rebase::result_of;
use crate::rebase::select::{Selection, origin_push_url};
use crate::views::names::Names;

/// Pushes each rebased branch to origin with its lease; a pushed branch drops
/// its backup and its entry in the record of agent fixes in debaser's
/// directory `dir`. A refusal keeps git's output in the report's `rebase/`.
/// Returns the lines that report the pushes, each refusal with the command
/// that pushes the branch again (spec 013, FR-008). A branch whose agent
/// fixes are not accepted is never pushed: it is held, without a line
/// (FR-012, SC-003), whatever the caller let through.
pub fn push(
    repo: &Path,
    dir: &Path,
    report_dir: &str,
    results: &mut [&mut RebaseResult],
    published: Option<&str>,
    names: &Names,
    substitutes: &[&Substitution],
) -> Result<Vec<String>> {
    let (each, after) = push_each(repo, dir, report_dir, results, published, names, substitutes)?;
    Ok(each.into_iter().flatten().chain(after).collect())
}

/// [`push`] with the lines of each result apart, in the order of `results`
/// (none for a held branch), then the lines that follow them all (a record
/// that could not be updated).
pub fn push_each(
    repo: &Path,
    dir: &Path,
    report_dir: &str,
    results: &mut [&mut RebaseResult],
    published: Option<&str>,
    names: &Names,
    substitutes: &[&Substitution],
) -> Result<(Vec<Vec<String>>, Vec<String>)> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut after: Vec<String> = Vec::new();
    let mut done: Vec<String> = Vec::new();
    let mut logs: Vec<std::path::PathBuf> = Vec::new();
    let url = origin_push_url(repo)?;
    // `origin/<branch>` tracks the fork this pushes to only when origin
    // fetches from it too; without that, git's own push would update it.
    let tracked = git(repo, &["remote", "get-url", "origin"]).stdout_text().trim() == url;
    for r in results.iter_mut() {
        let mut lines: Vec<String> = Vec::new();
        if r.unaccepted_fixes().is_some() {
            r.push = Some(PushOutcome::Held);
            out.push(lines);
            continue;
        }
        // Never the published branch, however it got here (FR-016).
        if published == Some(r.branch.as_str()) {
            lines.push(format!(
                "  not pushed {}: it is the published branch",
                names.branch(&r.branch)
            ));
            out.push(lines);
            continue;
        }
        if substitutes
            .iter()
            .any(|copy| copy.branch == r.branch && without_credentials(&url) != copy.fork)
        {
            r.push = Some(PushOutcome::Refused);
            lines.push(format!(
                "  push of {} refused: origin no longer pushes to the recorded fork",
                names.branch(&r.branch)
            ));
            out.push(lines);
            continue;
        }
        let to = r.to.clone().unwrap_or_default();
        let pushed = push_with_lease(repo, &url, &r.branch, &to, &r.lease);
        if pushed.success() {
            r.push = Some(PushOutcome::Pushed);
            for name in [
                refs::rebase_backup(&r.branch),
                refs::rebased(&r.branch),
                refs::rebase_lease(&r.branch),
            ] {
                delete_ref(repo, &name);
            }
            // What origin holds now, so `status` doesn't read the old tip as a
            // divergence: the tool's record, and the tracking ref it prefers.
            let mut updates = vec![RefUpdate {
                name: refs::fork(&r.branch),
                value: to.clone(),
                old: Old::Any,
            }];
            if tracked {
                updates.push(RefUpdate {
                    name: format!("refs/remotes/origin/{}", r.branch),
                    value: to.clone(),
                    old: Old::Any,
                });
            }
            update_refs(repo, &updates);
            lines.push(format!("  pushed {} to origin", names.branch(&r.branch)));
            done.push(r.branch.clone());
            out.push(lines);
            continue;
        }
        r.push = Some(PushOutcome::Refused);
        let stderr = pushed.stderr_text();
        let text = if stderr.is_empty() {
            pushed.stdout_text()
        } else {
            stderr
        };
        let text = text.trim().to_string();
        // Branches whose names read the same as a file (`Fix/A`, `fix-a`) each keep their own log.
        let folder = Path::new(report_dir).join("rebase");
        let mut log = folder.join(format!("{}-push.log", slug(&r.branch)));
        let mut n = 2;
        while logs.contains(&log) {
            log = folder.join(format!("{}-{n}-push.log", slug(&r.branch)));
            n += 1;
        }
        logs.push(log.clone());
        // A log that cannot be written leaves the reason on the line: the
        // pushes that went through are still recorded below.
        let written = std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(&log, format!("$ {}\n{text}\n", push_command(r))));
        let shown = match written {
            Ok(()) => {
                let log = log.display().to_string();
                r.push_detail = Some(log.clone());
                format!(" ({log})")
            }
            Err(_) => String::new(),
        };
        lines.push(format!(
            "  push of {} refused: {}{shown}",
            names.branch(&r.branch),
            refusal_line(&text)
        ));
        lines.push(format!("  retry: {}", retry_command(&r.branch)));
        out.push(lines);
    }
    // Pushed fixes wait for nothing more. A record that cannot be written
    // keeps the entry, accepted: a later rebase carries it, accepted, or
    // asks about it again next to a new fix; it is never pushed unasked.
    if let Ok(mut record) = crate::rebase::fixes::load(dir)
        && done.iter().any(|b| record.branches.contains_key(b))
    {
        for b in &done {
            crate::rebase::fixes::forget(&mut record, b);
        }
        if let Err(err) = crate::rebase::fixes::save(dir, &record) {
            after.push(format!(
                "  warning: cannot update {}: {err}",
                crate::core::paths::Paths::new(dir).fixes().display()
            ));
        }
    }
    Ok((out, after))
}

/// Pushes the build branch `branch` to origin as `build --push` does, with
/// `--force-with-lease` (spec 013, research R6): its commit `at` when given
/// (the tip `debaser push` planned, so a branch moved meanwhile is never
/// pushed), else what it holds. Git's whole output goes to `log` only when
/// the push fails. The target is the full ref, so a tag of the same name on
/// origin is never taken for the branch.
pub fn push_build(repo: &Path, branch: &str, at: Option<&str>, log: &Path) -> BranchPush {
    let tip = match at {
        Some(at) => at.to_string(),
        None => rev_parse(repo, &format!("refs/heads/{branch}")).unwrap_or_default(),
    };
    let source = match at {
        Some(at) => at.to_string(),
        None => format!("refs/heads/{branch}"),
    };
    let refspec = format!("{source}:refs/heads/{branch}");
    let out = git(repo, &["push", "--force-with-lease", "origin", &refspec]);
    if out.success() {
        return BranchPush {
            pushed: true,
            tip,
            reason: None,
            log: None,
        };
    }
    let stderr = out.stderr_text();
    let text = if stderr.is_empty() { out.stdout_text() } else { stderr };
    let text = text.trim().to_string();
    let command = format!("git push --force-with-lease origin {}", word(&refspec));
    let written = log
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(log, format!("$ {command}\n{text}\n")));
    // Git names a commit it was given by its id: the branch, as for a push by name.
    let reason = match at {
        Some(at) => refusal_line(&text).replace(at, branch),
        None => refusal_line(&text),
    };
    BranchPush {
        pushed: false,
        tip,
        reason: Some(reason),
        log: written.ok().map(|()| log.display().to_string()),
    }
}

/// The build branch's tip when it waits for a push (research R6, FR-009):
/// `refs/debaser/unpushed_build` exists, the branch still holds it, and
/// origin's tracking ref does not (the push has not happened since). Refs
/// are read through `commit`, a snapshot's lookup in `status`.
pub fn build_waiting(commit: impl Fn(&str) -> Option<String>, branch: &str) -> Option<String> {
    let tip = commit(&refs::unpushed_build())?;
    let at = commit(&format!("refs/heads/{branch}"))?;
    let on_origin = commit(&format!("refs/remotes/origin/{branch}"));
    (at == tip && on_origin.as_deref() != Some(tip.as_str())).then_some(tip)
}

/// The own branches whose rebase waits for a push, as `debaser push` pushes
/// them and `status` counts them (research R9): the pending results of
/// `sel`, and its pending targets (a pending branch behind upstream again)
/// as results that push what the branch holds, in `list`'s order.
pub fn waiting(sel: &Selection, list: &PatchList) -> Vec<RebaseResult> {
    let mut out: Vec<RebaseResult> = sel
        .results
        .iter()
        .filter(|r| r.pending == Some(true))
        .cloned()
        .collect();
    out.extend(sel.targets.iter().filter(|t| t.pending == Some(true)).map(|t| {
        // As `select` turns a pending branch it does not rebase into a result.
        let mut r = result_of(t, RebaseOutcome::Current, Some("rebased earlier; push pending".into()));
        r.to = Some(t.from.clone());
        r.pending = Some(true);
        r
    }));
    let at = |r: &RebaseResult| {
        list.patches
            .iter()
            .position(|p| display(&p.source) == r.patch)
            .unwrap_or(usize::MAX)
    };
    out.sort_by_key(at);
    out
}

/// Records whether the build branch waits for a push (research R6): the tip
/// whose push failed under `refs/debaser/unpushed_build`; without a failed
/// push (pushed, or a build without `--push`), no such ref.
pub fn record_build_push(repo: &Path, push: Option<&BranchPush>) {
    match push.filter(|p| !p.pushed && !p.tip.is_empty()) {
        Some(p) => {
            update_refs(
                repo,
                &[RefUpdate {
                    name: refs::unpushed_build(),
                    value: p.tip.clone(),
                    old: Old::Any,
                }],
            );
        }
        None => {
            delete_ref(repo, &refs::unpushed_build());
        }
    }
}

/// Git's refusal line of a refused own push, read from its log (whose first
/// line is the command); `None` when the log cannot be read.
pub fn push_reason(r: &RebaseResult) -> Option<String> {
    let text = std::fs::read_to_string(r.push_detail.as_deref()?).ok()?;
    let reason = refusal_line(text.split_once('\n').map_or("", |(_, rest)| rest));
    (!reason.is_empty()).then_some(reason)
}

/// Git's refusal or error line in a push's output (research R3): the first
/// line starting with `!`, `error:` or `fatal:` that is not git's "failed to
/// push some refs", else the last line; trimmed. Two pushes refused for the
/// same reason give the same line, once the branch name is left out.
pub fn refusal_line(text: &str) -> String {
    let text = text.trim();
    let why = text.split('\n').find(|line| {
        let refusal = line.trim_start().starts_with('!') || line.starts_with("error:") || line.starts_with("fatal:");
        refusal && !line.contains("failed to push some refs")
    });
    // A remote's words reach the terminal as text, never as escape codes.
    crate::live::term::printable(why.unwrap_or_else(|| text.split('\n').next_back().unwrap_or("")).trim())
}

/// A commit's first seven characters.
fn short7(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// The command that pushes a branch waiting for a push (spec 013, FR-008):
/// `debaser push <b>`, which keeps the lease and the record of its fixes.
pub fn retry_command(branch: &str) -> String {
    format!("debaser push {}", word(branch))
}

/// The undo command while the backup exists; a push removed it.
fn undo_hint(r: &RebaseResult) -> String {
    if r.push == Some(PushOutcome::Pushed) {
        return String::new();
    }
    let undo = if r.created == Some(true) {
        format!("git branch -D {}", word(&r.branch))
    } else {
        format!(
            "git branch -f {} {}",
            word(&r.branch),
            word(&refs::rebase_backup(&r.branch))
        )
    };
    format!("; undo: {undo}")
}

fn how_word(how: Option<RebaseHow>) -> &'static str {
    match how {
        Some(RebaseHow::Clean) => "clean",
        Some(RebaseHow::Rerere) => "rerere",
        Some(RebaseHow::Harness) => "harness",
        Some(RebaseHow::User) => "user",
        None => "undefined",
    }
}

/// One line per own patch: what happened, how to undo it, flaky checks and
/// the push. Without `current`, branches that were already current are left
/// out. A move to origin's copy, an older copy that was not moved and a
/// divergence are stated once, in the end block with what to do about them
/// (spec 011, FR-013a; spec 013, FR-008).
pub fn lines(results: &[RebaseResult], current: bool, names: &Names) -> Vec<String> {
    results
        .iter()
        .filter(|r| current || r.outcome != RebaseOutcome::Current || r.pending == Some(true))
        .map(|r| line_of(r, names))
        .collect()
}

/// A rebase result's own line.
fn line_of(r: &RebaseResult, names: &Names) -> String {
    let pushed = match r.push {
        Some(PushOutcome::Pushed) => "; pushed",
        Some(PushOutcome::Refused) => "; push refused",
        // Held for review: not pushed, not refused; the fixes say why.
        Some(PushOutcome::Held) | None => "",
    };
    let flaky = match r.flaky.as_ref().filter(|f| !f.is_empty()) {
        Some(f) => format!(
            "; {} failed once and passed when run again, it may be flaky ({})",
            f.iter().map(|x| x.step.as_str()).collect::<Vec<_>>().join(", "),
            f.iter().map(|x| x.log.as_str()).collect::<Vec<_>>().join(", ")
        ),
        None => String::new(),
    };
    // Held for review on a rebased branch (FR-012); a review holds earlier
    // runs' fixes too (FR-012a). On a branch that wasn't rebased, this run's
    // tries only: the fixes it still holds are in the block.
    let fixed = if r.outcome == RebaseOutcome::Rebased {
        r.review.as_ref().map(|v| &v.fixes).or(r.fixes.as_ref())
    } else {
        r.fixes.as_ref()
    };
    // A branch pushed in this run put its new tip and its fixes on origin:
    // their ids link to their pages there (spec 013, FR-018, FR-019). The
    // old tip and the ids of a branch not pushed stay text.
    let on_origin = r.push == Some(PushOutcome::Pushed);
    let pushed_id = |sha: &str| {
        if on_origin && !sha.is_empty() {
            names.commit(sha, &short7(sha))
        } else {
            short7(sha)
        }
    };
    let fixes = match fixed.filter(|f| !f.is_empty()) {
        Some(f) => {
            let shown = f.iter().map(|c| pushed_id(c)).collect::<Vec<_>>().join(", ");
            if r.outcome != RebaseOutcome::Rebased {
                format!("; the harness's tries: {shown}")
            } else if r.review.as_ref().is_some_and(|v| v.accepted) {
                format!("; the agent fixed its checks in {shown} (accepted)")
            } else {
                format!("; the agent fixed its checks in {shown}, held for your review")
            }
        }
        None => String::new(),
    };
    let reason = r.reason.as_deref().unwrap_or("undefined");
    let patch = names.patch(&r.patch);
    match r.outcome {
        RebaseOutcome::Rebased => format!(
            "rebased {patch}: {} to {} ({}){fixes}{}{flaky}{pushed}",
            short7(&r.from),
            pushed_id(r.to.as_deref().unwrap_or("")),
            how_word(r.how),
            undo_hint(r)
        ),
        _ if r.pending == Some(true) => {
            format!("{patch}: rebased earlier, push pending{}{pushed}", undo_hint(r))
        }
        RebaseOutcome::Current => match r.reason.as_deref().filter(|x| !x.is_empty()) {
            Some(why) => format!("{patch}: current ({why})"),
            None => format!("{patch}: current"),
        },
        RebaseOutcome::Failed => format!("{patch}: not rebased: {reason}{fixes}{flaky}"),
        // `reason` stays self-contained for run.json; the path and command are the end block's.
        RebaseOutcome::Skipped if r.held.is_some() => format!(
            "{patch}: skipped: the local branch is an older copy of origin/{}{flaky}",
            r.branch
        ),
        RebaseOutcome::Skipped => format!("{patch}: skipped: {reason}{flaky}"),
    }
}

/// A branch name as a shell word, quoted when it needs it (`/^[\w./@+:-]+$/`).
pub fn word(text: &str) -> String {
    let bare = !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "_./@+:-".contains(c));
    if bare {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

/// The command that pushes a rebased branch whose push is still due.
pub fn push_command(r: &RebaseResult) -> String {
    format!(
        "git push --force-with-lease={} origin {}",
        word(&format!("refs/heads/{}:{}", r.branch, r.lease)),
        word(&format!(
            "{}:refs/heads/{}",
            r.to.as_deref().unwrap_or("null"),
            r.branch
        ))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rebase::select::skipped;

    #[test]
    fn the_refusal_line_is_gits_first_refusal_or_error_else_its_last_line() {
        let hook = "remote: refused for the test\nTo /w/fork.git\n ! [remote rejected] 1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b -> mine (pre-receive hook declined)\nerror: failed to push some refs to '/w/fork.git'\n";
        assert_eq!(
            refusal_line(hook),
            "! [remote rejected] 1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b -> mine (pre-receive hook declined)"
        );
        let agent = "sign_and_send_pubkey: signing failed: agent refused operation\ngit@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.";
        assert_eq!(refusal_line(agent), "fatal: Could not read from remote repository.");
        // Git's closing line names no reason: it is skipped.
        assert_eq!(
            refusal_line("error: failed to push some refs to 'x'\nerror: src refspec y does not match any"),
            "error: src refspec y does not match any"
        );
        // Without such a line, the last line.
        assert_eq!(refusal_line("one\ntwo  \n"), "two");
        assert_eq!(refusal_line(""), "");
    }

    /// Spec 013, FR-012, SC-003: a branch with unaccepted agent fixes is never
    /// pushed, whatever the caller let through; a pushed branch's fixes leave
    /// the record.
    #[test]
    fn unaccepted_fixes_are_held_and_a_pushed_branch_leaves_the_record() {
        use crate::core::runstate::Review;
        use crate::git::git::tests::Repo;
        use crate::git::remotes::remote_tip;
        use crate::rebase::fixes::{BranchFixes, Fix, Record, load, save};
        let r = Repo::new("push-held");
        let origin = r.dir.join("origin.git").display().to_string();
        r.run(&["init", "-q", "--bare", "-b", "main", &origin]);
        r.write(".gitignore", "origin.git/\ndebaser/\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "one"]);
        r.run(&["remote", "add", "origin", &origin]);
        let one = r.run(&["rev-parse", "HEAD"]);
        let dir = r.dir.join("debaser");
        let mut record = Record::default();
        for b in ["held", "accepted"] {
            record.branches.insert(
                b.into(),
                BranchFixes {
                    base: one.clone(),
                    fixes: vec![Fix {
                        commit: one.clone(),
                        subject: "fix".into(),
                        authored: 1,
                    }],
                    accepted: b == "accepted",
                },
            );
        }
        save(&dir, &record).unwrap();
        let with = |branch: &str, accepted: bool| {
            let mut x = skipped(branch, branch, &one, "", String::new());
            x.outcome = RebaseOutcome::Rebased;
            x.reason = None;
            x.to = Some(one.clone());
            x.review = Some(Review {
                fixes: vec![one.clone()],
                accepted,
                base: one.clone(),
                newest: true,
                worktree: None,
            });
            x
        };
        let (mut held, mut accepted) = (with("held", false), with("accepted", true));
        let report = r.dir.join("report").display().to_string();
        let lines = push(
            &r.dir,
            &dir,
            &report,
            &mut [&mut held, &mut accepted],
            None,
            &Names::plain(),
            &[],
        )
        .unwrap();
        assert_eq!(lines, ["  pushed accepted to origin"]);
        assert_eq!(
            (held.push, accepted.push),
            (Some(PushOutcome::Held), Some(PushOutcome::Pushed))
        );
        assert_eq!(remote_tip(&r.dir, &origin, "refs/heads/held"), Ok(String::new()));
        let left: Vec<String> = load(&dir).unwrap().branches.into_keys().collect();
        assert_eq!(left, ["held"]);
    }

    /// Spec 013, research R6: the build branch's push keeps git's whole
    /// output in its log when it fails, and the ref records the tip that
    /// waits until a later build pushes it or builds without `--push`.
    #[test]
    fn the_build_branchs_failed_push_is_logged_and_recorded_until_a_later_build() {
        use crate::git::git::tests::Repo;
        use std::os::unix::fs::PermissionsExt;
        let r = Repo::new("push-build");
        let origin = r.dir.join("origin.git");
        r.run(&["init", "-q", "--bare", "-b", "main", &origin.display().to_string()]);
        let hook = origin.join("hooks").join("pre-receive");
        std::fs::write(&hook, "#!/bin/sh\necho refused for the test\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        r.write(".gitignore", "origin.git/\nreport/\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "one"]);
        r.run(&["branch", "debaser"]);
        r.run(&["remote", "add", "origin", &origin.display().to_string()]);
        let tip = r.run(&["rev-parse", "debaser"]);
        let log = r.dir.join("report").join("push.log");
        let failed = push_build(&r.dir, "debaser", None, &log);
        assert_eq!(
            failed,
            BranchPush {
                pushed: false,
                tip: tip.clone(),
                reason: Some("! [remote rejected] debaser -> debaser (pre-receive hook declined)".into()),
                log: Some(log.display().to_string()),
            }
        );
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(
            text.starts_with("$ git push --force-with-lease origin refs/heads/debaser:refs/heads/debaser\n"),
            "{text}"
        );
        assert!(text.contains("refused for the test"), "{text}");
        record_build_push(&r.dir, Some(&failed));
        assert_eq!(rev_parse(&r.dir, &refs::unpushed_build()), Some(tip.clone()));
        // A later build without `--push` drops it.
        record_build_push(&r.dir, None);
        assert_eq!(rev_parse(&r.dir, &refs::unpushed_build()), None);
        // A push that goes through: no log, no ref.
        record_build_push(&r.dir, Some(&failed));
        std::fs::remove_file(&hook).unwrap();
        let _ = std::fs::remove_file(&log);
        let pushed = push_build(&r.dir, "debaser", Some(&tip), &log);
        assert_eq!(
            (pushed.pushed, &pushed.tip, &pushed.reason, &pushed.log),
            (true, &tip, &None, &None)
        );
        assert!(!log.exists());
        record_build_push(&r.dir, Some(&pushed));
        assert_eq!(rev_parse(&r.dir, &refs::unpushed_build()), None);
    }

    /// Research R6: the build branch waits while the ref names its tip, the
    /// branch still holds it and origin's tracking ref does not.
    #[test]
    fn the_build_branch_waits_only_at_the_recorded_tip_and_not_on_origin() {
        use crate::git::git::tests::Repo;
        let r = Repo::new("build-waiting");
        r.run(&["commit", "-q", "--allow-empty", "-m", "one"]);
        r.run(&["branch", "debaser"]);
        let tip = r.run(&["rev-parse", "debaser"]);
        let waits = || build_waiting(|name| rev_parse(&r.dir, name), "debaser");
        assert_eq!(waits(), None);
        r.run(&["update-ref", &refs::unpushed_build(), &tip]);
        assert_eq!(waits(), Some(tip.clone()));
        // Moved since its push failed: not waiting.
        r.run(&["commit", "-q", "--allow-empty", "-m", "two"]);
        r.run(&["branch", "-f", "debaser", "HEAD"]);
        assert_eq!(waits(), None);
        r.run(&["branch", "-f", "debaser", &tip]);
        assert_eq!(waits(), Some(tip.clone()));
        // Pushed another way: origin's copy holds it.
        r.run(&["update-ref", "refs/remotes/origin/debaser", &tip]);
        assert_eq!(waits(), None);
    }

    /// Research R9: pending results and pending targets, in the list's order,
    /// a target pushing what the branch holds.
    #[test]
    fn what_waits_is_every_pending_result_and_target_in_list_order() {
        use crate::core::patchlist::{Patch, Source, Upstream, create};
        use crate::core::runstate::RebaseTarget;
        let mut list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        list.patches = ["a", "b", "c"]
            .iter()
            .map(|n| Patch {
                source: Source::Branch { name: n.to_string() },
                description: String::new(),
                added: "2026-12-13".into(),
                substitution: None,
                pin: None,
                acceptance: None,
            })
            .collect();
        let mut pending = skipped("c", "c", &"1".repeat(40), "", String::new());
        pending.outcome = RebaseOutcome::Current;
        pending.to = Some("1".repeat(40));
        pending.pending = Some(true);
        let current = skipped("b", "b", &"2".repeat(40), "", String::new());
        let target = |name: &str, pending: Option<bool>| RebaseTarget {
            patch: name.into(),
            branch: name.into(),
            from: "3".repeat(40),
            lease: "4".repeat(40),
            local: Some("3".repeat(40)),
            conflicts: false,
            worktree: None,
            pending,
            replaced: None,
        };
        let sel = Selection {
            targets: vec![target("a", Some(true)), target("x", None)],
            results: vec![pending, current],
            note: None,
        };
        let got = waiting(&sel, &list);
        let shown: Vec<(&str, Option<&str>, &str)> = got
            .iter()
            .map(|r| (r.branch.as_str(), r.to.as_deref(), r.lease.as_str()))
            .collect();
        let (one, three, four) = ("1".repeat(40), "3".repeat(40), "4".repeat(40));
        assert_eq!(
            shown,
            [
                ("a", Some(three.as_str()), four.as_str()),
                ("c", Some(one.as_str()), "")
            ]
        );
        assert!(got.iter().all(|r| r.pending == Some(true)));
    }

    #[test]
    fn a_push_command_quotes_only_what_the_shell_needs() {
        let mut r = skipped("mine", "mine", "a", "b", String::new());
        r.to = Some("c".into());
        assert_eq!(
            push_command(&r),
            "git push --force-with-lease=refs/heads/mine:b origin c:refs/heads/mine"
        );
        r.branch = "it's".into();
        assert_eq!(
            push_command(&r),
            "git push --force-with-lease='refs/heads/it'\\''s:b' origin 'c:refs/heads/it'\\''s'"
        );
        assert_eq!(word("a=b"), "'a=b'");
    }

    /// The selection never picks the published branch, but a run stopped
    /// before the publish target was set keeps the targets it selected then:
    /// `continue` must still not push it (FR-016).
    #[test]
    fn the_published_branch_is_never_pushed_however_it_got_here() {
        use crate::git::git::tests::Repo;
        use crate::git::remotes::remote_tip;
        let r = Repo::new("push-published");
        let origin = r.dir.join("origin.git").display().to_string();
        r.run(&["init", "-q", "--bare", "-b", "main", &origin]);
        r.write(".gitignore", "origin.git/\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "one"]);
        r.run(&["remote", "add", "origin", &origin]);
        let one = r.run(&["rev-parse", "HEAD"]);
        let rebased = |branch: &str| {
            let mut x = skipped(branch, branch, &one, "", String::new());
            x.outcome = RebaseOutcome::Rebased;
            x.reason = None;
            x.to = Some(one.clone());
            x
        };
        let (mut release, mut mine) = (rebased("release"), rebased("mine"));
        let report = r.dir.join("report").display().to_string();
        let lines = push(
            &r.dir,
            &r.dir.join("debaser"),
            &report,
            &mut [&mut release, &mut mine],
            Some("release"),
            &Names::plain(),
            &[],
        )
        .unwrap();
        assert_eq!(
            lines,
            [
                "  not pushed release: it is the published branch",
                "  pushed mine to origin"
            ]
        );
        assert_eq!((release.push, mine.push), (None, Some(PushOutcome::Pushed)));
        assert_eq!(remote_tip(&r.dir, &origin, "refs/heads/release"), Ok(String::new()));
        assert_eq!(remote_tip(&r.dir, &origin, "refs/heads/mine"), Ok(one.clone()));
    }

    /// Two branches whose names give the same file name each keep their own
    /// refusal log, which the ending and the report read back.
    #[test]
    fn branches_with_the_same_log_name_keep_their_own_refusal_logs() {
        use crate::git::git::tests::Repo;
        use std::os::unix::fs::PermissionsExt;
        let r = Repo::new("push-logs");
        let origin = r.dir.join("origin.git");
        r.run(&["init", "-q", "--bare", "-b", "main", &origin.display().to_string()]);
        let hook = origin.join("hooks").join("pre-receive");
        std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        r.write(".gitignore", "origin.git/\nreport/\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "one"]);
        r.run(&["remote", "add", "origin", &origin.display().to_string()]);
        let one = r.run(&["rev-parse", "HEAD"]);
        let refused = |branch: &str| {
            let mut x = skipped(branch, branch, &one, "", String::new());
            x.outcome = RebaseOutcome::Rebased;
            x.reason = None;
            x.to = Some(one.clone());
            x
        };
        let (mut a, mut b) = (refused("Fix/A"), refused("fix-a"));
        let report = r.dir.join("report").display().to_string();
        push(
            &r.dir,
            &r.dir.join("debaser"),
            &report,
            &mut [&mut a, &mut b],
            None,
            &Names::plain(),
            &[],
        )
        .unwrap();
        let (la, lb) = (a.push_detail.clone().unwrap(), b.push_detail.clone().unwrap());
        assert_ne!(la, lb);
        for (log, branch) in [(&la, "Fix/A"), (&lb, "fix-a")] {
            let text = std::fs::read_to_string(log).unwrap();
            assert!(text.contains(&format!("refs/heads/{branch}")), "{text}");
        }
    }

    /// Spec 013, FR-008: a refusal names git's refusal line and the log, and
    /// the command that pushes the branch again is `debaser push <b>`.
    #[test]
    fn a_refused_push_names_its_reason_and_log_and_retries_with_debaser_push() {
        use crate::git::git::tests::Repo;
        let r = Repo::new("push-refused");
        let origin = r.dir.join("origin.git");
        r.run(&["init", "-q", "--bare", "-b", "main", &origin.display().to_string()]);
        let hook = origin.join("hooks").join("pre-receive");
        std::fs::write(&hook, "#!/bin/sh\necho refused for the test\nexit 1\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        r.write(".gitignore", "origin.git/\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "one"]);
        r.run(&["remote", "add", "origin", &origin.display().to_string()]);
        let one = r.run(&["rev-parse", "HEAD"]);
        let mut mine = skipped("it's", "it's", &one, "", String::new());
        mine.outcome = RebaseOutcome::Rebased;
        mine.reason = None;
        mine.to = Some(one.clone());
        let report = r.dir.join("report").display().to_string();
        let lines = push(
            &r.dir,
            &r.dir.join("debaser"),
            &report,
            &mut [&mut mine],
            None,
            &Names::plain(),
            &[],
        )
        .unwrap();
        let log = format!("{report}/rebase/it-s-push.log");
        assert_eq!(
            lines,
            [
                format!(
                    "  push of it's refused: ! [remote rejected] {one} -> it's (pre-receive hook declined) ({log})"
                ),
                "  retry: debaser push 'it'\\''s'".to_string(),
            ]
        );
        assert_eq!(mine.push, Some(PushOutcome::Refused));
        assert_eq!(mine.push_detail.as_deref(), Some(log.as_str()));
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.starts_with(&format!("$ {}\n", push_command(&mine))), "{text}");
        assert!(text.contains("refused for the test"), "{text}");
        assert_eq!(retry_command("mine"), "debaser push mine");
    }

    #[test]
    fn each_own_patch_gets_one_line_with_its_undo_flaky_checks_and_push() {
        use crate::core::runstate::FlakyStep;
        let mut rebased = skipped("mine", "mine", &"a".repeat(40), "", String::new());
        rebased.outcome = RebaseOutcome::Rebased;
        rebased.reason = None;
        rebased.to = Some("b".repeat(40));
        rebased.how = Some(RebaseHow::Harness);
        rebased.fixes = Some(vec!["c".repeat(40)]);
        rebased.flaky = Some(vec![FlakyStep {
            step: "test".into(),
            log: "/r/rebase/mine-test-flaky.log".into(),
        }]);
        let mut current = skipped("theirs", "theirs", "d", "", String::new());
        current.outcome = RebaseOutcome::Current;
        current.reason = None;
        let mut failed = skipped("other", "other", "e", "", "test fails on the rebased branch".into());
        failed.outcome = RebaseOutcome::Failed;
        let mut pushed = rebased.clone();
        pushed.push = Some(PushOutcome::Pushed);
        pushed.created = Some(true);
        let all = [rebased.clone(), current.clone(), failed.clone(), pushed];
        let names = Names::plain();
        assert_eq!(
            lines(&all, false, &names),
            vec![
                "rebased mine: aaaaaaa to bbbbbbb (harness); the agent fixed its checks in ccccccc, held for your review; undo: git branch -f mine refs/debaser/rebase-backup/mine; test failed once and passed when run again, it may be flaky (/r/rebase/mine-test-flaky.log)".to_string(),
                "other: not rebased: test fails on the rebased branch".into(),
                "rebased mine: aaaaaaa to bbbbbbb (harness); the agent fixed its checks in ccccccc, held for your review; test failed once and passed when run again, it may be flaky (/r/rebase/mine-test-flaky.log); pushed".into(),
            ]
        );
        assert_eq!(lines(&all[1..2], true, &names), vec!["theirs: current".to_string()]);
        // Spec 013: accepted fixes say so; a review names earlier runs' fixes
        // too; a failed rebase keeps the harness's tries.
        let mut accepted = rebased.clone();
        accepted.flaky = None;
        accepted.review = Some(crate::core::runstate::Review {
            fixes: vec!["d".repeat(40), "c".repeat(40)],
            accepted: true,
            base: "e".repeat(40),
            newest: true,
            worktree: None,
        });
        assert_eq!(
            lines(&[accepted.clone()], false, &names),
            [
                "rebased mine: aaaaaaa to bbbbbbb (harness); the agent fixed its checks in ddddddd, ccccccc (accepted); undo: git branch -f mine refs/debaser/rebase-backup/mine"
            ]
        );
        accepted.review.as_mut().unwrap().accepted = false;
        accepted.push = Some(PushOutcome::Held);
        assert_eq!(
            lines(&[accepted], false, &names),
            [
                "rebased mine: aaaaaaa to bbbbbbb (harness); the agent fixed its checks in ddddddd, ccccccc, held for your review; undo: git branch -f mine refs/debaser/rebase-backup/mine"
            ]
        );
        let mut tried = failed.clone();
        tried.fixes = Some(vec!["c".repeat(40)]);
        assert_eq!(
            lines(&[tried], false, &names),
            ["other: not rebased: test fails on the rebased branch; the harness's tries: ccccccc"]
        );
    }

    /// Spec 013, FR-018, FR-019, research R11: the new tip of a branch pushed
    /// in the run and the agent's fixes pushed with it are on origin, so each
    /// id links to its commit page there: OSC 8 on a terminal, a Markdown link
    /// in report.md. The old tip, every id of a branch not pushed and every id
    /// without an origin page stay text; plain output has no escape code.
    #[test]
    fn a_pushed_branchs_tip_and_fixes_link_to_their_commits_on_origin() {
        use crate::core::patchlist::{Upstream, create};
        use crate::core::runstate::Review;
        use crate::live::term::link;
        use crate::views::names::NameMode;
        let list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        let (to, fix) = ("b".repeat(40), "c".repeat(40));
        let mut pushed = skipped("mine", "mine", &"a".repeat(40), "", String::new());
        pushed.outcome = RebaseOutcome::Rebased;
        pushed.reason = None;
        pushed.to = Some(to.clone());
        pushed.how = Some(RebaseHow::Harness);
        pushed.review = Some(Review {
            fixes: vec![fix.clone()],
            accepted: true,
            base: "e".repeat(40),
            newest: true,
            worktree: None,
        });
        pushed.push = Some(PushOutcome::Pushed);
        let page = |sha: &str| format!("https://github.com/me/widget/commit/{sha}");
        let markdown = Names::of_target(NameMode::Markdown, "github.com/me/widget", &list);
        assert_eq!(
            lines(std::slice::from_ref(&pushed), false, &markdown),
            [format!(
                "rebased mine: aaaaaaa to [bbbbbbb]({}) (harness); the agent fixed its checks in [ccccccc]({}) (accepted); pushed",
                page(&to),
                page(&fix)
            )]
        );
        let terminal = markdown.with_mode(NameMode::Terminal);
        assert_eq!(
            lines(std::slice::from_ref(&pushed), false, &terminal),
            [format!(
                "rebased mine: aaaaaaa to {} (harness); the agent fixed its checks in {} (accepted); pushed",
                link("bbbbbbb", Some(&page(&to)), true),
                link("ccccccc", Some(&page(&fix)), true)
            )]
        );
        let text =
            "rebased mine: aaaaaaa to bbbbbbb (harness); the agent fixed its checks in ccccccc (accepted); pushed";
        // Off a terminal: the ids alone, no escape code.
        let plain = markdown.with_mode(NameMode::Plain);
        let shown = lines(std::slice::from_ref(&pushed), false, &plain);
        assert_eq!(shown, [text]);
        assert!(!shown[0].contains('\x1b'), "{shown:?}");
        // Without an origin page: text in every mode.
        for mode in [NameMode::Markdown, NameMode::Terminal] {
            let names = Names::of_target(mode, "/tmp/fork", &list);
            assert_eq!(lines(std::slice::from_ref(&pushed), false, &names), [text]);
        }
        // Fixes of this run alone, without a review: linked once pushed.
        let mut tried = pushed.clone();
        tried.review = None;
        tried.fixes = Some(vec![fix.clone()]);
        assert!(
            lines(&[tried], false, &markdown)[0].contains(&format!("in [ccccccc]({})", page(&fix))),
            "a pushed fix of this run links to its commit"
        );
        // Not pushed (refused, held for review, not pushed yet) or not rebased: no link.
        let mut unpushed: Vec<RebaseResult> = [Some(PushOutcome::Refused), Some(PushOutcome::Held), None]
            .into_iter()
            .map(|push| {
                let mut r = pushed.clone();
                r.push = push;
                r
            })
            .collect();
        let mut failed = skipped("other", "other", "e", "", "test fails on the rebased branch".into());
        failed.outcome = RebaseOutcome::Failed;
        failed.fixes = Some(vec![fix.clone()]);
        unpushed.push(failed);
        for r in &unpushed {
            let want = lines(std::slice::from_ref(r), false, &plain);
            assert_eq!(lines(std::slice::from_ref(r), false, &markdown), want);
            assert_eq!(lines(std::slice::from_ref(r), false, &terminal), want);
        }
    }

    #[test]
    fn a_moved_branch_has_no_move_line_of_its_own_current_or_rebased() {
        use crate::core::runstate::Replaced;
        let old = "1".repeat(40);
        let moved = || Replaced {
            local: old.clone(),
            origin: "2".repeat(40),
            worktree: None,
        };
        let mut current = skipped("one", "one", &"2".repeat(40), "", String::new());
        current.outcome = RebaseOutcome::Current;
        current.reason = None;
        current.replaced = Some(moved());
        let mut rebased = skipped("two", "two", &"2".repeat(40), "", String::new());
        rebased.outcome = RebaseOutcome::Rebased;
        rebased.reason = None;
        rebased.to = Some("3".repeat(40));
        rebased.how = Some(RebaseHow::Clean);
        rebased.replaced = Some(moved());
        let plain = skipped("three", "three", "a", "", "checked out in /w".into());
        // The undo is in the end block only (spec 011, FR-013a).
        let all = [current.clone(), rebased.clone(), plain.clone()];
        // Spec 013, FR-008: the move is stated once, in the end block.
        let names = Names::plain();
        assert_eq!(
            lines(&all, false, &names),
            vec![
                "rebased two: 2222222 to 3333333 (clean); undo: git branch -f two refs/debaser/rebase-backup/two"
                    .to_string(),
                "three: skipped: checked out in /w".to_string(),
            ]
        );
        assert_eq!(lines(&all[..1], true, &names), vec!["one: current".to_string()]);
    }

    /// Spec 011, FR-013a: what to do is in the end block; a result's line
    /// says what happened, without a path or a command.
    #[test]
    fn a_diverged_or_held_branchs_line_stands_alone_without_a_command() {
        use crate::core::runstate::Divergence;
        let lease = "9".repeat(40);
        let mut r = skipped(
            "one",
            "one",
            &"1".repeat(40),
            &lease,
            "the local branch and origin/one have diverged".into(),
        );
        r.diverged = Some(true);
        r.divergence = Some(Divergence {
            local_only: vec!["4c5d6e7 Fix it".into()],
            more: 0,
            error: None,
            worktree: None,
            origin: String::new(),
        });
        assert_eq!(
            lines(&[r], false, &Names::plain()),
            vec!["one: skipped: the local branch and origin/one have diverged".to_string()]
        );
        // An older copy a worktree holds: the reason's first clause only;
        // `reason` keeps its whole text for run.json.
        use crate::core::runstate::{Held, HeldWhy};
        let reason = format!(
            "the local branch is an older copy of origin/two; a build merges origin's copy and leaves the branch and its worktree as they are: it is checked out in /w; update both with: git -C /w reset --keep {lease}"
        );
        let mut held = skipped("two", "two", &lease, &lease, reason.clone());
        held.stale = Some(true);
        held.held = Some(Held {
            worktree: "/w".into(),
            origin: lease.clone(),
            why: HeldWhy::CheckedOut,
        });
        assert_eq!(
            lines(&[held.clone()], false, &Names::plain()),
            vec!["two: skipped: the local branch is an older copy of origin/two".to_string()]
        );
        assert_eq!(held.reason, Some(reason));
    }
}
