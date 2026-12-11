# Agent help for adding a PR and rebuilding

## Intent

A coding agent asked to add a GitHub pull request to an existing Debaser patch list should be able to discover and complete the workflow from the installed binary. The agent should tell the user what the build produced or where it stopped.

## Approaches

- **`debaser --agent-help` (chosen).** A top-level flag gives agents a short, version-matched workflow and can be advertised in `debaser --help`. Reveal provides a precedent for the name.
- **`debaser help agent`.** A help topic follows the pattern used by Git and GitHub CLI. Debaser's current `help` command prints the top-level usage with any trailing arguments, so a topic would introduce topic dispatch.
- **Online quick start.** A guide page has a stable link and can be updated independently of releases. The agent has to find and fetch it, and the instructions can get ahead of the installed version.

## CLI behavior

Advertise `--agent-help` in the top-level help. The flag prints a short, bundled Markdown walkthrough to stdout and exits successfully. It works outside a Git checkout and without reading project state or accessing the network. The walkthrough is for agents operating Debaser on the user's behalf. Debaser's repair harness already supplies instructions specific to the task it hands off.

## Walkthrough

1. In the target checkout, use `debaser status --json` and `debaser list --json` to check the run state and identify the patch list. If a run is active or stopped, surface its state before making changes. If the PR is already present, proceed to the build when the checkout is ready.
2. Run `debaser add '<PR URL>'`. If Debaser cannot obtain the PR title, supply a short description as the second argument. Proceed to the build once the PR is in the list.
3. Run `debaser build --json`. This runs the regular build pipeline, including the recipe checks and install behavior. Push and publication are separate choices from the requested rebuild.
4. On success, report the installed artifact path if present and the report path. On failure, read stderr and any build result, then use `debaser status --json` to check for a stopped run and find its report and suggested next action. Use the reported worktree for any authorized repair. Resume with `debaser continue` after the issue is resolved and use `debaser rollback` when the user asks to abandon the run.

## Implementation and verification

Keep the walkthrough in one bundled Markdown file. Use the existing early help dispatch and the existing parity mechanism for the added usage line. Verify that `--help` advertises the flag, that `--agent-help` succeeds outside a checkout, and that the walkthrough matches the current command syntax and result fields.
