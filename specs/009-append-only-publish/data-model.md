# Data Model: Publish builds to an append-only branch

## PublishTarget (patch list, `patches.json`)

| Field | Type | Required | Rule |
|---|---|---|---|
| `remote` | string | no (default `origin`) | non-empty; written only when the user wrote it |
| `branch` | string | yes | a valid branch name (`git check-ref-format --branch`) |

Placement: top-level key `publish`, after `tree`, before `patches`. Absent means no publish target; then nothing in this feature is active.

Loading only checks the shape (object, valid branch name, non-empty remote). Refusals run in `publish_preflight` before `build`, `rebase`, `continue` and `publish` change anything (research R2), by name:

- `remote` (default `origin`) equals the upstream remote and `branch` equals `upstream.branch`: `publish target <remote>/<branch> is the upstream branch; nothing was changed`
- `remote` is `origin` and `branch` equals the integration `branch`: `publish target origin/<branch> is the integration branch, which --push force-pushes; nothing was changed`

and by destination, comparing the URLs as git resolves them (`git remote get-url [--push] --all`, which the publish itself fetches from and pushes to):

- a push URL of the publish remote is the upstream repository and `branch` is `upstream.branch`
- a push URL of the publish remote equals a push URL of `origin` and `branch` is the integration branch

Example:

```json
"publish": { "remote": "downstream", "branch": "main" }
```

## PublishRun (run state, `run.json`, optional)

| Field | Type | Meaning |
|---|---|---|
| `requested` | bool | `--publish` or `--adopt` was given; false when only a target is set (a terminal may still ask) |
| `adopt` | bool | `--adopt` was given |
| `seen` | `Seen` or absent | the published head the start check found; absent when the start check did not run (not requested) |

`Seen` is tagged: `{ "kind": "absent" }` or `{ "kind": "at", "commit": "<sha>" }`.

Present only when the patch list has a publish target. Set by `build` from the start check, which runs before the build directory is prepared and before anything is written; restored by `continue`.

## Verified build (run state `run.json`, optional)

| Field | Type | Meaning |
|---|---|---|
| `verified` | string or absent | top-level key: the integration branch tip every step and acceptance check passed |

Present only when the patch list has a publish target. Set when the run reaches its report phase, after the acceptance checks passed and before `finish` runs the after-build command. `finish` publishes this commit and names it as the build record's `commit`, so a `finish` that `continue` runs again publishes it, not what an after-build command committed since (SC-002). Absent before the report phase; `finish` then takes the integration branch tip.

## Publication (run state `run.json` and result record)

| Field | Type | Meaning |
|---|---|---|
| `outcome` | enum | `published`, `unchanged`, `not-requested`, `declined`, `refused`, `failed` |
| `remote` | string | the publish remote |
| `branch` | string | the published branch |
| `commit` | string or absent | the publish commit pushed (`published` only) |
| `head` | string or absent | the published head the publish was based on (absent for a new branch or when it could not be fetched) |
| `build` | string | the build commit |
| `foreign` | number | foreign commits found on the published head (0 when none, or when the head is a publish of this patch list); counted for `unchanged` too |
| `reason` | string or absent | why it was not published (`declined`, `refused`, `failed`, `not-requested`) |

Exit code per outcome: `published` 0, `unchanged` 0, `not-requested` 0, `declined` 0, `refused` 1, `failed` 1.

State transitions within one publish:

```text
fetch head ─fail──────────────────────────────────────────────▶ failed (1)
   │ (or, when not requested and asking: not-requested (0))
   ▼
tree equal? ─yes──────────────────────────────────────────────▶ unchanged (0)
   │ no
   ▼
own head? ─no─▶ consent? (--adopt covering head, or yes) ─no──▶ declined (0) / refused (1)
   │ yes                         │ yes
   ▼                             ▼
requested or yes to question? ─no────────────────────────────▶ declined (0) / not-requested (0)
   │ yes
   ▼
identity ok? ─no─▶ failed (1)
   ▼
commit-tree, push ─rejected/failed─▶ failed (1)
   ▼
published (0)
```

## BuildRecord (`<data dir>/builds/<tip>.json`, only with a publish target)

The file is named after the integration branch tip the run finished at, after its after-build command, which is the commit `refs/debaser/last_build` names.

| Field | Type | Meaning |
|---|---|---|
| `version` | number | `1` |
| `commit` | string | the build commit: the integration branch tip every step and acceptance check passed, whose tree a publish publishes; the same as the file's tip unless the after-build command committed |
| `branch` | string | the integration branch |
| `finishedAt` | string | ISO time the run finished |
| `upstream` | object | `{ "repo": "owner/repo", "branch": "main", "commit": "<sha>" }` |
| `patches` | array | merged patches in merge order: `{ "source": <Source>, "display": "#12", "description": "...", "commit": "<sha>", "pinned": false }` |

Written by `finish` for every successful run when a target is set. Pruned to the ten newest by `finishedAt`, never removing the records `refs/debaser/last_build` or `refs/heads/<branch>-prev` point at.

## Ref `refs/debaser/last_build` (only with a publish target)

Points at the integration branch tip of the last build debaser finished, or the build `rollback` restored. `debaser publish` publishes only when `refs/heads/<branch>` equals it and a build record by that tip exists. Moved by `finish` (to the integration branch tip after the after-build command) and by `restore_previous` (to `-prev`). `rollback` suggests `debaser publish` only when the restored build has a record.

## Published record (`<data dir>/published.json`, only with a publish target)

| Field | Type | Meaning |
|---|---|---|
| `remote` | string | the publish remote the record is about |
| `branch` | string | the published branch |
| `head` | string or `null` | the published head debaser last saw; `null` when the branch did not exist |

What debaser last saw of the published branch, where the publish remote pushes to (FR-009, FR-019). Written by every fetch of the published branch (`status --fetch`, the start check of `build --publish`, a publish) and after every publish (`head` is then the publish commit), always after the refs below. A fetch moves those refs in one transaction, and only from the values they held before it began: when one of them moved meanwhile (a publish next to a `status --fetch`, which takes no lock), the fetch records nothing, and the newer record stays. A publish moves them whatever they hold. Never written without a publish target.

`status` reads it: no file, or a file about another target, is "not fetched yet". Otherwise the head is the one `refs/debaser/published_head` names when the ref exists (it is never older than the file), else the file's `head`: `null` is "does not exist yet", and a head whose commit is not in the repository is shown as recorded, without its time or content.

## Ref `refs/debaser/published_head` (only with a publish target)

The commit `published.json` names, so it stays in the repository: moved to the head a fetch of the published branch found (the fetch itself brings only the objects) and to each publish commit. Deleted when a fetch found no such branch.

`refs/remotes/<remote>/<branch>` is set (or deleted for a missing branch), in the same transaction, only when `<remote>` is a configured remote whose fetch URL names the repository it pushes to; otherwise it is left to git, and a publish puts back the value `git push` gives it on its own.

## Publish commit

| Part | Content |
|---|---|
| tree | `<build>^{tree}` |
| parents | `<published head>`, `<build>`; only `<build>` when the branch is new |
| author, committer | the user's git identity |
| message | see contracts/commit-message.md |

## ForeignSummary (computed, not stored)

| Field | Meaning |
|---|---|
| `last` | newest own publish commit on the first-parent history, or none |
| `count` | number of foreign commits |
| `newest` | up to 20 `(short sha, subject)` pairs, newest first |

## ChangeSummary (computed, not stored)

| Field | Meaning |
|---|---|
| `added`, `removed`, `changed` | counts of paths by kind (`git diff --name-status --no-renames <head> <build>`) |
| `paths` | up to 20 paths per kind |
