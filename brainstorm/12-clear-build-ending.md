# Brainstorm: A clear end of a build, `debaser push`, reviewed agent fixes, and clickable links

**Date:** 2026-12-13
**Status:** spec-created (specs/013-clear-build-ending, merged in 732b5c1)

## Problem Framing

The corgi build of 2026-12-13 (`debaser build --rebase all --in-worktree --push`, report `20261213-115508`) ended with about 70 lines after the stage bars, and the user could not tell what they said or what to do. Read closely, they said three things:

1. **Nothing was pushed, for one reason.** The SSH agent refused to sign (`sign_and_send_pubkey: … agent refused operation`), so all ten pushes failed: nine rebased own branches and the build branch. The output showed nine `push of <branch> refused (<log path>)` lines, each followed by a `retry: git push --force-with-lease=…` command with two 40-character commit ids, wrapped in the middle of paths so they could not be copied. The cause appeared once, at the very bottom (`warning: push to origin failed: …`). The plain summary has `push of <branch> refused: <reason> (<log>)`, but the live card's short list (`rebase/push.rs` `attention`) drops the reason.
2. **Two branches need a review.** `review 004-workspace-section-tint: the harness fixed its checks in 43a6774` and the same for `status-indicator-room`: the agent changed code on those branches to make their checks pass. The guide says the line "asks you to review them before pushing", but `build --push` pushes them anyway; nothing waits for the review, and there is no way to accept or reject a fix.
3. **Routine work, listed twice.** Eight branches were older copies of origin's and were moved with their worktrees (spec 011). Each move was listed as `took origin's copy of …` and again in the `own branches:` block with an undo command, about 30 lines for work that needs nothing from the user.

`debaser status` after the run repeated the push problem as nine `<patch> was rebased earlier; push it with: git push …` lines with 40-character ids, though `debaser rebase --push` pushes every branch waiting for a push.

The user also wants every mention of a PR or a remote branch to be clickable in Ghostty or any modern terminal. debaser has an OSC 8 helper (`live/term.rs` `link`, on only when standard output is a terminal with colors) and uses it for the PATCH column of `status` and `list` and the patch rows of the live view. The end card's lines, the `own branches:` block, the push and retry lines, and the hints and Conflicts section of `status` are not linked; own branches have no link at all (a `<repo>/tree/<branch>` builder exists for fork branches). `list` colors patches by kind (PRs cyan, own branches blue, fork branches magenta); the PATCH column of `status` is not colored.

Success: in a terminal, the end of a build says in a few lines what needs the user (most severe first, one line per cause, one command each) and what debaser did for them; the full details are there for agents, logs and `--verbose`. An agent's fix is not pushed until the user accepts it, and accepting is one command. Every PR and remote branch can be clicked.

Anti-goals: hiding a failure in the short ending; a fix pushed without the user's consent (unless they asked for that); more commands than the problems need; escape codes in output that is not a terminal.

## Approaches Considered

### A: One feature with all parts (chosen)
- Pros: everything lands together; every new line is clickable and colored from the start; one spec and one review keep the wording consistent.
- Cons: the largest change so far; mixes a behavior change (held-back pushes) with much visual work.

### B: Two features in a row (end of a build with `push` and review; then links and colors)
- Pros: each smaller; links and colors are mechanical work done once the lines are settled.
- Cons: the first feature's new lines become clickable only with the second.

### C: Three features (B's first feature split into the short ending and `debaser push` with review)
- Cons: the short ending would need a temporary push line that the next feature changes at once.

### Sub-decisions

- **The one command for "push everything":** a new `debaser push` (chosen) rather than `debaser rebase --push` plus a raw `git push` for the build branch (two commands).
- **Accepting and rejecting agent fixes:** pushing accepts (chosen): branches with unaccepted fixes are held back, `debaser push <branch>` accepts and pushes, and a printed command rejects. Dropped: a `debaser review` command with its own state (more interactive, a new command and state); hints only (a fix nobody looked at still gets pushed).
- **Accepting fixes without asking:** a flag `--accept-fixes` (chosen). Dropped names: `--auto-accept` (does not say what), `--trust-fixes` (sounds like `--trust-recipe`, a security decision), `--push-fixes` (sounds like pushing only the fixes), `--yes` (too broad).
- **Dropped altogether:** accepting agent fixes automatically by default (works against the review); always printing the full details (the problem itself).

## Decision

Approach A: one feature.

## Key Requirements

1. **Two levels of detail.** In a terminal without `--verbose`, the end of a build or `rebase` run is the short ending (2). When standard output is not a terminal (pipes, agents, CI), or with `--verbose`, debaser prints the full details, tidied: each fact once, the reason of every refused push, commands whole and never wrapped by debaser. *(User's requirement.)* `debaser status` follows the same rule and gets a `--verbose` flag. *(My proposal: status has no `--verbose` today.)*
2. **The short ending.** After the stage bars and counts:
   - a **"needs you"** section first, ordered by severity, one line per cause with one command; its header is prominent: bold, with a marker (`▶ needs you`), colored by its most severe item (red when something failed, amber otherwise); items carry `✗` in red or `!` in amber *(user asked for a prominent, colorful header; the exact styling is my proposal)*;
   - a **"done for you"** section, dimmed with a green `✓`, as counted lines (`took origin's copy of 8 branches · 2 tests passed only on retry`);
   - a line pointing to the details (`report.md`, or run with `--verbose`).
3. **One cause, one line.** Failures with the same cause are grouped: nine pushes refused by the SSH agent are one item that names the cause and the command (`debaser push`). The short ending shows a refused push's reason, which the card drops today.
4. **`debaser push`** (new): pushes every own branch whose rebase is waiting for a push, with a lease as today, and the build branch when the last `build --push` did not push it *(build branch: my proposal)*; `debaser push <branch>...` pushes the named ones. `status` and the endings point to it instead of raw `git push` commands.
5. **Agent fixes wait for the user.** An own branch with agent fix commits is not pushed until its fixes are accepted, also with `build --push` and `rebase --push`. The "needs you" section lists such branches with `git show <id>` per fix. Accepting is pushing: `debaser push <branch>` accepts and pushes; a plain `debaser push` in a terminal asks per branch with fixes (`push 004-workspace-section-tint with the agent's fix 43a6774? [y/N]`), and without a terminal it never asks and skips them with a note *(prompt and skip: my proposal)*. Rejecting is a printed command that drops the fix commits and keeps the rebase (`git -C <worktree> reset --keep <commit before the first fix>`), in the details and `report.md`; debaser keeps no "rejected" state, the next build sees a rebased branch whose check fails as usual *(my proposal)*. A pushed branch's fixes leave "needs you". *(User chose approach A for acknowledging fixes.)*
6. **`--accept-fixes`** on `build`, `rebase` and `push` accepts agent fixes without asking: their branches are pushed like any other, and the fixes are listed under "done for you" (`✓ pushed 2 branches with the agent's fixes: …`). It is also how agents and CI accept fixes on purpose. No patch list setting for now *(my proposal)*. *(Name chosen by the user's request for such an option; `--accept-fixes` is my proposal.)*
7. **Clickable links.** Every mention of a PR or a remote branch in terminal output is an OSC 8 link, wherever it appears: live rows, the end card and short ending, the `own branches:` block, push lines, the `status` table, its hints and Conflicts section, and `list`. PRs link to the PR; own branches to their page on origin (`<fork>/tree/<branch>`); the build branch to its page on origin. *(User's requirement.)* No escape codes when standard output is not a terminal (as today). `report.md` gets Markdown links *(my proposal)*. A commit id links to its commit on origin once it is pushed *(my proposal)*.
8. **Colors.** Patch and branch names use `list`'s colors by kind (PRs cyan, own branches blue, fork branches magenta) everywhere in terminal output, the `status` PATCH column included. *(User's requirement.)*
9. **Compatibility.** `--json` outputs and `result.json` keep their structure; additions are optional fields. Exit codes stay unless the spec decides a held-back push needs one (open question).
10. **Documentation.** The guide's pages on own branches, status, the end of a build and the new `push` command describe the short ending, the details, reviewing and accepting fixes, `--accept-fixes` and the links.

## Open Questions

- Exit code of a build or `push` that held back branches for review: 0, or the refused-push exit code 1?
- Does `debaser push` also cover a publish target (spec 009), or only own branches and the build branch?
- Which commits count as "the agent's fixes" when the user committed on the branch after the agent, and what does the reject command do then?
- What counts as the same cause for grouping failures (the same refusal line, the same remote)?
- What does `status --verbose` show beyond today's hints?
- In a terminal with `--verbose`, does the live view stay and the details follow the card, or does `--verbose` switch to plain output as today?
- How do the spec 011 end block's undo commands fit: details and `report.md` only, with "done for you" counting the moves?
- Which parity scenarios change (plain output keeps the details; the short ending is live-only), and which need a mask tag?
