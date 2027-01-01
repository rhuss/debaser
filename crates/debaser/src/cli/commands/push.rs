//! `debaser push` (spec 013, FR-009 to FR-011, research R9): pushes the
//! rebased own branches that wait for a push, with the lease of their
//! rebase, and the build branch when the last `build --push` could not push
//! it. It reads what waits as `status` does, without fetching, and writes no
//! report: a refused push keeps its log under `reports/push-<stamp>/`.

use crate::run::base::known_base;
use std::collections::BTreeSet;
use std::path::Path;

use crate::ask::{Answer, Question};
use crate::cli::args::Options;
use crate::cli::commands::status::ask_gh_ahead;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result};
use crate::core::patchlist::{RebaseMode, Source};
use crate::core::paths::Paths;
use crate::core::runstate::{PushOutcome, RebaseResult};
use crate::git::git::{delete_ref, rev_parse, short_ids};
use crate::git::refs;
use crate::publish::target::published_own_branch;
use crate::rebase::fixes::{self, Record};
use crate::rebase::push::{build_waiting, push_build, push_each, record_build_push, retry_command, waiting};
use crate::rebase::select::{SelectEnv, SelectOpts, select};
use crate::report::report::prune;
use crate::run::common::{new_report_dir, run_names};
use crate::run::r#where::refuse_while_running;
use crate::views::names::{NameMode, Names};

/// What a `debaser push` pushes: the waiting own branches, the build
/// branch's tip when it waits, and the named branches that do not wait.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Plan {
    own: Vec<RebaseResult>,
    build: Option<String>,
    nothing: Vec<String>,
}

/// The refusal of names that are neither an own branch of the patch list
/// nor the build branch (FR-009a).
fn unknown(names: &[String]) -> String {
    match names {
        [one] => format!("{one} is neither an own branch of the patch list nor the build branch"),
        _ => format!(
            "{} are neither own branches of the patch list nor the build branch",
            names.join(", ")
        ),
    }
}

/// What to push of what waits (`own`, the build branch's `build` tip), for
/// the `names` given (all of it without names); an error when a name is not
/// in `known`, before anything is pushed.
fn plan(
    own: Vec<RebaseResult>,
    build: Option<String>,
    known: &BTreeSet<String>,
    names: &[String],
    build_branch: &str,
) -> std::result::Result<Plan, String> {
    let mut given: Vec<String> = Vec::new();
    for n in names {
        if !given.contains(n) {
            given.push(n.clone());
        }
    }
    let strangers: Vec<String> = given.iter().filter(|n| !known.contains(*n)).cloned().collect();
    if !strangers.is_empty() {
        return Err(unknown(&strangers));
    }
    if given.is_empty() {
        return Ok(Plan {
            own,
            build,
            nothing: Vec::new(),
        });
    }
    let own: Vec<RebaseResult> = own.into_iter().filter(|r| given.contains(&r.branch)).collect();
    let build = build.filter(|_| given.iter().any(|n| n == build_branch));
    let nothing = given
        .into_iter()
        .filter(|n| {
            let waits = own.iter().any(|r| &r.branch == n) || (build.is_some() && n == build_branch);
            !waits
        })
        .collect();
    Ok(Plan { own, build, nothing })
}

/// The lines above the question for `branch`'s fixes: one per fix, its
/// short id and subject (from the record).
fn fix_lines(branch: &str, fixes: &[String], record: &Record, short: &dyn Fn(&str) -> String) -> Vec<String> {
    let subject = |id: &str| {
        record
            .branches
            .get(branch)
            .and_then(|e| e.fixes.iter().find(|f| f.commit == id))
            .map(|f| f.subject.clone())
            .unwrap_or_default()
    };
    let mut out = vec![format!("{branch} has fixes the agent made after its rebase:")];
    // A subject is shown as text, never as escape codes.
    out.extend(
        fixes
            .iter()
            .map(|f| format!("  {} {}", short(f), crate::live::term::printable(&subject(f)))),
    );
    out
}

/// The note of a branch held back for review of its agent fixes, the
/// branch named by `names` (linked on a terminal), its commands plain.
fn held_note(branch: &str, fixes: &[String], short: &dyn Fn(&str) -> String, names: &Names) -> Vec<String> {
    let mut out = vec![format!(
        "  not pushed {}: the agent's fixes wait for your review",
        names.branch(branch)
    )];
    out.extend(fixes.iter().map(|f| format!("    git show {}", short(f))));
    out.push(format!("    accept them and push: {}", retry_command(branch)));
    out
}

/// The headline: every branch pushed, or how many of those that wait.
fn headline(pushed: usize, total: usize) -> String {
    if pushed == total {
        format!(
            "debaser: pushed {pushed} {} to origin",
            if pushed == 1 { "branch" } else { "branches" }
        )
    } else {
        format!(
            "debaser: pushed {pushed} of {total} {} waiting for a push",
            if total == 1 { "branch" } else { "branches" }
        )
    }
}

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    let list = ctx.list_of()?.clone();
    // A stopped run pushes its rebased branches with its own leases when it ends (FR-009a).
    refuse_while_running(ctx)?;
    let ctx: &Context = ctx;
    // Which fixes wait for review; never guessed when it cannot be read (SC-003).
    let mut record = fixes::load(&ctx.dir).map_err(|e| Error::msg(fixes::unreadable(&ctx.dir, &e)))?;
    let snap = ctx.snapshot()?;
    if !snap.has_remote("origin") {
        return Err(Error::msg("there is no origin remote to push to"));
    }
    let substitutes: Vec<_> = list.patches.iter().filter_map(|p| p.substitution.as_ref()).collect();
    let fork = crate::git::remotes::push_url(snap, "origin").map(|url| crate::git::remotes::without_credentials(&url));
    for copy in &substitutes {
        if o.positionals.contains(&copy.branch) && fork.as_deref() != Some(copy.fork.as_str()) {
            return Err(Error::msg(format!(
                "{}: origin no longer pushes to the recorded fork",
                copy.branch
            )));
        }
    }
    let remote = ctx.upstream_remote()?;
    // The base as `status` reads it: the pin when pinned (spec 014).
    let base = known_base(ctx, &list)?;
    let upstream = base.tip.clone();
    // The names a push may be given: every own branch of the list (a pinned
    // one never waits), the head branches of own PRs, and the build branch.
    let mut known: BTreeSet<String> = list
        .patches
        .iter()
        .filter_map(|p| match p.effective_source().as_ref() {
            Source::Branch { name } => Some(name.clone()),
            _ => None,
        })
        .collect();
    known.insert(list.branch.clone());
    // What waits, read as `status` reads it: no fetch (research R9).
    let own = match &upstream {
        Some(upstream) => {
            ask_gh_ahead(&list, &ctx.env);
            let sel = select(
                &SelectEnv {
                    repo: &ctx.repo,
                    snap,
                    config: &list,
                    env: &ctx.env,
                    upstream,
                    tracked: base.tracked.as_deref(),
                    upstream_remote: &remote,
                },
                RebaseMode::All,
                &SelectOpts::default(),
            )?;
            known.extend(sel.results.iter().map(|r| r.branch.clone()));
            known.extend(sel.targets.iter().map(|t| t.branch.clone()));
            // After the pending targets became results: a pending branch behind
            // upstream again keeps its unaccepted fixes held (SC-003).
            let mut own = waiting(&sel, &list);
            fixes::attach(&ctx.repo, &record, snap, &mut own);
            own
        }
        None => Vec::new(),
    };
    // Entries that hold nothing go (data-model.md): a branch that is gone,
    // or none of whose recorded fixes is on it any more (rejected). Whether
    // this run selected the branch does not matter: an entry that may still
    // hold a fix stays, so the fix is never let through (SC-003).
    let stale: Vec<String> = record
        .branches
        .iter()
        .filter(|(b, entry)| {
            let tip = snap.commit(&format!("refs/heads/{b}"));
            fixes::holds_nothing(&ctx.repo, tip.as_deref(), entry)
        })
        .map(|(b, _)| b.clone())
        .collect();
    let mut changed = !stale.is_empty();
    for b in &stale {
        fixes::forget(&mut record, b);
    }
    let build = build_waiting(|name| snap.commit(name), &list.branch);
    let plan = plan(own, build, &known, &o.positionals, &list.branch).map_err(Error::msg)?;
    // A build branch that moved, or reached origin another way, waits no more.
    if plan.build.is_none() && o.positionals.is_empty() {
        delete_ref(&ctx.repo, &refs::unpushed_build());
    }
    // Links and colors on a terminal, as `status` writes them (spec 013, FR-018).
    let names = run_names(ctx, if ctx.color { NameMode::Terminal } else { NameMode::Plain });
    let shown_name = |b: &str| {
        if b == list.branch {
            names.build_branch()
        } else {
            names.branch(b)
        }
    };
    let mut nothing: Vec<String> = plan
        .nothing
        .iter()
        .map(|b| format!("  {}: nothing to push", shown_name(b)))
        .collect();
    // Selecting leaves these out without a word; a named one was refused above.
    nothing.extend(
        substitutes
            .iter()
            .filter(|copy| fork.as_deref() != Some(copy.fork.as_str()))
            .map(|copy| {
                format!(
                    "  not pushed {}: origin no longer pushes to the recorded fork",
                    shown_name(&copy.branch)
                )
            }),
    );
    if plan.own.is_empty() && plan.build.is_none() {
        if changed {
            fixes::save(&ctx.dir, &record)?;
        }
        let mut lines = vec!["debaser: nothing waits for a push".to_string()];
        lines.extend(nothing);
        return Ok(Outcome::new(Exit::Ok, lines));
    }
    let mut own = plan.own;
    let ids: Vec<String> = own
        .iter()
        .filter_map(|r| r.review.as_ref())
        .flat_map(|v| v.fixes.iter().cloned())
        .collect();
    let shorts = short_ids(&ctx.repo, &ids.iter().map(String::as_str).collect::<Vec<_>>());
    let short = |id: &str| crate::git::git::short_of(&shorts, id);
    // Agent fixes (FR-014): a named branch's are accepted, `--accept-fixes`
    // accepts them all, a terminal asks per branch; else the branch is held.
    for r in own.iter_mut() {
        let Some(fixes) = r.unaccepted_fixes().map(<[String]>::to_vec) else {
            continue;
        };
        let named = o.positionals.contains(&r.branch);
        let yes = named
            || o.accept_fixes
            || (ctx.asker.terminal()
                && ctx.asker.ask(&Question::AcceptFixes {
                    branch: r.branch.clone(),
                    shown: fix_lines(&r.branch, &fixes, &record, &short),
                })? == Answer::Yes);
        if yes {
            fixes::accept(&mut record, r);
            changed = true;
        }
    }
    // Saved before the push, so a refused push leaves them accepted (FR-016).
    if changed {
        fixes::save(&ctx.dir, &record)?;
    }
    let report_dir = new_report_dir(ctx, "push-")?;
    let published = published_own_branch(&ctx.repo, &list);
    // Only the tip whose push failed: a build branch moved meanwhile (during
    // a question) waits no more.
    let build_moved = plan
        .build
        .as_ref()
        .is_some_and(|tip| rev_parse(&ctx.repo, &format!("refs/heads/{}", list.branch)).as_ref() != Some(tip));
    let going: Vec<String> = own
        .iter()
        .filter(|r| r.unaccepted_fixes().is_none() && published != Some(r.branch.as_str()))
        .map(|r| r.branch.clone())
        .chain(plan.build.iter().filter(|_| !build_moved).map(|_| list.branch.clone()))
        .collect();
    if !going.is_empty() {
        ctx.progress(&format!("pushing {} to origin", going.join(", ")));
    }
    // One push for every own branch; each branch's lines stay in the patch list's order.
    let fixes_of: Vec<Option<Vec<String>>> = own
        .iter()
        .map(|r| r.review.as_ref().map(|v| v.fixes.clone()).filter(|f| !f.is_empty()))
        .collect();
    let mut targets: Vec<&mut RebaseResult> = own.iter_mut().collect();
    let (shown, after) = push_each(
        &ctx.repo,
        &ctx.dir,
        &report_dir,
        &mut targets,
        published,
        &names,
        &substitutes,
    )?;
    let mut lines: Vec<String> = Vec::new();
    for ((r, shown), with_fixes) in own.iter().zip(shown).zip(&fixes_of) {
        match (r.push, with_fixes) {
            (Some(PushOutcome::Held), Some(f)) => lines.extend(held_note(&r.branch, f, &short, &names)),
            (Some(PushOutcome::Pushed), Some(f)) => {
                let ids: Vec<String> = f.iter().map(|c| names.commit(c, &short(c))).collect();
                lines.push(format!(
                    "  pushed {} to origin with the agent's fixes ({})",
                    names.branch(&r.branch),
                    ids.join(", ")
                ));
            }
            _ => lines.extend(shown),
        }
    }
    lines.extend(after);
    let mut refused = own.iter().any(|r| r.push == Some(PushOutcome::Refused));
    let mut pushed = own.iter().filter(|r| r.push == Some(PushOutcome::Pushed)).count();
    let mut total = own.len();
    // Checked again now that the own branches are pushed; the push takes
    // the planned tip itself, so a move in between is never pushed.
    let planned = plan.build.as_ref().filter(|tip| {
        !build_moved && rev_parse(&ctx.repo, &format!("refs/heads/{}", list.branch)).as_ref() == Some(*tip)
    });
    if plan.build.is_some() && planned.is_none() {
        nothing.push(format!("  {}: nothing to push", names.build_branch()));
    }
    if let Some(tip) = planned {
        total += 1;
        let log = Path::new(&report_dir).join("push.log");
        let result = push_build(&ctx.repo, &list.branch, Some(tip), &log);
        if result.pushed {
            pushed += 1;
            lines.push(format!("  pushed {} to origin", names.build_branch()));
        } else {
            refused = true;
            lines.push(format!(
                "  push of {} to origin failed: {}{}",
                names.build_branch(),
                result.reason.as_deref().unwrap_or("see the log"),
                result.log.as_deref().map(|l| format!(" ({l})")).unwrap_or_default()
            ));
            lines.push(format!("  retry: {}", retry_command(&list.branch)));
        }
        record_build_push(&ctx.repo, Some(&result));
    }
    lines.extend(nothing);
    // The logs are kept only for a refusal.
    let reports = Paths::new(&ctx.dir).reports();
    if !refused {
        let _ = std::fs::remove_dir_all(&report_dir);
    }
    prune(&reports, 10);
    let mut out = vec![headline(pushed, total)];
    out.extend(lines);
    Ok(Outcome::new(if refused { Exit::Usage } else { Exit::Ok }, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rebase::select::skipped;

    fn waits(branch: &str) -> RebaseResult {
        let mut r = skipped(branch, branch, &"1".repeat(40), "", String::new());
        r.to = Some("1".repeat(40));
        r.pending = Some(true);
        r
    }

    fn known(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// Contracts/cli.md: the question's lines and the held branch's note.
    #[test]
    fn a_held_branch_is_asked_about_with_its_fixes_or_noted_with_its_commands() {
        let mut record = Record::default();
        record.branches.insert(
            "fix-jump-to-blocked".into(),
            fixes::BranchFixes {
                base: "9".repeat(40),
                fixes: vec![fixes::Fix {
                    commit: "1".repeat(40),
                    subject: "fix: pass test on upstream 4f5e6d7".into(),
                    authored: 1,
                }],
                accepted: false,
            },
        );
        let short = |id: &str| id.chars().take(7).collect::<String>();
        let fixes = ["1".repeat(40)];
        assert_eq!(
            fix_lines("fix-jump-to-blocked", &fixes, &record, &short),
            [
                "fix-jump-to-blocked has fixes the agent made after its rebase:",
                "  1111111 fix: pass test on upstream 4f5e6d7",
            ]
        );
        assert_eq!(
            held_note("fix-jump-to-blocked", &fixes, &short, &Names::plain()),
            [
                "  not pushed fix-jump-to-blocked: the agent's fixes wait for your review",
                "    git show 1111111",
                "    accept them and push: debaser push fix-jump-to-blocked",
            ]
        );
        let mut r = waits("fix-jump-to-blocked");
        assert_eq!(r.unaccepted_fixes(), None);
        r.review = Some(crate::core::runstate::Review {
            fixes: fixes.to_vec(),
            accepted: false,
            base: "9".repeat(40),
            newest: true,
            worktree: None,
        });
        assert_eq!(r.unaccepted_fixes(), Some(&fixes[..]));
    }

    #[test]
    fn the_headline_says_what_was_pushed_of_what_waits() {
        assert_eq!(headline(1, 1), "debaser: pushed 1 branch to origin");
        assert_eq!(headline(4, 4), "debaser: pushed 4 branches to origin");
        assert_eq!(headline(3, 4), "debaser: pushed 3 of 4 branches waiting for a push");
        assert_eq!(headline(0, 1), "debaser: pushed 0 of 1 branch waiting for a push");
    }

    /// FR-009a: names that are neither an own branch nor the build branch
    /// fail the command, also next to good names.
    #[test]
    fn an_unknown_name_is_refused_before_anything_is_pushed() {
        let k = known(&["one", "two", "debaser"]);
        assert_eq!(
            plan(vec![waits("one")], None, &k, &strings(&["ghost"]), "debaser"),
            Err("ghost is neither an own branch of the patch list nor the build branch".into())
        );
        assert_eq!(
            plan(
                vec![waits("one")],
                None,
                &k,
                &strings(&["one", "ghost", "spook", "ghost"]),
                "debaser"
            ),
            Err("ghost, spook are neither own branches of the patch list nor the build branch".into())
        );
    }

    /// FR-009: everything that waits without names, in order, the build
    /// branch last; with names only those, a name that does not wait (a
    /// pinned own branch among them) gets "nothing to push".
    #[test]
    fn names_restrict_the_push_and_a_name_that_does_not_wait_has_nothing_to_push() {
        let k = known(&["one", "two", "pinned", "debaser"]);
        let all = plan(
            vec![waits("one"), waits("two")],
            Some("b".repeat(40)),
            &k,
            &[],
            "debaser",
        )
        .unwrap();
        let branches: Vec<&str> = all.own.iter().map(|r| r.branch.as_str()).collect();
        assert_eq!((branches, all.build.is_some()), (vec!["one", "two"], true));
        assert!(all.nothing.is_empty());
        let named = plan(
            vec![waits("one"), waits("two")],
            Some("b".repeat(40)),
            &k,
            &strings(&["two", "pinned"]),
            "debaser",
        )
        .unwrap();
        let branches: Vec<&str> = named.own.iter().map(|r| r.branch.as_str()).collect();
        assert_eq!((branches, named.build), (vec!["two"], None));
        assert_eq!(named.nothing, ["pinned"]);
        let build = plan(
            vec![waits("one")],
            Some("b".repeat(40)),
            &k,
            &strings(&["debaser"]),
            "debaser",
        )
        .unwrap();
        assert_eq!((build.own.len(), build.build.is_some()), (0, true));
        let none = plan(vec![], None, &k, &strings(&["debaser", "one"]), "debaser").unwrap();
        assert_eq!(none.nothing, ["debaser", "one"]);
    }
}
