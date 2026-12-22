# Research: Pin the upstream, and share a patch list to rebuild from

Paths are relative to `crates/debaser/src/` unless they start with `crates/`, `schemas/`, `docs/` or `xtask/`.

## R1: Where the pin lives

- **Decision**: `Upstream` (`core/patchlist.rs:250`) gains `pin: Option<UpstreamPin>` with `#[serde(default, skip_serializing_if = "Option::is_none")]`, where `UpstreamPin { commit: String, tag: Option<String> }` (`tag` also skipped when `None`). `validate` (`patchlist.rs:411`) parses it by hand like the other optional keys: `commit` must be 40 lowercase hex, `tag` a non-empty string without whitespace. The patch list stays version 2; `schemas/patches-2.json` is regenerated with `cargo xtask schema`, and the schemars description and example follow the `examples` module.
- **Rationale**: an optional, skipped field keeps every unpinned file, `list --json` and schema-driven output byte-identical (FR-001, SC-002). The project has one user (memory: no migration tooling), so a version bump buys nothing.
- **Alternatives**: a separate `pin.json` record (rejected: the pin is list configuration and must travel with `list --json`); `patches-3.json` (rejected: no breaking change).

## R2: How a pinned build gets its base

- **Decision**: one helper `run/base.rs::fetch_base(ctx, list) -> Result<Base>` replaces the direct `fetch_remote` calls in `run/fetch.rs:87` (build) and `run/rebase_phase.rs:491` (rebase).
  - It always fetches the tracked branch as today (`fetch_remote`, refspec unchanged), giving `tracked` (the branch tip).
  - Without a pin: `base = tracked`; nothing else happens (no extra git process).
  - With a pin: it fetches the pinned commit into the private ref `refs/debaser/upstream_pin` (`git fetch <remote> +<commit>:refs/debaser/upstream_pin`; the ref also keeps the commit from garbage collection), and the tag, when recorded, into `refs/debaser/upstream_tags/<tag>`. Both names are defined in `git/refs.rs` beside `last_build` and `published_head`; the underscore keeps them apart from patch refs `refs/debaser/<owner>/...`, since a GitHub owner cannot contain `_`. When the tag now resolves elsewhere, it returns a warning naming both commits (FR-006). When the commit fetch fails and `cat-file -e <commit>^{commit}` succeeds locally, it returns a warning and goes ahead (FR-005); when it is not local either, it stops with `Error::explained` naming the pin and the two ways out (`debaser pin <ref>`, `debaser pin --clear`).
  - It returns `Base { tip: String /* what builds */, tracked: Option<String>, pin: Option<UpstreamPin>, warnings: Vec<String> }`.
- `RunState.upstream` (`core/runstate.rs:44`) gains optional `tracked: Option<String>` and `pin: Option<UpstreamPin>` (skipped when `None`), and `tip` is set to the base. Every reader of `run.upstream.tip` (merge loop, reset `build.rs:136`, report, manifest, `finish.rs:365`, verify loop, rollback, resume, live view) then uses the pinned commit without change, which is what FR-004 asks. `r#ref` becomes `refs/debaser/upstream_pin` when pinned.
- A second helper `run/base.rs::known_base(ctx, list) -> KnownBase { tip: Option<String>, tracked: Option<String>, pin: Option<UpstreamPin> }` reads without fetching: the pinned commit when it is present locally (else `tip: None`), otherwise `refs/remotes/<remote>/<branch>`. Every command that reads the base without a run uses it instead of the remote-tracking ref: `cli/commands/push.rs:150`, `cli/commands/trust.rs:18-25` (trust fetches through `fetch_base` and hashes the recipe at the base, so a pinned build and `trust` agree), `cli/commands/recipe.rs:30`, and `recipes/load.rs:17` (`load_recipe` without a commit, used at `run/rebase_phase.rs:487`).
- **Rationale**: one value already carries the base through the whole run (survey §2); changing what goes into it is the smallest change and cannot miss a reader.
- **Alternatives**: threading a separate `base` through every phase (rejected: dozens of call sites for no gain); fetching tags into `refs/tags` (rejected: a moved tag would clash with the user's own tags).

## R3: Own branches under a pin

- **Decision**: a pure helper `rebase/cut.rs::cut_point(repo, branch, pin, tracked) -> String` returns the branch's own base: the later of `merge-base(branch, tracked)` and `merge-base(branch, pin)` (whichever descends from the other; `merge-base(branch, tracked)` when they are not comparable). Unpinned, it is not called and every call stays as today.
  - `rebase::rebase::Env` (`rebase/rebase.rs:47`) gains `tracked: Option<String>`, set only when pinned. Every git rebase in `rebase/rebase.rs` (`:151`, `:215`, `:591`, and `rebase_keeping_todo` at `:596`) then runs `git rebase --onto <pin> <cut> <branch>` (the existing `--onto` form, `git/rebase.rs:51-80`), and the drop list built from `upstream..commit^` (`:583`) and the `log_commits`/`merge-base`/`rev-list` calls (`:664`, `:703`, `:719`, `:1072`) use `<cut>` as their lower bound, so only the branch's own commits are replayed onto the pin.
  - `SelectEnv` (`rebase/select.rs`) gains `tracked: Option<&str>`, filled at all four construction sites (`run/rebase_phase.rs:107` and `:499`, `cli/commands/status.rs:341`, `cli/commands/push.rs:167`). Under a pin a branch is up to date exactly when `cut_point == pin`; this holds for a pin off the tracked branch too (a release-branch tag), because `merge-base(branch, pin)` then wins. The `Conflicting` mode's "behind upstream but merges cleanly" shortcut (`select.rs:~430`) is off under a pin: a branch with `cut != pin` is always rebased.
  - The branch itself moves to the pin, as an unpinned rebase moves it (spec clarification).
- **Rationale**: the plain form replays `pin..branch`, which includes upstream commits between the pin and the branch's old base (review-spec I1). `--onto` with the tracked tip as the cut point is git's own idiom for "my commits only".
- **Alternatives**: rebasing in a throwaway copy and leaving the own branches alone (rejected by the user's "apply all": own branches move as today).

## R4: Patches that bring post-pin upstream commits (FR-004a)

- **Decision**: when pinned, after a PR or fork-branch patch is fetched, `run/fetch.rs` counts `rev-list --count <pin>..<merge-base(patch, tracked)>`: the upstream commits newer than the pin that merging the patch drags in. A non-zero count adds a warning `<patch> brings N upstream commits newer than the pin` to the run's warnings (report and ending details). The patch is still merged. The same count and warning apply to an own branch that keeps a tip not based on the pin (rebase mode `off`, or a failed rebase that keeps the old tip): its count is `rev-list --count <pin>..<merge-base(branch, tracked)>`.
- **Rationale**: one `merge-base` plus one `rev-list` per patch, only under a pin; no cost for unpinned lists (SC-002).
- **Alternatives**: refusing the patch (rejected: the user chose warn); rebasing PRs onto the pin (rejected: changes what a PR patch means).

## R5: `debaser pin`

- **Decision**: a new verb `pin` in `cli/args.rs` (`VERBS`, positionals 0..=1, new `Opt::Clear` flag `--clear`, `--json`, `locks: true`), module `cli/commands/pin.rs`, usage line in `cli/usage.rs`, added to `ADDED_USAGE_LINES` (`crates/debaser/tests/support/mask.rs:177`) and `cli/agent-help.md`.
  - No list → `Context::list_of()` refusal (FR-002). A stopped run → `run/where.rs::refuse_while_running` (FR-002).
  - `pin` alone: prints `pinned at <tag> (<short>) on <remote>/<branch>` or `following <remote>/<branch>`; `--json`: `{"pin": {...} | null, "following": "<remote>/<branch>"}`.
  - `pin --clear`: removes the pin and `refs/debaser/upstream_pin`; on an unpinned list prints `not pinned; following <remote>/<branch>` and exits 0 (FR-003).
  - `pin <ref>` resolution order (pure classifier in `pin.rs`, unit-tested):
    1. 40 hex → commit: `git fetch <remote> +<sha>:refs/debaser/upstream_pin`.
    2. `git ls-remote --tags <remote> refs/tags/<ref>` finds it → tag: fetch into `refs/debaser/upstream_tags/<ref>`, peel with `^{commit}`.
    3. 4 to 39 hex → abbreviated: fetch the tracked branch and `+refs/tags/*:refs/debaser/upstream_tags/*`, `rev-parse --verify <ref>^{commit}`, and accept only a commit reachable from the tracked tip or a fetched tag; otherwise refuse asking for the full commit.
    4. Anything else (branch names, `#123`, `owner/repo#123`) → refuse with the accepted forms.
  - On success it writes the pin, updates `refs/debaser/upstream_pin`, and prints the tag and full commit, adding `(not on <remote>/<branch>)` when the commit is not an ancestor of the tracked tip (FR-002, edge "pin off the tracked branch").
- **Rationale**: reuses the hand-rolled argument reader and refusal helpers; resolving against the remote guarantees a recorded pin is fetchable (clarification Q2).
- **Alternatives**: accepting branches as "pin to their current commit" (rejected in Assumptions).

## R6: Status, propose, report, manifest, publish under a pin

- **Decision**:
  - `cli/commands/status.rs`: without `--fetch` it reads `known_base`; when the pinned commit is not present locally (an imported clone never built) the header says `pinned at <tag> (<short>), not fetched yet` and the merge checks are skipped, as today's "not fetched yet" path does. `status --fetch` fetches through `fetch_base`, so the pin is fetched too. The since-build count and the publish and foreign checks use the base (the pin). After the fetch, when pinned, the per-patch merge checks (`:430`) and `SelectEnv.upstream` (`:347`) use the pin; a second `merge_commit_in` against the tracked tip marks patches "merged upstream after the pin". Text header (`views/status.rs:332`): `upstream <remote>/<branch> pinned at <tag> (<short>), <n> newer upstream commits` (plus `, off the tracked branch`); the drift line keeps its meaning against the build. JSON: `upstream` gains `pin: {commit, tag, newerCommits, onBranch}` only when pinned; `tip` stays the branch tip (FR-007, clarification Q3).
  - `run/propose.rs:147` and the `--fetch` path use `fetch_base`'s `tip` (the pin) for `ask_upstream_prs`, `merge_commit_in` and containment (FR-008).
  - `report/report.rs`: text lines `:576`, `:641` say `upstream <tag> (<short>)` when pinned; JSON `upstream` gains optional `pin`.
  - `report/manifest.rs`: `ManifestUpstream` gains `pin: Option<UpstreamPin>` (skipped when `None`); `commit` is already `run.upstream.tip`, i.e. the pin.
  - `run/finish.rs:365`: `built <b> on upstream <tag> (<short>) with N patches` when pinned.
  - `publish/message.rs:16`: subject `debaser: <repo>@<tag> with N patches` when the pin has a tag (commit otherwise as today); body adds `Pinned: <tag> <commit>`. `BuildRecord.upstream` carries the manifest's pin.
- **Rationale**: every surface FR-007 names, with optional keys only.

## R7: The exported file

- **Decision**: a new module `share/` (`share/format.rs` types, `share/export.rs`, `share/import.rs`, `share/urls.rs`) and a schema `schemas/shared-1.json` generated by `schemas.rs` + `xtask/src/schema.rs` beside `patches-2.json`, drift-checked like it. Every type of the file, nested ones included, uses `#[serde(deny_unknown_fields)]` so malformed files are refused with the field (edge case "unknown fields"): the file gets its own `SharedSource` (only `pr` and `fork-branch`, so a `branch` source is refused) and `SharedAcceptance` instead of reusing `Source` and `AcceptanceCheck`, converted to and from them in `share/format.rs`. `description` and `added` are required, as in the patch list (`core/patchlist.rs:103`, `:106`); `version` is checked with `core/json.rs::require_version` (FR-016). Shape in [data-model.md](data-model.md) and [contracts/shared-json.md](contracts/shared-json.md).
- Patch sources reuse `Source`. An own branch becomes `fork-branch` with `repo: <owner/name>` when the fork is on GitHub, else `url: <https url>` (FR-012).
- **Rationale**: its own schema because own-branch translation, the inlined recipe and the URL-only upstream differ from the private list (Assumptions).

## R8: URLs (FR-013, FR-016a, FR-018)

- **Decision**: `share/urls.rs`, pure functions with unit tests:
  - `upstream_url(repo) = "https://github.com/<repo>.git"`, always, from `upstream.repo` (FR-013).
  - `github_repo_of(url, github_base) -> Option<String>`: `owner/repo` for `https://github.com/o/r(.git)`, `git@github.com:o/r(.git)`, `ssh://git@github.com/o/r(.git)`, and URLs under `DEBASER_GITHUB` (`plugins/sources/github.rs:6`, so test worlds map their `file://` forks to GitHub repositories).
  - `public_fork(url) -> Result<ForkRef>` with `enum ForkRef { Repo(String), Url(String) }`: GitHub → `Repo`; `https://` on another host → `url` through `git/remotes.rs::without_credentials`; SSH on another host, `file://` outside `DEBASER_GITHUB` or a plain path → error naming the branches (FR-013).
  - Repository match for adoption: `github_repo_of(remote_url)` compared case-insensitively with the file's `owner/repo`, after applying `git ls-remote --get-url <remote>` so `insteadOf` rewrites count (FR-018).
- **Rationale**: building the upstream URL from `upstream.repo` keeps local paths out of the file even in test worlds (review-spec I3, SC-006).

## R9: Export checks (FR-015)

- **Decision**: for each own branch, export asks the fork once with `git ls-remote <public url> refs/heads/<b>...` (one call for all own branches; no objects are fetched), so a copy pushed outside debaser counts. Amended after review: the URL is the one the file names, read anonymously (no credential helper, no prompt, no SSH); a fork that cannot be read that way stops the export, and the `pushed_copy` fallback below is gone. When the pushed commit is not present locally, export warns that the receiver gets the pushed state of that branch; when no pushed copy exists, it stops. The local fallback for comparisons is found without a `FetchContext` through a new `pub(crate) fn pushed_copy(snap, name) -> Option<String>` in `plugins/sources/branch.rs`, factored out of the private `copy_of` (which then calls it). None → stop: `<b> has no pushed copy on the fork; push it first: debaser push <b>`. Local ahead or diverged (`rev-list --left-right --count`) → warning `the receiver gets the pushed state of <b>`. An own branch's patch pin that is not an ancestor of its pushed copy → stop. PR and fork-branch pins came from their remote and are written as is (the spec's FR-015 local-only check is narrowed to own branches on purpose, user decision at review-plan). No origin push URL with own branches → stop.
- Recipe: read `<dir>/recipe.toml` (`core/paths.rs:136`), parse it with `recipes/validate.rs::parse_recipe(.., LayerKind::Local)`, and inline the text plus each relative `prompts.<name>.file` (read from `<dir>`). An absolute prompt path or one that leaves `<dir>` (`..`) stops the export (SC-006).
- Output: `--output <file>` (new `Opt::Output`) written atomically with `write_json_atomic`; otherwise pretty JSON on stdout. Warnings go to stderr.

## R10: Import outside a repository

- **Decision**: `cli/main.rs:155` loads a `RepoSnapshot` before every verb; `import` gets a bypass like `recipe schema` (`:133`) and therefore builds its own asker from `io.terminal` (`TerminalAsker` or `NoTerminalAsker`), as `cli/main.rs:166-170` does for other verbs. Entry point: `share::import::import(args: ImportArgs { file, into, branch, yes, cwd, env }, asker: &mut dyn Asker) -> Result<Imported { directory, cloned, patches, pin, next }>`, printing in `cli/commands/import.rs`. When it adopts a clone, it takes the patch list lock (`core/lock.rs::acquire`) on that clone's debaser directory for steps 5 and 6. Flow:
  1. Read and validate the file (FR-016, FR-016a); parse the inlined recipe with `recipes/validate.rs::parse_recipe(.., LayerKind::Local)` and refuse a broken one; require the prompt map's keys to equal the `prompts.<name>.file` paths the recipe references; validate the prompt paths (relative, no `..`, no absolute paths: a hostile file must not write outside debaser's directory).
  2. Decide the target: `git rev-parse --show-toplevel` in cwd succeeds → adoption (refuse `--into`, refuse when no remote matches, FR-018); else clone into `--into <dir>` (new `Opt::Into`) or the repository name, refusing a non-empty existing directory (FR-017).
  3. Confirmation of commands and prompts **before** any change (FR-021): a new `Question::ImportCommands { lines }` in `ask/mod.rs` with `TerminalAsker`, `NoTerminalAsker` (refuses with "pass --yes") and `ask/live.rs` arms; skipped with `--yes` or when the file brings none. The listing is built by `share/import.rs` through `runs_of` (the recipe's runs and prompts, plus the acceptance checks' `run` arrays); `recipes/trust.rs::commands_of` keeps its signature for `trust`.
  4. Clone: `git clone <github_base>/<repo>.git <dir>` (origin = upstream). This is debaser's first `git clone`.
  5. Refuse when the target's debaser directory (`core/paths.rs::resolve_dir`) already holds `patches.json`, or the integration branch (`--branch` or the file's) exists as a local branch or equals the upstream branch (FR-019). In a fresh clone these checks run after cloning; a refusal then removes the clone it just made.
  6. Write `patches.json` (`patchlist::create` + fields, remote = matched remote or `origin`, `patchlist::save`), `recipe.toml` and prompt files with `write_atomic`.
  7. Print the next commands (`cd <dir>` when cloned, `debaser list`, `debaser build`, `debaser trust` when `.debaser/recipe.toml` exists at the pinned commit (or at HEAD when unpinned or when the pinned commit is not in the clone) and `recipes/trust.rs` does not trust its hash) (FR-022).
- **Rationale**: the import never fetches patches and never needs `gh`; cloning over HTTPS from GitHub needs no account.
- **Risk**: with `remote = origin` equal to upstream, a receiver's `build --push` would push to upstream; `run/preflight.rs:26-50` already refuses pushing to the upstream remote, so the receiver gets that refusal. Integration tests cover a build without `--push`.

## R11: Tests

- **Decision**: unit tests in each new module (pure classifier, URL mapping, format validation, path safety). Integration tests (slow tier, `slow-tests` feature) in new modules `crates/debaser/tests/integration/pin.rs` and `share.rs`, registered in `integration/main.rs`, using `support/world.rs` (upstream `github/acme/widget.git` with tags added by a helper, fork `github/me/widget.git`, `DEBASER_GITHUB=file://…/github`). Import tests run the binary in an empty temp directory. Per-task command: `CARGO_TARGET_DIR=<scratchpad>/tgt-014 nice -n 15 rtk proxy cargo test`; per touched module: `--features slow-tests --test integration pin::` and `share::`; `cargo test-all` niced only at checkpoints (memory: slow tier slows Corgi).
- Gates: `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`, `cargo xtask lint` (printing only in `cli/output.rs`, stdin only in `ask/`), `cargo xtask schema --check`, `cargo xtask inventory check`, `--test parity` unchanged.

## R12: Docs

- **Decision**: `README.md` (Quick start, Patch list), guide `reference/commands.adoc` (`pin`, `export`, `import`), `reference/patches-json.adoc` (`upstream.pin`), `reference/manifest-json.adoc` (`upstream.pin`), a new section "Pin a release and share the list" in `user/patch-list.adoc`, `user/status.adoc` (pinned header), `cli/agent-help.md`, and a release note `docs/release-notes/0.2.2.md` (the workspace version is 0.2.2-dev). `cargo xtask schema check-guide` must pass.
