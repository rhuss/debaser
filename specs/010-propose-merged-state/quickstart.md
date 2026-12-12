# Quickstart: Validating merged-upstream detection in `move --propose`

## Automated validation

Prerequisites: Rust 1.93 toolchain, `git`; no GitHub access needed (tests stub `gh`).

```sh
# fast tier (default): unit + integration tests for the new behavior
cargo test merged_state          # decide_skip / note_for pure rules
cargo test lookup_pr             # gh failure classification, per-classification stubs
cargo test --test integration propose_merged   # stories 1 and 2 end to end, real binary + stubbed gh

# regression: existing plain propose tests must stay green with the note printed first
cargo test --test integration order

# full suite at a checkpoint (slow tier included), niced
nice -n 15 cargo test-all
```

Expected outcomes:

- `propose_merged` covers: plain and `--fetch` runs agree on a squash-merged PR (`stub_gh` reports it MERGED with the merge commit in the fetched upstream); a merged-after-last-fetch PR still participates; no `gh` on PATH falls back to the build report with one `note: PR states unavailable (gh: not installed); ...` line and exit 0; a not-logged-in `gh` is asked once and gives the same fallback; a single unreadable PR (stub unknown key) names it in the note while answered PRs use the merged rule.

## Manual validation (against real GitHub)

1. In a real debaser checkout with upstream PRs, time one plain `move --propose`: fifteen answered PRs must add well under 15 seconds of lookups (SC-004).
2. With GitHub unreachable (`gh` stubbed off or network cut), the proposal still prints, exits 0, and the note says why (SC-002); the run waits at most one lookup (15 s) past the answered lookups (SC-003).
3. `move --propose --fetch`, `build` and `status` behave exactly as before (FR-009).
