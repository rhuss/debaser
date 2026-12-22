//! The short ending of a build or `rebase` run (spec 013, FR-003 to FR-007,
//! research R2 to R4): what needs the user, most severe first, one item per
//! cause with at most one command; what debaser did for them, counted; and
//! where the details are.
//!
//! The ending is built from the run state once the report is written; it
//! returns data, and the live view's card draws it.

use std::collections::HashMap;

use crate::core::context::Context;
use crate::core::runstate::{PublishOutcome, PushOutcome, RebaseOutcome, RebaseResult, RunState};
use crate::git::git::short_ids;
use crate::rebase::own_block::{self, Entry, RunKind};
use crate::rebase::push::{push_reason, word};
use crate::views::names::Names;

/// The short ending: carried by `Outcome.ending` and `RunEvent::End.ending`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ending {
    /// What needs the user, in the order of contracts/cli.md (failures first).
    pub needs: Vec<Need>,
    /// Counted lines of routine work.
    pub done: Vec<String>,
    /// The run's `report.md`.
    pub report: String,
    /// How many handoffs the run wrote.
    pub handoffs: u32,
}

/// One cause that needs the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub severity: Severity,
    /// What it is; may hold links and colors written by [`Names`].
    pub text: String,
    /// Its command lines: at most one, except for agent fixes to review (FR-013).
    pub lines: Vec<NeedLine>,
}

/// How bad a [`Need`] is; the header takes the most severe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// `✗`, red: something failed.
    Failure,
    /// `!`, amber: something to look at.
    Look,
}

/// A command line of a [`Need`]: drawn on one line, never wrapped by debaser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedLine {
    /// Said before the command (`<branch>`, `accept and push`).
    pub label: Option<String>,
    pub command: String,
}

/// What the run state does not hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extra {
    /// Why the run did not end well (`write_report`'s reason), when it did not.
    pub failed: Option<String>,
    /// The after-build command failed.
    pub after_build_failed: bool,
    /// The run's `report.md`.
    pub report: String,
    pub handoffs: u32,
    /// The own branch that is the publish target's branch, which no push
    /// touches (spec 009): it never waits for a push.
    pub published: Option<String>,
}

/// `n` and `one`, or `many` unless it is 1.
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn line(command: impl Into<String>) -> NeedLine {
    NeedLine {
        label: None,
        command: command.into(),
    }
}

fn need(severity: Severity, text: impl Into<String>, lines: Vec<NeedLine>) -> Need {
    Need {
        severity,
        text: text.into(),
        lines,
    }
}

/// Whether `c` can be part of a branch name next to an occurrence of it.
fn name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// `text` with every whole occurrence of `name` replaced by `with`: one that
/// is not part of a longer word (a branch `e` leaves `rejected` alone).
fn replace_whole(text: &str, name: &str, with: &str) -> String {
    if name.is_empty() {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    let mut before: Option<char> = None;
    while let Some(at) = rest.find(name) {
        let prev = rest[..at].chars().next_back().or(before);
        let next = rest[at + name.len()..].chars().next();
        out.push_str(&rest[..at]);
        if prev.is_some_and(name_char) || next.is_some_and(name_char) {
            out.push_str(name);
        } else {
            out.push_str(with);
        }
        before = name.chars().next_back();
        rest = &rest[at + name.len()..];
    }
    out.push_str(rest);
    out
}

/// Every word of 40 hexadecimal digits cut to 7 (FR-007), and no control
/// character: a reason from git or a check is text, never escape codes.
fn cut_ids(text: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if word.len() == 40 && word.chars().all(|c| c.is_ascii_hexdigit()) {
            out.push_str(&word[..7]);
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for c in crate::live::term::printable(text).chars() {
        if c.is_ascii_alphanumeric() {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// Git's refusal line of a refused own push, read from its log (its first
/// line is the command), with the pushed id read as the branch name.
fn own_push_reason(r: &RebaseResult) -> String {
    let Some(reason) = push_reason(r) else {
        return "see the details".into();
    };
    match r.to.as_deref().filter(|to| !to.is_empty()) {
        Some(to) => reason.replace(to, &r.branch),
        None => reason,
    }
}

/// A branch in a group of items of the same cause.
struct Member {
    /// Its name, for a command.
    plain: String,
    /// Its name as [`Names`] writes it, for the item's text.
    shown: String,
    /// Its own reason, for an item of one branch.
    own: String,
}

/// Items of the same cause, in the order their first member came.
struct Groups<K> {
    order: Vec<K>,
    members: HashMap<K, Vec<Member>>,
}

impl<K: std::hash::Hash + Eq + Clone> Groups<K> {
    fn new() -> Groups<K> {
        Groups {
            order: Vec::new(),
            members: HashMap::new(),
        }
    }

    fn add(&mut self, key: K, member: Member) {
        if !self.members.contains_key(&key) {
            self.order.push(key.clone());
        }
        self.members.entry(key).or_default().push(member);
    }

    fn each(&self) -> impl Iterator<Item = (&K, &Vec<Member>)> {
        self.order.iter().map(|k| (k, &self.members[k]))
    }
}

/// Groups `branch`'s `reason` by its text with the branch name left out
/// (FR-005): its whole occurrences read `<branch>`.
fn add_reason<K: std::hash::Hash + Eq + Clone>(
    groups: &mut Groups<K>,
    key: impl FnOnce(String) -> K,
    branch: &str,
    shown: String,
    reason: String,
) {
    let k = key(replace_whole(&reason, branch, "<branch>"));
    groups.add(
        k,
        Member {
            plain: branch.to_string(),
            shown,
            own: reason,
        },
    );
}

/// The kinds of run events the notes item counts: those no other item or
/// done line covers.
fn counted_note(kind: &str, detail: &str) -> bool {
    match kind {
        // A pending push's note: the waiting, pushed or fixes item covers its branch.
        "note" => !detail.starts_with("rebased earlier, push pending"),
        "rebase-note" | "skipped-merged" | "closed-warning" | "base-warning" => true,
        // A divergence's warning is the divergence item's.
        "warning" => !detail.starts_with("diverged from origin/"),
        _ => false,
    }
}

const IN_WORKTREE_HINT: &str = "; `rebase --in-worktree` rebases it there";

/// The ending of a finished run of `kind` (contracts/cli.md "The short ending").
pub fn of_run(ctx: &Context, run: &RunState, kind: RunKind, extra: &Extra, names: &Names) -> Ending {
    let mut entries = own_block::entries_of_run(run);
    // Items name branches in the patch list's order, as the details do.
    let mut ordered = run.clone();
    if let Some(list) = ctx.list.as_ref() {
        own_block::in_list_order(&mut entries, list);
        let at = |patch: &str| {
            list.patches
                .iter()
                .position(|p| crate::plugins::sources::parse::display(&p.source) == patch)
                .unwrap_or(usize::MAX)
        };
        if let Some(results) = ordered.rebased.as_mut() {
            results.sort_by_key(|r| at(&r.patch));
        }
    }
    let mut extra = extra.clone();
    if extra.published.is_none() {
        extra.published = ctx
            .list
            .as_ref()
            .and_then(|list| crate::publish::target::published_own_branch(&ctx.repo, list))
            .map(String::from);
    }
    let run = &ordered;
    let extra = &extra;
    let ids: Vec<&str> = run
        .rebased
        .iter()
        .flatten()
        .filter_map(|r| r.review.as_ref())
        .flat_map(|v| v.fixes.iter().map(String::as_str))
        .collect();
    let short = short_ids(&ctx.repo, &ids);
    of_parts(run, kind, extra, names, &entries, &short)
}

/// [`of_run`] with the own-branch block's entries and the short ids given.
pub(crate) fn of_parts(
    run: &RunState,
    kind: RunKind,
    extra: &Extra,
    names: &Names,
    entries: &[Entry],
    short: &HashMap<String, String>,
) -> Ending {
    let id = |sha: &str| crate::git::git::short_of(short, sha);
    let results: Vec<&RebaseResult> = run.rebased.iter().flatten().collect();
    let mut failures: Vec<Need> = Vec::new();
    // Refused own pushes and a failed build push, one item per reason.
    let same = |key: String| key;
    let mut pushes: Groups<String> = Groups::new();
    for r in results.iter().filter(|r| r.push == Some(PushOutcome::Refused)) {
        let reason = cut_ids(&own_push_reason(r));
        add_reason(&mut pushes, same, &r.branch, names.branch(&r.branch), reason);
    }
    if let Some(b) = run.branch_push.as_ref().filter(|b| !b.pushed) {
        let reason = cut_ids(b.reason.as_deref().unwrap_or("see the details"));
        add_reason(&mut pushes, same, names.build_name(), names.build_branch(), reason);
    }
    for (key, members) in pushes.each() {
        // The command names the branch plainly: a shell word, not a link.
        let (text, command) = match members.as_slice() {
            [m] => (
                format!("the push of {} to origin failed: {}", m.shown, m.own),
                format!("debaser push {}", word(&m.plain)),
            ),
            _ => (
                format!("{} pushes to origin failed: {key}", members.len()),
                "debaser push".to_string(),
            ),
        };
        failures.push(need(Severity::Failure, text, vec![line(command)]));
    }
    // The pushes' items explain a failed exit; so does a publish's, below.
    let mut explained = !failures.is_empty();
    // Branches not rebased, one item per reason.
    let mut failed: Groups<String> = Groups::new();
    for r in results.iter().filter(|r| r.outcome == RebaseOutcome::Failed) {
        let reason = cut_ids(r.reason.as_deref().unwrap_or("undefined"));
        add_reason(&mut failed, same, &r.branch, names.branch(&r.branch), reason);
    }
    for (key, members) in failed.each() {
        let text = match members.as_slice() {
            [m] => format!("{} was not rebased: {}", m.shown, m.own),
            _ => format!("{} branches were not rebased: {key}", members.len()),
        };
        failures.push(need(Severity::Failure, text, Vec::new()));
    }
    if extra.after_build_failed {
        failures.push(need(
            Severity::Failure,
            "the after-build command failed; the build itself succeeded",
            Vec::new(),
        ));
    }
    if let Some(p) = &run.publication {
        let target = format!("{}/{}", p.remote, p.branch);
        explained |= matches!(p.outcome, PublishOutcome::Refused | PublishOutcome::Failed);
        match p.outcome {
            PublishOutcome::Refused => failures.push(need(
                Severity::Failure,
                format!("the publish to {target} was refused: it has commits debaser did not publish"),
                vec![line("debaser publish --adopt")],
            )),
            PublishOutcome::Failed => failures.push(need(
                Severity::Failure,
                format!(
                    "the publish to {target} failed: {}",
                    cut_ids(p.reason.as_deref().unwrap_or("unknown reason"))
                ),
                vec![line("debaser publish")],
            )),
            _ => {}
        }
    }
    // The exit is explained by a push or publish item; any other reason of a
    // failed run is an item of its own, so no failure is left out (FR-005a).
    if let Some(reason) = extra.failed.as_deref().filter(|_| !explained) {
        failures.insert(
            0,
            need(
                Severity::Failure,
                format!("the run failed: {}", cut_ids(reason)),
                Vec::new(),
            ),
        );
    }
    let mut needs = failures;
    // Agent fixes to review: the one item with more than one command (FR-013).
    let fixed: Vec<&&RebaseResult> = results.iter().filter(|r| r.fixes_to_review()).collect();
    if !fixed.is_empty() {
        let n = fixed.len();
        let text = if n == 1 {
            "1 branch has agent fixes to review and was not pushed; the details say how to reject them".to_string()
        } else {
            format!("{n} branches have agent fixes to review and were not pushed; the details say how to reject them")
        };
        let mut lines: Vec<NeedLine> = Vec::new();
        for r in &fixed {
            for fix in r.review.iter().flat_map(|v| v.fixes.iter()) {
                lines.push(NeedLine {
                    label: Some(names.branch(&r.branch)),
                    command: format!("git show {}", id(fix)),
                });
            }
        }
        // Only a branch that waits for a push is accepted and pushed by name.
        let all: Vec<String> = fixed
            .iter()
            .filter(|r| r.waits_for_push())
            .map(|r| word(&r.branch))
            .collect();
        if !all.is_empty() {
            lines.push(NeedLine {
                label: Some("accept and push".into()),
                command: format!("debaser push {}", all.join(" ")),
            });
        }
        needs.push(need(Severity::Look, text, lines));
    }
    let diverged = entries.iter().filter(|e| matches!(e, Entry::Diverged { .. })).count();
    if diverged > 0 {
        let used = match kind {
            RunKind::Rebase => "builds use your local copy",
            _ => "the build used your local copy",
        };
        needs.push(need(
            Severity::Look,
            format!(
                "{} from origin; {used}, and the details give the two ways out",
                count(diverged, "branch diverged", "branches diverged")
            ),
            Vec::new(),
        ));
    }
    let published = extra.published.as_deref();
    let left = results
        .iter()
        .filter(|r| r.push_due() && !r.fixes_to_review() && published != Some(r.branch.as_str()))
        .count();
    if left > 0 {
        needs.push(need(
            Severity::Look,
            count(
                left,
                "rebased branch waits for a push",
                "rebased branches wait for a push",
            ),
            vec![line("debaser push")],
        ));
    }
    if kind == RunKind::Rebase {
        let mut alone: Groups<(String, bool)> = Groups::new();
        for r in results
            .iter()
            .filter(|r| r.outcome == RebaseOutcome::Skipped && r.held.is_none() && r.diverged != Some(true))
        {
            let reason = cut_ids(r.reason.as_deref().unwrap_or("undefined"));
            let (reason, hint) = match reason.strip_suffix(IN_WORKTREE_HINT) {
                Some(rest) => (rest.to_string(), true),
                None => (reason, false),
            };
            add_reason(
                &mut alone,
                |key| (key, hint),
                &r.branch,
                names.branch(&r.branch),
                reason,
            );
        }
        for ((key, hint), members) in alone.each() {
            let text = match members.as_slice() {
                [m] => format!("{} was left alone: {}", m.shown, m.own),
                _ => format!("{} branches were left alone: {key}", members.len()),
            };
            let lines = if *hint {
                vec![line("debaser rebase --in-worktree")]
            } else {
                Vec::new()
            };
            needs.push(need(Severity::Look, text, lines));
        }
    }
    let notes = run
        .events
        .iter()
        .filter(|e| counted_note(&e.kind, e.detail.as_deref().unwrap_or("")))
        .count();
    if notes > 0 {
        needs.push(need(
            Severity::Look,
            format!(
                "{} in the details",
                count(notes, "note and warning", "notes and warnings")
            ),
            Vec::new(),
        ));
    }
    // Done for you.
    let mut done: Vec<String> = Vec::new();
    let moved = entries.iter().filter(|e| matches!(e, Entry::Moved { .. })).count();
    if moved > 0 {
        done.push(format!(
            "{} to origin's copy",
            count(moved, "older copy moved", "older copies moved")
        ));
    }
    let kept = entries.iter().filter(|e| matches!(e, Entry::Held { .. })).count();
    if kept > 0 {
        let used = match kind {
            RunKind::Rebase => "builds use origin's copy",
            _ => "the build used origin's copy",
        };
        done.push(format!(
            "{}; {used}",
            count(
                kept,
                "older copy left in its worktree",
                "older copies left in their worktrees"
            )
        ));
    }
    let flaky = results
        .iter()
        .map(|r| r.flaky.as_ref().map_or(0, Vec::len))
        .sum::<usize>()
        + run.events.iter().filter(|e| e.kind == "flaky").count();
    if flaky > 0 {
        done.push(count(
            flaky,
            "check passed only when run again",
            "checks passed only when run again",
        ));
    }
    let pushed = results.iter().filter(|r| r.push == Some(PushOutcome::Pushed)).count()
        + usize::from(run.branch_push.as_ref().is_some_and(|b| b.pushed));
    if pushed > 0 {
        done.push(count(pushed, "branch pushed to origin", "branches pushed to origin"));
    }
    let accepted: Vec<String> = results
        .iter()
        .filter(|r| r.push == Some(PushOutcome::Pushed))
        .filter_map(|r| {
            let v = r.review.as_ref().filter(|v| v.accepted && !v.fixes.is_empty())?;
            let ids: Vec<String> = v.fixes.iter().map(|f| names.commit(f, &id(f))).collect();
            Some(format!("{} ({})", names.branch(&r.branch), ids.join(", ")))
        })
        .collect();
    if !accepted.is_empty() {
        done.push(format!("pushed with accepted agent fixes: {}", accepted.join(", ")));
    }
    if let Some(p) = run
        .publication
        .as_ref()
        .filter(|p| matches!(p.outcome, PublishOutcome::Published | PublishOutcome::Unchanged))
    {
        done.push(p.line());
    }
    Ending {
        needs,
        done,
        report: extra.report.clone(),
        handoffs: extra.handoffs,
    }
}

impl Ending {
    /// One `!` item per warning the view collected, without its `warning: `
    /// prefix, before the item that counts the notes and warnings.
    pub fn add_warnings(&mut self, warnings: &[String]) {
        let at = self
            .needs
            .iter()
            .position(|n| {
                n.severity == Severity::Look
                    && n.lines.is_empty()
                    && n.text.ends_with(" in the details")
                    && (n.text.contains(" note and warning ") || n.text.contains(" notes and warnings "))
            })
            .unwrap_or(self.needs.len());
        let items = warnings.iter().map(|w| {
            let text = w.strip_prefix("warning: ").unwrap_or(w);
            need(Severity::Look, cut_ids(text), Vec::new())
        });
        self.needs.splice(at..at, items);
    }

    /// The most severe item, which colors the header; `None` without items.
    pub fn worst(&self) -> Option<Severity> {
        self.needs.iter().map(|n| n.severity).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Whether `text` names a log file, for the tests that keep log paths out.
    fn has_log_path(text: &str) -> bool {
        text.split_whitespace()
            .any(|w| w.contains('/') && Path::new(w.trim_matches(['(', ')'])).extension().is_some())
    }

    use crate::core::patchlist::{Upstream, create};
    use crate::core::runstate::{
        BranchPush, Divergence, Event, FlakyStep, Held, HeldWhy, Phase, Publication, Replaced, Review, Start,
        UpstreamTip,
    };
    use crate::rebase::select::skipped;
    use crate::timings::Command;
    use crate::views::names::NameMode;
    use std::path::PathBuf;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let p = std::env::temp_dir().join(format!("debaser-ending-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Scratch(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn names() -> Names {
        let list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        Names::of_target(NameMode::Plain, "/tmp/fork", &list)
    }

    fn run(command: Command) -> RunState {
        let mut run = RunState::new(
            command,
            "t".into(),
            Start::default(),
            UpstreamTip::default(),
            Phase::Report,
        );
        run.report_dir = "/r".into();
        run
    }

    fn sha(c: char) -> String {
        c.to_string().repeat(40)
    }

    fn rebased(branch: &str, to: char) -> RebaseResult {
        let mut r = skipped(branch, branch, &sha('0'), &sha('9'), String::new());
        r.outcome = RebaseOutcome::Rebased;
        r.reason = None;
        r.to = Some(sha(to));
        r
    }

    /// A refused push whose log holds git's output for `reason`.
    fn refused(dir: &Path, branch: &str, to: char, reason: &str) -> RebaseResult {
        let mut r = rebased(branch, to);
        r.push = Some(PushOutcome::Refused);
        let log = dir.join(format!("{branch}-push.log"));
        std::fs::write(
            &log,
            format!("$ git push x\nTo /f.git\n{reason}\nerror: failed to push some refs to '/f.git'\n"),
        )
        .unwrap();
        r.push_detail = Some(log.display().to_string());
        r
    }

    fn with_fixes(mut r: RebaseResult, fixes: &[char], accepted: bool) -> RebaseResult {
        r.review = Some(Review {
            fixes: fixes.iter().map(|c| sha(*c)).collect(),
            accepted,
            base: sha('b'),
            newest: true,
            worktree: None,
        });
        r
    }

    fn extra() -> Extra {
        Extra {
            report: "/r/report.md".into(),
            ..Extra::default()
        }
    }

    fn ending(run: &RunState, kind: RunKind, entries: &[Entry]) -> Ending {
        of_parts(run, kind, &extra(), &names(), entries, &HashMap::new())
    }

    fn texts(e: &Ending) -> Vec<String> {
        e.needs.iter().map(|n| n.text.clone()).collect()
    }

    fn commands(n: &Need) -> Vec<String> {
        n.lines
            .iter()
            .map(|l| match &l.label {
                Some(label) => format!("{label}: {}", l.command),
                None => l.command.clone(),
            })
            .collect()
    }

    fn moved(branch: &str) -> Entry {
        Entry::Moved {
            branch: branch.into(),
            patch: branch.into(),
            replaced: Replaced {
                local: sha('1'),
                origin: sha('2'),
                worktree: None,
            },
        }
    }

    const HOOK: &str = "(pre-receive hook declined)";

    #[test]
    fn pushes_refused_for_one_reason_are_one_item_with_the_build_branch() {
        let s = Scratch::new("group");
        let mut run = run(Command::Build);
        run.rebased = Some(vec![
            refused(
                &s.0,
                "one",
                'a',
                &format!(" ! [remote rejected] {} -> one {HOOK}", sha('a')),
            ),
            refused(
                &s.0,
                "two",
                'c',
                &format!(" ! [remote rejected] {} -> two {HOOK}", sha('c')),
            ),
        ]);
        run.branch_push = Some(BranchPush {
            pushed: false,
            tip: sha('d'),
            reason: Some(format!("! [remote rejected] debaser -> debaser {HOOK}")),
            log: Some("/r/push.log".into()),
        });
        let e = ending(&run, RunKind::Build, &[]);
        assert_eq!(
            texts(&e),
            [format!(
                "3 pushes to origin failed: ! [remote rejected] <branch> -> <branch> {HOOK}"
            )]
        );
        assert_eq!(commands(&e.needs[0]), ["debaser push"]);
        assert_eq!(e.worst(), Some(Severity::Failure));
        // One push: its branch and reason, with the pushed id read as its name.
        run.rebased.as_mut().unwrap().truncate(1);
        run.branch_push = None;
        let e = ending(&run, RunKind::Build, &[]);
        assert_eq!(
            texts(&e),
            [format!(
                "the push of one to origin failed: ! [remote rejected] one -> one {HOOK}"
            )]
        );
        assert_eq!(commands(&e.needs[0]), ["debaser push one"]);
    }

    #[test]
    fn different_reasons_are_one_item_each_and_only_whole_names_are_replaced() {
        let s = Scratch::new("reasons");
        let mut run = run(Command::Build);
        run.rebased = Some(vec![
            refused(
                &s.0,
                "e",
                'a',
                &format!(" ! [remote rejected] {} -> e {HOOK}", sha('a')),
            ),
            refused(
                &s.0,
                "f",
                'c',
                &format!(" ! [remote rejected] {} -> f {HOOK}", sha('c')),
            ),
            refused(&s.0, "g", 'd', "fatal: Could not read from remote repository."),
        ]);
        let e = ending(&run, RunKind::Build, &[]);
        assert_eq!(
            texts(&e),
            [
                format!("2 pushes to origin failed: ! [remote rejected] <branch> -> <branch> {HOOK}"),
                "the push of g to origin failed: fatal: Could not read from remote repository.".into(),
            ]
        );
        assert_eq!(
            replace_whole("rejected e -> e.", "e", "<branch>"),
            "rejected <branch> -> <branch>."
        );
        assert_eq!(replace_whole("refs/heads/fix-1", "fix", "X"), "refs/heads/fix-1");
        assert_eq!(replace_whole("refs/heads/fix", "fix", "X"), "refs/heads/X");
    }

    #[test]
    fn a_40_character_id_left_in_a_reason_is_cut_to_7() {
        let mut run = run(Command::Build);
        run.branch_push = Some(BranchPush {
            pushed: false,
            tip: sha('d'),
            reason: Some(format!("error: cannot lock ref: {} is not {}", sha('a'), "abc")),
            log: None,
        });
        let e = ending(&run, RunKind::Build, &[]);
        assert_eq!(
            texts(&e),
            ["the push of debaser to origin failed: error: cannot lock ref: aaaaaaa is not abc"]
        );
        assert_eq!(commands(&e.needs[0]), ["debaser push debaser"]);
    }

    #[test]
    fn branches_not_rebased_group_by_reason() {
        let mut run = run(Command::Build);
        let failed = |b: &str, reason: &str| {
            let mut r = skipped(b, b, &sha('0'), "", reason.into());
            r.outcome = RebaseOutcome::Failed;
            r
        };
        run.rebased = Some(vec![
            failed("one", "test fails on the rebased branch"),
            failed("two", "test fails on the rebased branch"),
            failed("three", "git rebase failed: three is odd"),
        ]);
        let e = ending(&run, RunKind::Build, &[]);
        assert_eq!(
            texts(&e),
            [
                "2 branches were not rebased: test fails on the rebased branch",
                "three was not rebased: git rebase failed: three is odd",
            ]
        );
        assert!(
            e.needs
                .iter()
                .all(|n| n.severity == Severity::Failure && n.lines.is_empty())
        );
    }

    #[test]
    fn every_item_comes_in_the_contracts_order() {
        let s = Scratch::new("order");
        let mut run = run(Command::Build);
        let mut waits = rebased("waits", 'c');
        waits.push = None;
        let held_back = with_fixes(rebased("fixed", 'e'), &['f'], false);
        let mut failed = skipped(
            "broken",
            "broken",
            &sha('0'),
            "",
            "test fails on the rebased branch".into(),
        );
        failed.outcome = RebaseOutcome::Failed;
        run.rebased = Some(vec![
            failed,
            held_back,
            waits,
            refused(&s.0, "one", 'a', "fatal: Could not read from remote repository."),
        ]);
        run.publication = Some(Publication {
            outcome: PublishOutcome::Refused,
            remote: "downstream".into(),
            branch: "main".into(),
            build: sha('b'),
            head: None,
            commit: None,
            foreign: 2,
            reason: None,
            no_terminal: false,
        });
        run.events.push(Event {
            kind: "note".into(),
            patch: Some("x".into()),
            step: None,
            detail: Some("a note".into()),
        });
        run.events.push(Event {
            kind: "warning".into(),
            patch: Some("d".into()),
            step: None,
            detail: Some("diverged from origin/d; using the local copy (1 local-only commit)".into()),
        });
        let diverged = Entry::Diverged {
            branch: "d".into(),
            patch: "d".into(),
            divergence: Divergence {
                local_only: vec![],
                more: 0,
                error: None,
                worktree: None,
                origin: sha('2'),
            },
        };
        let mut x = extra();
        x.after_build_failed = true;
        x.failed = Some("a push of a rebased branch was refused".into());
        let mut e = of_parts(&run, RunKind::Build, &x, &names(), &[diverged], &HashMap::new());
        e.add_warnings(&["warning: could not record timings: disk full".into()]);
        assert_eq!(
            texts(&e),
            [
                "the push of one to origin failed: fatal: Could not read from remote repository.",
                "broken was not rebased: test fails on the rebased branch",
                "the after-build command failed; the build itself succeeded",
                "the publish to downstream/main was refused: it has commits debaser did not publish",
                "1 branch has agent fixes to review and was not pushed; the details say how to reject them",
                "1 branch diverged from origin; the build used your local copy, and the details give the two ways out",
                "1 rebased branch waits for a push",
                "could not record timings: disk full",
                "1 note and warning in the details",
            ]
        );
        assert_eq!(commands(&e.needs[3]), ["debaser publish --adopt"]);
        // The fixes item: one line per fix and the accept command; the held
        // branch is not counted as waiting.
        assert_eq!(
            commands(&e.needs[4]),
            ["fixed: git show fffffff", "accept and push: debaser push fixed"]
        );
        assert_eq!(commands(&e.needs[6]), ["debaser push"]);
        let severities: Vec<Severity> = e.needs.iter().map(|n| n.severity).collect();
        let mut sorted = severities.clone();
        sorted.sort();
        assert_eq!(severities, sorted);
        // Every item but the fixes item has at most one command (FR-005).
        assert!(
            e.needs
                .iter()
                .filter(|n| !n.text.contains("agent fixes"))
                .all(|n| n.lines.len() <= 1)
        );
    }

    #[test]
    fn the_run_failed_only_when_no_other_failure_explains_it() {
        let mut run = run(Command::Build);
        let mut x = extra();
        x.failed = Some("the build output was lost".into());
        let e = of_parts(&run, RunKind::Build, &x, &names(), &[], &HashMap::new());
        assert_eq!(texts(&e), ["the run failed: the build output was lost"]);
        // A branch that was not rebased does not explain a failed exit: both show.
        let mut failed = skipped("mine", "mine", &sha('0'), "", "test fails on the rebased branch".into());
        failed.outcome = RebaseOutcome::Failed;
        let mut with_failed = run.clone();
        with_failed.rebased = Some(vec![failed]);
        let e = of_parts(&with_failed, RunKind::Build, &x, &names(), &[], &HashMap::new());
        assert_eq!(
            texts(&e),
            [
                "the run failed: the build output was lost",
                "mine was not rebased: test fails on the rebased branch"
            ]
        );
        run.publication = Some(Publication {
            outcome: PublishOutcome::Failed,
            remote: "downstream".into(),
            branch: "main".into(),
            build: sha('b'),
            head: None,
            commit: None,
            foreign: 0,
            reason: Some("fatal: no route".into()),
            no_terminal: false,
        });
        let e = of_parts(&run, RunKind::Build, &x, &names(), &[], &HashMap::new());
        assert_eq!(texts(&e), ["the publish to downstream/main failed: fatal: no route"]);
        assert_eq!(commands(&e.needs[0]), ["debaser publish"]);
        // Exit 0: no such item.
        assert!(ending(&self::run(Command::Build), RunKind::Build, &[]).needs.is_empty());
    }

    #[test]
    fn a_rebase_run_names_the_branches_it_left_alone_and_moves_the_worktree_hint_to_the_command() {
        let mut run = run(Command::Rebase);
        let hint = "checked out in /w/one; `rebase --in-worktree` rebases it there";
        run.rebased = Some(vec![
            skipped("one", "one", &sha('0'), "", hint.into()),
            skipped(
                "two",
                "two",
                &sha('0'),
                "",
                "no commits left on top of upstream; remove the patch".into(),
            ),
            skipped(
                "three",
                "three",
                &sha('0'),
                "",
                "no commits left on top of upstream; remove the patch".into(),
            ),
        ]);
        let e = ending(&run, RunKind::Rebase, &[]);
        assert_eq!(
            texts(&e),
            [
                "one was left alone: checked out in /w/one",
                "2 branches were left alone: no commits left on top of upstream; remove the patch",
            ]
        );
        assert_eq!(commands(&e.needs[0]), ["debaser rebase --in-worktree"]);
        assert!(e.needs[1].lines.is_empty());
        // A build does not name them: the card's counts do.
        assert!(ending(&run, RunKind::Build, &[]).needs.is_empty());
        // The divergence wording of a rebase run.
        let diverged = Entry::Diverged {
            branch: "d".into(),
            patch: "d".into(),
            divergence: Divergence {
                local_only: vec![],
                more: 0,
                error: None,
                worktree: None,
                origin: sha('2'),
            },
        };
        let e = ending(
            &self::run(Command::Rebase),
            RunKind::Rebase,
            &[diverged.clone(), diverged],
        );
        assert_eq!(
            texts(&e),
            ["2 branches diverged from origin; builds use your local copy, and the details give the two ways out"]
        );
    }

    #[test]
    fn done_for_you_counts_routine_work_in_order() {
        let mut run = run(Command::Build);
        let mut pushed = rebased("one", 'a');
        pushed.push = Some(PushOutcome::Pushed);
        pushed.flaky = Some(vec![FlakyStep {
            step: "test".into(),
            log: "/r/rebase/one-test-flaky.log".into(),
        }]);
        let mut accepted = with_fixes(rebased("two", 'c'), &['f', 'e'], true);
        accepted.push = Some(PushOutcome::Pushed);
        run.rebased = Some(vec![pushed, accepted]);
        run.branch_push = Some(BranchPush {
            pushed: true,
            tip: sha('d'),
            reason: None,
            log: None,
        });
        run.events.push(Event {
            kind: "flaky".into(),
            patch: None,
            step: Some("lint".into()),
            detail: Some("/r/steps/lint-flaky.log".into()),
        });
        run.publication = Some(Publication {
            outcome: PublishOutcome::Published,
            remote: "downstream".into(),
            branch: "main".into(),
            build: sha('b'),
            head: None,
            commit: Some(sha('c')),
            foreign: 0,
            reason: None,
            no_terminal: false,
        });
        let held = Entry::Held {
            branch: "h".into(),
            patch: "h".into(),
            held: Held {
                worktree: "/w".into(),
                origin: sha('2'),
                why: HeldWhy::CheckedOut,
            },
            in_worktree_hint: false,
        };
        let e = ending(&run, RunKind::Build, &[moved("m1"), moved("m2"), held.clone()]);
        assert!(e.needs.is_empty(), "{:?}", e.needs);
        assert_eq!(
            e.done,
            [
                "2 older copies moved to origin's copy",
                "1 older copy left in its worktree; the build used origin's copy",
                "2 checks passed only when run again",
                "3 branches pushed to origin",
                "pushed with accepted agent fixes: two (fffffff, eeeeeee)",
                "published bbbbbbb to downstream/main as ccccccc",
            ]
        );
        let e = ending(
            &self::run(Command::Rebase),
            RunKind::Rebase,
            &[moved("m"), held.clone(), held],
        );
        assert_eq!(
            e.done,
            [
                "1 older copy moved to origin's copy",
                "2 older copies left in their worktrees; builds use origin's copy"
            ]
        );
        assert_eq!((e.report.as_str(), e.handoffs), ("/r/report.md", 0));
    }

    /// A pending push's note and a divergence's warning are covered by other
    /// items, so the notes item does not count them.
    #[test]
    fn the_notes_item_counts_only_what_no_other_item_covers() {
        let mut run = run(Command::Build);
        for (kind, detail) in [
            ("note", "rebased earlier, push pending; using the local branch"),
            (
                "warning",
                "diverged from origin/d; using the local copy (1 local-only commit)",
            ),
            ("note", "a note"),
        ] {
            run.events.push(Event {
                kind: kind.into(),
                patch: Some("p".into()),
                step: None,
                detail: Some(detail.into()),
            });
        }
        assert_eq!(
            texts(&ending(&run, RunKind::Build, &[])),
            ["1 note and warning in the details"]
        );
    }

    #[test]
    fn warnings_come_before_the_notes_count_and_lose_their_prefix() {
        let mut run = run(Command::Build);
        run.events.push(Event {
            kind: "rebase-note".into(),
            patch: None,
            step: None,
            detail: Some("x".into()),
        });
        run.events.push(Event {
            kind: "skipped-merged".into(),
            patch: Some("p".into()),
            step: None,
            detail: None,
        });
        let mut e = ending(&run, RunKind::Build, &[]);
        assert_eq!(texts(&e), ["2 notes and warnings in the details"]);
        e.add_warnings(&["warning: one".into(), "two".into()]);
        assert_eq!(texts(&e), ["one", "two", "2 notes and warnings in the details"]);
        let mut e = ending(&self::run(Command::Build), RunKind::Build, &[]);
        e.add_warnings(&["warning: one".into()]);
        assert_eq!(texts(&e), ["one"]);
        assert_eq!(e.worst(), Some(Severity::Look));
    }

    /// SC-001: the corgi run's situation in ten lines after the counts, with
    /// no log path, undo command or 40-character id (FR-007).
    #[test]
    fn the_corgi_situation_ends_in_ten_lines() {
        let s = Scratch::new("corgi");
        let reason = "fatal: Could not read from remote repository.";
        let mut results: Vec<RebaseResult> = ["a", "b", "c", "d", "e", "f", "g"]
            .iter()
            .enumerate()
            .map(|(i, b)| refused(&s.0, b, char::from(b'a' + i as u8), reason))
            .collect();
        let mut one = with_fixes(rebased("fix-jump-to-blocked", 'a'), &['1'], false);
        one.push = Some(PushOutcome::Held);
        let mut two = with_fixes(rebased("status-indicator-room", 'b'), &['5'], false);
        two.push = Some(PushOutcome::Held);
        results.extend([one, two]);
        let mut run = run(Command::Build);
        run.rebased = Some(results);
        run.branch_push = Some(BranchPush {
            pushed: false,
            tip: sha('d'),
            reason: Some(reason.into()),
            log: Some("/r/push.log".into()),
        });
        let entries: Vec<Entry> = (0..8).map(|i| moved(&format!("m{i}"))).collect();
        let short: HashMap<String, String> = [(sha('1'), "1a2b3c4".to_string()), (sha('5'), "5d6e7f8".to_string())]
            .into_iter()
            .collect();
        let mut x = extra();
        x.failed = Some("a push of a rebased branch was refused; the push of debaser to origin failed".into());
        let e = of_parts(&run, RunKind::Build, &x, &names(), &entries, &short);
        let mut shown = vec![" ✗ needs you".to_string()];
        for n in &e.needs {
            shown.push(format!(
                "   {} {}",
                if n.severity == Severity::Failure { "✗" } else { "!" },
                n.text
            ));
            shown.extend(commands(n).iter().map(|c| format!("       {c}")));
        }
        shown.push(" ✓ done for you".into());
        shown.extend(e.done.iter().map(|d| format!("   {d}")));
        shown.push(format!(" details   {}  · or run with --verbose", e.report));
        assert_eq!(
            shown,
            [
                " ✗ needs you",
                "   ✗ 8 pushes to origin failed: fatal: Could not read from remote repository.",
                "       debaser push",
                "   ! 2 branches have agent fixes to review and were not pushed; the details say how to reject them",
                "       fix-jump-to-blocked: git show 1a2b3c4",
                "       status-indicator-room: git show 5d6e7f8",
                "       accept and push: debaser push fix-jump-to-blocked status-indicator-room",
                " ✓ done for you",
                "   8 older copies moved to origin's copy",
                " details   /r/report.md  · or run with --verbose",
            ]
        );
        for line in &shown[..shown.len() - 1] {
            assert!(!has_log_path(line) && !line.contains("undo"), "{line}");
            assert!(
                !line.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w.len() == 40),
                "{line}"
            );
        }
    }

    /// FR-007: a reason's full ids are cut to 7, and an escape code from
    /// git or a check stays out of the card.
    #[test]
    fn a_reason_keeps_its_text_without_escape_codes_or_full_ids() {
        let id = "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b";
        assert_eq!(
            cut_ids(&format!(
                "! [remote rejected] {id} -> mine (\x1b]8;;https://x\x07hook\x1b]8;;\x07)"
            )),
            "! [remote rejected] 1a2b3c4 -> mine (]8;;https://xhook]8;;)"
        );
    }
}
