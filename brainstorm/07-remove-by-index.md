# Brainstorm: Removing a patch by position

**Date:** 2026-11-29
**Status:** approved (2026-11-29)

## Problem Framing

`remove` takes a patch source only. After `list` prints patches as `#1`, `#2`, ..., the quickest way to name one is its number, as `move` and `add --after/--before` already allow. `remove 12` cannot mean position 12 today: the source parser reads a bare number as upstream PR 12 (`src/plugins/sources/pr.ts`), and the ordering spec's `#12` rule keeps that meaning. Making `remove` read bare numbers as positions would change what an existing command does, and a script that retires the wrong patch is hard to undo (there is no unretire command).

Success: `debaser remove --index 3 --reason "..."` retires the third patch in `list`, `remove 12` still means PR 12, and a bare number that was probably meant as a position gets a hint.

Non-goals: removing several patches in one call; unretiring; changing `move` or `add` references.

Anti-goal: a silent reinterpretation of an existing spelling that retires the wrong patch.

## Approaches Considered

### A: An explicit `--index` option (chosen)

- `remove --index <n> --reason <text>` retires the live patch at 1-based position n, the same number `list` shows.
- Reuse `resolveRef`'s position branch; `--index` is strictly numeric (a source spelling is refused).
- The positional source argument keeps its current meaning, so `remove 12` still means PR 12, as does `remove #12`.
- When a bare positional number is not in the list as a PR but is a valid position, the "not in the list" error adds `did you mean --index 12 (<source at 12>)?`.
- Pros: no behavior change; the option names the role; one code path for requests and hints.
- Cons: `remove` takes a flag where `move` takes a bare number.

### B: A bare number is a position in `remove` too

- `remove 3` retires position 3; PRs need `#12`, `owner/repo#12` or a URL.
- Pros: one rule for every patch reference.
- Cons: silently flips `remove 12` from PR 12 to position 12; a stale script can retire the wrong patch, and there is no undo. Rejected.

## Decision

Approach A. `--index` names the role, keeps every existing spelling working, and the hint covers the mistake this feature invites.

## Key Requirements

User decisions:

- `remove --index <n> --reason <text>` retires the nth live patch.
- `remove` still takes a source as before; a bare number there still means a PR.
- A bare number that is not a PR in the list but is a valid position gets a hint naming `--index`.

Calls by Claude:

- The index is 1-based and counts live patches only, exactly like `list`'s `#` column and `move`.
- `--index` and a positional source are mutually exclusive (usage error).
- `--index` refuses anything but digits, including `#12`.
- One patch per call; `--index` is not repeatable.
- The reason prompt and the `retired <shown>: <reason>` line are unchanged.
- Update `src/cli/usage.ts` and `README.md`; tests in `tests/integration/patchlist.test.ts` cover position removal, `--index=`, out of range, a non-numeric value, both forms together, the hint, and that `remove <bare number>` still means a PR.

## Open Questions

None.
