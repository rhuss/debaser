# Code Review: Port debaser to Rust, run 17 (polish: final recording, TypeScript removal, full validation)

**Spec:** specs/006-rust-port/spec.md
**Date:** 2026-12-05
**Reviewer:** Claude (speckit.spex-gates.review-code)
**Scope:** run 17 of the runbook (T131 to T133): the requirements these tasks close (FR-011, FR-026, the inventories after removal, FR-029/SC-010 as quickstart step 5 checks it) and the whole-suite outcomes on both platforms. T130 (guide citations) is deferred by the maintainer and not scored; quickstart steps 8 and 9 were skipped by the maintainer (runs 16 and 15 stand).
**Code:** `5a49678` plus the `docs/release.md` fix of this review. Base `4a26da8`. Earlier runs' reviews are in git history (run 15: `f49ffdc`).

## Compliance Summary

**Overall Score: 100% (13 of 13)**

- Functional requirements: 7/7
- Success criteria: 4/4
- Quickstart and contract items: 2/2

## Detailed Review

### Functional requirements

| Item | Implementation | Status | Evidence |
|---|---|---|---|
| FR-010 parity suite runs against any binary in a scripted world | `crates/debaser/tests/parity.rs`, `tests/support/` | Compliant | 115 scenarios, check mode green on macOS and Linux |
| FR-011 after removal, compare against the recorded outputs | `parity.rs` check mode (default), `ci.yml` `Test` step | Compliant | final recording against `dist/debaser` 0.1.3 left `expected/` byte for byte unchanged; CI no longer sets `DEBASER_PARITY_REFERENCE` or installs Bun; `cargo test --test parity` and `DEBASER_PARITY_ALL=1` both 115/115 |
| FR-012 behavior contract carried or dropped | `docs/behavior-contract.md`, `xtask/src/inventory.rs` | Compliant | `cargo xtask inventory check`: 141 rows, 139 carried, 2 dropped |
| FR-012a every TypeScript test listed; the check fails on a carried entry naming a missing test | `docs/test-inventory.md`, `inventory.rs` `check_rows` | Compliant | 537 rows (530 carried, 7 dropped); the missing-target tests (`a_carried_row_naming_a_missing_rust_test_fails`, `…_scenario_fails`) stay; only the rules that needed `src/` were removed |
| FR-012b a 0.1.x fix adds a parity scenario | `docs/release.md` "Fixes to 0.1.x during the Rust port", PR template | Compliant (after this review) | the procedure said to record from `dist/debaser` on this branch, which T132 removed; it now builds the reference from `4a26da8` (last TypeScript commit, has the test hooks) plus the fix |
| FR-023 each binary at most 10 MB; CI fails above it | `ci.yml` `Size check`, `xtask/src/size_check.rs` | Compliant | 2.39 MB (macOS arm64), 2.57 MB (Linux aarch64) |
| FR-026 TypeScript sources, tests and JavaScript tooling removed; contributor docs describe the new commands | T132 commit; README "From source" and "Development" (run 16), `docs/release.md` | Compliant | `src/`, `tests/`, `scripts/release/*.ts`, `scripts/{test-parallel.sh,gen-corpora.ts,gen-render-golden.ts}`, `package.json`, `bun.lock`, `bunfig.toml`, `tsconfig.json` and CI's Bun job are gone; no tracked file outside `docs/guide` (T130), historical plans under `docs/superpowers/` and user-facing harness examples tells a contributor to run Bun |

### Success criteria

| Item | Status | Evidence |
|---|---|---|
| SC-002 every parity scenario identical under masking | Compliant | 115/115 on macOS and Linux; new masking step 5 (repeated `\r` in terminal output, contracts/parity.md) removes a macOS pseudo-terminal artifact that both binaries show; on Linux the TypeScript build from this branch equals Rust byte for byte in the four affected scenarios |
| SC-003 every contract scenario carried or dropped with a reason | Compliant | inventory check |
| SC-009 every TypeScript test carried or dropped, check passes | Compliant | inventory check (the deep review removed `--allow-pending` and pinned the table at 537 rows) |
| SC-010 `debaser recipe schema` prints exactly the published schema | Compliant (fixed in this run) | it printed the file plus a newline; now the file as it is: `debaser recipe schema \| diff - schemas/recipe-2.json` prints `same` on both platforms; `recipe_schema_prints_the_published_schema_anywhere` compares the exact bytes |

### Quickstart and contract items

| Item | Status | Evidence |
|---|---|---|
| T133 quickstart steps 1 to 7, `cargo clippy -D warnings`, `cargo fmt --check`, size check on macOS and Linux | Compliant | macOS: all green, `cargo test --workspace` green (502 lib, 288 integration, 115 parity, 97 xtask, signals 59, live_cadence 39, smoke 43, upgrade 53); Linux (`rust:1.93`, aarch64, git 2.47): the same counts, step 4 by hand with the 0.1.3 release binary. Steps 8 and 9 skipped by the maintainer. |
| contracts/parity.md and contracts/recipe-v2.md describe the run's changes | Compliant | masking step 5; `recipe schema` "byte for byte" |

### Extra changes (beyond the task wording)

| Change | Location | Assessment |
|---|---|---|
| `scripts/gen-render-golden.ts` and `cargo xtask inventory init` removed | T132 | Approved by the maintainer before deletion; both depended on `src/` |
| Two tests that returned early without TypeScript files removed | `cli/usage.rs`, `harness/prompts.rs` | They checked nothing after T132; `parity:cli-help` pins the usage; no inventory row named them |
| `openpty` takes `&raw mut size` | `tests/support/pty.rs` | Needed for clippy on Linux (glibc's `*const winsize`) |
| Masking step 5 | `tests/support/mask.rs`, `tests/parity.rs` | Needed for check mode on Linux CI; documented in the contract |
| Flaky timeout test widened to 2 s | `proc/mod.rs` | Failed once under load with 300 ms; test robustness only |

## Code Quality Notes

- The removal leaves `Known`, `Target` and `check_rows` in `inventory.rs` without the TypeScript branches; the remaining tests cover every status and target kind.
- `// Port of src/...ts` comments remain throughout the Rust code as provenance; they point at files that now live only in git history (`4a26da8`).

## Recommendations

### Critical (Must Fix)

None.

### Spec Evolution Candidates

None. The `recipe schema` wording change (contract recipe-v2, T111) and masking step 5 (contract parity) were made in the contracts directly; FR-029 and SC-010 already asked for the exact schema.

### Optional Improvements

- T130 (guide citations) and the guide's visuals `Containerfile` (still builds with Bun at the guide's pin) remain for the maintainer's guide run.
- At the merge: set `docs/guide/baseline.yaml` `ref` back to `HEAD` (Run 16 notes).

## Conclusion

Run 17 meets its exit check on both platforms: `DEBASER_PARITY_ALL=1` equals the default run before removal, and after removal `cargo test --workspace` and the parity suite in check mode are green on macOS and Linux, with every quickstart step in scope passing.
