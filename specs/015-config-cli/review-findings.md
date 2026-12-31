# Deep Review Findings

**Date:** 2026-12-18
**Branch:** 015-config-cli
**Rounds:** 2 (round 1 full review, round 2 narrowed re-review of the fix diff)
**Gate Outcome:** PASS
**Invocation:** quality-gate (ship pipeline, ask: smart)

## Summary

| Severity | Found (merged) | Fixed | Remaining |
|----------|----------------|-------|-----------|
| Critical | 0 | 0 | 0 |
| Important | 14 | 12 | 0 (2 partly fixed, rest downgraded to Minor/Notable) |
| Minor | 27 | 17 | 10 |
| Notable | 6 | - | 6 |
| **Total** | **47** | **29** | **16** |

**Agents completed:** 5/5 internal (Goal Alignment skipped: no PR) + CodeRabbit + Codex (Copilot disabled in config)
**Agents failed:** none. CodeRabbit's first call used `--files`, which the installed CLI no longer has; it was rerun with `--committed --base main --dir crates`.

Stage 1 fixes (before the deep review, commit 85ae15d): `+5` accepted for timeout and attempts, `config harness.command` without an agent printing nothing, `config unset branch` not warning.

## Findings

Fix commits: 85ae15d and bc8fbc2 (Stage 1), 3ed8f26 (round 1), 251dfa8 and 69a27af (round 2). Each finding names who reported it; duplicates are merged.

### Important

| ID | File | Finding | Source | Resolution |
|----|------|---------|--------|------------|
| F-1 | cli/commands/config.rs | `config set/unset branch` while a build is stopped lets `continue`/`rollback` act on a branch the stopped run never used | Codex (P1) | Fixed (3ed8f26): refused with the existing "a run is stopped or in progress" error; other keys still change |
| F-2 | core/settings.rs | `unset publish.branch` with an explicit `publish.remote` silently drops the remote (FR-024) | Stage 1, Codex | Fixed: refused, "unset publish.remote first" |
| F-3 | core/settings.rs, config.rs | `publish.branch` refused by name alone (upstream or integration branch) whatever the remote, so `downstream/main` could not be configured; conversely `set branch` onto an existing publish branch was accepted and left `build` refusing | Correctness, Codex | Fixed: name checks dropped; after the write, `branch`/`publish.*` changes run the publish preflight's remote-aware `destination_problem`; round 2 adds a placeholder hint for targets on another remote |
| F-4 | views/settings.rs | `config harness.tasks.check.kind` printed the task's command; a profile-provided task command read `set`; a task without an entry printed nothing | Codex, CodeRabbit, Correctness | Fixed: a task leaf renders its own value and marker; an absent task shows `(none)` |
| F-5 | core/shellwords.rs | Inside double quotes a backslash before an ordinary character was dropped (`"\d+"` became `d+`) | Codex, Correctness | Fixed: POSIX rule (escapes only `$`, backtick, `"`, `\`, newline); round-trip tests with `profiles::join` |
| F-6 | core/settings.rs, patchlist.rs | `config set` refused a quoted empty argument the loader accepts; loader accepted `[""]` | Codex, Architecture | Fixed: one rule in both, program non-empty, later arguments may be empty |
| F-7 | core/patchlist.rs | `harness: null`, `[]` or `"claude"` silently became "no agent" | Codex | Fixed: `harness must be an object` |
| F-8 | patchlist.rs, schemas/patches-2.json | Schema lost `minItems: 1` on `command` (moved to item `minLength`); timeout number variant was `double` with no minimum | Architecture, Correctness, Codex | Fixed: `minItems: 1` back; `Timeout::Seconds(u64)` with `minimum: 1`; schema regenerated |
| F-9 | tests/integration/config.rs | FR-020/US3.7 warning and FR-019 availability untested (host PATH decided the outcome) | Test quality | Fixed: test with a PATH holding only git and fixtures (round 2 removed `/usr/bin:/bin` after CodeRabbit) |
| F-10 | views/settings.rs tests | US1.2 "custom command marked set" never set a command; the default check always passed | Test quality | Fixed in unit and integration tests |
| F-11 | tests/integration/config.rs | FR-024 "leave the rest alone" not asserted | Test quality | Fixed: whole-document comparison around a write |
| F-12 | settings.rs, select.rs, views | Defaults for timeout (900, "15m") and attempts (3) written out in several places | Architecture | Partly fixed: `duration::DEFAULT_SECONDS` and `patchlist::DEFAULT_ATTEMPTS` used everywhere; the `origin` default and kind/command resolution still exist twice (downgraded to Minor, M-1) |
| F-13 | core/settings.rs | Module doc claimed a key "cannot exist in one place and not another", but behavior is four string `match`es and `--json` had its own key list | Architecture | Partly fixed: doc reworded to what is guaranteed, `--json` keys derived from `SETTINGS`; enum-keyed refactor left as Notable N-1 |
| F-14 | tests/integration/config.rs | (round 2) PATH test still appended host directories | CodeRabbit | Fixed |

### Minor, fixed

| ID | Finding | Source |
|----|---------|--------|
| m-1 | Compound durations saturated on overflow and huge numbers turned into "no timeout"; now checked arithmetic and a cap of 4294967295 s | Production, Codex |
| m-2 | `harness.attempts 4294967296` saved but ran 0 attempts (u32 cast); now refused above u32::MAX in loader and `config set`, `try_from` in select | Production, Correctness, Codex |
| m-3 | `duration::seconds` fell back to 0 s (instant kill) for unparsable text; now the default | Production |
| m-4 | `config set harness.timeout_seconds` got the generic unknown-key list; now names `harness.timeout` | Production |
| m-5 | `config set <unknown key>` without a value said "needs a value"; key now resolved first | Correctness |
| m-6 | `profiles::join` left `{a,b}`, `x{1..3}`, leading `=`/`~` bare and double-quoted `!`; now quoted safely (single quotes for `!`) | Security |
| m-7 | Patch-list values reached the terminal with control characters; now `term::printable` in the view and change lines, with a test | Security, re-review |
| m-8 | `rebase()` built an error it then discarded | Architecture |
| m-9 | `owner()` duplicated `matches_prefix` | Architecture |
| m-10 | Guide said task entries ignore other keys; the loader refuses them | Architecture |
| m-11 | Dead assertions (`"timeout:"` never matches JSON; `harness.get("attempts")` on a pruned group) | Test quality |
| m-12 | Default `tree` derived from the git dir's parent, unlike `build` (`git worktree list`) | Codex |
| m-13 | Unit test asserting `timeout_seconds` never written serialized no timeout at all | Test quality |
| m-14 | `parse_value` accepted a leading `+` (Stage 1) | Stage 1 |
| m-15 | `config harness.command` without an agent printed nothing (Stage 1) | Stage 1 |
| m-16 | `config unset branch` did not warn (Stage 1) | Stage 1 |
| m-17 | Not-on-PATH warning named the kind even when a custom command replaces its executable | Stage 1 |

### Minor, remaining

| ID | Finding | Source |
|----|---------|--------|
| M-1 | `origin` default and kind/command resolution still written in settings.rs, select.rs and the view | Architecture |
| M-2 | Formatting helpers (`shown`, `expanded_call`, `profile_list`, `warning_line`) live in the command, not the view | Architecture |
| M-3 | The command re-parses key strings (`ends_with(".kind")`, `replace`) instead of asking the registry | Architecture |
| M-4 | `Harness.timeout` (f64 seconds) lost its unit in the name | Architecture |
| M-5 | `config` without a patch list words the refusal differently from `Context::list_of` | Architecture |
| M-6 | `known_prefixes()` is hard-coded; `join` lives in `profiles`, not next to `split` | Architecture |
| M-7 | `--json` on a terminal is checked only after stripping escapes | Test quality |
| M-8 | Only claude's built-in call runs end to end; codex/pi argv after flag insertion not compared in full | Test quality |
| M-9 | Change line `auto → rust-cargo`, `set branch` warning and `unset` under a held lock not asserted | Test quality |
| M-10 | The upstream-branch arm of the publish check is not exercised from `config` | Re-review |

## Notable Observations

- **N-1** (core/settings.rs, architecture): keys as an enum matched exhaustively would make a missing arm a compile error instead of a silent `_ => None`.
- **N-2** (core/settings.rs `check`, architecture): `check()` serializes and revalidates the whole list and trims the loader's `": "` prefix; a typed validator would not depend on message format.
- **N-3** (harness/profiles.rs, security): the built-in calls limit tools by flags only; claude and opencode still read project-level agent configuration (hooks, permissions, MCP) from the build directory, which holds merged third-party branches, and pi is granted bash. FR-014 pins the argv, so this needs a spec decision.
- **N-4** (patchlist.rs, failure.rs, production): the old-key refusal and the timeout stop hint still point at editing the file; they could name `debaser config set harness.timeout`.
- **N-5** (config.rs save, Codex): `config set` saves the typed list, so a custom `$schema` and omitted upstream fields are rewritten; every other command does the same.
- **N-6** (publish target, re-review): a target on another remote whose branch matches the integration or upstream branch needs a placeholder branch first, because a new target starts on `origin`; the refusal now says so.

## Post-Fix Spec Coverage

No requirement code was removed; the fixes replaced checks and added refusals. FR-001 to FR-025 re-checked against the fixed code: all still implemented. FR-007's publish behavior is now stricter in the spec's direction (FR-024, FR-025).

## Test Suite Results

| Round | Command | Result |
|-------|---------|--------|
| Stage 1 | `nice -n 15 cargo test`; `cargo test -p debaser --features slow-tests --test integration config::` | passed |
| 1 | same, plus `harness::` and `stop_layout::`, `cargo xtask lint`, `cargo clippy`, `cargo xtask schema --check` | passed |
| 2 | `nice -n 15 cargo test`; config integration; `cargo xtask lint` | passed |
| Final | `nice -n 15 cargo test-all` (unit, integration with slow tests, parity) | passed, 0 failures |

## Unverified external findings (CodeRabbit), checked and refuted

- Unsetting a task's last leaf leaves an empty task object: `prune_task` removes it (unit-tested).
- `unset branch` when `upstream.branch` is `debaser`: `check()` runs the loader, which refuses equal branches before the save.
- `stub_harness` writing `5.0` as a timeout: accepted as 5 seconds (`duration::from_json` test).
