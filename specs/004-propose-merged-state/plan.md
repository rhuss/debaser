# Implementation Plan: Merged-upstream detection in `move --propose` without `--fetch`

**Branch**: `004-propose-merged-state` | **Date**: 2026-11-26 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/004-propose-merged-state/spec.md`

## Summary

The plain (`--fetch`-less) path of `move --propose` looks up each unpinned upstream PR with `gh` and applies `build`'s merged rule against the last fetched upstream; failed lookups fall back to the newest build report plus containment, and one note line says so. A new classified lookup in `src/github/gh.ts` tells "this PR cannot be read" apart from "gh cannot be used", with a caller-chosen timeout; `prInfo` keeps its behavior for every other command. Only `src/run/propose.ts` (plain path) and the proposal's output in `src/cli/commands/move.ts` change behavior.

## Technical Context

**Language/Version**: TypeScript 5.9 on Bun 1.4 (single compiled binary)

**Primary Dependencies**: none at run time beyond `git` and the `gh` CLI debaser already uses; no new dependency

**Storage**: none new; reads `reports/*/result.json` (fallback) and `refs/remotes/<remote>/<branch>` (last fetch)

**Testing**: `bun test`; unit tests next to sources, integration tests in `tests/integration/` with `tests/support/world.ts` (`stubGh`, `noGh`)

**Target Platform**: macOS and Linux terminals and CI

**Project Type**: CLI

**Performance Goals**: at most 15 s extra when GitHub is unreachable (one timed-out lookup); under 15 s of lookups for 15 answering PRs (SC-004)

**Constraints**: `build`, `status`, `move --propose --fetch` and `prInfo` callers unchanged (FR-009); never fail because of `gh` (FR-005)

**Scale/Scope**: patch lists of a few to a few dozen patches

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

`.specify/memory/constitution.md` is the unfilled template; no project gates. Codebase conventions followed: no new runtime dependency, pure decision logic unit-tested, behavior covered by integration tests on real repositories, user-visible output documented in `contracts/cli.md`. Post-design re-check: no violations.

## Project Structure

### Documentation (this feature)

```text
specs/004-propose-merged-state/
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   └── cli.md
└── tasks.md             # /speckit-tasks
```

### Source Code (repository root)

```text
src/
├── github/
│   ├── gh.ts                # + lookupPr(repo, n, env, { timeoutMs }) → PrLookup; askGh shared; prInfo unchanged
│   └── gh.test.ts           # NEW or extended: classification of gh failures
├── run/
│   ├── propose.ts           # plain path: lookups, merged rule, fallback, notes; computeProposal returns notes
│   └── merged-state.ts      # NEW, pure: decideSkip(...) per patch and noteFor(...) from lookup results
├── run/merged-state.test.ts # NEW unit tests
└── cli/commands/move.ts     # print notes on stdout before the proposal
tests/
├── support/world.ts         # stubGh: unknown PR answers like gh ("Could not resolve to a PullRequest"); stubs for not-logged-in and stalling gh
└── integration/propose-merged.test.ts   # NEW: scenarios of stories 1 and 2
```

**Structure Decision**: Single project. Classification lives with the other `gh` code; the skip and note decisions are a small pure module so the rules are unit-tested without git or `gh`; `propose.ts` only gathers inputs.

## Design Notes

- **Lookup (FR-001, FR-007)**: `lookupPr` runs the same `gh pr view` command as `askGh` with `timeout: timeoutMs` (15 000 in propose) and returns `{ kind: "answered", info }`, `{ kind: "missing" }` (exit non-zero and stderr matches `Could not resolve to a PullRequest`, `not found`, `HTTP 404`, or `HTTP 403`/`Resource not accessible`), or `{ kind: "unavailable", reason }` (no `gh` on PATH → "gh not installed"; stderr mentions `gh auth login` or `not logged` → "gh not logged in"; timeout → "gh timed out"; anything else → first stderr line, or "gh failed"). An answer whose JSON state is not OPEN/CLOSED/MERGED counts as `missing`. `prInfo` maps through `lookupPr` with its existing 60 s timeout and keeps its cache and null-on-failure contract.
- **Order of lookups**: live patches in list order; once one returns `unavailable`, the rest are not asked (FR-007). PRs answered earlier keep their answers (edge case).
- **Skip decision (FR-002 to FR-005)**, per live patch, in `merged-state.ts`:
  - containment of the patch's commit (pin for pinned) in upstream → skip;
  - unpinned upstream PR answered → skip iff `state === MERGED`, `mergeCommit` set, and `isAncestor(mergeCommit, upstream)` (false when the object is missing locally); the report mark is ignored;
  - unpinned upstream PR not answered (missing or unavailable) → today's rule: report mark or containment;
  - anything else (own branches, fork branches, PRs on other repositories, pinned PRs) → containment only.
- **Notes (FR-006)**: computed by `noteFor`:
  - gh unavailable and at least one PR fell back: `note: PR states unavailable (<reason>); a PR squash-merged since the last build may be test-merged`;
  - only `missing` lookups: `note: PR state unavailable for <#a, #b>; using the last build's report for them`;
  - plus, per answered PR merged on GitHub whose merge commit is not in the last fetch: the same note `fetchPatch` gives (`the PR is merged, but not into the fetched <branch>; merging it`), on stderr as a progress line, matching `--fetch`.
  - Printed once, on stdout before the proposal, in every outcome (shown, kept, already best, applied with `--yes`).
- **`--fetch` path**: untouched (`fetchPatch` already applies the rule).

## Complexity Tracking

No constitution violations.
