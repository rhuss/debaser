# CLI contract: `pin`, `export`, `import`, and pinned output

Exit codes follow the existing convention: 0 success, 1 refusal or failure, 2 usage error.

## `debaser pin`

```text
debaser pin                 show the pin
debaser pin <tag|commit>    pin the upstream to a tag or commit
debaser pin --clear         follow the upstream branch head again
```

Options: `--json`, `--dir`. Locks the patch list. Refuses (exit 1) with no patch list (`there is no patch list yet; add a patch first`) and while a run is running or stopped (same message as `publish`).

| Call | Output (text) | Exit |
|------|---------------|------|
| `pin` (pinned) | `pinned at v1.2.3 (3f2a1b0) on upstream/main` | 0 |
| `pin` (unpinned) | `following upstream/main` | 0 |
| `pin v1.2.3` | `pinned at v1.2.3 (3f2a1b0c…full 40…)` | 0 |
| `pin <40 hex>` | `pinned at 3f2a1b0c…full 40…` | 0 |
| `pin <tag on a release branch>` | `… (not on upstream/main)` appended | 0 |
| `pin --clear` (pinned) | `cleared the pin; following upstream/main` | 0 |
| `pin --clear` (unpinned) | `not pinned; following upstream/main` | 0 |
| `pin main` / `pin #12` / unknown | `cannot pin "<ref>": pin takes a tag or a commit of acme/widget` | 1 |
| `pin <abbrev>` not found | `cannot find commit <abbrev> on upstream/main or its tags; give the full commit` | 1 |
| remote cannot provide | `upstream cannot provide <ref>: <git's first error line>` | 1 |
| `pin <ref> --clear` | usage error | 2 |

`--json`: `{"pin": {"commit": "…", "tag": "v1.2.3"} | null, "following": "upstream/main"}`.

## `debaser export`

```text
debaser export [--output <file>]
```

Options: `--output <file>`, `--dir`. Does not lock (read-only); does not fetch.

- Success without `--output`: the shared file (pretty JSON, trailing newline) on stdout; warnings on stderr. With `--output`: written atomically, stdout prints `exported N patches to <file>`.
- Warnings (stderr, exit 0): `warning: the receiver gets the pushed state of <b> (local is ahead of / has diverged from its pushed copy)`.
- Warning (stderr, exit 0): `warning: <file> line <n> names a path on this machine; the receiver may need to change it`: `recipe.toml` or an inlined prompt file holds an absolute local path (a word or string value starting with `/`, `~/` or a Windows drive such as `C:\`), for example `artifact.install_to`. The first such line of each file is named; the file is exported unchanged.
- Stops (exit 1, nothing written):
  - `cannot export: <b> has no pushed copy on the fork; push it first: debaser push <b>` (one line per branch).
  - `cannot export: <b>'s pin <short> is not on its pushed copy`.
  - `cannot export: the fork URL <url> is not public; own branches <b…> need an https or GitHub fork`.
  - `cannot export: the fork <url> is not publicly readable; own branches <b…> need a public fork`: the own branches are checked with an anonymous `git ls-remote` of the URL the file names (`https://github.com/<owner>/<repo>.git` for a GitHub fork, the credential-free HTTPS URL otherwise), with no credential helper, no prompt and no SSH, so a private fork stops the export.
  - `cannot export: the recipe's prompt file <path> is outside debaser's directory`.
  - `cannot export: <file> line <n> looks like it holds a credential; remove it from the recipe first`: `recipe.toml` or an inlined prompt file holds a URL with a user and password or a token (`user:password@`, `https://token@`) or a token starting with `ghp_`, `gho_`, `ghs_`, `github_pat_` or `glpat-`. The credential itself is never printed.
  - no patch list: the existing `there is no patch list yet` refusal.

## `debaser import`

```text
debaser import <file> [--into <dir>] [--branch <name>] [--yes]
```

Runs without a repository in the current directory. Never builds, never fetches patches, never calls `gh`.

- Inside a clone: adopts it; `--into` refused (`--into only applies outside a clone`).
- Outside a clone: clones `https://github.com/<owner>/<repo>.git` (honoring `DEBASER_GITHUB`) into `--into` or `<repo>`.
- Confirmation (only when the file brings commands or prompts): lists every recipe step, `after_build`/`after_install` command, `install_to`, prompt override and acceptance check, then asks `Import these commands into your local recipe? [y/N]`. Without a terminal and without `--yes`: refused, exit 1, `the file brings commands; read them above and pass --yes to import`.
- Success output ends with the next commands:

```text
imported 4 patches for acme/widget, pinned at v1.2.3 (3f2a1b0)
next:
  cd widget
  debaser list
  debaser build
```

(`debaser trust` is added before `debaser build` when the clone holds an untrusted `.debaser/recipe.toml`; `cd` only when it cloned.)

- Refusals (exit 1, nothing changed; a clone made by this run is removed):
  - `cannot import: <dir> already holds a patch list`
  - `cannot import: branch <name> already exists; pass --branch <other>`
  - `cannot import: <dir> exists and is not empty`
  - `cannot import: the file is for <owner/repo>; this clone's remotes are <remote> (<x/y>) and <remote> (<x/y>)`: every remote compared, each with the GitHub repository it points at (or its URL without credentials off GitHub); `this clone's remote is <remote> (<x/y>)` for one, `this clone has no remote` for none.
  - `cannot import: <file> has version N; this debaser reads version 1`
  - `cannot import: <file>: <field>: <reason>` (malformed, unknown field, non-GitHub upstream, unsafe prompt path)
- `--json`: `{"directory": "<abs path>", "cloned": true, "patches": 4, "pin": {...} | null, "next": ["cd widget", "debaser list", "debaser build"]}`.

## Pinned output changes (only when a pin is set)

- Build/rebase ending: `built debaser on upstream v1.2.3 (3f2a1b0) with 4 patches`.
- Warnings in the ending details and report: `the tag v1.2.3 moved: pinned 3f2a1b0, now 9c8d7e6; building the pinned commit`, `upstream unreachable; building the pinned commit 3f2a1b0 found locally`, `<patch> brings N upstream commits newer than the pin`.
- Stop before merging: `cannot build: upstream cannot provide the pinned commit 3f2a1b0 (v1.2.3)` with hints `debaser pin <newer tag>` and `debaser pin --clear`.
- `status` header: `upstream upstream/main pinned at v1.2.3 (3f2a1b0), 12 newer upstream commits` (`, off the tracked branch` when applicable); patches merged upstream after the pin are labeled `merged upstream after the pin`.
- Report text: `rebased own branches onto upstream v1.2.3 (3f2a1b0)`.
- Publish commit: subject `debaser: acme/widget@v1.2.3 with 4 patches`, body line `Pinned: v1.2.3 <commit>`.

Unpinned lists: every line above is unchanged, byte for byte.
