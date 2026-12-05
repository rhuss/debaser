# Deep Review Findings

**Date:** 2026-12-05
**Branch:** 006-rust-port
**Scope:** run 17 of `implementation-runbook.md` (T131 to T133: final recording, TypeScript removal, validation on macOS and Linux), `git diff 4a26da8..92b5adf` without the deleted TypeScript files and spec documents
**Rounds:** 1 (plus a re-review of the fixes)
**Gate Outcome:** PASS
**Invocation:** quality-gate (after review-code of run 17, 100% spec compliance)

## Summary

| Severity | Found | Fixed | Remaining |
|----------|-------|-------|-----------|
| Critical | 0 | 0 | 0 |
| Important | 4 | 4 | 0 |
| Minor | 10 | 10 | 0 |
| Notable | 3 | 1 | 2 |
| **Total** | **17** | **15** | **2** |

Counts are after deduplication (the CI comment about `expected-v2/` came from two agents; Codex's finding on the 0.1.x fix procedure was already fixed in `92b5adf` and is not counted). Two Minor findings came from the re-review of the fix round.

**Agents completed:** 5/5 (Goal Alignment skipped: no pull request for the branch) + 2 external tools (CodeRabbit: 0 findings; Codex: 3 findings, P2/P2/P3). Copilot is disabled in the config.

## Findings

### FINDING-1
- **Severity:** Important
- **Confidence:** 88
- **File:** xtask/src/inventory.rs, xtask/src/main.rs, docs/test-inventory.md
- **Category:** architecture
- **Source:** architecture-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** `cargo xtask inventory init` was removed, and it was the only writer of `pending` rows, but `--allow-pending`, `Known::allow_pending`, the pending branch of the summary and the doc text about pending rows stayed.

**Why this matters:** the flag could only hide a bad hand edit, and the text described a porting phase that is over.

**How it was resolved:** `inventory check` takes no options (`parse`, tested); a `pending` row always fails (`a_pending_row_fails`, which replaces `pending_rows_pass_only_when_allowed` in the inventory row that names it); the summary and the inventory's intro no longer mention pending rows.

### FINDING-2
- **Severity:** Important
- **Confidence:** 85
- **File:** crates/debaser/src/cli/usage.rs
- **Category:** test-quality
- **Source:** test-quality-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** the deleted `the_usage_is_0_1_2_s_plus_the_recipe_schema_line` was the only check of the `recipe schema` usage line; the parity runner drops that line from the Rust output before comparing (allowed difference `usage`), so `cli-help` passes with the line missing, misplaced or doubled.

**Why this matters:** FR-002a (c) allows exactly this one line, after the `recipe [--json]` entry (contracts/recipe-v2.md); the one difference from 0.1.2 was the one part nothing checked.

**How it was resolved:** `the_recipe_schema_line_follows_the_recipe_entry_once` checks the two lines together and that `recipe schema` appears once.

### FINDING-3
- **Severity:** Important
- **Confidence:** 75
- **File:** crates/debaser/src/harness/prompts.rs
- **Category:** test-quality
- **Source:** test-quality-agent (also reported by: codex)
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** the deleted `the_shipped_templates_are_0_1_2s` compared the six templates with the TypeScript files; without it, `acceptance.md`, `rebase-conflict.md` and `rebase-check.md` were pinned by nothing (no parity recording contains them).

**Why this matters:** FR-010 and SC-002 cover the harness prompt files; an edit to these three would pass unnoticed.

**How it was resolved:** the test is back under the same name and pins each template by the SHA-256 of 0.1.2's file (`git show 4a26da8:src/prompts/<name>.md`), the golden-hash approach of `live::render` and `live::screen`.

**External tool analysis (Codex):**
> Deleting `the_shipped_templates_are_0_1_2s` removes the byte-for-byte checks for the shipped acceptance, rebase-conflict, and rebase-check templates. The recorded parity fixtures don't exercise those prompts, and the remaining integration assertions check only selected fragments, so changes to the instructions sent to the harness can pass unnoticed.

### FINDING-4
- **Severity:** Important
- **Confidence:** 75
- **File:** .github/workflows/ci.yml
- **Category:** production-readiness
- **Source:** production-readiness-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** CI ran clippy, tests and the release build without `--locked`, while the release workflow builds with `--locked`. With `package.json` gone, `Cargo.toml` is the only version source and `Cargo.lock` changes with every version bump.

**Why this matters:** a release commit that bumps `Cargo.toml` but not `Cargo.lock` would pass CI (and therefore the release guard) and then fail all four release builds after the tag exists.

**How it was resolved:** `--locked` on the Clippy, Test and Build steps, with a comment saying why.

### FINDING-5
- **Severity:** Minor
- **File:** .github/workflows/ci.yml
- **Category:** architecture
- **Source:** architecture-agent (also reported by: production-readiness-agent)
- **Resolution:** fixed (round 1)

The comment on the Test step said `expected-v2/` was recorded from the TypeScript build; it is the Rust binary's own pinned output (`cargo xtask parity record --v2`). The comment now says so.

### FINDING-6
- **Severity:** Minor
- **File:** .github/workflows/ci.yml
- **Category:** architecture
- **Source:** architecture-agent
- **Resolution:** fixed (round 1)

The file lost its final newline when the parity steps were removed.

### FINDING-7
- **Severity:** Minor
- **File:** crates/debaser/tests/terminal/mod.rs, crates/debaser/tests/git_process_count.rs, crates/debaser/tests/upgrade.rs
- **Category:** architecture
- **Source:** architecture-agent
- **Resolution:** fixed (round 1)

Doc comments told readers to run with `dist/debaser`, which no longer exists. They now point at a 0.1.x build from `4a26da8` as `docs/release.md` describes; the stale sentence about `#[ignore]` tests in the terminal module (there are none) is gone.

### FINDING-8
- **Severity:** Minor
- **File:** crates/debaser/src/cli/commands/recipe.rs, crates/debaser/src/cli/main.rs
- **Category:** architecture
- **Source:** architecture-agent
- **Resolution:** fixed (round 1)

`schema_text()` had become `SCHEMA.to_string()` with a tautological test. Callers use `SCHEMA` directly; its doc says the output is the file byte for byte.

### FINDING-9
- **Severity:** Minor
- **File:** crates/debaser/tests/support/mask.rs
- **Category:** architecture
- **Source:** architecture-agent
- **Resolution:** fixed (round 1)

`mask()` was documented as "the four masking steps" after the contract gained step 5. The doc now says it applies steps 1 to 4 when a run is recorded and that step 5 applies at comparison time.

### FINDING-10
- **Severity:** Minor
- **File:** .gitignore
- **Category:** production-readiness
- **Source:** production-readiness-agent
- **Resolution:** fixed (round 1)

T132 dropped `node_modules/`, `dist/` and `*.bun-build`, but the main checkout still has those directories and the documented 0.1.x fix procedure builds a Bun reference; after the merge they would show up untracked. The three entries are back, with a comment.

### FINDING-11
- **Severity:** Minor
- **File:** xtask/src/inventory.rs
- **Category:** test-quality
- **Source:** test-quality-agent
- **Resolution:** fixed (round 1)

No test covered a carried row without a target, nor the rewritten argument parsing. Added `a_carried_row_without_a_target_fails` and `check_is_the_only_command_and_takes_no_options`.

### FINDING-12
- **Severity:** Minor
- **File:** specs/006-rust-port/quickstart.md
- **Category:** external
- **Source:** codex (P3)
- **Resolution:** fixed (round 1)

The upgrade step's setup commit depended on the reader's git identity and signing config. It passes `-c user.name=demo -c user.email=demo@example.com -c commit.gpgsign=false`; checked with an empty `HOME`.

### FINDING-13
- **Severity:** Minor
- **File:** crates/debaser/tests/data/v01-dir/README.md
- **Category:** test-quality
- **Source:** re-review
- **Round found:** re-review of round 1
- **Resolution:** fixed

The fixture README, which the `upgrade.rs` doc points to, still gave the `dist/debaser` command. It keeps how the fixture was made and gives the command with a 0.1.x build from `4a26da8`.

### FINDING-14
- **Severity:** Minor
- **File:** xtask/src/inventory.rs
- **Category:** correctness
- **Source:** re-review
- **Round found:** re-review of round 1
- **Resolution:** fixed

The new size check said "the reference suite has 537 tests" for the test inventory; the 537 are debaser 0.1.x's TypeScript tests, while "reference suite" means the 141 contract scenarios. Each table now has its own message.

## Notable Observations

### NOTABLE-1 (addressed)
- **File:** xtask/src/inventory.rs
- **Category:** correctness
- **Source:** correctness-agent
- **Description:** with the "every TypeScript test has a row" rule gone, deleting rows from `docs/test-inventory.md` went unnoticed, while the behavior contract was pinned at 141 rows.
- **Rationale:** FR-012a needs every TypeScript test listed. Cheap to close, so it was done in round 1: `INVENTORY_ROWS = 537` and `table_size` check both tables (`the_test_inventory_keeps_one_row_per_typescript_test`).

### NOTABLE-2
- **File:** .github/workflows/ci.yml, .github/workflows/release.yml
- **Category:** security
- **Source:** security-agent
- **Description:** actions are pinned to movable tags (`actions/checkout@v4`, `actions-rust-lang/setup-rust-toolchain@v1`); predates the port, and this run removed one third-party action (`oven-sh/setup-bun`).
- **Rationale:** a retargeted tag would run arbitrary code, in the release jobs with write permissions. Captured in `brainstorm/idea-inbox.md`.

### NOTABLE-3
- **File:** .github/workflows/ci.yml
- **Category:** architecture
- **Source:** architecture-agent
- **Description:** the only CI job is still named `rust (...)`, a name that told it apart from the removed Bun job.
- **Rationale:** cosmetic; `main` has no required checks. Captured in `brainstorm/idea-inbox.md`.

## Post-Fix Spec Coverage

The fix round removed code (`--allow-pending`, `schema_text()`), so requirements were rechecked:

| Requirement | Implementation | Status |
|-------------|---------------|--------|
| FR-011 compare against recorded outputs after removal | `tests/parity.rs` check mode, CI `Test` step | ✓ |
| FR-012 behavior contract carried or dropped | `inventory.rs` `check_rows` + `table_size` (141) | ✓ |
| FR-012a every TypeScript test listed; check fails on a missing target | `inventory.rs` `check_rows` + `table_size` (537) | ✓ |
| FR-026 TypeScript removed, contributor docs on Cargo | tree, README, `docs/release.md` | ✓ |
| FR-029 / SC-010 `recipe schema` prints exactly the schema | `cli/main.rs` prints `recipe::SCHEMA`; `recipe_schema_prints_the_published_schema_anywhere` | ✓ |

All spec requirements verified after the fix loop.

## Test Suite Results

| Round | Test Command | Exit Code | Failures | Status |
|-------|-------------|-----------|----------|--------|
| 1 | `cargo test --workspace --locked` (macOS) | 0 | 0 | passed (504 lib, 288 integration, 115 parity in check mode, signals 59, live_cadence 39, smoke 43, upgrade 53, xtask 100) |

The two re-review fixes (inventory message, fixture README) came after that run; `cargo test -p xtask inventory` (13) and clippy passed after them. Linux was not re-run after the review fixes; none of them is platform-specific.
