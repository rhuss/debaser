//! Lease-protected pushes of rebased branches and the lines that report them
//! (port of `push`, `attention`, `lines` and `pushCommand` in
//! `src/rebase/rebase.ts`, re-exported by `src/rebase/push.ts`; FR-033): a
//! refused push keeps the remote copy and its log, a branch not pushed yet
//! stays pending and is offered again.

use std::path::Path;

use crate::core::errors::Result;
use crate::core::runstate::{PushOutcome, RebaseHow, RebaseOutcome, RebaseResult};
use crate::git::git::{delete_ref, git};
use crate::git::refs::{self, Old, RefUpdate, update_refs};
use crate::git::remotes::push_with_lease;
use crate::plugins::sources::github::slug;
use crate::rebase::origin_copy::move_line;
use crate::rebase::select::origin_push_url;

/// Pushes each rebased branch to origin with its lease; a pushed branch drops
/// its backup. A refusal keeps git's output in the report's `rebase/`. Returns
/// the lines that report the pushes.
pub fn push(
    repo: &Path,
    report_dir: &str,
    results: &mut [&mut RebaseResult],
    published: Option<&str>,
) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    let url = origin_push_url(repo)?;
    // `origin/<branch>` tracks the fork this pushes to only when origin
    // fetches from it too; without that, git's own push would update it.
    let tracked = git(repo, &["remote", "get-url", "origin"]).stdout_text().trim() == url;
    for r in results.iter_mut() {
        // Never the published branch, however it got here (FR-016).
        if published == Some(r.branch.as_str()) {
            lines.push(format!("  not pushed {}: it is the published branch", r.branch));
            continue;
        }
        let to = r.to.clone().unwrap_or_default();
        let out = push_with_lease(repo, &url, &r.branch, &to, &r.lease);
        if out.success() {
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
            lines.push(format!("  pushed {} to origin", r.branch));
            continue;
        }
        r.push = Some(PushOutcome::Refused);
        let stderr = out.stderr_text();
        let text = if stderr.is_empty() { out.stdout_text() } else { stderr };
        let text = text.trim().to_string();
        let dir = Path::new(report_dir).join("rebase");
        let log = dir.join(format!("{}-push.log", slug(&r.branch)));
        let why = text.split('\n').find(|line| {
            let refusal =
                line.trim_start().starts_with('!') || line.starts_with("error:") || line.starts_with("fatal:");
            refusal && !line.contains("failed to push some refs")
        });
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&log, format!("$ {}\n{text}\n", push_command(r)))?;
        let log = log.display().to_string();
        r.push_detail = Some(log.clone());
        let shown = why.unwrap_or_else(|| text.split('\n').next_back().unwrap_or(""));
        lines.push(format!("  push of {} refused: {} ({log})", r.branch, shown.trim()));
        lines.push(format!("  retry: {}", push_command(r)));
    }
    Ok(lines)
}

/// A commit's first seven characters.
fn short7(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// What of the rebased branches needs the user on a short summary: moves to
/// origin's copy (their undo is in the end block), harness fixes to review,
/// and refused pushes with the command to retry.
pub fn attention(results: &[RebaseResult]) -> Vec<String> {
    let mut out = Vec::new();
    for r in results {
        if let Some(moved) = &r.replaced {
            out.push(format!("  {}", move_line(&r.branch, moved)));
        }
        if let Some(fixes) = r
            .fixes
            .as_ref()
            .filter(|f| !f.is_empty() && r.outcome == RebaseOutcome::Rebased)
        {
            out.push(format!(
                "  review {}: the harness fixed its checks in {}",
                r.branch,
                fixes.iter().map(|c| short7(c)).collect::<Vec<_>>().join(", ")
            ));
        }
        if r.push == Some(PushOutcome::Refused) {
            out.push(format!(
                "  push of {} refused ({})",
                r.branch,
                r.push_detail.as_deref().unwrap_or("see the report")
            ));
            out.push(format!("  retry: {}", push_command(r)));
        }
    }
    out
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
/// out. A move to origin's copy gets its own line right before (spec 008),
/// also for a branch whose own line is left out. What to do about a move, an
/// older copy that was not moved or a divergence is in the end block (spec
/// 011, FR-013a).
pub fn lines(results: &[RebaseResult], current: bool) -> Vec<String> {
    let mut out = Vec::new();
    for r in results {
        if let Some(moved) = &r.replaced {
            out.push(move_line(&r.branch, moved));
        }
        if current || r.outcome != RebaseOutcome::Current || r.pending == Some(true) {
            out.push(line_of(r));
        }
    }
    out
}

/// A rebase result's own line.
fn line_of(r: &RebaseResult) -> String {
    let pushed = match r.push {
        Some(PushOutcome::Pushed) => "; pushed",
        Some(PushOutcome::Refused) => "; push refused",
        None => "",
    };
    let flaky = match r.flaky.as_ref().filter(|f| !f.is_empty()) {
        Some(f) => format!(
            "; {} failed once and passed when run again, it may be flaky ({})",
            f.iter().map(|x| x.step.as_str()).collect::<Vec<_>>().join(", "),
            f.iter().map(|x| x.log.as_str()).collect::<Vec<_>>().join(", ")
        ),
        None => String::new(),
    };
    // Kept for review on a rebased branch; on one that wasn't, still reachable for a look.
    let fixes = match r.fixes.as_ref().filter(|f| !f.is_empty()) {
        Some(f) => {
            let shown = f.iter().map(|c| short7(c)).collect::<Vec<_>>().join(", ");
            if r.outcome == RebaseOutcome::Rebased {
                format!("; the harness fixed its checks in {shown}, review before pushing")
            } else {
                format!("; the harness's tries: {shown}")
            }
        }
        None => String::new(),
    };
    let reason = r.reason.as_deref().unwrap_or("undefined");
    match r.outcome {
        RebaseOutcome::Rebased => format!(
            "rebased {}: {} to {} ({}){fixes}{}{flaky}{pushed}",
            r.patch,
            short7(&r.from),
            short7(r.to.as_deref().unwrap_or("")),
            how_word(r.how),
            undo_hint(r)
        ),
        _ if r.pending == Some(true) => {
            format!("{}: rebased earlier, push pending{}{pushed}", r.patch, undo_hint(r))
        }
        RebaseOutcome::Current => match r.reason.as_deref().filter(|x| !x.is_empty()) {
            Some(why) => format!("{}: current ({why})", r.patch),
            None => format!("{}: current", r.patch),
        },
        RebaseOutcome::Failed => format!("{}: not rebased: {reason}{fixes}{flaky}", r.patch),
        // `reason` stays self-contained for run.json; the path and command are the end block's.
        RebaseOutcome::Skipped if r.held.is_some() => format!(
            "{}: skipped: the local branch is an older copy of origin/{}{flaky}",
            r.patch, r.branch
        ),
        RebaseOutcome::Skipped => format!("{}: skipped: {reason}{flaky}", r.patch),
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
        let lines = push(&r.dir, &report, &mut [&mut release, &mut mine], Some("release")).unwrap();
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
        assert_eq!(
            lines(&all, false),
            vec![
                "rebased mine: aaaaaaa to bbbbbbb (harness); the harness fixed its checks in ccccccc, review before pushing; undo: git branch -f mine refs/debaser/rebase-backup/mine; test failed once and passed when run again, it may be flaky (/r/rebase/mine-test-flaky.log)".to_string(),
                "other: not rebased: test fails on the rebased branch".into(),
                "rebased mine: aaaaaaa to bbbbbbb (harness); the harness fixed its checks in ccccccc, review before pushing; test failed once and passed when run again, it may be flaky (/r/rebase/mine-test-flaky.log); pushed".into(),
            ]
        );
        assert_eq!(lines(&all[1..2], true), vec!["theirs: current".to_string()]);
        assert_eq!(
            attention(&all[..1]),
            vec!["  review mine: the harness fixed its checks in ccccccc".to_string()]
        );
    }

    #[test]
    fn a_moved_branch_gets_its_move_line_right_before_its_own_line_even_when_current() {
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
        let move_of = |b: &str| format!("took origin's copy of {b} (1111111 to 2222222)");
        let all = [current.clone(), rebased.clone(), plain.clone()];
        assert_eq!(
            lines(&all, false),
            vec![
                move_of("one"),
                move_of("two"),
                "rebased two: 2222222 to 3333333 (clean); undo: git branch -f two refs/debaser/rebase-backup/two"
                    .into(),
                "three: skipped: checked out in /w".to_string(),
            ]
        );
        assert_eq!(lines(&all[..1], true), vec![move_of("one"), "one: current".to_string()]);
        // The card's short summary has the move lines; their undo is in the block.
        assert_eq!(
            attention(&all),
            vec![format!("  {}", move_of("one")), format!("  {}", move_of("two"))]
        );
        assert!(attention(&all[2..]).is_empty());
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
            lines(&[r], false),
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
            lines(&[held.clone()], false),
            vec!["two: skipped: the local branch is an older copy of origin/two".to_string()]
        );
        assert_eq!(held.reason, Some(reason));
        assert!(attention(&[held]).is_empty());
    }
}
