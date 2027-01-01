//! `debaser status` (port of `src/cli/commands/status.ts`; FR-036, FR-037):
//! read only, no lock, no fetch unless `--fetch`.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::clock::now_ms;
use crate::core::context::Context;
use crate::core::errors::{Exit, Result};
use crate::core::lock::live_holder;
use crate::core::patchlist::{PatchList, PublishTarget, RebaseMode, Source};
use crate::core::paths::{Env, Paths};
use crate::core::runstate::{HeldWhy, RebaseOutcome, RebaseResult, load_run};
use crate::core::tree::config_info;
use crate::git::git::is_ancestor;
use crate::git::git::{GitOpts, fetch, first_line, git, git_with, rev_parse, short_ids};
use crate::git::query::RepoSnapshot;
use crate::git::refs;
use crate::git::remotes::{Direction, push_url, remote_target, without_credentials};
use crate::github::gh::{ask_ahead, pr_info};
use crate::live::term::{Tone, paint};
use crate::publish::observed;
use crate::publish::summary::foreign_count;
use crate::publish::{fetch_head, same_content};
use crate::rebase::fixes;
use crate::rebase::own_block::{Entry, PathStyle, RunKind, commits_of, in_list_order, lines};
use crate::rebase::push::{build_waiting, push_command, waiting};
use crate::rebase::select::{SelectEnv, SelectOpts, select};
use crate::report::report::last_build_result;
use crate::run::base::{fetch_base, known_base};
use crate::run::common::short;
use crate::run::fetch::{JOBS, fetch_original};
use crate::run::known::known_commits;
use crate::run::merged_state::{merged_after_pin, merged_on_upstream};
use crate::run::r#where::{span, where_stopped};
use crate::views::config::config_header;
use crate::views::list::{kind_tone, patch_link};
use crate::views::names::{NameMode, Names};
use crate::views::status::{Own, PinView, Published, Row, RunInfo, Running, SubstituteStatus, View, Wait, render};

/// The commands that can run an in-worktree rebase check.
const REBASING: [&str; 3] = ["build", "rebase", "continue"];

/// `checking`: a command that can run an in-worktree rebase check holds the lock right now.
fn own_state(r: &RebaseResult, snap: &RepoSnapshot, checking: bool) -> Own {
    // An in-worktree rebase still checking the branch: it already moved the branch, which then
    // looks up to date (never pushed), diverged from origin or push pending until the check passes.
    // Without a rebasing command the marker is left over from a killed run, and the state as read is real.
    if checking && snap.ref_sha(&refs::rebase_checking(&r.branch)).is_some() {
        return Own::Checking;
    }
    // An older copy of origin's (spec 008): the next run takes origin's copy,
    // unless a worktree has it checked out (or rebases or bisects it); the row
    // describes origin's commit, the one a build merges either way.
    if r.replaced.is_some() {
        return Own::Stale { held: None };
    }
    if r.stale == Some(true) {
        return Own::Stale { held: r.held.clone() };
    }
    if r.pending == Some(true) {
        let review = r.review.clone().filter(|v| !v.fixes.is_empty());
        return Own::Pending {
            command: push_command(r),
            fixes: review.as_ref().map(|v| v.fixes.clone()),
            fixes_accepted: review.as_ref().map(|v| v.accepted),
            review,
        };
    }
    if r.outcome == RebaseOutcome::Current {
        return Own::Current {
            reason: r.reason.clone().filter(|x| !x.is_empty()),
        };
    }
    if let Some(path) = &r.worktree {
        return Own::Worktree {
            path: path.clone(),
            rebasable_there: r.rebasable_there == Some(true),
        };
    }
    if r.diverged == Some(true) {
        return Own::Diverged {
            divergence: r.divergence.clone(),
        };
    }
    let outcome = serde_json::to_value(r.outcome)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    Own::Other {
        reason: r.reason.clone().unwrap_or(outcome),
    }
}

/// The own-branch block of `status` (spec 011, FR-017): the held older
/// copies and divergences as read now, in patch-list order, with the
/// `--in-worktree` label for an older copy only checked out; a free older
/// copy, which the next build moves, has no entry (FR-016).
fn status_block(
    ctx: &Context,
    list: &PatchList,
    results: &[RebaseResult],
    owns: &BTreeMap<String, Own>,
    names: &Names,
) -> Vec<String> {
    let mut entries: Vec<Entry> = Vec::new();
    for r in results {
        let (branch, patch) = (r.branch.clone(), r.patch.clone());
        match owns.get(&r.patch) {
            Some(Own::Stale { held: Some(held) }) => entries.push(Entry::Held {
                branch,
                patch,
                in_worktree_hint: held.why == HeldWhy::CheckedOut,
                held: held.clone(),
            }),
            Some(Own::Diverged {
                divergence: Some(divergence),
            }) => {
                let mut divergence = divergence.clone();
                if divergence.origin.is_empty() {
                    divergence.origin = r.lease.clone();
                }
                entries.push(Entry::Diverged {
                    branch,
                    patch,
                    divergence,
                });
            }
            _ => {}
        }
    }
    in_list_order(&mut entries, list);
    let commits = commits_of(&entries);
    let short = short_ids(&ctx.repo, &commits.iter().map(String::as_str).collect::<Vec<_>>());
    lines(
        &entries,
        RunKind::Status,
        &PathStyle::Relative(ctx.cwd.clone()),
        &short,
        names,
    )
}

/// A patch's acceptance result from the last build: `none` without a check,
/// `None` for a check with no result yet (added since). A result.json from
/// before `none` says `unverified` for a patch without a check.
fn last_acceptance(last: Option<&str>, has_check: bool) -> Option<String> {
    let result = match last {
        Some("unverified") => Some("none".to_string()),
        other => other.map(String::from),
    };
    if !has_check {
        return Some(result.unwrap_or_else(|| "none".into()));
    }
    result.filter(|r| r != "none")
}

/// `git rev-list --count --no-merges <from>..<to>`, as JavaScript's `Number(…) || 0`.
fn count(ctx: &Context, from: &str, to: &str) -> u64 {
    git(
        &ctx.repo,
        &["rev-list", "--count", "--no-merges", &format!("{from}..{to}")],
    )
    .stdout_text()
    .trim()
    .parse()
    .unwrap_or(0)
}

fn merge_base(ctx: &Context, a: &str, b: &str) -> String {
    git(&ctx.repo, &["merge-base", a, b]).stdout_text().trim().to_string()
}

/// Where the published branch stands as of the last fetch (FR-019), as
/// debaser saw it where the publish remote pushes to ([`observed`]), and its
/// `status --json` key; `fetched`: `--fetch` fetched it just now.
fn published(
    ctx: &Context,
    list: &PatchList,
    target: &PublishTarget,
    built: Option<&str>,
    upstream: Option<&str>,
    fetched: bool,
) -> (Published, Value) {
    let repo = &ctx.repo;
    let seen = observed::read(&ctx.dir, repo, target);
    let head = seen.clone().flatten();
    // A recorded head whose commit is gone from the repository: shown as
    // recorded, without its time, content or history.
    let here = head.as_deref().filter(|h| rev_parse(repo, h).is_some());
    let utc = GitOpts {
        env: vec![("TZ".into(), "UTC".into())],
        ..GitOpts::default()
    };
    let field = |format: &str, head: &str| {
        git_with(
            repo,
            &[
                "log",
                "-1",
                "--no-show-signature",
                "--date=format-local:%Y-%m-%dT%H:%M:%SZ",
                format,
                "--end-of-options",
                head,
            ],
            &utc,
        )
        .stdout_text()
        .trim()
        .to_string()
    };
    let holds = match (here, built) {
        (Some(h), Some(b)) => same_content(repo, h, b),
        _ => false,
    };
    // Without a build or upstream to compare with, only what follows an own publish is counted.
    let foreign = here.map_or(0, |h| foreign_count(repo, h, built.or(upstream).unwrap_or(h), list));
    let (at, age) = match here {
        Some(h) => {
            let seconds: i64 = field("--format=%ct", h).parse().unwrap_or(0);
            let age = format!("{} ago", span(now_ms() as i64 - seconds * 1000));
            (Some(field("--format=%cd", h)), Some(age))
        }
        None => (None, None),
    };
    let json = json!({
        "remote": target.remote(),
        "branch": target.branch,
        "head": head,
        "headAt": at,
        "exists": seen.as_ref().map(Option::is_some),
        "holdsLastBuild": holds,
        "foreignCommits": foreign,
        "fetched": fetched,
    });
    let view = Published {
        target: target.display(),
        head: here.zip(age).map(|(h, age)| (short(Some(h)), age)),
        missing: head.as_deref().filter(|_| here.is_none()).map(|h| short(Some(h))),
        absent: seen == Some(None),
        holds,
        foreign,
    };
    (view, json)
}

/// Asks gh about every PR of the list, as many at once as the fetch pool
/// fetches, so the rows (and the own-branch selection) read the answers in
/// list order from `pr_info`'s cache.
pub(crate) fn ask_gh_ahead(list: &PatchList, env: &Env) {
    let prs: Vec<(&str, u64)> = list
        .patches
        .iter()
        .filter_map(|p| match &p.source {
            Source::Pr { repo, number } => Some((repo.as_str(), *number)),
            _ => None,
        })
        .collect();
    ask_ahead(&prs, env, JOBS, None);
}

pub fn run(ctx: &Context, o: &Options) -> Result<Outcome> {
    let list = ctx.list_of()?;
    let remote = ctx.upstream_remote()?;
    let name = format!("{remote}/{}", list.upstream.branch);
    // `--fetch` fetches the tracked branch; under a pin, `fetch_base` fetches
    // it together with the pinned commit and its tag, as a build does (spec
    // 014, R6), so the plain fetch would only repeat it.
    if o.fetch
        && list.upstream.pin.is_none()
        && let Some(failed) = fetch(
            &ctx.repo,
            &remote,
            &format!("+refs/heads/{}:refs/remotes/{name}", list.upstream.branch),
        )
    {
        ctx.progress(&format!("warning: cannot fetch {name}: {failed}"));
    }
    // Under a pin, `--fetch` fetches the pinned commit too, and warns about
    // the base as a build does (spec 014, R6).
    if o.fetch && list.upstream.pin.is_some() {
        match fetch_base(ctx, list, "status") {
            Ok(base) => base.warn(ctx),
            Err(e) => ctx.progress(&format!("warning: {e}")),
        }
    }
    // The published branch too, with a publish target (FR-019); a failure is a warning likewise.
    let mut publish_fetched = false;
    if o.fetch
        && let Some(target) = &list.publish
    {
        match fetch_head(ctx, target) {
            Ok(_) => publish_fetched = true,
            Err(failed) => ctx.progress(&format!(
                "warning: cannot fetch {}: {}",
                target.display(),
                first_line(&failed)
            )),
        }
    }
    let observed: BTreeMap<String, Option<String>> = if o.fetch {
        list.patches
            .iter()
            .filter(|p| p.substitution.is_some())
            .map(|patch| {
                let shown = crate::plugins::sources::parse::display(&patch.source);
                let fresh = fetch_original(ctx, patch)
                    .map(|p| p.commit)
                    .map_err(|error| {
                        ctx.progress(&format!("warning: {error}"));
                    })
                    .ok();
                (shown, fresh)
            })
            .collect()
    } else {
        BTreeMap::new()
    };
    // Read only: the command's snapshot answers every question (R16), read
    // afresh after a `--fetch`.
    let fetched;
    let snap = if o.fetch {
        fetched = ctx.snapshot()?.fresh();
        &fetched
    } else {
        ctx.snapshot()?
    };
    let run = load_run(&ctx.dir)?;
    let tracked = snap.commit(&format!("refs/remotes/{name}"));
    // What the patches are checked against: the pin when pinned (spec 014,
    // FR-007, FR-008), not known while the pinned commit is not local.
    let known = known_base(ctx, list)?;
    let upstream = match &known.pin {
        Some(_) => known.tip.clone(),
        None => tracked.clone(),
    };
    let pin_view = known.pin.as_ref().map(|pin| {
        let both = upstream.as_deref().zip(tracked.as_deref());
        PinView {
            named: pin.named(),
            missing: upstream.is_none(),
            newer: both.map(|(p, t)| crate::git::git::count(&ctx.repo, &format!("{p}..{t}")) as u64),
            on_branch: both.map(|(p, t)| is_ancestor(&ctx.repo, p, t)),
        }
    });
    let built = snap.commit(&format!("refs/heads/{}", list.branch));
    // Links and kind colors on a terminal (spec 013, FR-018 to FR-020).
    let names = Names::new(if ctx.color { NameMode::Terminal } else { NameMode::Plain }, list, snap);
    // The newest build's result.json, if any: a `rebase` run since then moves
    // `latest` but has no check or acceptance results to show.
    let last = last_build_result(&Paths::new(&ctx.dir).reports());
    let unpushed = build_waiting(|name| snap.commit(name), &list.branch).map(|tip| (list.branch.clone(), tip));
    let mut v = View {
        // Short hints on a terminal; every command with --verbose (FR-021).
        short: ctx.color && !o.verbose,
        unpushed_build: unpushed.clone(),
        names: names.clone(),
        style: Some(PathStyle::Relative(ctx.cwd.clone())),
        run: run.as_ref().map(|run| {
            let (place, next) = where_stopped(run);
            RunInfo {
                place,
                next,
                started_at: run.started_at.clone(),
                report: run.report_dir.clone(),
            }
        }),
        running: live_holder(&ctx.dir).map(|h| Running {
            command: h.command,
            pid: h.pid,
            started_at: h.started_at,
        }),
        upstream_name: name.clone(),
        upstream_tip: upstream.clone(),
        pin: pin_view.clone(),
        home: ctx.env.get("HOME").cloned().unwrap_or_default(),
        ..View::default()
    };
    let publish = list
        .publish
        .as_ref()
        .map(|t| published(ctx, list, t, built.as_deref(), upstream.as_deref(), publish_fetched));
    v.publish = publish.as_ref().map(|(view, _)| view.clone());
    if let Some(upstream) = &upstream {
        ask_gh_ahead(list, &ctx.env);
        // Own branches: read the remote state git records (FR-037), never fetching.
        let env = SelectEnv {
            repo: &ctx.repo,
            snap,
            config: list,
            env: &ctx.env,
            upstream,
            // The snapshot's tracked tip, only under a pin (spec 014).
            tracked: known.pin.as_ref().and(tracked.as_deref()),
            upstream_remote: &remote,
        };
        let mode = list.rebase.unwrap_or(RebaseMode::All);
        let mut own = select(&env, mode, &SelectOpts::default())?;
        // What waits does not depend on the list's rebase mode: `debaser
        // push` reads every own branch (FR-021a).
        let every = if mode == RebaseMode::Off {
            Some(select(&env, RebaseMode::All, &SelectOpts::default())?)
        } else {
            None
        };
        // What waits for a push, with its agent fixes, as `debaser push`
        // sees it (spec 013); the record is read without the lock, and one
        // that cannot be read is a warning: no fixes are shown.
        let record = fixes::load(&ctx.dir).unwrap_or_else(|e| {
            ctx.progress(&format!("warning: {}", fixes::unreadable(&ctx.dir, &e)));
            fixes::Record::default()
        });
        fixes::attach(&ctx.repo, &record, snap, &mut own.results);
        let mut waits = waiting(every.as_ref().unwrap_or(&own), list);
        fixes::attach(&ctx.repo, &record, snap, &mut waits);
        v.waits = waits
            .iter()
            .map(|r| Wait {
                patch: r.patch.clone(),
                branch: r.branch.clone(),
                review: r.review.clone().filter(|v| !v.fixes.is_empty()),
            })
            .collect();
        let fix_commits: Vec<&str> = v
            .waits
            .iter()
            .flat_map(|w| w.review.iter().flat_map(|r| r.fixes.iter().chain([&r.base])))
            .map(String::as_str)
            .collect();
        v.short_ids = short_ids(&ctx.repo, &fix_commits);
        let checking = v
            .running
            .as_ref()
            .is_some_and(|r| REBASING.contains(&r.command.as_str()));
        let mut owns: BTreeMap<String, Own> = BTreeMap::new();
        let mut tips: BTreeMap<String, String> = BTreeMap::new();
        for t in &own.targets {
            // A pending push behind upstream again with fixes to review is
            // named as such, in the table and in `--json` (FR-021a).
            let held = waits
                .iter()
                .find(|w| t.pending == Some(true) && w.branch == t.branch && w.fixes_to_review());
            let state = if let Some(w) = held {
                own_state(w, snap, checking)
            } else if t.replaced.is_some() {
                Own::Stale { held: None }
            } else {
                Own::Behind { conflicts: t.conflicts }
            };
            owns.insert(t.patch.clone(), state);
            // Where the rebase starts: origin's commit for an older copy.
            tips.insert(t.patch.clone(), t.from.clone());
        }
        for r in &own.results {
            owns.insert(r.patch.clone(), own_state(r, snap, checking));
            let at =
                r.to.clone()
                    .filter(|t| !t.is_empty())
                    .or(Some(r.from.clone()).filter(|f| !f.is_empty()));
            if let Some(at) = at {
                tips.insert(r.patch.clone(), at);
            }
        }
        // With the list's rebasing off the selection above is empty: a branch
        // that waits for a push is named in the table and `--json` all the
        // same, with its fixes (FR-021a).
        if every.is_some() {
            for w in &waits {
                owns.entry(w.patch.clone())
                    .or_insert_with(|| own_state(w, snap, checking));
            }
        }
        let fork = (ctx.color && snap.has_remote("origin")).then(|| remote_target(snap, "origin", Direction::Push));
        // Upstream commits since the last build: from where the integration branch meets upstream.
        let since = built.as_ref().map(|b| merge_base(ctx, b, upstream)).unwrap_or_default();
        v.since_build = Some((!since.is_empty()).then(|| count(ctx, &since, upstream)));
        let patches = last.as_ref().and_then(|l| l.get("patches")).and_then(Value::as_array);
        let known_rows = known_commits(ctx, snap)?;
        let shas: Vec<Option<String>> = known_rows
            .iter()
            .map(|k| {
                let r#ref = tips.get(&k.display).cloned().or(k.r#ref.clone());
                r#ref.as_deref().and_then(|r| snap.commit(r))
            })
            .collect();
        // The own branches' checks ran while selecting; the others in one batch (git 2.40+).
        snap.merge_checks(upstream, &shas.iter().flatten().map(String::as_str).collect::<Vec<_>>());
        for ((k, p), sha) in known_rows.iter().zip(&list.patches).zip(shas) {
            let check = match &sha {
                Some(sha) => Some(snap.merge_check(upstream, sha)?),
                None => None,
            };
            let pr = match &p.source {
                Source::Pr { repo, number } => Some(
                    pr_info(repo, *number, &ctx.env).map_or("UNKNOWN".to_string(), |i| i.state.as_str().to_string()),
                ),
                _ => None,
            };
            let known = patches.and_then(|ps| {
                ps.iter()
                    .find(|x| x.get("display").and_then(Value::as_str) == Some(k.display.as_str()))
            });
            let field = |name: &str| known.and_then(|x| x.get(name)).and_then(Value::as_str);
            // Under a pin: merged into the tracked branch, but not into the
            // pin (FR-008). The patch's selected commit decides first: a
            // patch pinned to a commit the pin already contains is skipped
            // as merged, so the PR's newer merge commit never marks it
            // after-pin; the badge stays for a patch whose selected commit
            // and merge commit are both outside the pin.
            let merged_after_pin = pin_view.is_some()
                && tracked.as_deref().is_some_and(|tracked| {
                    let pr_merged = match &p.source {
                        Source::Pr { repo, number } => pr_info(repo, *number, &ctx.env).is_some_and(|i| {
                            merged_on_upstream(i.state, repo, &list.upstream.repo)
                                && p.pin.as_deref().is_none_or(|c| !is_ancestor(&ctx.repo, c, upstream))
                                && merged_after_pin(&ctx.repo, i.merge_commit.as_deref(), upstream, tracked)
                        }),
                        _ => false,
                    };
                    pr_merged
                        || sha
                            .as_deref()
                            .is_some_and(|s| merged_after_pin(&ctx.repo, Some(s), upstream, tracked))
                });
            v.rows.push(Row {
                patch: k.display.clone(),
                url: patch_link(&p.source, fork.as_deref()),
                tone: Some(kind_tone(&p.source)),
                clean: check.as_ref().map(|c| c.clean),
                files: check.map(|c| c.files).unwrap_or_default(),
                own: owns.get(&k.display).cloned(),
                pr,
                pinned: p.pin.clone(),
                substitution: p.substitution.as_ref().map(|copy| {
                    let observed_head = match observed.get(&k.display) {
                        Some(value) => value.clone(),
                        None => crate::plugins::sources::parse::private_ref(&p.source)
                            .and_then(|reference| snap.commit(&reference)),
                    };
                    let freshness = match observed_head.as_deref() {
                        Some(sha) if sha == copy.original_head => "current",
                        Some(_) => "stale",
                        None => "unknown",
                    };
                    SubstituteStatus {
                        branch: copy.branch.clone(),
                        original_head: copy.original_head.clone(),
                        observed_head,
                        freshness,
                        action: (freshness == "stale").then(|| {
                            format!(
                                "debaser substitute {} <new-branch> or debaser substitute {} --clear",
                                k.display, k.display
                            )
                        }),
                        fetched: observed.get(&k.display).is_some_and(Option::is_some),
                        fork_matches: push_url(snap, "origin")
                            .is_some_and(|url| without_credentials(&url) == copy.fork),
                    }
                }),
                checks: field("checks").map(String::from),
                acceptance: last_acceptance(field("acceptance"), p.acceptance.is_some()),
                // Upstream commits the patch lacks: with one merge base the
                // same count as from the merge base, without asking for it.
                behind: sha.as_ref().map(|s| count(ctx, s, upstream)),
                merged_after_pin,
            });
        }
        v.note = own.note;
        v.own_block = status_block(ctx, list, &own.results, &owns, &names);
    }
    // Read only: the build directory is described, never checked or created (FR-022).
    let config = config_info(ctx, snap)?;
    let dim = |text: &str| paint(text, Some(Tone::Dim), ctx.color);
    let mut lines = config_header(&config, ctx.color, &list.branch, built.is_some());
    let modified = &config.tree.modified;
    lines.extend(modified.iter().take(10).map(|f| format!("  {} {f}", dim("modified:"))));
    if modified.len() > 10 {
        lines.push(format!("  {}", dim(&format!("and {} more", modified.len() - 10))));
    }
    lines.push(String::new());
    lines.extend(render(&v, ctx.color));
    let rows: Vec<Value> = v
        .rows
        .iter()
        .map(|r| {
            let mut row = json!({
                "display": r.patch,
                "pr": r.pr,
                "pinned": r.pinned,
                "merges": r.clean,
                "conflicts": r.files,
                "rebase": r.own.as_ref().map(Own::kind),
                "rebaseDetail": r.own,
                "behind": r.behind,
                "checks": r.checks,
                "acceptance": r.acceptance,
            });
            // Only for a patch merged upstream after the pin, so other rows keep their shape.
            if r.merged_after_pin
                && let Value::Object(fields) = &mut row
            {
                fields.insert("mergedAfterPin".into(), json!(true));
            }
            if let Some(copy) = &r.substitution {
                row["substitution"] = json!(copy);
            }
            row
        })
        .collect();
    let mut json = json!({
        "config": config,
        "run": v.run,
        "running": v.running,
        "upstream": {
            "name": name,
            "tip": tracked,
            "newCommitsSinceBuild": v.since_build.flatten(),
        },
        "patches": rows,
        "note": v.note,
    });
    // Only when pinned, under `upstream` (spec 014, FR-007); `upstream.tip` stays the branch tip.
    if let (Some(pin), Some(view)) = (&known.pin, &pin_view)
        && let Some(Value::Object(up)) = json.get_mut("upstream")
    {
        up.insert(
            "pin".into(),
            json!({ "commit": pin.commit, "tag": pin.tag, "newerCommits": view.newer, "onBranch": view.on_branch }),
        );
    }
    // Last, only when the build branch waits for a push (contracts/json.md).
    if let (Some((branch, commit)), Value::Object(doc)) = (&unpushed, &mut json) {
        doc.insert("unpushedBuild".into(), json!({ "branch": branch, "commit": commit }));
    }
    // Only with a publish target, right after `upstream` (contracts/json.md).
    if let (Some((_, published)), Value::Object(doc)) = (publish, &mut json) {
        let mut ordered = serde_json::Map::new();
        for (key, value) in std::mem::take(doc) {
            let after = key == "upstream";
            ordered.insert(key, value);
            if after {
                ordered.insert("publish".into(), published.clone());
            }
        }
        *doc = ordered;
    }
    Ok(Outcome {
        json: Some(json),
        ..Outcome::new(Exit::Ok, lines)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_without_a_check_reads_none_and_one_with_a_check_waits_for_its_result() {
        assert_eq!(last_acceptance(None, false).as_deref(), Some("none"));
        assert_eq!(last_acceptance(Some("unverified"), false).as_deref(), Some("none"));
        assert_eq!(last_acceptance(Some("pass"), false).as_deref(), Some("pass"));
        assert_eq!(last_acceptance(None, true), None);
        assert_eq!(last_acceptance(Some("none"), true), None);
        assert_eq!(last_acceptance(Some("fail"), true).as_deref(), Some("fail"));
    }
}
