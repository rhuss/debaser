//! The block of agent fixes to review (spec 013, FR-013, FR-015, research
//! R5, R7): one entry per own branch held back for review of its agent
//! fixes, with the commands to look at them, to accept them and push, and to
//! reject them and keep the rebase. Each command stands alone on a line of
//! its own, as in spec 011's own-branch block, so it can be copied as it is.
//!
//! It returns lines; the callers print them.

use std::collections::HashMap;

use crate::core::context::Context;
use crate::core::runstate::{Review, RunState};
use crate::git::git::short_ids;
use crate::rebase::own_block::{PathStyle, shown_path};
use crate::rebase::push::{retry_command, word};
use crate::views::names::Names;

/// One branch of the block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub branch: String,
    pub review: Review,
    /// The branch waits for a push, so `debaser push <b>` accepts and
    /// pushes it; one that kept fixes without a rebase waiting gets no such
    /// command (its fixes are held until its next rebase).
    pub waits: bool,
}

/// The branches of a run whose agent fixes wait for review: not accepted,
/// not pushed; in patch-list order.
pub fn entries_of_run(run: &RunState) -> Vec<Entry> {
    let mut found: Vec<(usize, Entry)> = run
        .rebased
        .iter()
        .flatten()
        .filter(|r| r.fixes_to_review())
        .filter_map(|r| {
            let review = r.review.as_ref()?;
            let at = run.plan.iter().position(|p| p.display == r.patch).unwrap_or(usize::MAX);
            Some((
                at,
                Entry {
                    branch: r.branch.clone(),
                    review: review.clone(),
                    waits: r.waits_for_push(),
                },
            ))
        })
        .collect();
    found.sort_by_key(|(at, _)| *at);
    found.into_iter().map(|(_, e)| e).collect()
}

/// Every commit the block names (the fixes and the bases), for
/// [`crate::git::git::short_ids`].
pub fn commits_of(entries: &[Entry]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in entries {
        out.extend(e.review.fixes.iter().cloned());
        out.push(e.review.base.clone());
    }
    out.retain(|c| !c.is_empty());
    out
}

/// One way out of an entry: what it does, then its commands.
struct Way {
    label: String,
    commands: Vec<String>,
}

/// An entry's branch line and its ways out, worktrees named by `path` and
/// commits by `short`.
fn shown(
    e: &Entry,
    path: &dyn Fn(&str) -> String,
    short: &HashMap<String, String>,
    names: &Names,
) -> (String, Vec<Way>) {
    let id = |sha: &str| crate::git::git::short_of(short, sha);
    let v = &e.review;
    let b = &e.branch;
    let base = id(&v.base);
    let worktree = v.worktree.as_deref().map(path);
    let reject = if v.newest {
        Way {
            label: "reject them and keep the rebase".into(),
            commands: vec![match &worktree {
                Some(w) => format!("git -C {} reset --keep {}", word(w), word(&base)),
                None => format!("git branch -f {} {}", word(b), word(&base)),
            }],
        }
    } else {
        // A reset would drop the user's commits after the fix: only the fixes' lines go.
        let ids: Vec<String> = v.fixes.iter().map(|f| id(f)).collect();
        let lines = if ids.len() == 1 { "line" } else { "lines" };
        let here = if worktree.is_none() {
            format!(" (this checks {b} out here first)")
        } else {
            String::new()
        };
        Way {
            label: format!(
                "reject them and keep the rebase: later commits on the branch are yours, so delete only the {lines} of {} in the editor{here}",
                ids.join(", ")
            ),
            commands: vec![match &worktree {
                Some(w) => format!("git -C {} rebase -i {}", word(w), word(&base)),
                None => format!("git rebase -i {} {}", word(&base), word(b)),
            }],
        }
    };
    let mut ways = vec![Way {
        label: "look at them".into(),
        commands: v.fixes.iter().map(|f| format!("git show {}", id(f))).collect(),
    }];
    if e.waits {
        ways.push(Way {
            label: "accept them and push".into(),
            commands: vec![retry_command(b)],
        });
    }
    ways.push(reject);
    (
        format!("{}: not pushed until you accept the agent's fixes", names.branch(b)),
        ways,
    )
}

/// The block in terminal output: the heading two spaces in, each branch at
/// four, labels at six, commands at eight, in `status` too, as spec 011's
/// `own branches:` block that follows it. No lines without an entry.
pub fn lines(entries: &[Entry], style: &PathStyle, short: &HashMap<String, String>, names: &Names) -> Vec<String> {
    if entries.is_empty() {
        return Vec::new();
    }
    let path = |w: &str| shown_path(w, style);
    let mut out = vec!["  agent fixes to review:".to_string()];
    for e in entries {
        let (head, ways) = shown(e, &path, short, names);
        out.push(format!("    {head}"));
        for way in ways {
            out.push(format!("      {}:", way.label));
            out.extend(way.commands.iter().map(|c| format!("        {c}")));
        }
    }
    out
}

/// The body of `report.md`'s "Agent fixes to review": absolute paths, the
/// commands of each way in a fenced block; no lines without an entry.
pub fn markdown(entries: &[Entry], short: &HashMap<String, String>, names: &Names) -> Vec<String> {
    let path = |w: &str| w.to_string();
    let mut out: Vec<String> = Vec::new();
    for e in entries {
        let (head, ways) = shown(e, &path, short, names);
        out.push(format!("- {head}"));
        for way in ways {
            out.push(format!("  - {}:", way.label));
            out.push("    ```".into());
            out.extend(way.commands.iter().map(|c| format!("    {c}")));
            out.push("    ```".into());
        }
    }
    out
}

/// A run's entries with the short ids their lines name (one git call when
/// there is an entry).
fn of_run(ctx: &Context, run: &RunState) -> (Vec<Entry>, HashMap<String, String>) {
    let mut entries = entries_of_run(run);
    // A `rebase` run has no plan: the patch list gives the order.
    if let Some(list) = ctx.list.as_ref() {
        let at = |e: &Entry| {
            run.rebased
                .iter()
                .flatten()
                .find(|r| r.branch == e.branch)
                .and_then(|r| {
                    list.patches
                        .iter()
                        .position(|p| crate::plugins::sources::parse::display(&p.source) == r.patch)
                })
                .unwrap_or(usize::MAX)
        };
        entries.sort_by_key(at);
    }
    let commits = commits_of(&entries);
    let refs: Vec<&str> = commits.iter().map(String::as_str).collect();
    let short = short_ids(&ctx.repo, &refs);
    (entries, short)
}

/// A run's block in terminal output, worktrees named from the directory
/// debaser was run from.
pub fn run_lines(ctx: &Context, run: &RunState, names: &Names) -> Vec<String> {
    let (entries, short) = of_run(ctx, run);
    lines(&entries, &PathStyle::Relative(ctx.cwd.clone()), &short, names)
}

/// A run's block as `report.md`'s "Agent fixes to review" section body.
pub fn run_markdown(ctx: &Context, run: &RunState, names: &Names) -> Vec<String> {
    let (entries, short) = of_run(ctx, run);
    markdown(&entries, &short, names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::{Source, Upstream, create};
    use crate::core::runstate::{Phase, PlannedPatch, PushOutcome, RebaseOutcome, Start, UpstreamTip};
    use crate::rebase::select::skipped;
    use crate::timings::Command;
    use crate::views::names::NameMode;

    const FIX: &str = "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b";
    const FIX2: &str = "5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e";
    const BASE: &str = "9f8e7d6c5b4a39281706f5e4d3c2b1a098765432";

    fn short() -> HashMap<String, String> {
        [(FIX, "1a2b3c4"), (FIX2, "5d6e7f8"), (BASE, "9f8e7d6")]
            .into_iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    fn entry(branch: &str, fixes: &[&str], newest: bool, worktree: Option<&str>) -> Entry {
        Entry {
            waits: true,
            branch: branch.into(),
            review: Review {
                fixes: fixes.iter().map(|f| f.to_string()).collect(),
                accepted: false,
                base: BASE.into(),
                newest,
                worktree: worktree.map(String::from),
            },
        }
    }

    fn plain() -> Names {
        Names::plain()
    }

    #[test]
    fn a_held_branch_gets_its_look_accept_and_reject_commands() {
        let entries = [
            entry("fix-jump-to-blocked", &[FIX], true, Some("/w/fix jump")),
            entry("room", &[FIX2], true, None),
        ];
        let lines = lines(&entries, &PathStyle::Absolute, &short(), &plain());
        assert_eq!(
            lines,
            [
                "  agent fixes to review:",
                "    fix-jump-to-blocked: not pushed until you accept the agent's fixes",
                "      look at them:",
                "        git show 1a2b3c4",
                "      accept them and push:",
                "        debaser push fix-jump-to-blocked",
                "      reject them and keep the rebase:",
                "        git -C '/w/fix jump' reset --keep 9f8e7d6",
                "    room: not pushed until you accept the agent's fixes",
                "      look at them:",
                "        git show 5d6e7f8",
                "      accept them and push:",
                "        debaser push room",
                "      reject them and keep the rebase:",
                "        git branch -f room 9f8e7d6",
            ]
        );
        assert!(super::lines(&[], &PathStyle::Absolute, &short(), &plain()).is_empty());
        assert!(markdown(&[], &short(), &plain()).is_empty());
        assert_eq!(commits_of(&entries[..1]), [FIX, BASE]);
    }

    /// FR-015: commits of the user's after the fix: `rebase -i`, naming the
    /// lines to delete; without a worktree git checks the branch out first.
    #[test]
    fn later_commits_of_the_users_get_rebase_i_naming_the_fix_lines() {
        let one = entry("status-indicator-room", &[FIX2], false, None);
        let two = entry("mine", &[FIX, FIX2], false, Some("/w/mine"));
        let lines = lines(&[one, two], &PathStyle::Absolute, &short(), &plain());
        assert_eq!(
            lines[6..8],
            [
                "      reject them and keep the rebase: later commits on the branch are yours, so delete only the line of 5d6e7f8 in the editor (this checks status-indicator-room out here first):".to_string(),
                "        git rebase -i 9f8e7d6 status-indicator-room".into(),
            ]
        );
        assert_eq!(
            lines[9..12],
            [
                "      look at them:".to_string(),
                "        git show 1a2b3c4".into(),
                "        git show 5d6e7f8".into(),
            ]
        );
        assert_eq!(
            lines[14..16],
            [
                "      reject them and keep the rebase: later commits on the branch are yours, so delete only the lines of 1a2b3c4, 5d6e7f8 in the editor:".to_string(),
                "        git -C /w/mine rebase -i 9f8e7d6".into(),
            ]
        );
    }

    #[test]
    fn the_report_fences_each_command_of_a_way_out() {
        let entries = [entry("room", &[FIX2], true, Some("/w/room"))];
        assert_eq!(
            markdown(&entries, &short(), &plain()),
            [
                "- room: not pushed until you accept the agent's fixes",
                "  - look at them:",
                "    ```",
                "    git show 5d6e7f8",
                "    ```",
                "  - accept them and push:",
                "    ```",
                "    debaser push room",
                "    ```",
                "  - reject them and keep the rebase:",
                "    ```",
                "    git -C /w/room reset --keep 9f8e7d6",
                "    ```",
            ]
        );
        // With names: the branch links to origin in the report.
        let list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        let md = Names::of_target(NameMode::Markdown, "github.com/me/widget", &list);
        assert_eq!(
            markdown(&entries, &short(), &md)[0],
            "- [room](https://github.com/me/widget/tree/room): not pushed until you accept the agent's fixes"
        );
    }

    /// The run's held branches: not accepted, not pushed, in the list's order.
    #[test]
    fn a_runs_entries_are_its_unaccepted_unpushed_reviews_in_list_order() {
        let mut run = RunState::new(
            Command::Build,
            "t".into(),
            Start::default(),
            UpstreamTip::default(),
            Phase::Report,
        );
        let planned = |name: &str| PlannedPatch {
            substitution: None,
            source: Source::Branch { name: name.into() },
            display: name.into(),
            description: String::new(),
            commit: None,
            r#ref: String::new(),
            pr_link: None,
            pr_body: None,
            pr_state: None,
            pin: None,
            acceptance: None,
            skip: None,
            merge: None,
            older: None,
            replaced: None,
            held: None,
            divergence: None,
        };
        run.plan = vec![planned("a"), planned("b"), planned("c"), planned("d")];
        let with = |name: &str, accepted: bool, push: Option<PushOutcome>| {
            let mut r = skipped(name, name, BASE, "", String::new());
            r.outcome = RebaseOutcome::Rebased;
            r.push = push;
            r.review = Some(Review {
                fixes: vec![FIX.into()],
                accepted,
                base: BASE.into(),
                newest: true,
                worktree: None,
            });
            r
        };
        run.rebased = Some(vec![
            with("c", false, Some(PushOutcome::Held)),
            with("a", false, None),
            with("b", true, None),
            with("d", false, Some(PushOutcome::Pushed)),
        ]);
        let branches: Vec<String> = entries_of_run(&run).into_iter().map(|e| e.branch).collect();
        assert_eq!(branches, ["a", "c"]);
    }
}
