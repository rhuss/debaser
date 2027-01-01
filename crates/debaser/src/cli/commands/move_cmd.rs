//! `debaser move` (port of `src/cli/commands/move.ts`; spec 003): reorders
//! the patch list from the command line, through numbered questions, or by a
//! proposal. It never resolves conflicts, calls the harness, pushes or builds
//! (FR-025).

use crate::ask::{Answer, Question};
use crate::cli::args::Options;
use crate::cli::commands::list::ordered;
use crate::cli::outcome::Outcome;
use std::sync::{Arc, Mutex};

use crate::core::context::{Context, ProgressHook};
use crate::core::errors::{Error, Exit, Result};
use crate::core::order::{At, Proposal, move_to, place, resolve_ref, same_order};
use crate::core::patchlist::{self, Patch};
use crate::live::task_view::TaskView;
use crate::live::term::{Tone, paint};
use crate::plugins::sources::parse::source_key;
use crate::run::propose::compute_proposal;
use crate::run::r#where::refuse_while_running;
use crate::views::propose::{Verdict, hint, render, verdict, why_unchanged};

/// The option combinations `move` takes (FR-006).
fn check_options(o: &Options) -> Result<()> {
    let r#ref = o.positionals.first();
    let placed = o.after.is_some() || o.before.is_some();
    if o.propose {
        if r#ref.is_some() || placed {
            return Err(Error::Usage("--propose takes no patch, --after or --before".into()));
        }
        return Ok(());
    }
    if o.yes || o.fetch {
        return Err(Error::Usage("--yes and --fetch go with --propose".into()));
    }
    if o.after.is_some() && o.before.is_some() {
        return Err(Error::Usage("--after and --before can't be used together".into()));
    }
    match r#ref {
        Some(r) if !placed => Err(Error::Usage(format!(
            "move {r} needs --after <patch> or --before <patch>"
        ))),
        None if placed => Err(Error::Usage(
            "name the patch to move: move <patch> --after|--before <patch>".into(),
        )),
        _ => Ok(()),
    }
}

/// Saves `patches` as the live list.
fn save(ctx: &mut Context, patches: Vec<Patch>) -> Result<()> {
    let list = ctx
        .list
        .as_mut()
        .ok_or_else(|| Error::msg("there is no patch list yet"))?;
    patchlist::save_order(&ctx.dir, &list.patches, &patches)?;
    list.patches = patches;
    Ok(())
}

/// Where the patch with `moved`'s source is in `patches`.
fn index_of(patches: &[Patch], moved: &Patch) -> usize {
    let key = source_key(&moved.source);
    patches.iter().position(|p| source_key(&p.source) == key).unwrap_or(0)
}

/// Prints `lines` on stdout right away, as a list shown between questions.
fn show(ctx: &Context, lines: &[String]) {
    ctx.output.out(format!("{}\n", lines.join("\n")).as_bytes());
}

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    check_options(o)?;
    // `main` holds the run lock and read the list under it, until the list is written (FR-023).
    let list = ctx.list_of()?.clone();
    // Every form refuses before any question or merge test (FR-022).
    refuse_while_running(ctx)?;
    if list.patches.len() < 2 {
        return Ok(Outcome::new(Exit::Ok, vec!["nothing to reorder".into()]));
    }
    if o.propose {
        return proposed(ctx, o.fetch, o.yes, compute_proposal);
    }
    let Some(arg) = o.positionals.first() else {
        return interactive(ctx);
    };
    let r#ref = |a: &str| resolve_ref(&list.patches, a, &list.upstream.repo);
    let from = r#ref(arg)?;
    let moved = list.patches[from].clone();
    let at = match (&o.after, &o.before) {
        (Some(after), _) => At::After(r#ref(after)?),
        (None, Some(before)) => At::Before(r#ref(before)?),
        (None, None) => unreachable!("checked by check_options"),
    };
    let next = place(&list.patches, from, at)?;
    if same_order(&next, &list.patches) {
        return Ok(Outcome::new(Exit::Ok, vec!["the order is unchanged".into()]));
    }
    let marked = index_of(&next, &moved);
    save(ctx, next)?;
    Ok(Outcome::new(Exit::Ok, ordered(ctx, &[marked], None)?))
}

/// Plain `move` on a terminal (FR-009 to FR-012): numbered questions on a copy
/// of the list, saved once at the end when the order changed.
fn interactive(ctx: &mut Context) -> Result<Outcome> {
    if !ctx.asker.terminal() {
        return Err(Error::Usage(
            "move without a patch needs a terminal; use move <patch> --after|--before <patch> or move --propose".into(),
        ));
    }
    let saved = ctx.list_of()?.patches.clone();
    let count = saved.len();
    let mut patches = saved.clone();
    show(ctx, &ordered(ctx, &[], None)?);
    while let Answer::Number(from) = ctx.asker.ask(&Question::MovePick { count })? {
        let Answer::Number(to) = ctx.asker.ask(&Question::MoveTarget { count })? else {
            break;
        };
        patches = move_to(&patches, from - 1, to - 1);
        show(ctx, &ordered(ctx, &[to - 1], Some(&patches))?);
        if ctx.asker.ask(&Question::MoveAnother)? != Answer::Yes {
            break;
        }
    }
    if same_order(&patches, &saved) {
        return Ok(Outcome::new(Exit::Ok, vec!["the order is unchanged".into()]));
    }
    save(ctx, patches)?;
    Ok(Outcome::new(Exit::Ok, vec!["saved the new order".into()]))
}

/// The checklist `move --propose` shows on a terminal while it tests merges.
/// Progress lines (notes, warnings) wait until the list is closed, then print
/// on stderr below it.
struct Checklist {
    view: TaskView,
    held: Arc<Mutex<Vec<String>>>,
    progress: ProgressHook,
}

impl Checklist {
    /// On a terminal that takes colors, unless something else listens already.
    fn start(ctx: &mut Context) -> Option<Checklist> {
        if !ctx.color || ctx.sink.is_some() || ctx.on_task.is_some() {
            return None;
        }
        let branch = ctx.list.as_ref().map(|l| l.branch.clone());
        let view = TaskView::start("move --propose", branch, true);
        let (tasks, meters) = (view.clone(), view.clone());
        ctx.on_task = Some(Box::new(move |id, state, detail| {
            tasks.task(id, state, detail.unwrap_or(""))
        }));
        ctx.on_meter = Some(Box::new(move |id, done, total| meters.meter(id, done, total)));
        let held = Arc::new(Mutex::new(Vec::new()));
        let h = held.clone();
        let progress = std::mem::replace(
            &mut ctx.on_progress,
            Box::new(move |line| h.lock().unwrap_or_else(|e| e.into_inner()).push(line.to_string())),
        );
        Some(Checklist { view, held, progress })
    }

    /// Leaves the list in the scrollback (a running task failed with
    /// `failed`), puts the hooks back, and prints the held lines: warnings in
    /// amber, the rest dimmed.
    fn close(self, ctx: &mut Context, failed: bool) {
        self.view.close(failed);
        ctx.on_task = None;
        ctx.on_meter = None;
        ctx.on_progress = self.progress;
        for line in self.held.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            let tone = if line.starts_with("warning:") {
                Tone::Yellow
            } else {
                Tone::Dim
            };
            ctx.output
                .err(format!("{}\n", paint(&format!("debaser: {line}"), Some(tone), true)).as_bytes());
        }
    }
}

/// `move --propose` (FR-013 to FR-021): shows a conflict-reducing order and
/// applies it on yes, or with `--yes`; it never starts a build (FR-018).
/// `compute` is the proposal's git work, replaceable in tests. The notes lead
/// stdout on every outcome (FR-006 of spec 010).
pub fn proposed(
    ctx: &mut Context,
    fetch: bool,
    yes: bool,
    compute: impl Fn(&Context, bool) -> Result<(Proposal, Vec<String>, Vec<String>)>,
) -> Result<Outcome> {
    let checklist = Checklist::start(ctx);
    let computed = compute(ctx, fetch);
    if let Some(c) = checklist {
        c.close(ctx, computed.is_err());
    }
    let (p, names, notes) = computed?;
    let color = ctx.color;
    let mut shown: Vec<String> = notes.into_iter().map(|n| paint(&n, Some(Tone::Dim), color)).collect();
    shown.extend(render(&p, &names, ctx.color));
    let moved: Vec<usize> = p
        .proposed
        .iter()
        .enumerate()
        .filter(|(at, index)| **index != p.current[*at])
        .map(|(at, _)| at)
        .collect();
    let with = |last: &str| {
        let mut lines = shown.clone();
        lines.extend([String::new(), last.to_string()]);
        Outcome::new(Exit::Ok, lines)
    };
    if p.kept {
        return Ok(with(&verdict(
            "the proposed order merges with more conflicts than the current one; the current order stays",
            Verdict::Warn,
            color,
        )));
    }
    if moved.is_empty() {
        let best = verdict(
            "the current order is already the best order found",
            if p.counts.proposed == 0 {
                Verdict::Good
            } else {
                Verdict::Warn
            },
            color,
        );
        return Ok(with(&format!("{best}{}", why_unchanged(&p, color))));
    }
    let mut lines = shown.clone();
    lines.push(String::new());
    if !yes {
        if !ctx.asker.terminal() {
            return Ok(with(&hint(
                "run ",
                "debaser move --propose --yes",
                " to apply it",
                color,
            )));
        }
        show(ctx, &lines);
        lines.clear();
        if ctx.asker.ask(&Question::ApplyProposal)? != Answer::Yes {
            return Ok(Outcome::new(
                Exit::Ok,
                vec![verdict("the order is unchanged", Verdict::Quiet, color)],
            ));
        }
    }
    let current = ctx.list_of()?.patches.clone();
    save(ctx, p.proposed.iter().map(|&i| current[i].clone()).collect())?;
    lines.extend(ordered(ctx, &moved, None)?);
    lines.extend([String::new(), hint("next: ", "debaser build", "", color)]);
    Ok(Outcome::new(Exit::Ok, lines))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::{Asker, NoTerminalAsker};
    use crate::cli::output::Output;
    use crate::core::order::{Counts, Unavoidable, UpstreamConflict};
    use crate::core::patchlist::{Source, Upstream, create, save as save_list};
    use crate::core::paths::Env;

    /// Answers yes to everything, as a terminal would with "y" typed.
    struct Yes;
    impl Asker for Yes {
        fn ask(&self, _: &Question) -> Result<Answer> {
            Ok(Answer::Yes)
        }
    }

    fn patch(name: &str) -> Patch {
        Patch {
            source: Source::Branch { name: name.into() },
            description: name.into(),
            added: "2026-11-26".into(),
            substitution: None,
            pin: None,
            acceptance: None,
        }
    }

    #[test]
    fn a_proposal_that_verifies_with_more_conflicts_keeps_the_current_order_even_with_yes_and_still_shows_what_no_order_avoids()
     {
        let dir = std::env::temp_dir().join(format!("debaser-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        list.patches = ["a", "b", "c"].map(patch).to_vec();
        save_list(&dir, &list).unwrap();
        let was = std::fs::read_to_string(dir.join("patches.json")).unwrap();
        // The pure ordering moved c first, but merging that order conflicted more (FR-016).
        let proposal = Proposal {
            current: vec![0, 1, 2],
            proposed: vec![0, 1, 2],
            reasons: vec![],
            unavoidable: vec![Unavoidable {
                a: 0,
                b: 1,
                files: vec!["x.ts".into()],
            }],
            upstream: vec![UpstreamConflict {
                index: 2,
                files: vec!["u.ts".into()],
            }],
            skipped: vec![],
            counts: Counts {
                current: 1,
                proposed: 2,
            },
            kept: true,
        };
        let names: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        for yes in [true, false] {
            let asker: Box<dyn Asker> = if yes {
                Box::new(NoTerminalAsker {
                    offers_trust_recipe: false,
                })
            } else {
                Box::new(Yes)
            };
            let mut ctx = Context::new(dir.clone(), dir.clone(), Env::new(), Output::capture().0, asker);
            ctx.list = Some(list.clone());
            let r = proposed(&mut ctx, false, yes, |_, _| {
                Ok((proposal.clone(), names.clone(), Vec::new()))
            })
            .unwrap();
            assert_eq!(r.code, Exit::Ok);
            assert_eq!(
                r.lines.last().unwrap(),
                "the proposed order merges with more conflicts than the current one; the current order stays"
            );
            assert!(r.lines.contains(&"    a and b: x.ts".to_string()));
            assert!(r.lines.contains(&"    c: u.ts".to_string()));
            assert!(
                r.lines
                    .contains(&"  conflicts: current order 1, proposed order 2".to_string())
            );
            assert_eq!(std::fs::read_to_string(dir.join("patches.json")).unwrap(), was);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Answers no to everything, as a terminal would with "n" typed.
    struct No;
    impl Asker for No {
        fn ask(&self, _: &Question) -> Result<Answer> {
            Ok(Answer::No)
        }
    }

    #[test]
    fn the_note_line_precedes_the_proposal_in_every_outcome() {
        let dir = std::env::temp_dir().join(format!("debaser-move-note-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The applied outcome shows the reordered list, which reads the repository.
        std::process::Command::new("git")
            .arg("init")
            .arg("-q")
            .arg(&dir)
            .status()
            .unwrap();
        let mut list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        list.patches = ["a", "b"].map(patch).to_vec();
        save_list(&dir, &list).unwrap();
        let proposal = |kept: bool, best: bool| {
            let (current, proposed) = ([0, 1], if best { vec![0, 1] } else { vec![1, 0] });
            Proposal {
                current: current.to_vec(),
                proposed,
                reasons: vec![],
                unavoidable: vec![],
                upstream: vec![],
                skipped: vec![],
                counts: Counts {
                    current: 1,
                    proposed: 2,
                },
                kept,
            }
        };
        let names: Vec<String> = ["a", "b"].map(String::from).to_vec();
        let note = "note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged";
        let outcomes: Vec<(&'static str, bool, bool, bool)> = vec![
            ("kept", true, false, false),
            ("kept with --yes", true, false, true),
            ("already best", false, true, false),
            ("off a terminal", false, false, false),
            ("declined", false, false, false),
            ("applied with --yes", false, false, true),
        ];
        for (name, kept, best, yes) in outcomes {
            let asker: Box<dyn Asker> = if yes {
                Box::new(Yes)
            } else if name == "declined" {
                Box::new(No)
            } else {
                Box::new(NoTerminalAsker {
                    offers_trust_recipe: false,
                })
            };
            let (output, shown) = Output::capture();
            let mut ctx = Context::new(dir.clone(), dir.clone(), Env::new(), output, asker);
            ctx.list = Some(list.clone());
            let p = if kept {
                proposal(true, false)
            } else {
                proposal(false, best)
            };
            let r = proposed(&mut ctx, false, yes, |_, _| {
                Ok((p.clone(), names.clone(), vec![note.to_string()]))
            })
            .unwrap();
            assert_eq!(r.code, Exit::Ok, "{name}");
            if name == "declined" {
                // The note went out on stdout with the proposal before the question.
                let text = shown.lock().unwrap_or_else(|e| e.into_inner()).stdout_text();
                assert!(text.starts_with(&format!("{note}\n")), "{name}: {text}");
                assert_eq!(r.lines.first().unwrap(), "the order is unchanged", "{name}");
            } else {
                assert_eq!(r.lines.first().unwrap(), note, "{name}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_option_combinations_are_checked_first() {
        let o = |f: fn(&mut Options)| {
            let mut o = Options::default();
            f(&mut o);
            check_options(&o).map_err(|e| e.to_string())
        };
        assert_eq!(
            o(|o| {
                o.propose = true;
                o.after = Some("1".into());
            }),
            Err("--propose takes no patch, --after or --before".into())
        );
        assert_eq!(o(|o| o.yes = true), Err("--yes and --fetch go with --propose".into()));
        assert_eq!(
            o(|o| o.positionals = vec!["2".into()]),
            Err("move 2 needs --after <patch> or --before <patch>".into())
        );
        assert_eq!(
            o(|o| o.before = Some("1".into())),
            Err("name the patch to move: move <patch> --after|--before <patch>".into())
        );
        assert_eq!(o(|_| {}), Ok(()));
    }
}
