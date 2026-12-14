# Data Model: A clear end of a build, `debaser push`, reviewed agent fixes, and clickable links

Every new `run.json` field is optional (`#[serde(default, skip_serializing_if = ...)]`), so a `run.json` v2 written by 0.2.x loads, and a stopped run continues across the upgrade; a run without the new features writes the same `run.json` as before. Public JSON only gains optional keys (contracts/json.md, research R12).

## `RunState` (`core/runstate.rs`)

| Field | Type | Serde | Meaning |
|---|---|---|---|
| `accept_fixes` | `bool` | `default`, skipped when `false` | NEW: the run was started with `--accept-fixes` (FR-017); `continue` keeps it, as it keeps `push` |
| `branch_push` | `Option<BranchPush>` | `default`, skipped when `None` | NEW: what became of the build branch's push in `finish` (research R6) |

`BranchPush` (new):

| Field | Type | Meaning |
|---|---|---|
| `pushed` | `bool` | the push went through |
| `tip` | `String` | the build branch tip that was pushed |
| `reason` | `Option<String>` | git's refusal or error line (`push::refusal_line`), when not pushed |
| `log` | `Option<String>` | absolute path of `<report>/push.log`, when not pushed |

## `RebaseResult` (`core/runstate.rs`)

| Field | Type | Serde | Meaning |
|---|---|---|---|
| `fixes` | `Option<Vec<String>>` | unchanged | the fix commits this run's harness made (unchanged meaning) |
| `push` | `Option<PushOutcome>` | unchanged attribute | gains the value `held` (below) |
| `review` | `Option<Review>` | `default`, skipped when `None` | NEW: the agent fixes on the branch that are not pushed yet, this run's and earlier runs' (FR-012a), and whether they are accepted |

`PushOutcome` (lowercase): `pushed`, `refused`, NEW `held` (not pushed: its fixes are not accepted, FR-012). A branch with `held` is not offered again by `continue` (`push` is no longer `None`) and is not a refusal.

`Review` (new):

| Field | Type | Meaning |
|---|---|---|
| `fixes` | `Vec<String>` | full ids of the fix commits on the branch, oldest first |
| `accepted` | `bool` | accepted by naming, a yes, or `--accept-fixes` (FR-016) |
| `base` | `String` | the commit before the first fix, which reject commands reset or rebase to |
| `newest` | `bool` | every commit after `base` is a fix: the reject is `reset --keep` / `branch -f`, else `rebase -i` (FR-015) |
| `worktree` | `Option<String>` | absolute path of the worktree that has the branch checked out, for `git -C` |

Set by `rebase/rebase.rs` `finish` for a `Rebased` result with fixes (carried and new), and by `fixes::attach` for pending results; `offer_push` and `debaser push` set `accepted`.

## Fix record `fixes.json` (new; `rebase/fixes.rs`, `Paths::fixes()`)

In debaser's directory, next to `published.json`. Written atomically; read by `status` without the lock; changed only by commands that hold it.

```json
{
  "version": 1,
  "branches": {
    "fix-jump-to-blocked": {
      "base": "9f8e7d6c5b4a39281706f5e4d3c2b1a098765432",
      "fixes": [
        {
          "commit": "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b",
          "subject": "fix: pass test on upstream 4f5e6d7",
          "authored": 1797148800
        }
      ],
      "accepted": false
    }
  }
}
```

| Field | Type | Meaning |
|---|---|---|
| `version` | `u64` | `1`; another version is "unreadable" |
| `branches` | map, branch name to entry | one entry per own branch with agent fixes not pushed yet |
| entry `base` | `String` | the commit before the first fix |
| entry `fixes[].commit` | `String` | full id |
| entry `fixes[].subject` | `String` | the commit's subject, to find the commit again after a rebase |
| entry `fixes[].authored` | `i64` | author time (seconds), kept by a rebase |
| entry `accepted` | `bool` | the branch's fixes are accepted |

Rules:

- Matching after a rebase (research R7): a recorded fix still on the branch is itself; the rewritten copy of any other is a commit in `<upstream>..<tip>` with the same subject and author time, matched one to one, oldest first. Unmatched recorded fixes are dropped. A rebase carries the entry of any branch that has one, pending push or not, so a fix still on the branch stays held when origin's copy moved or went away.
- Which recorded fixes a branch still has: those among `git log <base>..<tip>`, by id or, for a copy the user rewrote (`rebase -i`, `commit --amend`), by subject and author time. When that log fails, every recorded fix the tip still contains is held. `debaser push` drops entries that hold nothing: a branch that is gone, or one none of whose recorded fixes is on it any more, checked the same way (a log that fails keeps the entry); whether the run selected the branch does not matter.
- Written by a rebase around its ref update: before it, an entry that names the fixes of both the old and the new tip (with the new base); after it, the entry of the new tip, or the old entry again when the refs did not move (a branch rebased in its own worktree, which moved already, keeps the first; so does one whose worktree changed during the checks). A branch rebased in its own worktree holds each harness fix from the moment it is committed, so the record names it then (with the entry's old fixes), before the checks go on: an interruption, an error or a failed check in a changed worktree leaves no fix unnamed. Whatever stops the run between the writes, every agent fix on the branch is in the record (SC-003).
- Unreadable (bad JSON, other version, an id that is not a full commit id): an error for `build`, `rebase`, `continue` and `debaser push`, a warning in `status`. Never treated as empty.

## Refs (`git/refs.rs`)

| Ref | Meaning |
|---|---|
| `refs/debaser/rebased/<b>` | CHANGED: the rebase of `<b>` without agent fixes: the commit before the first fix when the branch has fixes, else the rebased tip as before. `push_pending` reads it unchanged, so a branch whose fixes were rejected stays a pending push |
| `refs/debaser/unpushed_build` | NEW: the build branch tip whose push in `build --push` failed (research R6); deleted by a successful push and by every finished build that did not fail to push |

## Options and questions

| Item | Where | Meaning |
|---|---|---|
| `Opt::AcceptFixes`, `Options.accept_fixes` | `cli/args.rs` | `--accept-fixes` on `build`, `rebase`, `push` |
| `Verb "push"` | `cli/args.rs` | `accepts: [AcceptFixes]`, `positionals: usize::MAX`, `locks: true` |
| `Options.verbose` on `status` | `cli/args.rs` | `status` accepts `Verbose` |
| `Question::AcceptFixes { branch, shown }` | `ask/mod.rs` | `debaser push`'s per-branch question; `shown` are the fix lines above it; prompted like `ForcePush`; `NoTerminalAsker` answers `No` (never reached: the command checks `terminal()` first) |

## Ending (new; `run/ending.rs`; not persisted)

| Type | Fields | Notes |
|---|---|---|
| `Ending` | `needs: Vec<Need>`, `done: Vec<String>`, `report: String`, `handoffs: u32` | carried by `Outcome.ending` and `RunEvent::End.ending`, which replace `brief` |
| `Need` | `severity: Severity`, `text: String`, `lines: Vec<NeedLine>` | `text` may hold links and colors written by `Names` |
| `Severity` | `Failure` (`✗`, red), `Look` (`!`, amber) | the header takes the most severe |
| `NeedLine` | `label: Option<String>`, `command: String` | drawn on one line, never wrapped by debaser |

Entities of the spec: a Needs-you item is a `Need`; a Done-for-you line is one `done` string; a Waiting push is a pending own branch (`push_pending`) or the build branch under `unpushed_build`; an Agent fix is one entry of `Review.fixes` and of the record.

## `Names` (new; `views/names.rs`; not persisted)

| Field | Meaning |
|---|---|
| `mode` | `Plain` (no escapes), `Terminal` (paint and OSC 8 when colors are on), `Markdown` (`[text](url)`) |
| `origin` | `Option<String>`: `https://github.com/<owner>/<repo>` from origin's push target, when it is on github.com |
| `sources` | patch display to `Source`, for PR and fork pages and the kind color |

Pages: PR `https://github.com/<repo>/pull/<n>`; own branch and build branch `<origin>/tree/<branch_path>`; fork branch as `fork_branch::link`; commit `<origin>/commit/<sha>`. No page: the text alone.

## Live view (`live/events.rs`, `live/state.rs`)

| Item | Change |
|---|---|
| `RunEvent::Begin.tones` | NEW `BTreeMap<String, Tone>`: patch displays by kind (cyan PR, blue own branch, magenta fork branch) |
| `RunEvent::Stage.tones` | NEW `Option<BTreeMap<String, Tone>>`, with `links`: own branch ids of the rebase stage that are not patch displays |
| `RunEvent::End.brief` | replaced by `ending: Option<Ending>` |
| `Ended.brief` (`LiveState.ended`, the card's copy of the end) | replaced by `ending: Option<Ending>` |
| `LiveState.tones` | NEW, merged from the events like `links` |

## Status (`views/status.rs`, `cli/commands/status.rs`)

| Item | Change |
|---|---|
| `Own::Pending` | gains `fixes: Option<Vec<String>>` (serialized `fixes`, skipped when `None`), `fixes_accepted: Option<bool>` (`fixesAccepted`), and in memory `review: Option<Review>` (`#[serde(skip)]`); `command` unchanged |
| `Row.tone` | NEW `Option<Tone>`: the PATCH cell's kind color |
| `View.short` | NEW: short hints (colors on, no `--verbose`) |
| `View.unpushed_build` | NEW `Option<(String, String)>`: the build branch and its tip when it waits for a push |

## State transitions

Agent fix (per branch):

```text
made by the harness in a rebase ── recorded, accepted = false ──┐
                                                                │
  run with --accept-fixes and a push / debaser push <b> /       │
  a yes in debaser push / debaser push --accept-fixes ──> accepted = true
                                                                │
  accepted, push refused ──> still accepted, still waiting (no new question)
  push succeeded ──> entry removed, refs removed (done for you: pushed with accepted fixes)

  unaccepted, branch rebased again (pending target) ──> carried to the new commits, still unaccepted
  accepted, rebased again, no new fix ──> carried, still accepted
  accepted, rebased again, a new fix ──> carried plus new, accepted = false
  reject command run (reset --keep / branch -f / rebase -i) ──> fixes no longer on the branch
      ──> entry dropped at the next write; the branch is still a pending push (rebased/<b> = base)
```

Waiting push (own branch):

```text
rebased (Rebased, or pending from an earlier run)
  ├── unaccepted fixes, no --accept-fixes ──> held (push = held), waits
  ├── --push or a yes ──> pushed (refs and record removed) | refused (waits, retry: debaser push <b>)
  └── no --push, a no, or no terminal ──> waits (push: debaser push <b>)
debaser push ──> pushed | refused (waits) | held (unnamed, no terminal or a no)
```

Build branch:

```text
finish with --push: pushed ──> unpushed_build deleted
                    failed ──> unpushed_build = tip (waits)
finish without --push ──> unpushed_build deleted
waits ──> debaser push: pushed (deleted) | refused (kept)
       ──> branch moved or already on origin: not waiting (deleted by the next push or build)
```
