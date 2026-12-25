//! Which patches a failure points at (spec 016): reproduce the failure, find
//! the merge that brought it in, run that patch alone on upstream, and look
//! for the other side of a clash in pairs. A later failure in the same run
//! tries the patches an earlier one was attributed to before the search.

pub mod earlier;
pub mod search;

use std::path::Path;

use crate::core::context::Context;
use crate::core::errors::Result;
use crate::core::runstate::{Attribution, AttributionKind, RunState, Unattributed};
use crate::git::merge::files_touched_by_merge;
use crate::live::events::AttributePhase;
use crate::plugins::parsers::generic::failure_text;
use crate::plugins::parsers::registry::for_step;
use crate::plugins::parsers::{FailedTest, FailureParser, unique};
use crate::recipes::format::Step;
use crate::run::common::ms;
use crate::run::live::{Trying, attribute_progress};
use crate::steps::commands::narrowed;
use crate::steps::isolated::{Isolated, Selected, run_selected};
use crate::timings::{self, Timing};

/// A merged patch: its name, the commit merged and its merge commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    pub display: String,
    pub r#ref: String,
    pub merge: String,
}

/// The patches a failure points at, drift first, then clashes, each in merge
/// order; without any, why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attributed {
    pub found: Vec<Attribution>,
    pub unattributed: Option<Unattributed>,
}

/// Who a failure of `step` points at. `before` is the tree it happened on:
/// the commit before the fix that answered it (`fix` is that fix's number), or
/// the current commit at a stop (`fix` is `None`). `log` is its output.
///
/// Each failing test is attributed on its own where the step can be limited to
/// test files; otherwise the step as a whole stands for one test.
pub fn attribute(
    ctx: &Context,
    run: &RunState,
    fix: Option<usize>,
    step: &str,
    merged: &[Merged],
    before: &str,
    log: &Path,
) -> Result<Attributed> {
    attribute_inner(ctx, run, None, fix, step, merged, before, log)
}

/// Finished-build attribution with live progress and a timing item per run.
/// The snapshot keeps the isolated runner's read-only run context separate
/// from the timing collection being updated.
pub fn attribute_live(
    ctx: &Context,
    run: &mut RunState,
    fix: usize,
    step: &str,
    merged: &[Merged],
    before: &str,
    log: &Path,
) -> Result<Attributed> {
    let snapshot = run.clone();
    attribute_inner(
        ctx,
        &snapshot,
        Some(&mut run.timing),
        Some(fix),
        step,
        merged,
        before,
        log,
    )
}

#[allow(clippy::too_many_arguments)]
fn attribute_inner(
    ctx: &Context,
    run: &RunState,
    timing: Option<&mut Timing>,
    fix: Option<usize>,
    step: &str,
    merged: &[Merged],
    before: &str,
    log: &Path,
) -> Result<Attributed> {
    let nothing = |why: Unattributed| {
        ctx.progress(&match why {
            Unattributed::NotReproduced => format!("the {step} failure did not reproduce; not attributed"),
            Unattributed::NoPatchNamed => {
                format!("no merge shows the {step} failure and no merged patch touches a file it names; not attributed")
            }
            Unattributed::Unclear => format!("{}; not attributed", why.words()),
        });
        Ok(Attributed {
            found: Vec::new(),
            unattributed: Some(why),
        })
    };
    let Some(step) = ctx.recipe_of()?.steps.iter().find(|s| s.name == step) else {
        return nothing(Unattributed::Unclear);
    };
    let text = std::fs::read(log)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let mut search = Search {
        ctx,
        run,
        timing,
        fix,
        step,
        parser: for_step(step.parser.map(|p| p.as_str())),
        merged,
        counting: Counting::Step,
        latest_narrowed: None,
        latest_full: None,
        ran: Vec::new(),
    };
    search.show(Trying::default());
    if !search.reproduce(before, &text)? {
        return nothing(Unattributed::NotReproduced);
    }
    let candidates = search.candidates(&text);
    let mut results = Vec::new();
    let mut at = search.try_earlier(&candidates)?;
    search.first_failing(&mut at)?;
    let missed = at.iter().filter(|found| found.is_none()).count();
    if missed > 0 {
        results.push(shown_by_no_merge(merged, &candidates));
    }
    for (found, _) in merged.iter().enumerate() {
        let tests: Vec<usize> = (0..at.len()).filter(|test| at[*test] == Some(found)).collect();
        if !tests.is_empty() {
            search.confirm(found, tests, &candidates[..found], &mut results)?;
        }
    }
    let mut entries: Vec<Attribution> = Vec::new();
    for entry in results.iter().flat_map(|r| r.as_ref().ok()).flatten() {
        if !entries.contains(entry) {
            entries.push(entry.clone());
        }
    }
    if entries.is_empty() {
        let mut reasons = results.into_iter().filter_map(std::result::Result::err);
        let first = reasons.next().unwrap_or(Unattributed::Unclear);
        return nothing(if reasons.all(|r| r == first) {
            first
        } else {
            Unattributed::Unclear
        });
    }
    let position = |patch: &str| merged.iter().position(|m| m.display == patch);
    entries.sort_by_key(|a| {
        (
            a.kind == AttributionKind::BuildClash,
            position(&a.patch),
            a.others.iter().map(|other| position(other)).collect::<Vec<_>>(),
        )
    });
    Ok(Attributed {
        found: entries,
        unattributed: None,
    })
}

/// What came out for some of the counting tests: the patches, or why there are none.
type Finding = std::result::Result<Vec<Attribution>, Unattributed>;

/// One clash of `sides`, each handed off naming the others.
fn clash_of(sides: &[&Merged]) -> Vec<Attribution> {
    sides
        .iter()
        .map(|side| clash_with(side, sides.iter().copied().filter(|other| !std::ptr::eq(*other, *side))))
        .collect()
}

fn clash_with<'a>(patch: &Merged, others: impl Iterator<Item = &'a Merged>) -> Attribution {
    Attribution {
        kind: AttributionKind::BuildClash,
        patch: patch.display.clone(),
        others: others.map(|other| other.display.clone()).collect(),
    }
}

/// A failure at no merge (FR-018): the patches touching a file it names clash;
/// a lone one clashes with the rest merged.
fn shown_by_no_merge(merged: &[Merged], candidates: &[bool]) -> Finding {
    let sides = picked(merged, candidates);
    match sides.as_slice() {
        [] => Err(Unattributed::NoPatchNamed),
        [_] if merged.len() == 1 => Err(Unattributed::Unclear),
        [one] => Ok(vec![clash_with(
            one,
            merged.iter().filter(|other| !std::ptr::eq(*other, *one)),
        )]),
        sides => Ok(clash_of(sides)),
    }
}

fn picked<'a>(merged: &'a [Merged], candidates: &[bool]) -> Vec<&'a Merged> {
    merged
        .iter()
        .zip(candidates)
        .filter(|(_, candidate)| **candidate)
        .map(|(m, _)| m)
        .collect()
}

/// What counts as the failure in every run after the reproduction (FR-003).
enum Counting {
    /// These tests, in runs limited to the `files` of the reproduction.
    Tests { files: Vec<String>, tests: Vec<FailedTest> },
    /// The full step, as one test that fails where the step does.
    Step,
}

/// A run after the reproduction: `refs` merged onto `base`, how the step came
/// out there, and which of the counting tests failed.
struct Ran {
    base: String,
    refs: Vec<String>,
    outcome: Isolated,
    failed: Vec<usize>,
}

/// One attribution: what it runs, and what counts as the failure.
struct Search<'a> {
    ctx: &'a Context,
    run: &'a RunState,
    timing: Option<&'a mut Timing>,
    fix: Option<usize>,
    step: &'a Step,
    parser: &'static dyn FailureParser,
    merged: &'a [Merged],
    counting: Counting,
    /// How long the latest narrowed and the latest full run took.
    latest_narrowed: Option<f64>,
    latest_full: Option<f64>,
    /// The runs so far: the search repeats none that the check of an earlier
    /// result took.
    ran: Vec<Ran>,
}

impl Search<'_> {
    /// Reproduces the failure on the tree it happened on (FR-001, FR-002):
    /// only the failing files when the step takes a list of tests and the log
    /// names some, else, or when none of its tests fails there, the full step.
    /// False when that passes too.
    fn reproduce(&mut self, before: &str, text: &str) -> Result<bool> {
        let tree = if self.fix.is_some() {
            "on the tree before the fix"
        } else {
            "on the stopped tree"
        };
        let reproducing = Trying {
            phase: Some(AttributePhase::Reproduce),
            ..Trying::default()
        };
        let name = &self.step.name;
        let failures = self.parser.parse(text, &self.ctx.repo.display().to_string()).failures;
        if let Some(files) = narrowed(self.step, files_of(&failures)) {
            self.say(
                &format!("running {name} {tree}, only the failing files"),
                Trying {
                    narrowed: true,
                    ..reproducing.clone()
                },
            );
            let selected = self.isolated("reproduce", before, &[], Some(&files))?;
            let again = self.failures_in(&selected);
            let mut counting: Vec<FailedTest> = Vec::new();
            for test in failures {
                if again.contains(&test) && !counting.contains(&test) {
                    counting.push(test);
                }
            }
            if !counting.is_empty() {
                self.counting = Counting::Tests { files, tests: counting };
                return Ok(true);
            }
        }
        self.say(&format!("running {name} {tree}"), reproducing);
        let selected = self.isolated("reproduce-full", before, &[], None)?;
        Ok(selected.outcome == Isolated::Failed)
    }

    /// Which merged patches touch a file the failure names, from the parser or
    /// in the log outside lines that hold nothing but a path (FR-007).
    fn candidates(&self, text: &str) -> Vec<bool> {
        let root = self.ctx.repo.display().to_string();
        let named = self.parser.parse(text, &root).implicated_paths;
        // A substring search over the failing text, as 0.1.2's `scanned.includes(file)`.
        let scanned = failure_text(text);
        self.merged
            .iter()
            .map(|m| {
                files_touched_by_merge(&self.ctx.repo, &m.merge)
                    .iter()
                    .any(|file| named.contains(file) || scanned.contains(file.as_str()))
            })
            .collect()
    }

    /// For each counting test without one in `at`, the merge it first fails at:
    /// walked in merge order when narrowed (FR-004), bisected for the full step
    /// (FR-005).
    fn first_failing(&mut self, at: &mut [Option<usize>]) -> Result<()> {
        let open: Vec<usize> = (0..at.len()).filter(|test| at[*test].is_none()).collect();
        if open.is_empty() {
            return Ok(());
        }
        let merged = self.merged;
        let step = self.step.name.clone();
        if matches!(self.counting, Counting::Tests { .. }) {
            let total = merged.len();
            let found = search::walk(total, &open, |point, open| {
                let m = &merged[point];
                let n = point + 1;
                let left = merged[point..].iter().filter(|m| self.known(&m.merge, &[]).is_none());
                let trying = Trying {
                    left: Some(left.count()),
                    ..self.trying(AttributePhase::Search, m, Some((n, total)))
                };
                self.say_unless_known(
                    &m.merge,
                    &[],
                    &format!("running {step} at the merge of {} ({n} of {total})", m.display),
                    trying,
                );
                Ok(self.at_merge(m, open)?.unwrap_or_default())
            })?;
            for (test, found) in open.into_iter().zip(found) {
                at[test] = found;
            }
            return Ok(());
        }
        let total = search::most_runs(merged.len(), |point| {
            self.known(&merged[point].merge, &[]).map(|ran| !ran.failed.is_empty())
        });
        let mut n = 0;
        at[0] = search::bisect(merged.len(), |point| {
            let m = &merged[point];
            if self.known(&m.merge, &[]).is_none() {
                n += 1;
            }
            self.say_unless_known(
                &m.merge,
                &[],
                &format!(
                    "running {step} at the merge of {} (run {n} of at most {total})",
                    m.display
                ),
                self.trying(AttributePhase::Search, m, Some((n, total))),
            );
            Ok(self.at_merge(m, &[0])?.is_some_and(|f| !f.is_empty()))
        })?;
        Ok(())
    }

    /// Which of the `open` tests fail at the merge of `m`.
    fn at_merge(&mut self, m: &Merged, open: &[usize]) -> Result<Option<Vec<usize>>> {
        self.failing(&format!("at-{}", short(m)), &m.merge, &[], open)
    }

    /// Which of the `open` tests fail with `patch` alone on upstream (FR-006).
    fn alone(&mut self, patch: &Merged, open: &[usize]) -> Result<Option<Vec<usize>>> {
        let tip = self.run.upstream.tip.clone();
        let refs = std::slice::from_ref(&patch.r#ref);
        self.say_unless_known(
            &tip,
            refs,
            &format!("running {} with {} alone on upstream", self.step.name, patch.display),
            self.trying(AttributePhase::Alone, patch, None),
        );
        self.failing(&format!("alone-{}", short(patch)), &tip, refs, open)
    }

    /// Which of the `open` tests fail with `patch` and `other`, merged before
    /// it, on upstream (FR-007): the pair at `place`, with `left` still to run.
    fn pair(
        &mut self,
        patch: &Merged,
        other: &Merged,
        place: Option<(usize, usize)>,
        left: Option<usize>,
        open: &[usize],
    ) -> Result<Option<Vec<usize>>> {
        let tip = self.run.upstream.tip.clone();
        let refs = [other.r#ref.clone(), patch.r#ref.clone()];
        let place_text = place.map_or(String::new(), |(i, n)| format!(" ({i} of {n})"));
        self.say_unless_known(
            &tip,
            &refs,
            &format!(
                "running {} with {} and {} on upstream{place_text}",
                self.step.name, patch.display, other.display
            ),
            Trying {
                other: Some(other.display.clone()),
                left,
                ..self.trying(AttributePhase::Pair, patch, place)
            },
        );
        self.failing(&format!("pair-{}-{}", short(patch), short(other)), &tip, &refs, open)
    }

    /// Who is on the other side of the `tests` that came in with the merge at
    /// `found`: nobody when its patch fails alone on upstream (FR-006), else
    /// the first patch merged before it that a test fails with in a pair
    /// (FR-007), else all those candidates (FR-008).
    fn confirm(
        &mut self,
        found: usize,
        tests: Vec<usize>,
        candidates: &[bool],
        results: &mut Vec<Finding>,
    ) -> Result<()> {
        let merged = self.merged;
        let patch = &merged[found];
        let alone = self.alone(patch, &tests)?;
        // The first merge holds only upstream and its patch: where they do not
        // merge cleanly by themselves, the walk has shown the patch failing alone.
        let (drifted, mut open) = match &alone {
            Some(failing) => tests.into_iter().partition(|test| failing.contains(test)),
            None if found == 0 => (tests, Vec::new()),
            None => (Vec::new(), tests),
        };
        if !drifted.is_empty() {
            results.push(Ok(vec![Attribution {
                kind: AttributionKind::BuildDrift,
                patch: patch.display.clone(),
                others: Vec::new(),
            }]));
        }
        if open.is_empty() {
            return Ok(());
        }
        if found == 0 {
            results.push(Err(Unattributed::NotReproduced));
            return Ok(());
        }
        let others = picked(&merged[..found], candidates);
        // No pair with a patch that conflicts with upstream can merge.
        if alone.is_some() {
            for (i, other) in others.iter().enumerate() {
                if open.is_empty() {
                    break;
                }
                let tip = &self.run.upstream.tip;
                let refs = |other: &Merged| [other.r#ref.clone(), patch.r#ref.clone()];
                let left = others[i..]
                    .iter()
                    .filter(|o| self.known(tip, &refs(o)).is_none())
                    .count();
                let place = Some((i + 1, others.len()));
                let failing = self.pair(patch, other, place, Some(left), &open)?.unwrap_or_default();
                if !failing.is_empty() {
                    results.push(Ok(clash_of(&[other, patch])));
                    open.retain(|test| !failing.contains(test));
                }
            }
        }
        if !open.is_empty() {
            results.push(Ok(if others.is_empty() {
                vec![clash_with(patch, merged[..found].iter())]
            } else {
                let mut sides = others;
                sides.push(patch);
                clash_of(&sides)
            }));
        }
        Ok(())
    }

    /// What the step did on `base` with `refs` merged, when it ran there.
    fn known(&self, base: &str, refs: &[String]) -> Option<&Ran> {
        self.ran.iter().find(|ran| ran.base == base && ran.refs == refs)
    }

    /// Runs the step on `base` with `refs` merged, limited to the failing files
    /// when narrowed, unless it ran there before: which of the `open` tests
    /// fail there, or `None` when the refs don't merge cleanly.
    fn failing(&mut self, what: &str, base: &str, refs: &[String], open: &[usize]) -> Result<Option<Vec<usize>>> {
        if self.known(base, refs).is_none() {
            let files = match &self.counting {
                Counting::Tests { files, .. } => Some(files.clone()),
                Counting::Step => None,
            };
            let selected = self.isolated(what, base, refs, files.as_deref())?;
            let failed = match &self.counting {
                _ if selected.outcome != Isolated::Failed => Vec::new(),
                Counting::Tests { tests, .. } => {
                    let failed = self.failures_in(&selected);
                    (0..tests.len()).filter(|i| failed.contains(&tests[*i])).collect()
                }
                Counting::Step => vec![0],
            };
            self.ran.push(Ran {
                base: base.to_string(),
                refs: refs.to_vec(),
                outcome: selected.outcome,
                failed,
            });
        }
        Ok(self
            .known(base, refs)
            .filter(|ran| ran.outcome != Isolated::Conflict)
            .map(|ran| open.iter().copied().filter(|test| ran.failed.contains(test)).collect()))
    }

    /// The tests a run's log reports as failing.
    fn failures_in(&self, selected: &Selected) -> Vec<FailedTest> {
        if selected.outcome != Isolated::Failed {
            return Vec::new();
        }
        let text = std::fs::read(&selected.log)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        self.parser.parse(&text, &selected.tree.display().to_string()).failures
    }

    /// One run of the step, named `attribute-<fix or stop>-<what>`, timed as
    /// its own item in a finished build.
    fn isolated(&mut self, what: &str, base: &str, refs: &[String], tests: Option<&[String]>) -> Result<Selected> {
        let name = match self.fix {
            Some(fix) => format!("attribute-{fix}-{what}"),
            None => format!("attribute-stop-{what}"),
        };
        let prefix = "attribute-rerun:";
        let key = self.timing.as_deref_mut().map(|timing| {
            let sequence = timing.items.keys().filter(|key| key.starts_with(prefix)).count();
            let fix = self.fix.unwrap_or_default();
            let key = format!("{prefix}{sequence:06}:{fix:06}:{}:{name}", self.step.name);
            timings::start_item(timing, &key, ms());
            key
        });
        let selected = run_selected(self.ctx, self.run, &name, base, refs, self.step, tests);
        if let (Some(timing), Some(key)) = (self.timing.as_deref_mut(), key) {
            let took = Some(timings::end_item(timing, &key, ms(), 0) as f64);
            // Where the refs conflicted nothing ran, so it is no measure for a run.
            let ran = selected.as_ref().is_ok_and(|s| s.outcome != Isolated::Conflict);
            match tests {
                _ if !ran => {}
                Some(_) => self.latest_narrowed = took,
                None => self.latest_full = took,
            }
        }
        selected
    }

    /// Says what runs next, in plain output and in the live view.
    fn say(&self, line: &str, trying: Trying) {
        self.ctx.progress(line);
        self.show(Trying {
            latest: if trying.narrowed {
                self.latest_narrowed
            } else {
                self.latest_full
            },
            ..trying
        });
    }

    /// [`Search::say`], unless the step ran on `base` with `refs` before.
    fn say_unless_known(&self, base: &str, refs: &[String], line: &str, trying: Trying) {
        if self.known(base, refs).is_none() {
            self.say(line, trying);
        }
    }

    /// Shows progress in the live view of a finished build; a stop has none.
    fn show(&self, trying: Trying) {
        if let Some(timing) = self.timing.as_deref() {
            let mut current = self.run.clone();
            current.timing = timing.clone();
            attribute_progress(self.ctx, &current, &self.step.name, trying);
        }
    }

    /// The next run of `phase` with `patch`.
    fn trying(&self, phase: AttributePhase, patch: &Merged, place: Option<(usize, usize)>) -> Trying {
        Trying {
            phase: Some(phase),
            patch: Some(patch.display.clone()),
            place,
            narrowed: matches!(self.counting, Counting::Tests { .. }),
            ..Trying::default()
        }
    }
}

/// The files of `tests`, without repeats.
fn files_of(tests: &[FailedTest]) -> Vec<String> {
    unique(tests.iter().filter_map(|t| t.file.as_deref()).filter(|f| !f.is_empty()))
}

fn short(m: &Merged) -> String {
    m.merge.chars().take(7).collect()
}

/// Patches that fail only together: `members` are all of them, `handed` those
/// that got a handoff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClashGroup {
    pub handed: Vec<String>,
    pub members: Vec<String>,
}

/// The clashes among `attribution`: entries that name the same patches are one.
pub fn clash_groups(attribution: &[Attribution]) -> Vec<ClashGroup> {
    let mut groups: Vec<ClashGroup> = Vec::new();
    for a in attribution.iter().filter(|a| a.kind == AttributionKind::BuildClash) {
        let mut members = vec![a.patch.clone()];
        members.extend(a.others.iter().cloned());
        let same = groups
            .iter_mut()
            .find(|g| g.members.len() == members.len() && g.members.iter().all(|m| members.contains(m)));
        match same {
            Some(group) if group.handed.contains(&a.patch) => {}
            Some(group) => group.handed.push(a.patch.clone()),
            None => groups.push(ClashGroup {
                handed: vec![a.patch.clone()],
                members,
            }),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::output::Captured;
    use crate::core::runstate::{Fix, FixBy, StopFailure};
    use crate::git::git::tests::Repo;
    use crate::live::events::{AttributePhase, RunEvent};
    use crate::recipes::format::{ParserName, Step};
    use crate::steps::isolated::tests::{build_of, step};
    use AttributionKind::{BuildClash, BuildDrift};
    use std::sync::{Arc, Mutex};

    /// Prints what `bun test` prints. A test file holds one test per line,
    /// `<name>|<shell condition>`; every other line is ignored.
    const BUN: &str = r##"[ $# -gt 0 ] || set -- *.test.ts
code=0
for file in "$@"; do
  printf '\n%s:\n' "$file"
  while IFS='|' read -r name condition; do
    [ -n "$condition" ] || continue
    if eval "$condition"; then echo "(pass) $name [0.10ms]"; else echo "(fail) $name [0.10ms]"; code=1; fi
  done < "$file"
done
exit $code
"##;

    /// A test file with a line for each patch to change, far enough apart to
    /// merge cleanly.
    fn tests_file(tests: &str) -> String {
        let spots: String = (1..=5).map(|n| format!("spot {n}\n-\n-\n-\n-\n")).collect();
        format!("{tests}\n-\n-\n-\n-\n{spots}")
    }

    /// `text` as a patch leaves it that changes its spot `n`.
    fn touched(text: &str, n: usize) -> String {
        text.replace(&format!("spot {n}\n"), &format!("spot {n} changed\n"))
    }

    fn bun_step() -> Step {
        Step {
            run: vec!["sh".into(), "bun.sh".into(), "{tests}".into()],
            parser: Some(ParserName::BunTest),
            ..step("test", "")
        }
    }

    struct Patch {
        name: &'static str,
        files: Vec<(&'static str, String)>,
        /// Branched off before upstream's last commit, which wrote `moved.txt`.
        stale: bool,
    }

    fn patch(name: &'static str, files: &[(&'static str, &str)]) -> Patch {
        Patch {
            name,
            files: files.iter().map(|(f, text)| (*f, text.to_string())).collect(),
            stale: false,
        }
    }

    /// A patch that conflicts with upstream.
    fn stale(name: &'static str, files: &[(&'static str, &str)]) -> Patch {
        let mut patch = patch(name, files);
        patch.files.push(("moved.txt", format!("{name}\n")));
        patch.stale = true;
        patch
    }

    struct World {
        repo: Repo,
        ctx: Context,
        run: RunState,
        merged: Vec<Merged>,
        out: Arc<Mutex<Captured>>,
    }

    /// Upstream holding `files`, and `patches` merged on top in turn (a
    /// conflict resolved for the later one).
    fn world(tag: &str, files: &[(&str, &str)], patches: Vec<Patch>, steps: Vec<Step>) -> World {
        let repo = Repo::new(tag);
        let commit = |files: &[(&str, String)], message: &str| {
            for (file, text) in files {
                repo.write(file, text);
            }
            repo.run(&["add", "."]);
            repo.run(&["commit", "-q", "-m", message]);
            repo.run(&["rev-parse", "HEAD"])
        };
        let mut first: Vec<(&str, String)> = files.iter().map(|(f, text)| (*f, text.to_string())).collect();
        first.push(("bun.sh", BUN.into()));
        first.push(("moved.txt", "before\n".into()));
        let before = commit(&first, "before");
        let tip = commit(&[("moved.txt", "after\n".into())], "upstream");
        let mut merged = Vec::new();
        for p in &patches {
            repo.run(&["checkout", "-q", "-b", p.name, if p.stale { &before } else { &tip }]);
            merged.push(Merged {
                display: p.name.into(),
                r#ref: commit(&p.files, p.name),
                merge: String::new(),
            });
        }
        repo.run(&["checkout", "-q", "main"]);
        let (ctx, run, out) = build_of(&repo, steps);
        for m in &mut merged {
            repo.run(&["merge", "-q", "--no-ff", "--no-edit", "-X", "theirs", &m.r#ref]);
            m.merge = repo.run(&["rev-parse", "HEAD"]);
        }
        World {
            repo,
            ctx,
            run,
            merged,
            out,
        }
    }

    impl World {
        /// The log of `test` on the tree as it is, which fails.
        fn failed(&self) -> std::path::PathBuf {
            let out = std::process::Command::new("sh")
                .arg("bun.sh")
                .current_dir(&self.repo.dir)
                .output()
                .unwrap();
            assert!(!out.status.success(), "the step passes");
            self.log(&format!("$ sh bun.sh\n{}", String::from_utf8_lossy(&out.stdout)))
        }

        fn log(&self, text: &str) -> std::path::PathBuf {
            let log = self.repo.dir.join(".git/failed.log");
            std::fs::write(&log, text).unwrap();
            log
        }

        /// Attributes a failure of `step` as fix 1 answered it.
        fn attribute(&self, step: &str, log: &Path) -> Attributed {
            self.out.lock().unwrap().stderr.clear();
            let head = self.repo.run(&["rev-parse", "HEAD"]);
            attribute(&self.ctx, &self.run, Some(1), step, &self.merged, &head, log).unwrap()
        }

        /// debaser's own lines, without the prefix.
        fn said(&self) -> Vec<String> {
            let text = self.out.lock().unwrap().stderr_text();
            text.lines()
                .filter_map(|l| l.strip_prefix("debaser: "))
                .map(String::from)
                .collect()
        }

        /// The names of the runs, by the logs `step` left.
        fn runs(&self, step: &str) -> Vec<String> {
            let dir = Path::new(&self.run.report_dir).join("isolated");
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .filter_map(|n| n.strip_suffix(&format!("-{step}.log")).map(String::from))
                .collect();
            names.sort();
            names
        }
    }

    fn drift(patch: &str) -> Attribution {
        Attribution {
            kind: BuildDrift,
            patch: patch.into(),
            others: Vec::new(),
        }
    }

    fn clash(patch: &str, others: &[&str]) -> Attribution {
        Attribution {
            kind: BuildClash,
            patch: patch.into(),
            others: others.iter().map(|o| o.to_string()).collect(),
        }
    }

    fn found(all: &[Attribution]) -> Attributed {
        Attributed {
            found: all.to_vec(),
            unattributed: None,
        }
    }

    fn nothing(why: Unattributed) -> Attributed {
        Attributed {
            found: Vec::new(),
            unattributed: Some(why),
        }
    }

    /// Fails with a.txt and b.txt together.
    const A_AND_B: &str = "a and b|! { [ -e a.txt ] && [ -e b.txt ]; }";

    #[test]
    fn only_the_two_of_four_patches_that_clash_are_named() {
        let x = tests_file(A_AND_B);
        let w = world(
            "attribute-two-of-four",
            &[("x.test.ts", &x)],
            vec![
                patch("c", &[("x.test.ts", &touched(&x, 1))]),
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 2))]),
                patch("d", &[("x.test.ts", &touched(&x, 3))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 4))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[clash("a", &["b"]), clash("b", &["a"])])
        );
        // The pair check ends at the first pair that fails: d is not tried.
        assert_eq!(
            w.said(),
            [
                "running test on the tree before the fix, only the failing files",
                "running test at the merge of c (1 of 4)",
                "running test at the merge of a (2 of 4)",
                "running test at the merge of d (3 of 4)",
                "running test at the merge of b (4 of 4)",
                "running test with b alone on upstream",
                "running test with b and c on upstream (1 of 3)",
                "running test with b and a on upstream (2 of 3)",
            ]
        );
        let short = |i: usize| w.merged[i].merge[..7].to_string();
        let mut names = vec![
            "attribute-1-reproduce".to_string(),
            format!("attribute-1-alone-{}", short(3)),
            format!("attribute-1-pair-{}-{}", short(3), short(0)),
            format!("attribute-1-pair-{}-{}", short(3), short(1)),
        ];
        names.extend((0..4).map(|i| format!("attribute-1-at-{}", short(i))));
        names.sort();
        assert_eq!(w.runs("test"), names);
    }

    #[test]
    fn a_patch_that_fails_alone_is_drift_and_no_other_patch_is_named() {
        let x = tests_file("no b|[ ! -e b.txt ]");
        let w = world(
            "attribute-drift",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
                patch("c", &[("x.test.ts", &touched(&x, 3))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(w.attribute("test", &w.failed()), found(&[drift("b")]));
        assert_eq!(
            w.said()[1..],
            [
                "running test at the merge of a (1 of 3)",
                "running test at the merge of b (2 of 3)",
                "running test with b alone on upstream",
            ]
        );
    }

    #[test]
    fn an_unrelated_test_that_fails_alone_is_not_drift() {
        // With b alone, its own test misses what a brings; merged, it passes.
        let x = tests_file(&format!("{A_AND_B}\nb needs a|[ ! -e b.txt ] || [ -e a.txt ]"));
        let w = world(
            "attribute-unrelated",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[clash("a", &["b"]), clash("b", &["a"])])
        );
        let alone = format!("isolated/attribute-1-alone-{}-test.log", &w.merged[1].merge[..7]);
        let log = std::fs::read_to_string(Path::new(&w.run.report_dir).join(alone)).unwrap();
        assert!(log.contains("(fail) b needs a"), "{log}");
    }

    #[test]
    fn tests_from_different_merges_are_attributed_on_their_own_drift_first() {
        let x = tests_file(A_AND_B);
        let y = tests_file("no c|[ ! -e c.txt ]");
        let w = world(
            "attribute-two-tests",
            &[("x.test.ts", &x), ("y.test.ts", &y)],
            vec![
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
                patch("c", &[("c.txt", "c\n"), ("y.test.ts", &touched(&y, 1))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[drift("c"), clash("a", &["b"]), clash("b", &["a"])])
        );
    }

    #[test]
    fn every_run_keeps_all_the_failing_files_of_the_reproduction() {
        // `two` fails only when the other file, whose test is found first, runs before it.
        let first = tests_file("one|touch mark; [ ! -e a.txt ]");
        let second = tests_file("two|! { [ -e mark ] && [ -e b.txt ]; }");
        let w = world(
            "attribute-same-files",
            &[("x.test.ts", &first), ("y.test.ts", &second)],
            vec![patch("a", &[("a.txt", "a\n")]), patch("b", &[("b.txt", "b\n")])],
            vec![bun_step()],
        );
        assert_eq!(w.attribute("test", &w.failed()), found(&[drift("a"), drift("b")]));
    }

    #[test]
    fn a_patch_can_be_drift_for_one_test_and_clash_in_another() {
        let x = tests_file(&format!("{A_AND_B}\nno b|[ ! -e b.txt ]"));
        let w = world(
            "attribute-both-kinds",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[drift("b"), clash("a", &["b"]), clash("b", &["a"])])
        );
    }

    #[test]
    fn a_patch_in_two_pairs_has_one_entry_for_each() {
        let x = tests_file(&format!(
            "{A_AND_B}\na and b again|! {{ [ -e a.txt ] && [ -e b.txt ]; }}\na and c|! {{ [ -e a.txt ] && [ -e c.txt ]; }}"
        ));
        let w = world(
            "attribute-two-pairs",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
                patch("c", &[("c.txt", "c\n"), ("x.test.ts", &touched(&x, 3))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[
                clash("a", &["b"]),
                clash("a", &["c"]),
                clash("b", &["a"]),
                clash("c", &["a"]),
            ])
        );
    }

    #[test]
    fn the_pair_check_goes_on_until_every_test_has_its_pair() {
        // Both come in with c: one clashes with a, the other with b.
        let x = tests_file("a and c|! { [ -e a.txt ] && [ -e c.txt ]; }\nb and c|! { [ -e b.txt ] && [ -e c.txt ]; }");
        let w = world(
            "attribute-two-others",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
                patch("c", &[("c.txt", "c\n"), ("x.test.ts", &touched(&x, 3))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[
                clash("a", &["c"]),
                clash("b", &["c"]),
                clash("c", &["a"]),
                clash("c", &["b"]),
            ])
        );
    }

    #[test]
    fn without_a_pair_that_fails_the_found_patch_and_its_candidates_clash() {
        let x = tests_file("all three|! { [ -e a.txt ] && [ -e b.txt ] && [ -e c.txt ]; }");
        let w = world(
            "attribute-no-pair",
            // The log names z.test.ts only as the header of a file that passed.
            &[("x.test.ts", &x), ("z.test.ts", "fine|true\n")],
            vec![
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("aside", &[("z.test.ts", "fine|true\nchanged\n")]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
                patch("c", &[("c.txt", "c\n"), ("x.test.ts", &touched(&x, 3))]),
                patch("later", &[("x.test.ts", &touched(&x, 4))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[
                clash("a", &["b", "c"]),
                clash("b", &["a", "c"]),
                clash("c", &["a", "b"])
            ])
        );
    }

    #[test]
    fn only_tests_that_failed_originally_and_again_count() {
        // One fails in the checkout only, one in every throwaway worktree only.
        let x = tests_file(
            "no b|[ ! -e b.txt ]\n\
             checkout only|case $PWD in */isolated-*) true;; *) false;; esac\n\
             worktree only|case $PWD in */isolated-*) false;; *) true;; esac",
        );
        let w = world(
            "attribute-some-again",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(w.attribute("test", &w.failed()), found(&[drift("b")]));
    }

    #[test]
    fn tests_of_the_same_name_in_two_files_are_told_apart() {
        let w = world(
            "attribute-same-name",
            &[
                ("x.test.ts", "same|[ ! -e a.txt ]\n"),
                ("y.test.ts", "same|[ ! -e b.txt ]\n"),
            ],
            vec![patch("a", &[("a.txt", "a\n")]), patch("b", &[("b.txt", "b\n")])],
            vec![bun_step()],
        );
        assert_eq!(w.attribute("test", &w.failed()), found(&[drift("a"), drift("b")]));
    }

    #[test]
    fn a_test_without_a_pair_clashes_next_to_one_that_has_its_pair() {
        // Both come in with c.
        let x = tests_file(
            "a and c|! { [ -e a.txt ] && [ -e c.txt ]; }\n\
             all three|! { [ -e a.txt ] && [ -e b.txt ] && [ -e c.txt ]; }",
        );
        let w = world(
            "attribute-half-paired",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
                patch("c", &[("c.txt", "c\n"), ("x.test.ts", &touched(&x, 3))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[
                clash("a", &["b", "c"]),
                clash("a", &["c"]),
                clash("b", &["a", "c"]),
                clash("c", &["a"]),
                clash("c", &["a", "b"]),
            ])
        );
    }

    #[test]
    fn a_pair_two_tests_end_at_is_named_once() {
        // The second test passes in the pair run, so it falls back to the same two.
        let x = tests_file(&format!(
            "{A_AND_B}\nnot in a pair|case $PWD in */isolated-*-pair-*) true;; *) ! {{ [ -e a.txt ] && [ -e b.txt ]; }};; esac"
        ));
        let w = world(
            "attribute-named-once",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[clash("a", &["b"]), clash("b", &["a"])])
        );
    }

    #[test]
    fn a_pair_that_does_not_merge_cleanly_is_not_run() {
        let x = tests_file(A_AND_B);
        let w = world(
            "attribute-pair-conflict",
            &[("x.test.ts", &x), ("shared.txt", "0\n")],
            vec![
                patch(
                    "a",
                    &[("a.txt", "a\n"), ("shared.txt", "a\n"), ("x.test.ts", &touched(&x, 1))],
                ),
                patch(
                    "b",
                    &[("b.txt", "b\n"), ("shared.txt", "b\n"), ("x.test.ts", &touched(&x, 2))],
                ),
            ],
            vec![bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[clash("a", &["b"]), clash("b", &["a"])])
        );
        assert!(
            !w.runs("test").iter().any(|n| n.contains("pair")),
            "{:?}",
            w.runs("test")
        );
    }

    #[test]
    fn a_found_patch_that_conflicts_with_upstream_clashes_without_a_pair_check() {
        let x = tests_file("no b|[ ! -e b.txt ]");
        let w = world(
            "attribute-alone-conflict",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("x.test.ts", &touched(&x, 1))]),
                stale("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[clash("a", &["b"]), clash("b", &["a"])])
        );
        assert_eq!(w.said().last().unwrap(), "running test with b alone on upstream");
    }

    #[test]
    fn with_no_candidate_the_found_patch_names_the_patches_merged_before_it() {
        let x = tests_file(A_AND_B);
        let w = world(
            "attribute-no-candidate",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("a.txt", "a\n")]),
                patch("aside", &[("aside.txt", "x\n")]),
                patch("b", &[("b.txt", "b\n")]),
                patch("later", &[("x.test.ts", &touched(&x, 1))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(w.attribute("test", &w.failed()), found(&[clash("b", &["a", "aside"])]));
    }

    /// A test that fails only in the runs whose name holds one of `names`.
    fn fails_in(test: &str, names: &str) -> String {
        format!("{test}|case $PWD in {names}) false;; */isolated-*) true;; *) false;; esac")
    }

    #[test]
    fn a_first_patch_that_passes_alone_did_not_reproduce_the_failure() {
        let x = tests_file(&fails_in("odd", "*-reproduce|*-at-*"));
        let w = world(
            "attribute-first-passes",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("x.test.ts", &touched(&x, 2))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(w.attribute("test", &w.failed()), nothing(Unattributed::NotReproduced));
        assert_eq!(
            w.said()[1..],
            [
                "running test at the merge of a (1 of 2)",
                "running test with a alone on upstream",
                "the test failure did not reproduce; not attributed",
            ]
        );
    }

    #[test]
    fn a_first_patch_that_conflicts_with_upstream_is_drift() {
        let x = tests_file("no a|[ ! -e a.txt ]");
        let w = world(
            "attribute-first-conflicts",
            &[("x.test.ts", &x)],
            vec![
                stale("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("x.test.ts", &touched(&x, 2))]),
            ],
            vec![bun_step()],
        );
        assert_eq!(w.attribute("test", &w.failed()), found(&[drift("a")]));
    }

    #[test]
    fn a_failure_no_merge_shows_goes_to_the_patches_touching_a_named_file() {
        let x = tests_file(&fails_in("odd", "*-reproduce"));
        let touching = |name, n| patch(name, &[("x.test.ts", &touched(&x, n))]);
        let aside = |name| {
            patch(
                name,
                &[(if name == "a" { "aside-1.txt" } else { "aside-2.txt" }, "x\n")],
            )
        };
        let cases = [
            (
                vec![touching("a", 1), aside("b"), touching("c", 2)],
                found(&[clash("a", &["c"]), clash("c", &["a"])]),
            ),
            (
                vec![aside("a"), touching("b", 1), aside("c")],
                found(&[clash("b", &["a", "c"])]),
            ),
            (vec![aside("a"), aside("b")], nothing(Unattributed::NoPatchNamed)),
            (vec![touching("a", 1)], nothing(Unattributed::Unclear)),
            (vec![aside("a")], nothing(Unattributed::NoPatchNamed)),
            (vec![], nothing(Unattributed::NoPatchNamed)),
        ];
        for (i, (patches, expected)) in cases.into_iter().enumerate() {
            let w = world("attribute-no-merge", &[("x.test.ts", &x)], patches, vec![bun_step()]);
            assert_eq!(w.attribute("test", &w.failed()), expected, "case {i}");
            // The walk is all that ran.
            assert_eq!(w.runs("test").len(), 1 + w.merged.len(), "case {i}");
            let last = w.said().last().unwrap().clone();
            match expected.unattributed {
                Some(Unattributed::NoPatchNamed) => assert_eq!(
                    last,
                    "no merge shows the test failure and no merged patch touches a file it names; not attributed"
                ),
                Some(_) => assert_eq!(
                    last,
                    "it could not be worked out which patch the failure belongs to; not attributed"
                ),
                None => assert!(last.contains("at the merge of"), "{last}"),
            }
        }
    }

    #[test]
    fn a_failure_an_earlier_fix_caused_belongs_to_no_merge() {
        // The step cannot be narrowed: bisection ends after the last merge.
        let check = step(
            "check",
            "[ ! -e fix.txt ] || { echo 'trouble in a.txt and c.txt'; exit 1; }",
        );
        let w = world(
            "attribute-after-fix",
            &[],
            vec![
                patch("a", &[("a.txt", "a\n")]),
                patch("b", &[("b.txt", "b\n")]),
                patch("c", &[("c.txt", "c\n")]),
            ],
            vec![check],
        );
        w.repo.write("fix.txt", "fixed\n");
        w.repo.run(&["add", "."]);
        w.repo.run(&["commit", "-q", "-m", "an earlier fix"]);
        let log = w.log("trouble in a.txt and c.txt\n");
        assert_eq!(
            w.attribute("check", &log),
            found(&[clash("a", &["c"]), clash("c", &["a"])])
        );
        assert_eq!(
            w.said(),
            [
                "running check on the tree before the fix",
                "running check at the merge of b (run 1 of at most 2)",
                "running check at the merge of c (run 2 of at most 2)",
            ]
        );
    }

    #[test]
    fn a_typecheck_failing_from_the_third_merge_on_does_not_decide() {
        let x = tests_file("a and d|! { [ -e a.txt ] && [ -e d.txt ]; }");
        let w = world(
            "attribute-typecheck",
            &[("x.test.ts", &x)],
            vec![
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("x.test.ts", &touched(&x, 2))]),
                patch("c", &[("c.txt", "c\n"), ("x.test.ts", &touched(&x, 3))]),
                patch("d", &[("d.txt", "d\n"), ("x.test.ts", &touched(&x, 4))]),
            ],
            vec![step("typecheck", "[ ! -e c.txt ]"), bun_step()],
        );
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[clash("a", &["d"]), clash("d", &["a"])])
        );
    }

    #[test]
    fn a_merge_whose_test_file_does_not_load_does_not_count() {
        // From b on the file does not load, until c repairs it.
        let x = tests_file("no a|[ ! -e a.txt ]");
        let stub = Step {
            run: vec![
                "sh".into(),
                "-c".into(),
                "if [ -e b.txt ] && [ ! -e c.txt ]; then echo 'error: cannot load'; exit 1; fi; sh bun.sh \"$@\""
                    .into(),
                "stub".into(),
                "{tests}".into(),
            ],
            ..bun_step()
        };
        let w = world(
            "attribute-no-load",
            &[("x.test.ts", &tests_file("other|true"))],
            vec![
                patch("a", &[("a.txt", "a\n")]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &x)]),
                patch("c", &[("c.txt", "c\n")]),
            ],
            vec![stub],
        );
        // c is found; alone it passes, and with b (the candidate) too.
        assert_eq!(
            w.attribute("test", &w.failed()),
            found(&[clash("b", &["c"]), clash("c", &["b"])])
        );
    }

    #[test]
    fn a_step_no_longer_in_the_recipe_runs_nothing() {
        let w = world(
            "attribute-no-step",
            &[],
            vec![patch("a", &[("a.txt", "a\n")])],
            vec![step("build", "true")],
        );
        let log = w.log("trouble in a.txt\n");
        assert_eq!(w.attribute("test", &log), nothing(Unattributed::Unclear));
        assert_eq!(
            w.said(),
            ["it could not be worked out which patch the failure belongs to; not attributed"]
        );
        assert!(!Path::new(&w.run.report_dir).join("isolated").exists());
    }

    #[test]
    fn a_missing_log_runs_the_full_step() {
        let x = tests_file("no b|[ ! -e b.txt ]");
        let w = world(
            "attribute-no-log",
            &[("x.test.ts", &x)],
            vec![patch("a", &[("a.txt", "a\n")]), patch("b", &[("b.txt", "b\n")])],
            vec![bun_step()],
        );
        assert_eq!(w.attribute("test", Path::new("/nonexistent/log")), found(&[drift("b")]));
        assert_eq!(w.said()[0], "running test on the tree before the fix");
        // The same for a failure that names no file.
        assert_eq!(w.attribute("test", &w.log("segfault\n")), found(&[drift("b")]));
    }

    #[test]
    fn a_failure_neither_run_shows_did_not_reproduce() {
        let x = tests_file("gone|true");
        let w = world(
            "attribute-gone",
            &[("x.test.ts", &x)],
            vec![patch("a", &[("x.test.ts", &touched(&x, 1))])],
            vec![bun_step()],
        );
        let log = w.log("x.test.ts:\n(fail) gone [1ms]\n");
        assert_eq!(w.attribute("test", &log), nothing(Unattributed::NotReproduced));
        assert_eq!(
            w.said(),
            [
                "running test on the tree before the fix, only the failing files",
                "running test on the tree before the fix",
                "the test failure did not reproduce; not attributed",
            ]
        );
    }

    #[test]
    fn tests_that_end_empty_for_different_reasons_are_unclear_and_an_attributed_one_wins() {
        // `first` shows at the first merge but not alone, `never` at no merge.
        let first = fails_in("first", "*-reproduce|*-at-*");
        let never = fails_in("never", "*-reproduce");
        let run = |tests: &str| {
            let x = tests_file(tests);
            let w = world(
                "attribute-reasons",
                &[("x.test.ts", &x)],
                vec![patch("a", &[("a.txt", "a\n")]), patch("b", &[("b.txt", "b\n")])],
                vec![bun_step()],
            );
            w.attribute("test", &w.failed())
        };
        assert_eq!(run(&format!("{first}\n{never}")), nothing(Unattributed::Unclear));
        assert_eq!(run(&never), nothing(Unattributed::NoPatchNamed));
        assert_eq!(
            run(&format!("{first}\n{never}\nno b|[ ! -e b.txt ]")),
            found(&[drift("b")])
        );
    }

    #[test]
    fn a_stop_names_its_own_tree_and_runs() {
        let x = tests_file("no a|[ ! -e a.txt ]");
        let w = world(
            "attribute-stop",
            &[("x.test.ts", &x)],
            vec![patch("a", &[("a.txt", "a\n")])],
            vec![bun_step()],
        );
        let head = w.repo.run(&["rev-parse", "HEAD"]);
        let at_stop = attribute(&w.ctx, &w.run, None, "test", &w.merged, &head, &w.failed()).unwrap();
        assert_eq!(at_stop, found(&[drift("a")]));
        assert_eq!(w.said()[0], "running test on the stopped tree, only the failing files");
        assert!(w.runs("test").contains(&"attribute-stop-reproduce".to_string()));
        assert!(
            !w.repo
                .dir
                .join(".git/debaser/work/isolated-attribute-stop-reproduce")
                .exists()
        );
    }

    #[test]
    fn every_run_of_a_finished_build_has_its_own_timing_item() {
        let x = tests_file("no a|[ ! -e a.txt ]");
        let mut w = world(
            "attribute-timing",
            &[("x.test.ts", &x)],
            vec![patch("a", &[("a.txt", "a\n")])],
            vec![bun_step()],
        );
        let (log, head) = (w.failed(), w.repo.run(&["rev-parse", "HEAD"]));
        for _ in 0..2 {
            let live = attribute_live(&w.ctx, &mut w.run, 1, "test", &w.merged, &head, &log).unwrap();
            assert_eq!(live, found(&[drift("a")]));
        }
        let merge = &w.merged[0].merge[..7];
        let keys: Vec<&str> = w.run.timing.items.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "attribute-rerun:000000:000001:test:attribute-1-reproduce".to_string(),
                format!("attribute-rerun:000001:000001:test:attribute-1-at-{merge}"),
                format!("attribute-rerun:000002:000001:test:attribute-1-alone-{merge}"),
                "attribute-rerun:000003:000001:test:attribute-1-reproduce".to_string(),
                format!("attribute-rerun:000004:000001:test:attribute-1-at-{merge}"),
                format!("attribute-rerun:000005:000001:test:attribute-1-alone-{merge}"),
            ]
        );
    }

    /// The commands `step` ran, by the first line of each log, without repeats.
    fn commands(w: &World, step: &str) -> Vec<String> {
        let dir = Path::new(&w.run.report_dir).join("isolated");
        let mut all: Vec<String> = w
            .runs(step)
            .iter()
            .map(|name| std::fs::read_to_string(dir.join(format!("{name}-{step}.log"))).unwrap())
            .map(|text| text.lines().next().unwrap().to_string())
            .collect();
        all.sort();
        all.dedup();
        all
    }

    #[test]
    fn after_a_narrowed_reproduction_every_run_is_limited_to_the_failing_files() {
        let x = tests_file(A_AND_B);
        let y = tests_file("no c|[ ! -e c.txt ]");
        let w = world(
            "attribute-narrowed",
            &[("x.test.ts", &x), ("y.test.ts", &y), ("z.test.ts", "fine|true\n")],
            vec![
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 2))]),
                patch("c", &[("c.txt", "c\n")]),
            ],
            vec![bun_step()],
        );
        let log = w.failed();
        assert!(std::fs::read_to_string(&log).unwrap().contains("z.test.ts:"));
        assert_eq!(w.attribute("test", &log).found.len(), 3);
        assert_eq!(commands(&w, "test"), ["$ sh bun.sh x.test.ts y.test.ts"]);
        // An error bun reports next to the failing tests does not stop the narrowing.
        let mut text = std::fs::read_to_string(&log).unwrap();
        text.push_str("broken.test.ts:\n# Unhandled error between tests\n 1 error\n");
        assert_eq!(w.attribute("test", &w.log(&text)).found.len(), 3);
        assert_eq!(commands(&w, "test"), ["$ sh bun.sh x.test.ts y.test.ts"]);
    }

    #[test]
    fn a_narrowed_run_that_does_not_reproduce_falls_back_to_the_full_step() {
        // y's test fails only after x's, which passes and so is not in the narrowed run.
        let w = world(
            "attribute-fallback",
            &[
                ("x.test.ts", "leaves a mark|touch mark\n"),
                ("y.test.ts", "trips|! { [ -e mark ] && [ -e b.txt ]; }\n"),
            ],
            vec![patch("a", &[("a.txt", "a\n")]), patch("b", &[("b.txt", "b\n")])],
            vec![bun_step()],
        );
        assert_eq!(w.attribute("test", &w.failed()), found(&[drift("b")]));
        assert_eq!(
            w.said(),
            [
                "running test on the tree before the fix, only the failing files",
                "running test on the tree before the fix",
                "running test at the merge of b (run 1 of at most 2)",
                "running test at the merge of a (run 2 of at most 2)",
                "running test with b alone on upstream",
            ]
        );
        assert_eq!(commands(&w, "test"), ["$ sh bun.sh", "$ sh bun.sh y.test.ts"]);
    }

    #[test]
    fn a_failing_file_that_is_no_path_inside_the_tree_leaves_the_step_unnarrowed() {
        let w = world(
            "attribute-names",
            &[("y.test.ts", "trips|[ ! -e b.txt ]\n")],
            vec![patch("b", &[("b.txt", "b\n")])],
            vec![bun_step()],
        );
        for printed in ["--preload=/x.test.ts", "/x.test.ts", "../x.test.ts"] {
            let log = w.log(&format!(
                "$ sh bun.sh\ny.test.ts:\n(fail) trips [0.10ms]\n{printed}:\n(fail) x [0.10ms]\n"
            ));
            assert_eq!(w.attribute("test", &log), found(&[drift("b")]));
            assert_eq!(w.said()[0], "running test on the tree before the fix", "{printed}");
        }
        assert!(commands(&w, "test").iter().all(|c| c == "$ sh bun.sh"));
    }

    #[test]
    fn a_step_without_a_list_of_tests_searches_11_merges_in_at_most_4_runs() {
        let names = ["p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p9", "p10", "p11"];
        let files = [
            "f1.txt", "f2.txt", "f3.txt", "f4.txt", "f5.txt", "f6.txt", "f7.txt", "f8.txt", "f9.txt", "f10.txt",
            "f11.txt",
        ];
        let patches = names.iter().zip(files).map(|(n, f)| patch(n, &[(f, "x\n")])).collect();
        let mut w = world("attribute-eleven", &[], patches, vec![]);
        for (name, file) in names.iter().zip(files) {
            // The parser names a test and its file, but the step has no place for it.
            let check = format!("[ ! -e {file} ] || {{ printf 'x.test.ts:\\n(fail) t\\n'; exit 1; }}");
            w.ctx.recipe.as_mut().unwrap().steps = vec![Step {
                parser: Some(ParserName::BunTest),
                ..step("check", &check)
            }];
            let log = w.log("x.test.ts:\n(fail) t\n");
            assert_eq!(w.attribute("check", &log), found(&[drift(name)]));
            let searched = w.said().iter().filter(|l| l.contains("at the merge of")).count();
            assert!((3..=4).contains(&searched), "{name}: {searched}");
            assert_eq!(w.said().len(), 1 + searched + 1, "{:?}", w.said());
        }
    }

    type Progress = (
        Option<AttributePhase>,
        &'static str,
        &'static str,
        Option<(usize, usize)>,
    );

    /// Attributes live, as a finished build does; each progress event and the
    /// time left that followed it.
    fn live(w: &mut World, step: &str, log: &Path) -> Vec<(RunEvent, Option<f64>)> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        w.ctx.sink = Some(Box::new(move |event| sink.lock().unwrap().push(event)));
        w.run.timing.open.insert("attribute".into(), 0);
        let head = w.repo.run(&["rev-parse", "HEAD"]);
        attribute_live(&w.ctx, &mut w.run, 1, step, &w.merged, &head, log).unwrap();
        let mut all: Vec<(RunEvent, Option<f64>)> = Vec::new();
        for event in seen.lock().unwrap().iter() {
            match event {
                RunEvent::AttributeProgress { .. } => all.push((event.clone(), None)),
                RunEvent::Estimate { estimate } => all.last_mut().unwrap().1 = estimate.left_ms,
                _ => {}
            }
        }
        all
    }

    fn progress(step: &str, (phase, patch, other, place): Progress) -> RunEvent {
        let name = |n: &str| (!n.is_empty()).then(|| n.to_string());
        RunEvent::AttributeProgress {
            step: step.into(),
            phase,
            patch: name(patch),
            other: name(other),
            index: place.map(|(index, _)| index),
            total: place.map(|(_, total)| total),
        }
    }

    /// How long the runs of an attribution took, in order.
    fn durations(w: &World) -> Vec<f64> {
        let items = w.run.timing.items.iter();
        items
            .filter(|(key, _)| key.starts_with("attribute-rerun:"))
            .map(|(_, ms)| *ms as f64)
            .collect()
    }

    #[test]
    fn the_live_view_hears_every_phase_and_the_time_the_narrowed_runs_need() {
        use AttributePhase::{Alone, Pair, Reproduce, Search};
        // Slow enough to be measured in whole milliseconds.
        let x = tests_file(&format!("slow|sleep 0.02\n{A_AND_B}"));
        let mut w = world(
            "attribute-live",
            &[("x.test.ts", &x)],
            vec![
                patch("c", &[("x.test.ts", &touched(&x, 1))]),
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 2))]),
                patch("b", &[("b.txt", "b\n"), ("x.test.ts", &touched(&x, 3))]),
            ],
            vec![bun_step()],
        );
        // The upstream rerun was a full run: no measure for a narrowed one.
        w.run.timing.items.insert("step:test:upstream:000000".into(), 60_000);
        let log = w.failed();
        let heard = live(&mut w, "test", &log);
        let expected: [Progress; 8] = [
            (None, "", "", None),
            (Some(Reproduce), "", "", None),
            (Some(Search), "c", "", Some((1, 3))),
            (Some(Search), "a", "", Some((2, 3))),
            (Some(Search), "b", "", Some((3, 3))),
            (Some(Alone), "b", "", None),
            (Some(Pair), "b", "c", Some((1, 2))),
            (Some(Pair), "b", "a", Some((2, 2))),
        ];
        let events: Vec<RunEvent> = heard.iter().map(|(event, _)| event.clone()).collect();
        assert_eq!(events, expected.map(|p| progress("test", p)));
        let took = durations(&w);
        assert_eq!(took.len(), 7);
        // The latest run's time for each run still possible in the phase.
        let left: Vec<Option<f64>> = heard[2..].iter().map(|(_, left)| *left).collect();
        let runs = [3.0, 2.0, 1.0, 1.0, 2.0, 1.0];
        let expected: Vec<Option<f64>> = runs.iter().zip(&took).map(|(n, ms)| Some(n * ms)).collect();
        assert_eq!(left, expected);
        assert_eq!(heard[1].1, None, "nothing is guessed before the first narrowed run");
    }

    #[test]
    fn a_pair_that_conflicts_does_not_change_the_time_per_run() {
        // Slow enough to tell a run from a merge that did not work out.
        let x = tests_file(&format!("slow|sleep 0.5\n{A_AND_B}"));
        let mut w = world(
            "attribute-live-conflict",
            &[("x.test.ts", &x), ("shared.txt", "0\n")],
            vec![
                patch("c", &[("shared.txt", "c\n"), ("x.test.ts", &touched(&x, 1))]),
                patch("a", &[("a.txt", "a\n"), ("x.test.ts", &touched(&x, 2))]),
                patch(
                    "b",
                    &[("b.txt", "b\n"), ("shared.txt", "b\n"), ("x.test.ts", &touched(&x, 3))],
                ),
            ],
            vec![bun_step()],
        );
        let log = w.failed();
        let heard = live(&mut w, "test", &log);
        let (last, left) = heard.last().unwrap();
        assert_eq!(
            *last,
            progress("test", (Some(AttributePhase::Pair), "b", "a", Some((2, 2))))
        );
        let took = durations(&w);
        assert_eq!(took.len(), 7);
        // Nothing ran for b and c: the run of b alone is still the latest.
        assert_eq!(*left, Some(took[4]));
    }

    #[test]
    fn a_full_run_is_estimated_from_the_upstream_rerun_until_one_ran() {
        let mut w = world(
            "attribute-live-full",
            &[],
            vec![patch("a", &[("a.txt", "a\n")]), patch("b", &[("b.txt", "b\n")])],
            vec![step("check", "sleep 0.02; [ ! -e b.txt ]")],
        );
        for (key, ms) in [("000000", 90_000), ("000001", 60_000)] {
            w.run.timing.items.insert(format!("step:check:upstream:{key}"), ms);
        }
        let log = w.log("trouble\n");
        let heard = live(&mut w, "check", &log);
        let took = durations(&w);
        let left: Vec<Option<f64>> = heard.iter().map(|(_, left)| *left).collect();
        assert_eq!(
            left[1..],
            [Some(60_000.0), Some(2.0 * took[0]), Some(took[1]), Some(took[2]),]
        );
    }

    #[test]
    fn a_full_run_after_a_narrowed_one_is_not_estimated_from_it() {
        let mut w = world(
            "attribute-live-fallback",
            &[
                ("x.test.ts", "leaves a mark|touch mark\n"),
                ("y.test.ts", "trips|! { [ -e mark ] && [ -e b.txt ]; }\n"),
            ],
            vec![patch("b", &[("b.txt", "b\n")])],
            vec![bun_step()],
        );
        w.run.timing.items.insert("step:test:upstream:000000".into(), 60_000);
        let log = w.failed();
        let heard = live(&mut w, "test", &log);
        let reproducing = progress("test", (Some(AttributePhase::Reproduce), "", "", None));
        assert_eq!(
            heard[1..3],
            [(reproducing.clone(), None), (reproducing, Some(60_000.0))]
        );
    }

    #[test]
    fn a_stop_sends_no_live_progress() {
        let mut w = world(
            "attribute-live-stop",
            &[],
            vec![patch("a", &[("a.txt", "a\n")])],
            vec![step("check", "[ ! -e a.txt ]")],
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        w.ctx.sink = Some(Box::new(move |event| sink.lock().unwrap().push(event)));
        let head = w.repo.run(&["rev-parse", "HEAD"]);
        attribute(&w.ctx, &w.run, None, "check", &w.merged, &head, &w.log("trouble\n")).unwrap();
        let seen = seen.lock().unwrap();
        let shown = |event: &RunEvent| !matches!(event, RunEvent::Log { .. });
        assert!(!seen.iter().any(shown), "{seen:?}");
    }

    /// As the attribution of fix 1 left the run: `earlier` is what it found.
    fn after(w: &mut World, earlier: &[Attribution]) {
        w.run.fixes = vec![Fix {
            step: "typecheck".into(),
            commit: String::new(),
            by: FixBy::Agent,
            files: Vec::new(),
            log: None,
            acceptance: None,
            attribution: Some(earlier.to_vec()),
            unattributed: None,
        }];
    }

    fn pair(one: &str, other: &str) -> Vec<Attribution> {
        vec![clash(one, &[other]), clash(other, &[one])]
    }

    /// c, a, d and b merged in turn, each adding its own file; `tests` names
    /// a.txt and b.txt, so a and b are the candidates. The step is `step`.
    fn four(tag: &str, tests: &str, step: Step) -> World {
        world(
            tag,
            &[("x.test.ts", tests)],
            ["c", "a", "d", "b"]
                .into_iter()
                .zip(["c.txt", "a.txt", "d.txt", "b.txt"])
                .map(|(name, file)| patch(name, &[(file, "x\n")]))
                .collect(),
            vec![step],
        )
    }

    /// Whether every one of `files` is there, as a shell condition that fails then.
    fn not_all(files: &[&str]) -> String {
        let there: Vec<String> = files.iter().map(|f| format!("[ -e {f}.txt ]")).collect();
        format!("! {{ {}; }}", there.join(" && "))
    }

    /// A step that cannot be narrowed and fails with all of `files`.
    fn full_step(files: &[&str]) -> Step {
        step(
            "test",
            &format!("{} || {{ echo 'trouble in a.txt and b.txt'; exit 1; }}", not_all(files)),
        )
    }

    #[test]
    fn a_second_failure_with_the_same_cause_is_not_searched_again() {
        let mut narrowed = four(
            "attribute-again",
            &format!("t a.txt b.txt|{}\n", not_all(&["a", "b"])),
            bun_step(),
        );
        let log = narrowed.log("x.test.ts:\nerror: a.txt and b.txt\n(fail) t a.txt b.txt [1ms]\n");
        let mut full = four("attribute-again-full", "", full_step(&["a", "b"]));
        let full_log = full.log("trouble in a.txt and b.txt\n");
        for (w, log, only) in [
            (&mut narrowed, log, ", only the failing files"),
            (&mut full, full_log, ""),
        ] {
            assert_eq!(w.attribute("test", &log), found(&pair("a", "b")));
            let searched = w.said().len();
            after(w, &pair("a", "b"));
            assert_eq!(w.attribute("test", &log), found(&pair("a", "b")));
            assert_eq!(
                w.said(),
                [
                    &format!("running test on the tree before the fix{only}"),
                    "running test with b and a on upstream",
                    "running test at the merge of b",
                    "running test at the merge of d",
                    "running test with b alone on upstream",
                ]
            );
            // Bisecting four merges takes no more than the two runs here.
            let saved = if only.is_empty() { 0 } else { 2 };
            assert_eq!(w.said().len() + saved, searched);
        }
    }

    #[test]
    fn a_second_failure_by_the_same_drift_is_not_searched_again() {
        let mut w = four("attribute-again-drift", "", full_step(&["d"]));
        let log = w.log("trouble\n");
        after(&mut w, &[drift("d")]);
        assert_eq!(w.attribute("test", &log), found(&[drift("d")]));
        assert_eq!(
            w.said(),
            [
                "running test on the tree before the fix",
                "running test with d alone on upstream",
                "running test at the merge of d",
                "running test at the merge of a",
            ]
        );
    }

    /// The shortcut finds what the search finds, whatever was found before:
    /// the same cause, one that shares a patch with it, another one, or both.
    #[test]
    fn what_an_earlier_attribution_found_does_not_change_the_result() {
        let causes: [&[&[&str]]; 8] = [
            &[&["a", "b"]],
            &[&["a"]],
            &[&["b"]],
            &[&["a", "d"]],
            &[&["c", "b"]],
            &[&["c"], &["a", "b"]],
            &[&["a", "d", "b"]],
            &[&["a", "b"], &["d"]],
        ];
        let earlier = [
            pair("a", "b"),
            vec![drift("b")],
            vec![
                clash("a", &["d", "b"]),
                clash("d", &["a", "b"]),
                clash("b", &["a", "d"]),
            ],
        ];
        for (i, cause) in causes.iter().enumerate() {
            // One test for each part of the cause, all in the file both candidates are named in.
            let tests: String = cause
                .iter()
                .enumerate()
                .map(|(n, files)| format!("t{n} a.txt b.txt|{}\n", not_all(files)))
                .collect();
            let whole = cause.iter().map(|f| not_all(f)).collect::<Vec<_>>().join(" && ");
            let whole = step(
                "test",
                &format!("{whole} || {{ echo 'trouble in a.txt and b.txt'; exit 1; }}"),
            );
            for (kind, step) in [("tests", bun_step()), ("step", whole)] {
                let mut w = four(&format!("attribute-same-{i}-{kind}"), &tests, step);
                let failing: String = (0..cause.len())
                    .map(|n| format!("(fail) t{n} a.txt b.txt [1ms]\n"))
                    .collect();
                let log = w.log(&format!("x.test.ts:\ntrouble in a.txt and b.txt\n{failing}"));
                let searched = w.attribute("test", &log);
                assert_ne!(searched.found, [], "{cause:?}");
                for earlier in &earlier {
                    after(&mut w, earlier);
                    assert_eq!(
                        w.attribute("test", &log),
                        searched,
                        "{kind} {cause:?} after {earlier:?}"
                    );
                    // What a run showed is not asked again.
                    let said = w.said();
                    let mut runs: Vec<&str> = said.iter().map(|l| l.split(" (").next().unwrap()).collect();
                    runs.sort_unstable();
                    runs.dedup();
                    assert_eq!(runs.len(), said.len(), "{said:?}");
                }
            }
        }
    }

    /// What was found before still fails on bare upstream, but c, merged before
    /// it, answers that by now: b brought this failure in.
    #[test]
    fn an_earlier_result_another_patch_masks_is_not_taken_over() {
        for (i, (group, earlier)) in [
            ("[ -e d.txt ]", vec![drift("d")]),
            ("[ -e a.txt ] && [ -e d.txt ]", pair("a", "d")),
        ]
        .into_iter()
        .enumerate()
        {
            let condition = format!("! {{ {group} && [ ! -e c.txt ]; }} && [ ! -e b.txt ]");
            let whole = step(
                "test",
                &format!("{condition} || {{ echo 'trouble in a.txt and d.txt'; exit 1; }}"),
            );
            for (kind, step) in [("tests", bun_step()), ("step", whole)] {
                let tests = format!("t a.txt d.txt|{condition}\n");
                let mut w = four(&format!("attribute-masked-{i}-{kind}"), &tests, step);
                let log = w.log("x.test.ts:\ntrouble in a.txt and d.txt\n(fail) t a.txt d.txt [1ms]\n");
                assert_eq!(w.attribute("test", &log), found(&[drift("b")]), "{kind}");
                after(&mut w, &earlier);
                assert_eq!(
                    w.attribute("test", &log),
                    found(&[drift("b")]),
                    "{kind} after {earlier:?}"
                );
            }
        }
    }

    /// At a stop the failure it stopped at is attributed first, then the
    /// fixes made before it.
    #[test]
    fn what_a_stop_was_attributed_to_is_tried_for_the_fixes_before_it() {
        let mut w = four("attribute-after-stop", "", full_step(&["a", "b"]));
        let log = w.log("trouble in a.txt and b.txt\n");
        w.run.stop_failure = Some(StopFailure {
            step: "typecheck".into(),
            acceptance: None,
            head: String::new(),
            log: String::new(),
            attribution: pair("a", "b"),
            unattributed: None,
        });
        assert_eq!(w.attribute("test", &log), found(&pair("a", "b")));
        assert_eq!(w.said()[1], "running test with b and a on upstream");
    }

    #[test]
    fn a_failing_run_before_the_known_merge_is_searched_even_when_another_test_failed_there() {
        // At a the file does not load, so whether `t` failed there is not known.
        let x = "t a.txt b.txt|[ ! -e b.txt ]\n";
        let stub = Step {
            run: vec![
                "sh".into(),
                "-c".into(),
                "if [ -e d.txt ] && [ ! -e b.txt ]; then echo 'error: cannot load'; exit 1; fi; sh bun.sh \"$@\""
                    .into(),
                "stub".into(),
                "{tests}".into(),
            ],
            ..bun_step()
        };
        let mut w = four("attribute-again-no-load", x, stub);
        let log = w.log("x.test.ts:\nerror: a.txt and b.txt\n(fail) t a.txt b.txt [1ms]\n");
        after(&mut w, &[drift("b")]);
        assert_eq!(w.attribute("test", &log), found(&[drift("b")]));
        assert!(
            w.said()
                .contains(&"running test at the merge of c (1 of 4)".to_string()),
            "{:?}",
            w.said()
        );
    }

    #[test]
    fn the_time_left_leaves_out_the_runs_an_earlier_result_already_took() {
        use AttributePhase::{Alone, Pair, Reproduce, Search};
        // Fails from the merge of a on: what was found before is no answer.
        let x = "slow|sleep 0.02\nt a.txt b.txt|[ ! -e a.txt ]\n";
        let mut w = four("attribute-again-live", x, bun_step());
        after(&mut w, &pair("a", "b"));
        let log = w.log("x.test.ts:\nerror: a.txt and b.txt\n(fail) t a.txt b.txt [1ms]\n");
        let heard = live(&mut w, "test", &log);
        let expected: [Progress; 8] = [
            (None, "", "", None),
            (Some(Reproduce), "", "", None),
            (Some(Pair), "b", "a", None),
            (Some(Search), "b", "", None),
            (Some(Search), "d", "", None),
            (Some(Search), "c", "", Some((1, 4))),
            (Some(Search), "a", "", Some((2, 4))),
            (Some(Alone), "a", "", None),
        ];
        let events: Vec<RunEvent> = heard.iter().map(|(event, _)| event.clone()).collect();
        assert_eq!(events, expected.map(|p| progress("test", p)));
        let took = durations(&w);
        // The merges of b and d have run, so two of the four are left at first.
        let runs = [1.0, 1.0, 1.0, 2.0, 1.0, 1.0];
        let left: Vec<Option<f64>> = heard[2..].iter().map(|(_, left)| *left).collect();
        let expected: Vec<Option<f64>> = runs.iter().zip(&took).map(|(n, ms)| Some(n * ms)).collect();
        assert_eq!(left, expected);
    }

    #[test]
    fn entries_that_name_each_other_are_one_clash_group() {
        let group = |handed: &[&str], members: &[&str]| ClashGroup {
            handed: handed.iter().map(|p| p.to_string()).collect(),
            members: members.iter().map(|p| p.to_string()).collect(),
        };
        assert_eq!(clash_groups(&[drift("#1")]), []);
        assert_eq!(
            clash_groups(&[
                drift("#9"),
                clash("#1", &["#2"]),
                clash("#1", &["#3"]),
                clash("#2", &["#1"]),
                clash("#3", &["#1"]),
                // The same pair again, from another fix.
                clash("#1", &["#2"]),
            ]),
            [group(&["#1", "#2"], &["#1", "#2"]), group(&["#1", "#3"], &["#1", "#3"])]
        );
        assert_eq!(
            clash_groups(&[clash("#3", &["#1", "#2"])]),
            [group(&["#3"], &["#3", "#1", "#2"])]
        );
    }
}
