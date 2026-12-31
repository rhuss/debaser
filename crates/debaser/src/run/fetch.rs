//! Fetching (port of `src/run/fetch.ts` and the fetch part of
//! `src/run/build.ts`; R15): upstream first, then the run recipe from its tip,
//! then every patch through a coordinator.
//!
//! The coordinator runs the patch fetches on a scoped pool of `jobs` threads
//! (8, or `DEBASER_TEST_FETCH_JOBS`). With more than one job, patches that
//! fetch from the same place share one `git fetch` with several refspecs.
//! Each patch's progress line, notes, warnings and result are released in
//! patch-list order (FR-015): a patch's line shows once every patch before it
//! was released and its own fetch started, its notes and result once it
//! finished. The first failure in list order ends the phase: the fetches still
//! running are cancelled (their process groups killed), and the error comes
//! only after every job finished or was cancelled, so nothing is reset before
//! (FR-013). Plain output is the same with one job or many.
//!
//! With more than one job, the live view also gets an item per patch on the
//! fetch stage (FR-014): started in list order as the jobs start, ended as
//! they finish; a failed one ends only when it is released, so no failure
//! but the one reported shows (only what 0.1.2 printed). With one job, the
//! run sends what 0.1.2 sent, so the parity runs (`DEBASER_TEST_FETCH_JOBS=1`)
//! compare the fetch frames too.

use std::path::Path;
use std::sync::mpsc;

use crate::core::context::{Context, signal};
use crate::core::errors::{Error, Result};
use crate::core::patchlist::{Patch, PatchList, PublishTarget, Source};
use crate::core::paths::Env;
use crate::core::runstate::{Event, PlannedPatch, RunState, Seen, Skip};
use crate::git::git::{fetch_refs, fetch_remote, first_line, is_ancestor, rev_parse};
use crate::git::query::RepoSnapshot;
use crate::git::remotes::push_url;
use crate::github::gh::{PrState, ask_ahead};
use crate::live::events::{ItemState, RunEvent, Stage};
use crate::plugins::sources::github::github_base;
use crate::plugins::sources::parse::{display, fetch_spec, fetched_source, link};
use crate::plugins::sources::{FetchContext, FetchSpec, FetchUpstream, FetchedPatch};
use crate::proc::Canceller;
use crate::publish::marker::is_own_publish;
use crate::publish::summary::ForeignSummary;
use crate::publish::{Head, fetch_head};
use crate::run::base::{Base, fetch_base, newer_than_pin, newer_warning};
use crate::run::common::{end_item, load_run_recipe, start_item};
use crate::run::live;
use crate::run::merged_state::{merge_commit_in, merged_after_pin, merged_not_into, merged_on_upstream};

/// Patch fetches at a time: enough to hide network latency without opening
/// many connections to one host (R15).
pub const JOBS: usize = 8;

/// The fetch pool's size: `DEBASER_TEST_FETCH_JOBS` (a test hook, at least 1), else [`JOBS`].
pub fn jobs(env: &Env) -> usize {
    env.get("DEBASER_TEST_FETCH_JOBS")
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n >= 1)
        .unwrap_or(JOBS)
}

/// A note or warning about a patch, for the report.
fn event(events: &mut Vec<Event>, kind: &str, patch: Option<&str>, detail: Option<String>) {
    crate::run::common::event(events, kind, patch, None, detail)
}

/// The whole fetch phase as the tests drive it: [`fetch_all`], then
/// [`end_fetch_stage`]. A build calls the two itself, because with rebasing
/// off it moves older copies in between (spec 008).
#[cfg(test)]
fn fetch_phase(ctx: &mut Context, run: &mut RunState, jobs: usize) -> Result<()> {
    fetch_all(ctx, run, jobs)?;
    end_fetch_stage(ctx, run)
}

/// The fetch phase of a run (FR-005, FR-007): fetches upstream, resolves the
/// run's recipe from the fetched tip (never from a patch, FR-042), then fetches
/// every patch into `run.plan`, with `jobs` fetches at a time. It does not end
/// the fetch stage in the live view: a build with rebasing off moves older
/// copies to origin's copy first, and their rows belong to the fetch stage
/// (spec 008); [`end_fetch_stage`] ends it.
///
/// It takes `&mut Context` (the Interfaces table says `&Context`) because the
/// recipe it resolves is kept on the context.
pub fn fetch_all(ctx: &mut Context, run: &mut RunState, jobs: usize) -> Result<()> {
    let list = ctx.list_of()?.clone();
    let remote = ctx.upstream_remote()?;
    start_item(run, "fetch");
    ctx.progress(&format!("fetching {remote} {}", list.upstream.branch));
    let base = fetch_base(ctx, &list, "build")?;
    set_base(run, &base, &remote, &list.upstream.branch);
    let tip = run.upstream.tip.clone();
    load_run_recipe(ctx, run, &tip)?;
    // The tracked tip the rebase phase reads too: `None` unpinned, and pinned
    // while upstream is unreachable and no remote-tracking ref is known.
    let plan = fetch_patches(
        ctx,
        &list.patches,
        &tip,
        run.upstream.tracked.as_deref(),
        jobs,
        &mut run.events,
    )?;
    run.plan.extend(plan);
    end_item(run, "fetch", 0);
    Ok(())
}

/// Records the run's upstream base (spec 014, R2): the tip it builds on and,
/// when pinned, the pin, the tracked tip, the pin's ref, and the warnings of
/// the fetch (a moved tag, an unreachable upstream).
pub fn set_base(run: &mut RunState, base: &Base, remote: &str, branch: &str) {
    run.upstream.tip = base.tip.clone();
    run.upstream.r#ref = base.r#ref(remote, branch);
    run.upstream.tracked = base.tracked.clone();
    run.upstream.pin = base.pin.clone();
    for warning in &base.warnings {
        event(&mut run.events, "base-warning", None, Some(warning.clone()));
    }
}

/// Ends the fetch stage in the live view with the patches fetched.
pub fn end_fetch_stage(ctx: &Context, run: &mut RunState) -> Result<()> {
    let fetched = run.plan.len();
    live::fetched(ctx, run, Some(fetched))
}

/// The start check of `build --publish` (FR-013): fetches the published
/// branch before the run writes anything of its own (the build directory, the
/// patch list's `tree`, `run.json`, a report or the integration branch; what
/// it fetches is recorded as any fetch records it) and returns the
/// head it found, which the run keeps so `--adopt` covers exactly that head
/// (FR-012). A fetch that fails, and (without `adopt` and without a terminal)
/// a head this patch list did not publish, refuse the run here, with nothing
/// changed; for that refusal it fetches upstream's tip from `remote` too, to
/// tell the commits upstream does not contain.
pub fn publish_start_check(ctx: &Context, target: &PublishTarget, remote: &str, adopt: bool) -> Result<Seen> {
    let list = ctx.list_of()?;
    ctx.progress(&format!("fetching {} {}", target.remote(), target.branch));
    let head = fetch_head(ctx, target).map_err(|e| {
        Error::explained(
            format!("cannot fetch {}: {}", target.display(), first_line(&e)),
            vec!["  nothing was changed; check the publish remote, then build again".into()],
        )
    })?;
    let head = match head {
        Head::Absent => return Ok(Seen::Absent),
        Head::At(head) => head,
    };
    // Consent comes at the end of the run, from --adopt or a question.
    if adopt || ctx.asker.terminal() || is_own_publish(&ctx.repo, &head, list) {
        return Ok(Seen::At { commit: head });
    }
    // Without consent and no one to ask, the run would build only to be refused.
    let upstream_tip = fetch_remote(&ctx.repo, remote, &list.upstream.branch)?;
    let mut lines = ForeignSummary::of(&ctx.repo, &head, &upstream_tip, list).lines(target);
    let first = lines.remove(0);
    lines.push(
        "  add their change as a patch, or run build --adopt to publish over them (it lists what the build changes first)"
            .into(),
    );
    Err(Error::explained(first, lines))
}

/// What fetching patches needs, as plain data the pool's threads share (the
/// context, with its view, stays on the run's thread).
struct Fetcher<'a> {
    repo: &'a Path,
    env: &'a Env,
    list: &'a PatchList,
    /// For the remotes only: fetching changes refs, which are read from git.
    snap: &'a RepoSnapshot,
    upstream: FetchUpstream,
    /// The tracked branch tip when the list is pinned (`upstream.tip` is the
    /// pin): patches that bring commits newer than the pin get a warning.
    tracked: Option<String>,
    cancel: Option<&'a Canceller>,
    /// How many fetches (and gh lookups of one shared fetch) run at once.
    jobs: usize,
}

impl<'a> Fetcher<'a> {
    fn new(ctx: &'a Context, upstream_tip: &str, cancel: Option<&'a Canceller>) -> Result<Fetcher<'a>> {
        let list = ctx.list_of()?;
        Ok(Fetcher {
            repo: &ctx.repo,
            env: &ctx.env,
            list,
            snap: ctx.snapshot()?,
            upstream: FetchUpstream {
                repo: list.upstream.repo.clone(),
                remote: ctx.upstream_remote()?,
                branch: list.upstream.branch.clone(),
                tip: upstream_tip.to_string(),
            },
            tracked: None,
            cancel,
            jobs: 1,
        })
    }

    fn source_ctx(&self) -> FetchContext<'_> {
        FetchContext {
            repo: self.repo,
            env: self.env,
            upstream: &self.upstream,
            snap: self.snap,
            cancel: self.cancel,
        }
    }

    fn spec(&self, patch: &Patch) -> Option<FetchSpec> {
        fetch_spec(&patch.source, &self.source_ctx())
    }

    /// One `git fetch` of `refspecs` from `from`; the error text on failure.
    fn fetch(&self, from: &str, refspecs: &[&str]) -> Option<String> {
        fetch_refs(self.repo, from, refspecs, self.cancel)
    }

    fn cancelled(&self) -> bool {
        self.cancel.is_some_and(Canceller::cancelled)
    }

    /// One patch, its source's fetch included.
    fn one(&self, patch: &Patch, events: &mut Vec<Event>) -> Result<PlannedPatch> {
        let failed = self.spec(patch).and_then(|s| self.fetch(&s.from, &[&s.refspec]));
        self.finish(patch, failed, events)
    }

    /// A patch whose source fetch ran (`failed`: its error text): the commit
    /// to merge (a pinned one fetched by its id when needed), its notes and
    /// warnings, and whether to merge it (FR-005, FR-007, FR-053).
    fn finish(&self, patch: &Patch, failed: Option<String>, events: &mut Vec<Event>) -> Result<PlannedPatch> {
        let (list, upstream_tip) = (self.list, self.upstream.tip.as_str());
        let shown = display(&patch.source);
        let source_ctx = self.source_ctx();
        let original = fetched_source(&patch.source, &source_ctx, failed);
        let mut verified_skip = None;
        let fetched = if let Some(copy) = &patch.substitution {
            let (fetched, skip) = super::substitution::resolve(patch, copy, &source_ctx, original)?;
            verified_skip = skip;
            fetched
        } else {
            match original {
                Ok(f) => f,
                // A pinned patch needs only its commit (FR-053): a source that is gone
                // (a deleted branch, an unreachable PR) doesn't stop it.
                Err(e) => match &patch.pin {
                    None => {
                        return Err(Error::explained(
                            e.to_string(),
                            vec!["  nothing was reset; fix the source or remove the patch, then build".into()],
                        ));
                    }
                    Some(pin) => crate::plugins::sources::FetchedPatch {
                        commit: pin.clone(),
                        r#ref: pin.clone(),
                        pr: None,
                        notes: vec![format!("warning: {e}; using the pinned commit")],
                        older: None,
                        divergence: None,
                    },
                },
            }
        };
        // A pinned patch merges its pin, never the local copy: a divergence of
        // its branch says nothing about the build (spec 011), as the rebase
        // phase never looks at it either (FR-053).
        let pinned_divergence = |note: &&String| {
            patch.pin.is_some() && fetched.divergence.is_some() && note.starts_with("warning: diverged from origin/")
        };
        for note in fetched.notes.iter().filter(|n| !pinned_divergence(n)) {
            match note.strip_prefix("warning: ") {
                Some(warning) => event(events, "warning", Some(&shown), Some(warning.into())),
                None => event(events, "note", Some(&shown), Some(note.clone())),
            }
        }
        let mut planned = PlannedPatch {
            substitution: patch.substitution.clone(),
            source: patch.source.clone(),
            display: shown.clone(),
            description: patch.description.clone(),
            commit: Some(fetched.commit.clone()),
            r#ref: fetched.r#ref.clone(),
            pr_link: link(&patch.source),
            pr_body: fetched.pr.as_ref().map(|pr| pr.body.clone()),
            pr_state: fetched.pr.as_ref().map(|pr| pr.state),
            pin: patch.pin.clone(),
            acceptance: patch.acceptance.clone(),
            skip: verified_skip,
            merge: None,
            // A pinned patch merges its pin: never an older copy to move or note.
            older: fetched.older.clone().filter(|_| patch.pin.is_none()),
            replaced: None,
            held: None,
            // Likewise: a pinned patch merges neither copy (spec 011).
            divergence: fetched.divergence.clone().filter(|_| patch.pin.is_none()),
        };
        if let Some(pin) = &patch.pin {
            // A pinned patch merges exactly its commit, fetched by its id when the source's tip moved past it.
            if rev_parse(self.repo, pin).is_none() {
                let from = match &patch.source {
                    Source::Branch { .. } => self
                        .snap
                        .has_remote("origin")
                        .then(|| push_url(self.snap, "origin").unwrap_or_else(|| "origin".into())),
                    Source::Pr { repo, .. } => Some(if repo.eq_ignore_ascii_case(&list.upstream.repo) {
                        self.upstream.remote.clone()
                    } else {
                        format!("{}/{repo}.git", github_base(self.env))
                    }),
                    Source::ForkBranch { repo, url, .. } => Some(url.clone().unwrap_or_else(|| {
                        format!("{}/{}.git", github_base(self.env), repo.as_deref().unwrap_or_default())
                    })),
                };
                if let Some(from) = from {
                    self.fetch(&from, &[pin]);
                }
            }
            planned.commit = Some(
                rev_parse(self.repo, pin)
                    .ok_or_else(|| Error::msg(format!("cannot find the pinned commit {pin} of {shown}")))?,
            );
        }
        let commit = planned.commit.clone().unwrap_or_default();
        if let (Source::Pr { repo, .. }, Some(pr)) = (&patch.source, &fetched.pr) {
            // MERGED on another repository means merged there, not upstream; on upstream it
            // counts once the fetched branch has the merge (the shared rule, spec 010).
            let merged_upstream = merged_on_upstream(pr.state, repo, &list.upstream.repo);
            // A pinned patch merges its own commit: only whether upstream contains that commit counts.
            let into_upstream = patch.pin.is_none()
                && merged_upstream
                && merge_commit_in(self.repo, pr.merge_commit.as_deref(), upstream_tip);
            if into_upstream {
                planned.skip = Some(Skip::Merged);
            } else if merged_upstream && !is_ancestor(self.repo, &commit, upstream_tip) {
                // Under a pin the merge may be in the tracked branch, only not in the pin (FR-008).
                let after_pin = self.tracked.as_deref().is_some_and(|tracked| {
                    merged_after_pin(
                        self.repo,
                        pr.merge_commit.as_deref().or(Some(commit.as_str())),
                        upstream_tip,
                        tracked,
                    )
                });
                let detail = if after_pin {
                    "the PR is merged upstream after the pin; merging it".to_string()
                } else if patch.pin.is_some() {
                    format!(
                        "the PR is merged; {} doesn't contain the pinned commit, so merging it",
                        list.upstream.branch
                    )
                } else {
                    merged_not_into(&list.upstream.branch)
                };
                event(events, "note", Some(&shown), Some(detail));
            } else if pr.state == PrState::Closed {
                event(
                    events,
                    "closed-warning",
                    Some(&shown),
                    Some("the PR was closed without merging".into()),
                );
            }
        }
        if planned.skip.is_none() && is_ancestor(self.repo, &commit, upstream_tip) {
            planned.skip = Some(match patch.source {
                Source::Pr { .. } if patch.substitution.is_none() => Skip::Merged,
                _ => Skip::Contained,
            });
        }
        // Under a pin, a PR or fork branch based on a newer upstream brings
        // those commits in: merged all the same, with a warning (FR-004a).
        // An own branch, a substitute among them, may still be rebased onto
        // the pin: the rebase phase warns about the tip it ends up with.
        if let Some(tracked) = &self.tracked
            && planned.skip.is_none()
            && patch.own_branch().is_none()
        {
            let n = newer_than_pin(self.repo, &commit, upstream_tip, tracked);
            if n > 0 {
                event(events, "base-warning", Some(&shown), Some(newer_warning(&shown, n)));
            }
        }
        Ok(planned)
    }
}

/// Fetches one patch into a private ref (or picks the own branch's copy) and
/// decides whether to merge it (FR-005, FR-007, FR-053). Notes and warnings go
/// to `events`; `upstream_tip` is the fetched upstream commit.
pub fn fetch_patch(ctx: &Context, patch: &Patch, upstream_tip: &str, events: &mut Vec<Event>) -> Result<PlannedPatch> {
    Fetcher::new(ctx, upstream_tip, None)?.one(patch, events)
}

/// Look up the original PR without resolving its substitute or reading a stale ref.
pub(crate) fn fetch_original(ctx: &Context, patch: &Patch) -> Result<FetchedPatch> {
    let fetcher = Fetcher::new(ctx, "", None)?;
    let failed = fetcher.spec(patch).and_then(|s| fetcher.fetch(&s.from, &[&s.refspec]));
    fetched_source(&patch.source, &fetcher.source_ctx(), failed)
        .map_err(|_| super::substitution::source_error(patch, "cannot verify the original PR head"))
}

/// One patch's fetch, held until the coordinator releases it.
struct Fetched {
    /// Its notes and warnings for the report.
    events: Vec<Event>,
    planned: Result<PlannedPatch>,
}

/// What a job tells the coordinator.
enum Msg {
    /// The patch at this index finished.
    Done(usize, Box<Fetched>),
    /// The job ended.
    Ended,
}

/// Sends [`Msg::Ended`] when a job ends, however it ends.
struct Ending(mpsc::Sender<Msg>);

impl Drop for Ending {
    fn drop(&mut self) {
        let _ = self.0.send(Msg::Ended);
    }
}

/// The patches one job fetches (indices into the list, in list order) and
/// their fetches: several when they come from the same place, or when they
/// write the same private ref.
struct Unit {
    members: Vec<usize>,
    specs: Vec<Option<FetchSpec>>,
    /// The members share one fetch (they all come from the same place).
    shared: bool,
}

/// The private ref a fetch writes.
fn destination(spec: &FetchSpec) -> &str {
    spec.refspec.rsplit_once(':').map_or("", |(_, d)| d)
}

/// The jobs, in the order of their first patch. With `group`, pull requests
/// and fork branches fetched from the same place share a job and a fetch.
/// Own branches never do: one not pushed yet fails its fetch as a matter of
/// course, which would fail the whole shared fetch. Patches whose fetches
/// write the same private ref (two URLs that name the same place) share a
/// job too, but each is fetched and read before the next, as with one job.
fn units(f: &Fetcher, patches: &[Patch], group: bool) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    for (i, p) in patches.iter().enumerate() {
        let spec = f.spec(p);
        let collides = spec.as_ref().filter(|_| group).and_then(|s| {
            units
                .iter()
                .position(|u| u.specs.iter().flatten().any(|x| destination(x) == destination(s)))
        });
        let shares = group && !matches!(p.source, Source::Branch { .. });
        let same_place = spec.as_ref().filter(|_| shares).and_then(|s| {
            units.iter().position(|u| {
                u.shared
                    && !matches!(patches[u.members[0]].source, Source::Branch { .. })
                    && u.specs[0].as_ref().is_some_and(|x| x.from == s.from)
            })
        });
        match collides.or(same_place) {
            Some(at) => {
                let u = &mut units[at];
                u.shared &= collides.is_none();
                u.members.push(i);
                u.specs.push(spec);
            }
            None => units.push(Unit {
                members: vec![i],
                specs: vec![spec],
                shared: true,
            }),
        }
    }
    units
}

/// Runs one job: one `git fetch` for patches from the same place, each
/// fetched on its own after that fails (for its own error); then each
/// patch's rest, reported as it finishes. The pull requests of a shared
/// fetch are asked of gh at once first, so their lookups don't add up. Stops
/// once the fetch is cancelled.
fn run_unit(f: &Fetcher, patches: &[Patch], unit: &Unit, tx: mpsc::Sender<Msg>) {
    let _ending = Ending(tx.clone());
    let together = unit.shared && unit.members.len() > 1 && {
        let specs: Vec<&FetchSpec> = unit.specs.iter().flatten().collect();
        let refspecs: Vec<&str> = specs.iter().map(|s| s.refspec.as_str()).collect();
        f.fetch(&specs[0].from, &refspecs).is_none()
    };
    if together {
        let prs: Vec<(&str, u64)> = unit
            .members
            .iter()
            .filter_map(|&i| match &patches[i].source {
                Source::Pr { repo, number } => Some((repo.as_str(), *number)),
                _ => None,
            })
            .collect();
        ask_ahead(&prs, f.env, f.jobs, f.cancel);
    }
    for (spec, &i) in unit.specs.iter().zip(&unit.members) {
        if f.cancelled() {
            return;
        }
        let failed = if together {
            None
        } else {
            spec.as_ref().and_then(|s| f.fetch(&s.from, &[&s.refspec]))
        };
        // A patch whose fetch ended after the cancel has nothing to report.
        if f.cancelled() {
            return;
        }
        let mut events = Vec::new();
        let planned = f.finish(&patches[i], failed, &mut events);
        if tx.send(Msg::Done(i, Box::new(Fetched { events, planned }))).is_err() {
            return;
        }
    }
}

/// A fetch item of the live view (FR-014).
fn item(ctx: &Context, patch: &Patch, state: ItemState, outcome: Option<&str>, detail: Option<String>) {
    signal(
        ctx,
        RunEvent::Item {
            stage: Stage::Fetch,
            id: display(&patch.source),
            state,
            outcome: outcome.map(String::from),
            detail,
            ms: None,
        },
    );
}

/// The end of a fetched item.
fn item_done(ctx: &Context, patch: &Patch) {
    item(ctx, patch, ItemState::Done, Some("fetched"), None)
}

/// The end of the item whose failure ends the fetch, with the error's first line.
fn item_failed(ctx: &Context, patch: &Patch, e: &Error) {
    item(
        ctx,
        patch,
        ItemState::Failed,
        Some("failed"),
        e.to_string().lines().next().map(String::from),
    )
}

/// Fetches `patches`, `jobs` fetches at a time, and releases each one's
/// progress line, events and result in list order; the first failure in list
/// order cancels the rest and ends the fetch once every job ended.
pub fn fetch_patches(
    ctx: &Context,
    patches: &[Patch],
    upstream_tip: &str,
    tracked: Option<&str>,
    jobs: usize,
    events: &mut Vec<Event>,
) -> Result<Vec<PlannedPatch>> {
    let jobs = jobs.max(1);
    let parallel = jobs > 1;
    let cancel = Canceller::new();
    let f = Fetcher {
        jobs,
        tracked: tracked.map(String::from),
        ..Fetcher::new(ctx, upstream_tip, Some(&cancel))?
    };
    let units = units(&f, patches, parallel);
    let n = patches.len();
    let mut started = vec![false; n];
    let mut results: Vec<Option<Fetched>> = (0..n).map(|_| None).collect();
    // The view's items: started up to `shown` (in list order), and which ended.
    let (mut shown, mut ended) = (0, vec![false; n]);
    // The next patch to release, and whether its progress line is out.
    let (mut next, mut announced) = (0, false);
    let (mut next_unit, mut running) = (0, 0);
    let mut plan = Vec::new();
    let mut failure: Option<Error> = None;
    let (tx, rx) = mpsc::channel::<Msg>();
    std::thread::scope(|scope| {
        loop {
            while failure.is_none() && running < jobs && next_unit < units.len() {
                let unit = &units[next_unit];
                next_unit += 1;
                running += 1;
                for &i in &unit.members {
                    started[i] = true;
                }
                let (f, tx) = (&f, tx.clone());
                scope.spawn(move || run_unit(f, patches, unit, tx));
            }
            if parallel && failure.is_none() {
                while shown < n && started[shown] {
                    item(ctx, &patches[shown], ItemState::Start, None, None);
                    shown += 1;
                }
                // A failure shows only once released: it may not be the first in list order.
                for i in 0..shown {
                    if !ended[i] && results[i].as_ref().is_some_and(|r| r.planned.is_ok()) {
                        item_done(ctx, &patches[i]);
                        ended[i] = true;
                    }
                }
            }
            while failure.is_none() && next < n && started[next] {
                if !announced {
                    ctx.progress(&format!("fetching {}", display(&patches[next].source)));
                    announced = true;
                }
                let Some(r) = results[next].take() else { break };
                events.extend(r.events);
                match r.planned {
                    Ok(p) => plan.push(p),
                    Err(e) => {
                        if parallel {
                            item_failed(ctx, &patches[next], &e);
                        }
                        failure = Some(e);
                        cancel.cancel();
                        break;
                    }
                }
                next += 1;
                announced = false;
            }
            if running == 0 && (failure.is_some() || next_unit == units.len()) {
                break;
            }
            match rx.recv() {
                Ok(Msg::Done(i, r)) => results[i] = Some(*r),
                Ok(Msg::Ended) => running -= 1,
                Err(_) => break,
            }
        }
    });
    match failure {
        Some(e) => Err(e),
        None => Ok(plan),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::Output;
    use crate::core::patchlist::{Upstream, create};
    use crate::core::paths::Env;
    use crate::core::runstate::{Phase, Start, UpstreamTip};
    use crate::git::git::tests::Repo;
    use crate::timings::Command;

    fn branch(name: &str) -> Patch {
        Patch {
            source: Source::Branch { name: name.into() },
            description: format!("the {name} patch"),
            added: "2026-12-03".into(),
            substitution: None,
            pin: None,
            acceptance: None,
        }
    }

    /// An upstream repository with a Cargo project, and a checkout of it with
    /// the own branches `mine` (one commit ahead) and `old` (upstream's tip).
    fn world(
        tag: &str,
        patches: &[&str],
    ) -> (
        Repo,
        Repo,
        Context,
        std::sync::Arc<std::sync::Mutex<crate::cli::output::Captured>>,
    ) {
        let up = Repo::new(&format!("{tag}-up"));
        up.write("Cargo.toml", "");
        up.run(&["add", "."]);
        up.run(&["commit", "-q", "-m", "upstream"]);
        let repo = Repo::new(tag);
        repo.run(&["remote", "add", "upstream", &up.dir.display().to_string()]);
        repo.run(&["fetch", "-q", "upstream"]);
        repo.run(&["branch", "old", "upstream/main"]);
        repo.run(&["checkout", "-q", "-b", "mine", "upstream/main"]);
        repo.write("mine.txt", "mine\n");
        repo.run(&["add", "."]);
        repo.run(&["commit", "-q", "-m", "mine"]);
        let (out, buf) = Output::capture();
        let mut ctx = Context::new(
            repo.dir.clone(),
            repo.dir.join(".git/debaser"),
            Env::new(),
            out,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: false,
            }),
        );
        let mut list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        list.patches = patches.iter().map(|p| branch(p)).collect();
        ctx.list = Some(list);
        (up, repo, ctx, buf)
    }

    fn run() -> RunState {
        RunState::new(
            Command::Build,
            "2026-12-03T10:00:00.000Z".into(),
            Start::default(),
            UpstreamTip {
                r#ref: "refs/remotes/upstream/main".into(),
                tip: String::new(),
                tracked: None,
                pin: None,
            },
            Phase::Merge { cursor: 0 },
        )
    }

    #[test]
    fn the_fetch_phase_fetches_upstream_resolves_its_recipe_and_plans_every_patch_in_order() {
        let (up, repo, mut ctx, buf) = world("fetch-phase", &["mine", "old"]);
        let mut r = run();
        fetch_phase(&mut ctx, &mut r, 1).unwrap();
        assert_eq!(r.upstream.tip, up.run(&["rev-parse", "HEAD"]));
        assert_eq!(ctx.recipe.as_ref().unwrap().base.as_deref(), Some("rust-cargo"));
        let planned: Vec<_> = r.plan.iter().map(|p| (p.display.as_str(), p.skip)).collect();
        assert_eq!(planned, vec![("mine", None), ("old", Some(Skip::Contained))]);
        assert_eq!(r.plan[0].commit, Some(repo.run(&["rev-parse", "mine"])));
        assert_eq!(r.plan[0].description, "the mine patch");
        assert!(r.timing.items.contains_key("fetch"));
        assert_eq!(
            buf.lock().unwrap().stderr_text(),
            "debaser: fetching upstream main\ndebaser: fetching mine\ndebaser: fetching old\n"
        );
    }

    /// Spec 014: under a pin with upstream unreachable, the fetch phase and
    /// the rebase phase read one tracked tip, `run.upstream.tracked`: the
    /// remote-tracking ref when there is one, else none (never the pin).
    #[test]
    fn an_unreachable_pinned_upstream_records_the_tracked_tip_the_patches_were_fetched_against() {
        let (up, repo, mut ctx, _buf) = world("fetch-pin-offline", &["mine"]);
        let pinned = up.run(&["rev-parse", "HEAD"]);
        ctx.list.as_mut().unwrap().upstream.pin = Some(crate::core::patchlist::UpstreamPin {
            commit: pinned.clone(),
            tag: None,
        });
        repo.run(&["remote", "set-url", "upstream", "/nonexistent/upstream.git"]);
        let warnings = |r: &RunState| -> Vec<String> {
            r.events
                .iter()
                .filter(|e| e.kind == "base-warning")
                .filter_map(|e| e.detail.clone())
                .collect()
        };
        let offline = format!(
            "upstream unreachable; building the pinned commit {} found locally",
            &pinned[..7]
        );
        // The remote-tracking ref is the tracked tip while upstream is unreachable.
        let mut r = run();
        fetch_all(&mut ctx, &mut r, 1).unwrap();
        assert_eq!(r.upstream.tip, pinned);
        assert_eq!(r.upstream.tracked.as_deref(), Some(pinned.as_str()));
        assert_eq!(warnings(&r), std::slice::from_ref(&offline));
        // Without one, no tracked tip: the run builds on the pin alone.
        repo.run(&["update-ref", "-d", "refs/remotes/upstream/main"]);
        let mut r = run();
        fetch_all(&mut ctx, &mut r, 1).unwrap();
        assert_eq!(r.upstream.tip, pinned);
        assert_eq!(r.upstream.tracked, None);
        assert_eq!(warnings(&r), [offline]);
        let planned: Vec<_> = r.plan.iter().map(|p| (p.display.as_str(), p.skip)).collect();
        assert_eq!(planned, vec![("mine", None)]);
    }

    /// Spec 011, T008: a diverged own branch is planned at its local copy
    /// with its divergence as data, and one warning line says so.
    #[test]
    fn a_diverged_own_branch_carries_its_divergence_into_the_plan_with_a_one_line_warning() {
        let (_up, repo, ctx, _buf) = world("fetch-diverged", &["mine"]);
        let origin = repo.dir.join("origin.git").display().to_string();
        repo.run(&["init", "-q", "--bare", &origin]);
        repo.run(&["remote", "add", "origin", &origin]);
        repo.run(&["checkout", "-q", "-b", "theirs", "upstream/main"]);
        repo.write("theirs.txt", "theirs\n");
        repo.run(&["add", "theirs.txt"]);
        repo.run(&["commit", "-q", "-m", "theirs"]);
        let theirs = repo.run(&["rev-parse", "HEAD"]);
        repo.run(&["push", "-q", "origin", "theirs:mine"]);
        repo.run(&["checkout", "-q", "mine"]);
        let mine = repo.run(&["rev-parse", "mine"]);
        let tip = repo.run(&["rev-parse", "upstream/main"]);
        let mut events = Vec::new();
        let planned = fetch_patch(&ctx, &branch("mine"), &tip, &mut events).unwrap();
        assert_eq!(planned.commit, Some(mine.clone()));
        let d = planned.divergence.expect("a divergence");
        assert_eq!(d.local_only, [format!("{} mine", &mine[..7])]);
        assert_eq!((d.more, &d.error, &d.origin), (0, &None, &theirs));
        let shown: Vec<(&str, &str)> = events
            .iter()
            .map(|e| (e.kind.as_str(), e.detail.as_deref().unwrap_or("")))
            .collect();
        assert_eq!(
            shown,
            [(
                "warning",
                "diverged from origin/mine; using the local copy (1 local-only commit)"
            )]
        );
        // Pinned: the pin is merged, so neither the warning nor the data.
        let mut pinned = branch("mine");
        pinned.pin = Some(mine.clone());
        let mut events = Vec::new();
        let planned = fetch_patch(&ctx, &pinned, &tip, &mut events).unwrap();
        assert_eq!((planned.commit, planned.divergence), (Some(mine), None));
        assert!(events.is_empty(), "{events:?}");
    }

    #[test]
    fn the_first_failing_patch_ends_the_fetch_and_nothing_after_it_is_fetched() {
        let (_up, _repo, mut ctx, buf) = world("fetch-fails", &["mine", "missing", "old"]);
        let mut r = run();
        let err = fetch_phase(&mut ctx, &mut r, 1).unwrap_err();
        assert_eq!(
            err.lines(),
            ["  nothing was reset; fix the source or remove the patch, then build".to_string()]
        );
        assert_eq!(
            buf.lock().unwrap().stderr_text(),
            "debaser: fetching upstream main\ndebaser: fetching mine\ndebaser: fetching missing\n"
        );
        assert!(r.plan.is_empty());
    }

    #[test]
    fn many_fetches_at_once_plan_and_print_what_one_at_a_time_does() {
        let names = ["mine", "old", "mine-2", "mine-3", "mine-4"];
        let mut runs = Vec::new();
        // Two workers for five patches: the rest wait their turn (spec edge case).
        for jobs in [1, 2, 8] {
            let (_up, repo, mut ctx, buf) = world(&format!("fetch-pool-{jobs}"), &names);
            for extra in ["mine-2", "mine-3", "mine-4"] {
                repo.run(&["branch", extra, "mine"]);
            }
            let mut r = run();
            fetch_phase(&mut ctx, &mut r, jobs).unwrap();
            let planned: Vec<_> = r.plan.iter().map(|p| (p.display.clone(), p.skip)).collect();
            let text = buf.lock().unwrap().stderr_text();
            runs.push((planned, text));
        }
        assert_eq!(runs[0], runs[1]);
        assert_eq!(runs[0], runs[2]);
        assert_eq!(
            runs[2].0.iter().map(|(d, _)| d.as_str()).collect::<Vec<_>>(),
            names.to_vec()
        );
    }

    #[test]
    fn with_many_fetches_at_once_the_first_failure_in_list_order_ends_the_fetch() {
        let (_up, _repo, mut ctx, buf) = world("fetch-pool-fails", &["mine", "missing", "old", "gone"]);
        let mut r = run();
        let err = fetch_phase(&mut ctx, &mut r, 8).unwrap_err();
        assert_eq!(
            err.to_string(),
            "cannot find missing: no such local branch or origin/missing"
        );
        assert_eq!(
            buf.lock().unwrap().stderr_text(),
            "debaser: fetching upstream main\ndebaser: fetching mine\ndebaser: fetching missing\n"
        );
        assert!(r.plan.is_empty() && r.events.is_empty());
    }

    #[test]
    fn patches_from_one_place_share_a_fetch_but_own_branches_never_do() {
        let (_up, _repo, ctx, _) = world("fetch-units", &[]);
        let pr = |n: u64| Patch {
            source: Source::Pr {
                repo: "acme/widget".into(),
                number: n,
            },
            ..branch("x")
        };
        let fork = |repo: &str, b: &str| Patch {
            source: Source::ForkBranch {
                repo: Some(repo.into()),
                url: None,
                branch: b.into(),
            },
            ..branch("x")
        };
        let patches = [
            pr(1),
            fork("other/widget", "a"),
            branch("mine"),
            pr(2),
            fork("third/widget", "b"),
            fork("other/widget", "c"),
            branch("old"),
        ];
        let f = Fetcher::new(&ctx, "tip", None).unwrap();
        let members = |group| {
            units(&f, &patches, group)
                .into_iter()
                .map(|u| u.members)
                .collect::<Vec<_>>()
        };
        assert_eq!(members(true), vec![vec![0, 3], vec![1, 5], vec![2], vec![4], vec![6]]);
        assert_eq!(members(false), (0..7).map(|i| vec![i]).collect::<Vec<_>>());
        let grouped = units(&f, &patches, true);
        let refspecs: Vec<&str> = grouped[0].specs.iter().flatten().map(|s| s.refspec.as_str()).collect();
        assert_eq!(
            refspecs,
            [
                "+refs/pull/1/head:refs/debaser/acme/widget/pull/1",
                "+refs/pull/2/head:refs/debaser/acme/widget/pull/2"
            ]
        );
        assert_eq!(grouped[0].specs[0].as_ref().unwrap().from, "upstream");
    }

    #[test]
    fn patches_writing_the_same_private_ref_share_a_job_but_no_fetch() {
        let (_up, _repo, ctx, _) = world("fetch-same-ref", &[]);
        let url = |u: &str| Patch {
            source: Source::ForkBranch {
                repo: None,
                url: Some(u.into()),
                branch: "topic".into(),
            },
            ..branch("x")
        };
        // Two places whose names make the same private ref.
        let patches = [
            url("https://git.example.org/a-b.git"),
            branch("mine"),
            url("https://git.example.org/a_b.git"),
        ];
        let f = Fetcher::new(&ctx, "tip", None).unwrap();
        let specs: Vec<FetchSpec> = [&patches[0], &patches[2]].iter().map(|p| f.spec(p).unwrap()).collect();
        assert_eq!(destination(&specs[0]), destination(&specs[1]));
        assert_ne!(specs[0].from, specs[1].from);
        let grouped = units(&f, &patches, true);
        let members: Vec<_> = grouped.iter().map(|u| (u.members.clone(), u.shared)).collect();
        assert_eq!(members, [(vec![0, 2], false), (vec![1], true)]);
        // With one job everything is fetched one by one in list order anyway.
        assert!(units(&f, &patches, false).iter().all(|u| u.members.len() == 1));
    }

    #[test]
    fn with_many_fetches_at_once_the_view_gets_an_item_per_patch_in_list_order() {
        use std::sync::{Arc, Mutex};
        let (_up, _repo, mut ctx, _) = world("fetch-items", &["mine", "old", "missing"]);
        let seen: Arc<Mutex<Vec<RunEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let into = seen.clone();
        ctx.sink = Some(Box::new(move |e| into.lock().unwrap().push(e)));
        let mut r = run();
        assert!(fetch_phase(&mut ctx, &mut r, 8).is_err());
        let items: Vec<(String, ItemState, Option<String>)> = seen
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                RunEvent::Item {
                    stage: Stage::Fetch,
                    id,
                    state,
                    outcome,
                    ..
                } => Some((id.clone(), *state, outcome.clone())),
                _ => None,
            })
            .collect();
        let starts: Vec<&str> = items
            .iter()
            .filter(|(_, s, _)| *s == ItemState::Start)
            .map(|(id, _, _)| id.as_str())
            .collect();
        assert_eq!(starts, ["mine", "old", "missing"]);
        for (id, state, outcome) in &items {
            if *state != ItemState::Start {
                let want = if id == "missing" {
                    (ItemState::Failed, "failed")
                } else {
                    (ItemState::Done, "fetched")
                };
                assert_eq!((*state, outcome.as_deref()), (want.0, Some(want.1)), "{id}");
            }
        }
        // Only the failure that ends the fetch shows: `gone` (after it) never ends failed.
        let (_up, _repo, mut ctx, _) = world("fetch-items-two-failures", &["mine", "missing", "old", "gone"]);
        let into = seen.clone();
        seen.lock().unwrap().clear();
        ctx.sink = Some(Box::new(move |e| into.lock().unwrap().push(e)));
        assert!(fetch_phase(&mut ctx, &mut run(), 8).is_err());
        let failed: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                RunEvent::Item {
                    stage: Stage::Fetch,
                    id,
                    state: ItemState::Failed,
                    ..
                } => Some(id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(failed, ["missing"]);
        // With one fetch at a time the view gets what 0.1.2 sent: no fetch items.
        seen.lock().unwrap().clear();
        let mut r = run();
        assert!(fetch_phase(&mut ctx, &mut r, 1).is_err());
        assert!(!seen.lock().unwrap().iter().any(|e| matches!(
            e,
            RunEvent::Item {
                stage: Stage::Fetch,
                ..
            }
        )));
    }

    #[test]
    fn the_pool_size_comes_from_the_test_hook_or_is_eight() {
        let env = |v: &str| Env::from([("DEBASER_TEST_FETCH_JOBS".to_string(), v.to_string())]);
        assert_eq!(jobs(&Env::new()), JOBS);
        assert_eq!(jobs(&env("1")), 1);
        assert_eq!(jobs(&env(" 3 ")), 3);
        assert_eq!(jobs(&env("0")), JOBS);
        assert_eq!(jobs(&env("many")), JOBS);
    }
}
