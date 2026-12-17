# Data Model: Pin the upstream, and share a patch list to rebuild from

## UpstreamPin (new, inside `patches.json` → `upstream.pin`)

| Field | Type | Rules |
|-------|------|-------|
| `commit` | string | 40 lowercase hex; what builds |
| `tag` | string, optional | the tag the pin came from; no whitespace; omitted for a commit pin |

- Absent `pin` means "follow the head of `upstream.remote`/`upstream.branch`". Unpinned files serialize exactly as before (skipped field).
- Patch list version stays `2`; `schemas/patches-2.json` gains the optional property.

```json
"upstream": {
  "repo": "acme/widget",
  "remote": "upstream",
  "branch": "main",
  "pin": { "commit": "3f2a…40 hex…", "tag": "v1.2.3" }
}
```

### Pin state transitions

```text
following head ──pin <ref>──▶ pinned(commit, tag?)
pinned ──pin <ref>──▶ pinned(new commit, new tag?)
pinned ──pin --clear──▶ following head
following head ──pin --clear──▶ following head   (prints "not pinned", exit 0)
```

## Private refs (new)

| Ref | Holds | Written by |
|-----|-------|------------|
| `refs/debaser/pin` | the pinned commit, kept from garbage collection | `pin <ref>`, each pinned fetch; deleted by `pin --clear` |
| `refs/debaser/tags/<tag>` | the remote's current tag target, for moved-tag detection | `pin <tag>`, each pinned fetch |

## RunState.upstream (`run.json` v2, optional additions)

| Field | Type | Meaning |
|-------|------|---------|
| `tip` | string | the base the run builds on: the pin when pinned (unchanged meaning for unpinned runs) |
| `ref` | string | `refs/debaser/pin` when pinned, `refs/remotes/<remote>/<branch>` otherwise |
| `tracked` | string, optional | the fetched branch tip, only when pinned |
| `pin` | UpstreamPin, optional | only when pinned |

## Base (in memory, `run/base.rs`)

`{ tip, tracked: Option, pin: Option<UpstreamPin>, warnings: Vec<String> }`; returned by `fetch_base`, consumed by build, rebase, propose and status.

## Manifest and report additions

- `manifest.json` → `upstream.pin` (UpstreamPin) only when pinned; `upstream.commit` is the pinned commit.
- `result.json`/report JSON → `upstream.pin` only when pinned.
- `status --json` → `upstream.pin: { commit, tag, newerCommits, onBranch }` only when pinned; `upstream.tip` stays the branch tip.

## SharedList (new file, `schemas/shared-1.json`)

| Field | Type | Rules |
|-------|------|-------|
| `$schema` | string | the published schema URL |
| `version` | integer | `1`; a higher version is refused with the versions this debaser reads |
| `upstream.url` | string | `https://github.com/<owner>/<repo>.git`; import maps it back to `owner/repo` and refuses other hosts |
| `upstream.branch` | string | the tracked upstream branch |
| `upstream.pin` | UpstreamPin, optional | absent means the build follows the branch head |
| `branch` | string | integration branch; must differ from `upstream.branch` |
| `base_recipe` | string, optional | built-in base recipe choice |
| `patches` | array of SharedPatch | merge order; live patches only |
| `recipe` | SharedRecipe, optional | the local recipe override |

Unknown fields anywhere are refused.

### SharedPatch

| Field | Type | Rules |
|-------|------|-------|
| `source` | Source (`pr` or `fork-branch`) | `branch` (own) never appears; own branches are written as `fork-branch` |
| `description` | string, optional | as in the list |
| `added` | string, optional | `YYYY-MM-DD` |
| `pin` | string, optional | 40 hex; present only when the list pins the patch |
| `acceptance` | AcceptanceCheck, optional | as in the list (`run`, `match`) |

### SharedRecipe

| Field | Type | Rules |
|-------|------|-------|
| `text` | string | the verbatim `recipe.toml` |
| `prompts` | map path → text, optional | each `prompts.<name>.file` the recipe references; keys are relative paths without `..` |

## Own branch → shared source

| Fork remote URL | Shared source |
|-----------------|---------------|
| GitHub (HTTPS, SSH, or under `DEBASER_GITHUB`) | `{"kind":"fork-branch","repo":"<owner>/<name>","branch":"<b>"}` |
| HTTPS on another host | `{"kind":"fork-branch","url":"<url without credentials>","branch":"<b>"}` |
| SSH on another host, `file://`, local path | export stops |

## Import: imported patch list

`patchlist::create(Upstream { repo: <owner/repo>, remote: <matched remote> | "origin", branch, pin })` with `branch` (or `--branch`), `base_recipe`, `patches` (sources as in the file, `added` kept); no `harness`, `publish`, `tree`, `rebase` or `retired`. `recipe.toml` and its prompt files written into debaser's directory.
