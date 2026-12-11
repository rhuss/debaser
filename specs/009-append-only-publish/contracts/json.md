# Contract: JSON output

All keys below appear only when the patch list has a publish target. Without one, every JSON output is unchanged.

## `result.json` and `build --json`: `publication`

Inside the result document (next to `upstream`, `patches`, `artifact`):

```json
"publication": {
  "outcome": "published",
  "remote": "downstream",
  "branch": "main",
  "build": "1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e",
  "head": "0a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d4e3f2a1b",
  "commit": "5e4d3c2b1a0f9e8d7c6b5a4f3e2d1c0b9a8f7e6d",
  "foreign": 0
}
```

- `outcome`: `published` | `unchanged` | `not-requested` | `declined` | `refused` | `failed`.
- `head` is omitted when the branch did not exist or could not be fetched; `commit` only for `published`; `reason` (string) for `not-requested`, `declined`, `refused`, `failed`.
- `foreign`: the commits on the published head debaser did not publish (data-model.md "Publication"), also for `unchanged`; 0 when the head is a publish of this patch list.
- A run that stops has no `publication` (it is decided when `continue` finishes the run).
- `exitCode` in the result follows the table in data-model.md.

## `debaser publish --json`

Prints the `publication` object above as the whole document (no envelope, no report). Exit code follows the outcome. Refusals that happen before a publication exists (no target, run stopped or running, tip is not a finished build, destination check) are usage errors with exit 1 and print no JSON, as other commands' precondition errors do.

## `status --json`: `publish`

A top-level key after `upstream`:

```json
"publish": {
  "remote": "downstream",
  "branch": "main",
  "head": "5e4d3c2b1a0f9e8d7c6b5a4f3e2d1c0b9a8f7e6d",
  "headAt": "2026-12-10T00:31:12Z",
  "exists": true,
  "holdsLastBuild": true,
  "foreignCommits": 0,
  "fetched": true
}
```

- `head`, `headAt`: what debaser last saw of the published branch where the publish remote pushes to (`published.json` and `refs/debaser/published_head`, data-model.md), written by `status --fetch`, the start check of `build --publish` and every publish; `null` when debaser never looked at this target, or the branch did not exist. Not read from `refs/remotes/<remote>/<branch>`, which a plain `git fetch` fills from the remote's fetch URL. A recorded head whose commit is not in the repository keeps `head` and `exists: true`, with `headAt: null`, `holdsLastBuild: false` and `foreignCommits: 0`.
- `exists`: `true` when the branch existed at the last look, `false` when the last look found no such branch, `null` when debaser has not looked at this target yet.
- `holdsLastBuild`: the head's tree equals the tree of `refs/heads/<branch>`; `false` when either is missing.
- `foreignCommits`: research R6 against the last build (`refs/heads/<branch>`), or against the upstream tip when there is no build.
- `fetched`: whether `--fetch` fetched it in this call.

## `list --json` and `recipe --json`: `config.publish`

`ConfigInfo` gains `publish: { "remote": "downstream", "branch": "main" }` (remote resolved to `origin` when not written). Omitted without a target.
