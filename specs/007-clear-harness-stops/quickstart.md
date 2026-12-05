# Quickstart: Clearer harness failure stops

Validation scenarios for the finished feature. Run from the repository root.

## 1. The whole suite

```bash
cargo test --workspace --locked
cargo xtask parity record --v2 --filter <id>   # only when a stop-layout scenario changes on purpose
```

Expected: green. `stop-layout` scenarios match `expected-v2/` byte for byte, and `expected/` (0.1.2) byte for byte once the stop block is cut out of standard output and standard error, with exit codes, `report.md`, handoff and prompt files in full.

## 2. A harness that is not logged in

```bash
cargo test --test parity -- harness-fails-to-start
```

Expected `3.stdout` (in `expected-v2/harness-fails-to-start/`): the headline `debaser stopped: the harness could not fix typecheck`, one cause line quoting `Failed to authenticate: OAuth session expired` once, a `To fix it:` block, an aligned details block with `Handoffs … (2 files)`.

## 3. Copyable paths on a narrow terminal

Record the end card of a conflict stop at 60 columns (`live-*` stop scenario with `columns = 60`). Expected: no frame line ends inside a path or command that continues on the next line; the long lines exceed 60 columns instead.

## 4. By hand, in a real repository

With a stub harness that prints `Not logged in · Please run /login` and exits 1:

```bash
DEBASER_DIR=$(mktemp -d) debaser build    # in a repository with two conflicting own branches
```

Expected: the stop lists `<cmd> auth status`, `<cmd>` then `/login`, and `debaser continue`. Replace the stub with one that succeeds and run `debaser continue`: the run goes on.

## 5. Nothing else changed

```bash
cargo test --test parity
```

Expected: every scenario without the `stop-layout` tag still matches its 0.1.2 recording byte for byte.
