# Agent Help Implementation Plan

## Goal

Ship `debaser --agent-help` as an offline walkthrough for adding a GitHub PR to an existing patch list and rebuilding.

## Architecture and stack

Embed one Markdown file in the existing Rust CLI and print it through the early help dispatch. Extend the existing usage mask so parity can still compare with 0.1.2. The [approved design](../specs/2026-12-11-agent-help-design.md) defines the workflow.

## Review focus

- An agent outside a checkout, with a data path that does not exist, gets Markdown on stdout, no stderr, and exit 0. Check both invocations in the dispatch test.
- An agent using regular help sees the exact new option line. Check discovery in the dispatch test and run the CLI parity scenarios.
- A PR already in the list can proceed to the build. An active or stopped run must be surfaced before changing the list. Review both branches of the walkthrough against `status --json` and `list --json`.
- A failed build can have stderr but no result JSON. When present, `build --json` gives a report file, and `status --json` gives the stopped run's report directory. Verify the wording against the result builders.

## Task 1. Bundle and expose the walkthrough

`crates/debaser/src/cli/agent-help.md` holds the guide. `crates/debaser/src/cli/main.rs` dispatches the flag and tests the output. `crates/debaser/src/cli/usage.rs` advertises the flag. `crates/debaser/src/cli/args.rs` recognizes it alongside the other built-in help options. `crates/debaser/tests/support/mask.rs` accounts for the added usage line in the legacy comparison.

- [x] Add `agent_help_is_discoverable_and_needs_no_repository` in `crates/debaser/src/cli/main.rs`. Use the existing `debaser(outside(), argv)` helper to check exit 0, empty stderr, and the exact option line in `--help`. Check exit 0 and empty stderr with `--agent-help` and `--dir nowhere --agent-help`. Check that the output starts with `# Using Debaser as a coding agent` and contains `debaser status --json`, `debaser list --json`, `debaser add '<PR URL>'`, and `debaser build --json`.
- [x] Run `cargo test -p debaser --lib agent_help_is_discoverable_and_needs_no_repository`. Expect the discovery assertion to fail before the help line exists.
- [x] Add `agent-help.md` with the approved workflow. Include the optional description, how to read `artifact.installed` and `report` from a build result, and how to use `config.tree.path`, `run.report`, and `run.next` from status when a build stops. Handle an early failure by reading stderr.
- [x] In `run(argv: &[String], io: &Io) -> i32`, add a `--agent-help` arm beside `--help` to write the embedded file to stdout and return `Exit::Ok.code()`. Register the flag in `is_builtin(command: &str) -> bool`. Advertise it as `  --agent-help          show the agent workflow for adding a PR and rebuilding`. Add that whole line to `ADDED_USAGE_LINES`.
- [x] Run `cargo fmt --check`, `cargo test --workspace --locked`, and `cargo test -p debaser --locked --features slow-tests --test parity`. Review the example commands and JSON field names against the CLI, then check `git diff --check`.
- [x] Commit the plan, guide, CLI changes, and tests together as `feat(cli): add agent help`.
