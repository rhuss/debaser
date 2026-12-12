# Implementation Plan: Merged-upstream detection in `move --propose` without `--fetch`

**Branch**: `010-propose-merged-state` | **Date**: 2026-12-12 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/010-propose-merged-state/spec.md`

## Summary

The plain (`--fetch`-less) path of `move --propose` looks up each unpinned upstream PR with `gh` and applies `build`'s merged rule against the last fetched upstream; failed lookups fall back to the newest build report plus containment, and one note line says so. A new classified lookup in `crates/debaser/src/github/gh.rs` tells "this PR cannot be read" apart from "gh cannot be used", with a caller-chosen timeout; `pr_info` keeps its behavior for every other command. Only `run/propose.rs` (plain path) and the proposal's output in `cli/commands/move_cmd.rs` change behavior.

This plan redoes the reviewed spec 004 plan on the Rust codebase (spec 006 ported the tool). The design is the same; module names are Rust names.

## Technical Context

**Language/Version**: Rust 1.93.0 (rust-toolchain.toml), workspace crate `debaser`

**Primary Dependencies**: none at run time beyond `git` and the `gh` CLI debaser already uses; no new dependency

**Storage**: none new; reads `reports/*/result.json` (fallback, `report::last_build_result`) and `refs/remotes/<remote>/<branch>` (last fetch)

**Testing**: `cargo test` (fast tier) with inline `#[cfg(test)]` unit tests and integration tests in `crates/debaser/tests/integration/` driven by `tests/support/world.rs` (`stub_gh`, `no_gh`)

**Target Platform**: macOS and Linux terminals and CI

**Project Type**: CLI

**Performance Goals**: at most 15 s extra when GitHub is unreachable (one timed-out lookup, SC-003); under 15 s of lookups for 15 answering PRs (SC-004)

**Constraints**: `build`, `status`, `move --propose --fetch` and `pr_info` callers unchanged (FR-009); never fail because of `gh` (FR-005)

**Scale/Scope**: patch lists of a few to a few dozen patches

## Global Constraints

Copied from the spec; every task inherits them.

- A lookup inside `move --propose` MUST be limited to 15 seconds (FR-007). Other commands keep their own limit (60 s in `pr_info`).
- Only `move --propose` without `--fetch` changes; `move --propose --fetch`, `build`, `status`, and every other command MUST behave as before (FR-009).
- `gh` is the only tool used for PR states; no new dependency (Assumptions).
- "Upstream repository" is `upstream.repo` in the patch list, compared case-insensitively as `build` does (`eq_ignore_ascii_case`, as `fetch.rs` does; Assumptions).
- The note is one line on stdout, printed once per run, before the proposal, on every outcome (Edge Cases, FR-006).
- `move --propose` MUST NOT fail because of `gh` (FR-005).

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

`.specify/memory/constitution.md` is the unfilled template; no project gates. Codebase conventions followed: no new runtime dependency, pure decision logic unit-tested next to the sources, behavior covered by integration tests against real repositories with the real binary (`World`), user-visible output documented in `contracts/cli.md`. Post-design re-check: no violations.

## Project Structure

### Documentation (this feature)

```text
specs/010-propose-merged-state/
├── plan.md
├── research.md          # phase 0 (/speckit-plan)
├── data-model.md        # phase 1 (/speckit-plan)
├── quickstart.md        # phase 1 (/speckit-plan)
├── contracts/
│   └── cli.md
└── tasks.md             # /speckit-tasks
```

### Source Code (repository root)

```text
crates/debaser/src/
├── github/
│   └── gh.rs                  # + PrLookup, lookup_pr(...); pr_info/pr_info_with stay on it, contract unchanged
├── run/
│   ├── merged_state.rs        # NEW, pure: Lookup, PatchInput, decide_skip, note_for (+ inline unit tests)
│   └── propose.rs             # plain path: lookups, merged rule, fallback, notes; compute_proposal returns notes
└── cli/commands/
    └── move_cmd.rs            # proposed(): notes precede the rendered proposal on stdout, in every outcome
crates/debaser/tests/
├── support/world.rs           # GhMode::Stub: unknown key fails like real gh; + GhMode::NotLoggedIn
├── integration/
│   ├── main.rs                # + mod propose_merged;
│   ├── propose_merged.rs      # NEW: scenarios of stories 1 and 2
│   └── order.rs               # existing no_gh propose tests: the note now prints first (assertions stay green)
│   └── common.rs              # + gh_not_logged_in helper re-export
README.md                      # ordering subsection: plain move --propose asks gh, falls back with a note
```

**Structure Decision**: Single crate. Classification lives with the other `gh` code; the skip and note decisions are a small pure module so the rules are unit-tested without git or `gh`; `propose.rs` only gathers inputs.

## Interfaces

Names and types shared across tasks. A task that uses one of these uses exactly this name and shape.

```rust
// crates/debaser/src/github/gh.rs
pub enum PrLookup {
    Answered(PrInfo),
    Missing,                    // this PR cannot be read; gh stays available
    Unavailable(String),        // gh cannot be used for the rest of the run; reason is the note text
}
pub fn lookup_pr(repo: &str, number: u64, env: &Env,
                 timeout: Duration, cancel: Option<&Canceller>) -> PrLookup;
// pr_info / pr_info_with keep their signatures, the ANSWERS memo cache and the
// Option<PrInfo>/null-on-failure contract, and are reimplemented on lookup_pr
// with a 60 s timeout (today's hardcoded limit).

// crates/debaser/src/run/merged_state.rs
pub enum Lookup {
    Answered,                   // gh answered this PR
    Missing,                    // this PR could not be read
    Unavailable(String),        // gh was (or became) unavailable; reason for the note
    Skipped,                    // not asked: gh was already unavailable
    NotAsked,                   // not looked up by design (not an unpinned upstream PR)
}
pub struct PatchInput {
    pub display: String,            // display(&p.source), e.g. "acme/widget#12"
    pub upstream_pr: bool,          // unpinned Source::Pr on upstream.repo (case-insensitive)
    pub pinned: bool,               // p.pin.is_some()
    pub contained: bool,            // commit (pin for pinned) is an ancestor of the last fetched upstream
    pub report_merged: bool,        // newest build report marked it skipped-merged
    pub lookup: Lookup,
    pub merge_commit_contained: bool, // answered, MERGED, merge commit set and an ancestor of the last fetched upstream
}
pub fn decide_skip(p: &PatchInput) -> bool;
pub fn note_for(inputs: &[PatchInput]) -> Option<String>;

// crates/debaser/src/run/propose.rs
pub fn compute_proposal(ctx: &Context, fetch: bool)
    -> Result<(Proposal, Vec<String>, Vec<String>)>;
// (proposal, participant names, notes) — notes has zero or one entry and is
// always empty on the --fetch path.

// crates/debaser/src/cli/commands/move_cmd.rs
pub fn proposed(ctx: &mut Context, fetch: bool, yes: bool,
    compute: impl Fn(&Context, bool) -> Result<(Proposal, Vec<String>, Vec<String>)>)
    -> Result<Outcome>;
// The injected compute's existing test callers in move_cmd.rs are updated to
// return an empty notes Vec.

// crates/debaser/tests/support/world.rs
// GhMode::Stub: an unknown "<repo>#<n>" key prints
//   "GraphQL: Could not resolve to a PullRequest with the number of <n>."
// on stderr and exits 1 (what real gh prints), so the stub classifies Missing.
// New GhMode::NotLoggedIn: gh exits 1 with "error: ... run: gh auth login" on stderr.
```

## Design Notes

- **Lookup (FR-001, FR-007)**: `lookup_pr` runs the same `gh pr view <n> --repo <repo> --json ...` command as `ask_gh` today (`GH_PROMPT_DISABLED=1`, env-cleared, then the run's `Env`), with `Cmd::timeout(timeout)` whose kill `ProcOutput::timed_out` reports, and classifies:
  - `Answered` for exit 0 with a state of OPEN, CLOSED or MERGED (today's `parse`);
  - `Missing` when the exit is non-zero and stderr matches `Could not resolve to a PullRequest`, `not found`, `HTTP 404`, `HTTP 403` or `Resource not accessible`, unless stderr also mentions `rate limit` (a rate limit names no PR, so it is `Unavailable`); also `Missing` for exit 0 with JSON that does not parse or has another state;
  - `Unavailable` otherwise, with reason: `which_in("gh", PATH)` miss → `gh: not installed`; stderr mentions `gh auth login` or `not logged` → `gh: not logged in`; `ProcOutput::timed_out` → `gh: timed out`; else `gh: <first non-empty stderr line>`, or `gh failed` when stderr is empty. A spawn error counts as `gh failed`.
  - `pr_info`/`pr_info_with` map `lookup_pr(..., 60 s, ...)` to `Some(info)` or `None`, keeping the memo-cache behavior: the cache (keyed `gh path \0 repo#number`, lowercase) is consulted first and successful answers are inserted, so `ask_ahead` warming stays effective for `fetch` and `status`.
- **Where lookups happen**: in `commits()` of `run/propose.rs`, plain path only, after the existing "no fetched commit" check (an unfetched run is refused without calling `gh`, lines 59-65 today). Patches in list order; only `upstream_pr` patches are asked, once per distinct `(repo, number)`; a duplicate PR shares the first answer. Once one lookup returns `Unavailable`, the rest get `Lookup::Skipped` (FR-007); PRs answered earlier keep their answers. The timeout is `const LOOKUP_TIMEOUT: Duration = Duration::from_secs(15)`; unit tests exercise smaller timeouts through `lookup_pr`'s parameter directly (no environment knob).
- **Skip decision (FR-002 to FR-005)**, per live patch, `decide_skip` in `merged_state.rs`:
  - `contained` → skip (FR-003);
  - `Lookup::Answered` → skip iff `merge_commit_contained`; the report mark is ignored (FR-002). `merge_commit_contained` is `pr.merge_commit` is-a-true-ancestor of the last fetched upstream tip via `is_ancestor(repo, merge_commit, upstream)`, which is false when the object is missing locally (`merge-base --is-ancestor` exits non-zero);
  - otherwise → `!pinned && report_merged`, which is exactly today's plain rule (`(p.pin.is_none() && merged.contains(&source_key(&p.source))) || is_ancestor(...)`, propose.rs:68-75). This covers failed lookups (FR-005) and every patch that is not looked up. Build reports mark only PRs `skipped-merged` (`fetch.rs` → `Skip::Merged` → report state), so own and fork branches stay containment-only as the spec's edge cases say, and pinned PRs are decided by containment of the pin (FR-004).
- **Notes (FR-006)**, `note_for`: a PR fell back when `upstream_pr` and its `lookup` is not `Answered`.
  - any `Unavailable` (with at least one fallen-back PR): `note: PR states unavailable (<reason>); a PR squash-merged since the last build may be test-merged`. This wins over the per-PR note when both kinds of failure happened in one run (exactly one note line).
  - otherwise, when some lookups are `Missing`: `note: PR state unavailable for <display>, <display>; using the last build report` (displays in list order).
  - otherwise `None`.
- **Stderr notice (edge case)**: for an answered PR that is MERGED on GitHub, on the upstream repository, unpinned, whose merge commit is not in the last fetch and whose own commit is not contained (the same condition as `Fetcher::one`, fetch.rs:289-297), `commits()` calls `ctx.progress("note: <display>: the PR is merged, but not into the fetched <branch>; merging it")`, printed as `debaser: note: ...` on stderr, the same line `--fetch` prints. Pinned PRs are not looked up (FR-004), so `--fetch`'s pinned variant and its "closed without merging" warning have no plain counterpart; the skip decisions still agree.
- **Printing**: `compute_proposal` returns `notes` (zero or one line from `note_for`; always empty on the `--fetch` path, third tuple element). `proposed()` in `move_cmd.rs` builds the shown lines as `[...notes, ...render(...)]`, so the note leads stdout in every outcome: kept, already best, `run ... --yes` off a terminal, the interactive prompt (printed with the proposal before asking), declined, and applied.
- **`--fetch` path**: untouched (`fetch_patch` already applies the rule; notes flow through its events).
- **Existing tests**: `no_gh` is a `gh` that exits 1 with empty stderr, so plain `move --propose` tests in `order.rs` that use it now print `note: PR states unavailable (gh failed); ...` first. Their assertions are containment-style (contains/match on lines), so they stay green unchanged; the report-mark test there ("propose skips a patch the last build found merged upstream unless it is pinned") becomes the fallback regression test with `no_gh`.
- **SC-004 measurement**: lookups are sequential; fifteen answered PRs at gh's usual well-under-a-second each stay under the 15 s budget. `quickstart.md` step 5 times fifteen real lookups against GitHub; no perf test harness is added.

## Complexity Tracking

No constitution violations.
