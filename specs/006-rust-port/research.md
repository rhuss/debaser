# Research: Port debaser to Rust

**Feature**: [spec.md](./spec.md) | **Plan**: [plan.md](./plan.md) | **Date**: 2026-11-30

Each entry records a decision, why it was made, and what else was considered. Facts about the 0.1.2 code come from reading `src/` on this branch (file references are to the TypeScript sources).

## R1. Repository and crate layout

**Decision**: A Cargo workspace at the repository root with two members: `crates/debaser` (the CLI, as a library plus a thin `main.rs`) and `xtask` (developer and release tooling, never shipped). The TypeScript `src/` stays untouched beside it until the removal step (FR-026), so both binaries build from the same commit during the port (FR-011).

**Rationale**: Rust's `src/` cannot share the root with the TypeScript `src/` while both exist. A `crates/` directory avoids a big move at the end and keeps the root clean once TypeScript is gone. The library split lets integration tests and `xtask` use internal types (recipe types for schema generation, state types for test-world helpers) without exposing them to users.

**Alternatives considered**: a `rust/` subdirectory moved to the root at the end (a large rename right before release, and broken paths in every guide citation twice); moving TypeScript to `ts/` first (touches every TypeScript import and the guide citations during the freeze for no gain).

## R2. Toolchain and edition

**Decision**: Rust 1.93 pinned in `rust-toolchain.toml` (the version on the maintainer's machine), edition 2024, `rust-version = "1.93"` in the workspace manifest.

**Rationale**: One pinned toolchain gives identical builds on the four release runners and locally. Edition 2024 is current and stable; there is no reason to support older compilers for a binary-only product.

**Alternatives considered**: a lower MSRV such as 1.85 (no consumer builds from source: all channels repackage the release binaries, see R19).

## R3. Runtime dependencies

**Decision**: The shipped binary depends only on:

| Crate | Purpose | Replaces |
|---|---|---|
| `serde`, `serde_json` (`preserve_order`) | state files, `--json` output, harness JSONL streams, `gh` output | `JSON.*` |
| `toml` (with spans) | recipe parsing with line and column for errors | `Bun.TOML` |
| `sha2` | trust hashes, file snapshots | `Bun.CryptoHasher`, `Bun.hash` |
| `libc` | `isatty`, `TIOCGWINSZ`, `killpg`, `kill(pid, 0)` | `node:tty`, `process.kill` |
| `signal-hook` | SIGINT, SIGTERM, SIGHUP without unsafe handlers | `process.on("SIGINT")` |
| `unicode-width`, `unicode-segmentation` | display width and grapheme clusters | `Bun.stringWidth`, `Intl.Segmenter` |
| `regex-lite` | failure parsers and validation patterns (82 regex literals, none with lookbehind) | JavaScript regex |

No async runtime, no TUI framework (FR-024), no git library (FR-024), no date library (all timestamps are UTC ISO strings, formatted by hand from epoch milliseconds), no argument-parser crate (R4).

Development-only dependencies (never in the binary): `schemars` (behind the `schema` feature, R12), `jsonschema` (schema conformance tests), `vt100` (readable frame diffs), and a small pty helper built on `libc::openpty`.

**Rationale**: Each runtime crate replaces one Bun API and is small. The expected release binary is 2 to 4 MB, well below the 10 MB limit of FR-023. `regex-lite` is about a tenth of `regex` in size and supports everything the 82 patterns use.

**Alternatives considered**: `regex` (larger, Unicode tables not needed); `chrono` or `jiff` (only UTC formatting is needed, see the `toISOString` uses in `run/common.ts:23`, `add.ts:16`, `lock.ts:30`); `crossterm` (brings a terminal model debaser does not need; the escape strings are hand-written in `term.ts` already).

## R4. Argument parsing and usage

**Decision**: Port the hand-written parser of `src/cli/main.ts` and `src/cli/commands/index.ts` one to one, including `--x v` and `--x=v`, the per-verb option whitelist and the exact usage text from `src/cli/usage.ts`, with one new usage entry for `recipe schema` (FR-002a, FR-029).

**Rationale**: Usage text and usage errors must match 0.1.2 byte for byte (FR-002). A parser crate generates its own help and error wording; bending it to match costs more than the 150 lines it would replace.

**Alternatives considered**: `clap` (adds about 1 MB and its own help format), `lexopt` (small, but the existing parser is simpler than adapting).

## R5. Processes, timeouts and process groups

**Decision**: All children run through one `proc` module on `std::process::Command`. Long-running children (steps, harness, acceptance checks, fetches) start in their own process group (`CommandExt::process_group(0)`) and are killed as a group with `libc::killpg`. Timeouts use a waiter thread per child. Environment variables passed to children are the ones listed for 0.1.2 (`DEBASER_PATCHES`, `DEBASER_FORK_URL`, `DEBASER_COMMIT`, `DEBASER_MANIFEST`, `DEBASER_ARTIFACT`, `DEBASER_TASK`, `DEBASER_PROMPT`, `DEBASER_DROP`, `GIT_SEQUENCE_EDITOR`, `GIT_EDITOR=true`, `GIT_TERMINAL_PROMPT=0`, `GIT_HTTP_LOW_SPEED_*`, `GH_PROMPT_DISABLED=1`).

**Rationale**: This mirrors `Bun.spawn({detached})` plus `process.kill(-pid)` in `steps/run.ts`, `run/accept.ts` and `harness/invoke.ts`, and the 900 s timeout of network git calls in `git.ts`.

**Alternatives considered**: an async runtime (unneeded: the run logic is sequential except for fetches, R15).

## R6. Threads: run logic, drawing and the event boundary

**Decision**: The main thread runs the command logic synchronously, as 0.1.2 does. A drawing thread owns the terminal while the live view is shown. It receives run events over a `std::sync::mpsc` channel, ticks every 100 ms, and serializes all writes to standard output with a mutex. Questions use a request/acknowledge handshake: the main thread sends the question, the drawing thread clears or suspends the frame and acknowledges, then the main thread reads the answer (the `Atomics.wait` handshake of `live/live.ts:189-198`). The plain path and the drawing thread consume the same `RunEvent` stream (FR-021).

The bypasses found in 0.1.2 (direct writes in `trust.ts:24`, `move.ts:58,103`, `rebase-phase.ts:70`, `main.ts:127,135`, and the end-of-run writers in `commands/index.ts:168-192`) are routed through one `Output` sink in the port. The bytes written stay the same; only the path through the code changes.

**Rationale**: A Rust thread is the natural replacement for the Bun `Worker`. Animations keep running while the main thread waits on `git` (FR-006), exactly as today.

**Alternatives considered**: drawing from the main thread with non-blocking child I/O (would make every git call asynchronous for no gain).

## R7. Signals, cleanup and terminal restore

**Decision**: `signal-hook` turns SIGINT, SIGTERM and SIGHUP into messages for a dedicated signal thread. That thread runs the registered cleanups newest first (kill child process groups, drop worktrees, undo a rebase, restore the terminal, release the lock) and exits with 130, 143 or 129. A panic hook restores the terminal before the process ends. The release profile uses `panic = "abort"`, and the panic hook runs before the abort.

**Rationale**: This is the `onInterrupt` registry of `git.ts:16` and the exit hooks of `live.ts:164-169` with one owner instead of several listeners whose interplay depends on listener counts (`listenerCount > 1`).

**Alternatives considered**: raw `sigaction` handlers (unsafe and limited to async-signal-safe work); unwinding panics (larger binary, and nothing needs to catch a panic).

## R8. Text width, rounding and string lengths

**Decision**: A `width` module reproduces `Bun.stringWidth`: skip CSI and OSC 8 sequences, segment graphemes with `unicode-segmentation`, and measure each cluster with `unicode-width`, with Bun's rules for emoji, ZWJ sequences and variation selectors. A corpus of strings (ASCII, CJK, emoji, ZWJ, combining marks, ANSI, OSC 8) with the widths Bun returns is generated once from the TypeScript build and checked into `crates/debaser/tests/data/width-corpus.json`. Two more helpers keep JavaScript semantics where `render.ts` depends on them:

- `js_round(x)`: rounds .5 toward positive infinity, like `Math.round`.
- `utf16_len(s)`: used where the TypeScript code pads or measures with `.length` or `padEnd` (`render.ts:336,947,1001`).

**Rationale**: Byte-identical frames (FR-005) depend on the same cut and wrap points as 0.1.2. A corpus taken from the real `Bun.stringWidth` is the only reliable reference.

**Alternatives considered**: `unicode-width` alone (it differs from Bun on several emoji sequences).

## R9. JSON output that matches `JSON.stringify`

**Decision**: `--json` documents are Rust structs with fields in 0.1.2 order, printed with `serde_json`'s pretty printer (two-space indent, as `JSON.stringify(v, null, 2)`). Durations and counts are integers. The few values that can be fractional use a `JsNumber` newtype that formats like JavaScript's `Number.prototype.toString` (`3` not `3.0`). Optional fields that 0.1.2 omits are `#[serde(skip_serializing_if = "Option::is_none")]`, and fields that 0.1.2 prints as `null` stay `Option` without the skip. Golden outputs from the parity suite pin all of this.

**Rationale**: Scripts read the `--json` output (FR-003). `serde_json` prints `f64` values such as `3.0` with a decimal point, which JavaScript never does.

**Alternatives considered**: `serde_json::Value` built by hand (loses type checking, and key order needs `preserve_order` anyway).

## R10. Recipe format v2 and errors

**Decision**: Recipes keep TOML, get `version = 2`, and are redesigned so that every concept has one name and one place (details in [contracts/recipe-v2.md](./contracts/recipe-v2.md)). The main changes:

| 0.1.2 | v2 | Why |
|---|---|---|
| `recipe` (local) and `extends` (lowest layer) | `base` in any layer, highest layer wins | one key, one rule |
| kind decided by a `/` in `name` | `name` for base recipes, `repository` for project recipes | no rule hidden in naming |
| `[install]` and `[artifact] install` | `[dependencies]` and `[artifact] install_to` | `install` had two meanings |
| `install.triggers` | `dependencies.when_changed` | says what it does |
| `artifact.output`, placeholder `{output}` | `artifact.path`, placeholder `{artifact}` | matches the section name |
| top-level `after_build` | `artifact.after_install` | belongs to the artifact |
| top-level `steps_replace` | top-level `replace_steps` | reads as an instruction |
| `project_name` | `project` | shorter, same meaning |
| `leftovers` | `temporary_files` | says what the globs match |
| prompt value that is one line ending in `.md` means "read this file" | `[prompts.<name>]` with `text` or `file` | no rule hidden in values |

Errors come from serde with `deny_unknown_fields`, mapped into debaser's own wording. The `toml` crate's spans give line and column. An unknown key gets the closest known key by edit distance (a 20-line function, no crate). A file without `version` is reported as a 0.1.x recipe (FR-031), and a file with `version` above 2 is refused as written by a newer debaser.

**Rationale**: The maintainer chose the best format over compatibility, and debaser has no other users. Spans and suggestions serve agents as much as people: an agent can fix a recipe from one error message.

**Alternatives considered**: keep the 0.1.2 format (the stumbling blocks stay, and parity would demand Bun's TOML error wording, which a Rust parser cannot reproduce); YAML or JSON recipes (TOML is already what users and the guide know, and comments matter in hand-written files).

## R11. Patch list base-recipe key

**Decision**: The patch list's `recipe` key (choosing the base recipe for a project without a recipe file) becomes `base_recipe` in patches.json v2. Precedence: patch list `base_recipe`, else the highest recipe layer that sets `base`, else detection by `detect_files`.

**Rationale**: The same word as in recipes. It keeps the 0.1.2 precedence, in which the patch list overrides every recipe file.

## R12. Recipe JSON Schema: one source for schema and validator

**Decision**: The recipe types in `crates/debaser/src/recipes/format.rs` derive `serde::Deserialize`, and, behind a `schema` cargo feature, `schemars::JsonSchema`. Doc comments become descriptions; a `#[schemars(example = ...)]` attribute on each field supplies examples. `cargo xtask schema` writes `schemas/recipe-2.json` (and `schemas/patches-2.json`, R13). The binary embeds the committed file with `include_str!` for `debaser recipe schema`, so `schemars` never ships. Tests check:

1. Generating the schema yields the committed file byte for byte (FR-028).
2. Every property in the schema has a description and at least one example (SC-011).
3. The built-in recipes, the guide's example recipes and a corpus of valid recipes pass both the schema (`jsonschema` crate) and debaser's loader. A corpus of invalid recipes fails both (User Story 6, scenario 2).

The schema's `$id` is `https://ro14nd.de/debaser/schemas/recipe-2.json`, served by the guide site, so a recipe can start with `#:schema https://ro14nd.de/debaser/schemas/recipe-2.json` (understood by Taplo, Tombi and Even Better TOML).

**Rationale**: Deriving both from the same types makes drift impossible to miss (FR-028). Generating outside the binary keeps the size budget.

**Alternatives considered**: a hand-written schema (drifts); generating at build time in `build.rs` (would put `schemars` in every build, slower compiles).

## R13. State file formats v2

**Decision**: Every state file carries `"version": 2` and uses `snake_case` keys, matching the recipe TOML. JSON that debaser prints keeps camelCase, as in 0.1.2 (naming rule in contracts/recipe-v2.md). Each file's changes from 0.1.2 are listed in [data-model.md](./data-model.md). Principles:

- Files nobody else reads (`run.json`, `trust.json`, `timings.json`) are restructured to match the Rust types (tagged enums for phases and stop reasons), and drop the legacy fixes of 0.1.2 (for example the `kind: "rebuild"` rename in `runstate.ts:158-172`).
- `patches.json` keeps its structure, because users read it and the guide documents it. Keys move to `snake_case` (`timeoutSeconds` becomes `timeout_seconds`), `recipe` becomes `base_recipe` (R11), and a `$schema` key points at `schemas/patches-2.json`, so editors and agents get completion for the patch list too.
- `manifest.json` is fresh as well, as the maintainer decided. Recipe steps read it, so the guide documents it and the release notes call out the change.
- `result.json` on disk is an envelope, `{"version": 2, "result": {...}}`. The inner document is exactly what `build --json` and `rebase --json` print, and that keeps the 0.1.2 shape, including its own `"version": 1` (FR-003).
- The `lock` file keeps its 0.1.2 content (`{pid, command, startedAt}`) with no version, so 0.1.2 and the new release still exclude each other when both are installed.
- Every JSON state file is written atomically (temporary file in the same directory, then rename), including the files 0.1.2 wrote in place (`manifest.json`, `result.json`). The `reports/latest` link is replaced by symlinking a temporary name and renaming it over the link.

**Rationale**: The break is paid for once, so the formats should be the ones we want to keep. Atomic writes cost nothing and remove a class of torn files.

## R14. Detecting 0.1.x files and refusing

**Decision**: A single `upgrade::check(dir)` runs before any other access to the debaser directory, and before the lock is taken (taking the lock writes a file, and FR-018 forbids changes). It reads the `version` field of `patches.json`, `run.json`, `trust.json`, `timings.json`, `manifest.json` and `reports/latest/result.json` when they exist:

- No `version`, or `version` 1: the file is from 0.1.x. Refuse with the message in [contracts/state-files.md](./contracts/state-files.md).
- `version` above 2: refuse with the 0.1.2 "newer than this debaser understands" wording.

The check covers every command except `--version`, `--help`, usage errors and `recipe schema`. Older report directories under `reports/` are never read, so they are not checked.

A downgrade is safe by construction: every 0.1.2 command loads `patches.json` first (`main.ts:73`) and refuses `version` 2 there, before it reads or rewrites `trust.json` or `timings.json`, which 0.1.2 would otherwise read as empty.

## R15. Parallel fetches

**Decision**: The fetch phase first fetches upstream, as 0.1.2 does, because the recipe and the trust prompt come from the upstream tip (`build.ts:101-103`). Then patch fetches run on a scoped thread pool of 8 workers. Each job reproduces `fetchPatch` (`run/fetch.ts`), including the `gh` lookup and the pinned-commit fallback. It also collects its notes, warnings and result into a per-patch buffer. A coordinator releases buffers strictly in patch-list order. The first failure in list order stops the release, cancels the remaining jobs (killing their process groups), and is reported with 0.1.2's wording (FR-015). Nothing is reset before every job has finished or been cancelled (FR-013).

Patches that fetch from the same remote URL are grouped into one `git fetch` with several refspecs. Concurrent fetches into the same repository are safe because each writes distinct private refs (`refs/debaser/...`). They run with `--no-write-fetch-head` (git 2.29+, below the 2.38 minimum) so they don't fight over `FETCH_HEAD`, and with `-c gc.auto=0 -c maintenance.auto=false` so no fetch starts a background gc.

The live view gets one fetch item per patch, and several can be in progress at once (FR-014). The plain output and the report list results in patch-list order.

**Rationale**: Eight parallel fetches with a one-second delay each finish in about two seconds including the upstream fetch, under the three seconds of SC-004. Eight is enough to hide network latency without opening many connections to one host.

**Alternatives considered**: starting patch fetches before the upstream fetch has finished (saves one round trip, but the trust prompt can interrupt the fetch phase, and the extra concurrency complicates cancellation); a limit of 4 (SC-004 would need two rounds for eight patches).

## R16. Fewer git processes for `list` and `status`

**Decision**: A per-command `RepoSnapshot` loads, once and lazily:

- `git rev-parse --show-toplevel --git-common-dir --absolute-git-dir --symbolic-full-name HEAD` (one process instead of four or five)
- `git for-each-ref --format=... refs/heads refs/remotes refs/debaser`, which answers every `rev-parse --verify <ref>` and branch-exists check
- `git config --get-regexp '^remote\.'`, which answers every `remote get-url [--push]`
- `git worktree list --porcelain`, read once instead of twice

Per patch, `status` keeps `merge-tree --write-tree` (for git 2.40 and newer, one `merge-tree --stdin` for all patches). It replaces `merge-base` followed by `rev-list --count` with a single `rev-list --count <patch>..<upstream>`, which gives the same count when there is one merge base, and it computes the own-branch merge-tree once instead of twice. `gh pr view` calls for different PRs run in parallel threads and keep their output order.

Expected counts for a ten-patch list: `list` falls from about 11 to 14 git processes to 5, and `status` from about 63 to about 26 with git 2.38 (about 8 with 2.40+). Both meet FR-016. An integration test counts processes with a `git` wrapper on `PATH` that logs each call.

**Rationale**: These are the batches named in the brainstorm (`for-each-ref`, fewer `status` calls) and in the inbox item `lighter-list-inspection`, and none needs an in-process git library.

**Alternatives considered**: `cat-file --batch` as a long-lived process (more code for a gain `for-each-ref` already gives); `gh api graphql` for all PRs at once (changes the `gh` interface that the fake `gh` of the test world implements, and FR-016 counts only git processes).

## R17. Test hooks for deterministic recordings (FR-011a)

**Decision**: Both implementations read these environment variables, and behave normally when they are unset:

| Variable | Effect |
|---|---|
| `DEBASER_TEST_CLOCK=<epoch-ms>` | All wall-clock and monotonic reads return `<epoch-ms> + step × n`, where `n` counts the run events emitted so far and `step` defaults to 1000 ms (`DEBASER_TEST_CLOCK_STEP`). |
| `DEBASER_TEST_FRAMES=events` | The live view draws once per event and at the end: no timer ticks and no 100 ms throttle. |
| `DEBASER_TEST_FETCH_JOBS=<n>` | Rust only: the fetch concurrency, so parity runs can use 1 and compare fetch frames too. |
| `DEBASER_TEST_EVENTS=<file>` | Rust only (added in T127): the run's events go to `<file>`, one JSON object per line, in place of a view, as 0.1.2's tests passed an in-process sink to `main`; plain output is unchanged. |

The terminal size comes from the pseudo-terminal the parity runner opens, so it needs no hook. Commit ids are made deterministic by setting `GIT_AUTHOR_DATE` and `GIT_COMMITTER_DATE` in the scenario environment, since debaser's own merge commits use git's clock.

In TypeScript, the hooks need one `clock.ts` module that every time read goes through: `ctx.now`, `lock.ts:45`, `live.ts:187`, `worker.ts:53`, and the `performance.now` calls in `harness/invoke.ts:119`, `run/accept.ts:176` and `rebase/rebase.ts:455,707`. They also need a switch in `worker.ts` for ticks and the throttle. These are the only TypeScript changes during the freeze apart from 0.1.x fixes.

**Rationale**: A clock that advances per event, not per read, gives both implementations the same timestamps even though they read the clock a different number of times. Event sequences are identical by construction, because the parity suite asserts exactly that.

**Alternatives considered**: a frozen clock (every duration would be zero, so end cards and estimates would go untested); masking all times (weaker: a wrong duration format would pass).

## R18. Parity suite

**Decision**: `crates/debaser/tests/parity.rs` is a custom test harness (`harness = false`). It reads scenario files from `crates/debaser/tests/parity/scenarios/*.toml` and runs each one in a fresh test world against a binary. It has two modes:

- **compare**: `DEBASER_PARITY_REFERENCE=<ts-binary>` runs the scenario against both binaries and diffs the results. Used until TypeScript is removed (FR-011). `cargo xtask parity record` writes the reference results to `tests/parity/expected/`.
- **check** (default): diffs the Rust binary against `tests/parity/expected/`. Used after the removal.

Each run step records standard output, standard error, the exit code, `report.md`, and the handoff and harness prompt files, plus the existence of step logs at the 0.1.2 paths (FR-010). On a terminal it also records the raw bytes from the pseudo-terminal. Results are masked before comparison as [contracts/parity.md](./contracts/parity.md) defines. A diff of terminal frames is shown both as escaped bytes and as `vt100` screen text, so it can be read.

Scenarios create state only through debaser commands, never by writing state files, because the two binaries use different file formats. Where a scenario needs a recipe, it supplies a 0.1.2 version and a v2 version, and the runner picks the one matching the binary. The scenario vocabulary (fake upstream and fork, PRs, fork branches, upstream moves, fake `gh`, stub harnesses and steps) ports the `tests/support/world.ts` helpers to a Rust `testworld` module.

**Rationale**: Today only `tests/smoke/binary.test.ts` drives a binary. Everything else calls `main()` in-process with internal modules, so the old suite cannot compare two binaries. Scenarios as data files are readable, and the inventory (R20) can point at them by id.

## R19. Release pipeline

**Decision**: The release workflow keeps its matrix, runners, asset names and `SHA256SUMS` format. In the build job, `setup-bun`, `bun install` and `bun run build` become a pinned Rust toolchain and `cargo build --release --locked --target <triple>`:

| Asset | Runner | Target |
|---|---|---|
| linux-amd64 | `ubuntu-24.04` | `x86_64-unknown-linux-musl` |
| linux-arm64 | `ubuntu-24.04-arm` | `aarch64-unknown-linux-musl` |
| darwin-arm64 | `macos-15` | `aarch64-apple-darwin` |
| darwin-amd64 | `macos-15-intel` | `x86_64-apple-darwin` |

The Linux binaries are static (musl). They run in minimal containers, needing fewer libraries than 0.1.2's glibc Bun binary (User Story 5, scenario 3), and debaser does no networking of its own, so musl's DNS and TLS limits do not apply.

The platform smoke test becomes `crates/debaser/tests/smoke.rs`, run against the prebuilt binary with `DEBASER_BINARY` set. `cargo xtask size-check <binary>` fails above 10 MB and prints the binary and its size (FR-023). It runs in CI and in the release build job.

The release helpers move from `scripts/release/*.ts` and the `bun` parts of `guard.sh` to `xtask` subcommands with the same behavior: `parse-tag`, `is-prerelease`, `is-newer`, `sums` and `render`. That includes their 66 tests. The single version source moves from `package.json` to `[workspace.package] version` in `Cargo.toml`, which `--version` reads through `env!("CARGO_PKG_VERSION")`, and which the guard checks against the tag.

The channel workflows (Homebrew, COPR, AUR) keep their triggers and steps. Only the two lines that call `bun scripts/release/...` change to `cargo xtask ...`. The `ubuntu-24.04` runners ship a Rust toolchain. All three channels repackage the release binaries (`debaser.rb.tmpl:29-34`, `debaser.spec.tmpl`, `PKGBUILD.tmpl:2`), so no channel needs to build Rust.

Release profile: `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`.

The jobs are `guard`, `build`, `assemble` and `publish` (FR-034). `assemble` has read permission only: it names the four assets, writes and checks `SHA256SUMS`, renders the channel packaging with `cargo xtask release render`, and uploads the files as the artifact `release-files`. It runs in a dry run too, so the dry run shows exactly what would be published. `publish` downloads `release-files`, checks `sha256sum -c` again and creates the release; a dry run skips it. In a dry run (`DRY_RUN=true`) `guard.sh` prints the `origin/main` and `ci.yml` refusals as `guard: dry run, a release would be refused: ...` and continues, so the pipeline can be tried from a branch with `gh workflow run release.yml --ref <branch>`; the tag, version and existing-release checks still refuse.

**Rationale**: FR-034 keeps names, checksums, platforms and channels. FR-026 removes the JavaScript tooling, which forces the release helpers into another language, and Rust in `xtask` keeps them tested in the project's language.

**License**: since 0.1.3 the repository has an MIT `LICENSE` and `"license": "MIT"` in `package.json` (commit `183bc46`), which unblocked channel rendering. The port moves the field to `license = "MIT"` under `[workspace.package]` in `Cargo.toml`. `xtask release render` reads it from there and keeps the refusal of `render.ts:162-164` when either the field or the `LICENSE` file is missing.

**Build time**: Bun builds took about 20 s per target in the `v0.1.2` dry run, and the whole release run took about a minute. Rust release builds with fat LTO and one codegen unit take minutes when nothing is cached, so the build job uses a cargo cache keyed by target and `Cargo.lock`, and the dry run reports per-target build time. Spec 005's budget of 20 minutes from tag to release (its SC-002) still applies.

**State of the pipeline when this feature started**: `v0.1.2` and `v0.1.3` were published by `release.yml` (spec 005, PR #15). The apt channel had been dropped (`6717f03`, spec 005 FR-013 retired). Homebrew, COPR and AUR remain, and they wait only on their repository secrets, which is not part of this feature.

**Alternatives considered**: keeping Bun only for release scripts (contradicts FR-026); POSIX shell plus `jq` (the version comparison and template rendering would lose their tests).

## R20. Carrying the TypeScript tests (FR-012, FR-012a)

**Decision**: `docs/test-inventory.md` lists every TypeScript test as `<file> :: <title>` (file-qualified, because two titles repeat), with status `carried` or `dropped`. A carried entry names the Rust test (`<crate test path>::<fn>`) or the parity scenario (`parity:<id>`). A dropped entry gives the reason. The inventory is generated once from the TypeScript sources by `cargo xtask inventory init`. `cargo xtask inventory check` fails when:

- a carried entry names a Rust test missing from `cargo test -- --list`, or a scenario file that does not exist
- an entry has no status
- a dropped entry has no reason

`docs/behavior-contract.md` is rewritten the same way, with each of its 141 rows either carried to Rust tests or parity scenarios, or dropped with a reason (FR-012). Both checks run in CI.

**Rationale**: This is the `tests/contract.test.ts` mechanism (exact title equality, `+` for several targets) with a file qualifier added, and pointed at Rust test names.

## R21. Built-in recipes and prompt templates

**Decision**: The four built-in recipes, rewritten in v2, live in `crates/debaser/src/recipes/builtin/*.toml`. The harness prompt templates live in `crates/debaser/src/prompts/*.md`. Both are embedded with `include_str!`.

**Rationale**: This replaces the Bun macro (`builtin/index.ts:2`) and the text imports (`harness/prompts.ts:1-6`) with zero runtime cost.

## R22. File globs for temporary files

**Decision**: A small glob matcher, about 150 lines supporting `*`, `**`, `?`, `[...]` and `{a,b}`, replaces `Bun.Glob` for `temporary_files` and the built-in `.bun-build` pattern. A corpus of patterns and paths, with `Bun.Glob`'s answers, is generated from the TypeScript build and checked in.

**Rationale**: The only glob use is matching paths (`run/leftover.ts`), never walking directories. `globset` would pull in `regex`.

## R23. Startup time

**Decision**: `main` parses arguments before touching the file system or spawning anything. `--version` and `--help` return before any other work. Built-in data is static (`include_str!`). SC-005 is measured by `scripts/measure-startup.sh`, which runs `hyperfine` with warm-up and with `purge` for cold starts on macOS. The script stays in the repository, and the measured values go into `specs/006-rust-port/measurements.md`.

## R24. Prompts through one point (FR-022)

**Decision**: Every question goes through `ask(&Question) -> Answer` on the command context. `Question` is an enum: `TrustRecipe`, `ForcePush`, `MovePick`, `MoveTarget`, `MoveAnother`, `ApplyProposal`. The live view, the plain terminal path and "no terminal" (refuse, as 0.1.2 does without a TTY on stdin) are three implementations of one trait. `debaser trust` and `move` use it too, instead of calling `io.ask` directly as in 0.1.2.

**Rationale**: A later headless mode adds a fourth implementation that answers from flags or refuses, with no change to the run logic.

## R25. Implementation order on the branch

**Decision**: Work proceeds in phases on the feature branch. Each phase ends with its parity scenarios passing:

0. Freeze setup: TypeScript test hooks (R17), the test inventory (R20), the Cargo workspace and CI jobs beside the Bun ones.
1. The parity runner, the Rust test world, and scenarios recorded from TypeScript.
2. Foundation: errors and exit codes, paths, argument parsing and usage, the clock, process running, state v2 with the upgrade check, the lock, recipes v2 with schema and `recipe schema`.
3. Read-only and editing commands: `list`, `status` (batched), `recipe`, `add`, `remove`, `move`, `trust`.
4. The build engine with plain output: parallel fetch, merge, steps, verify, harness, acceptance, reports, handoffs, stop, `continue`, `rollback`, `rebase`, push.
5. The live view, task view, signals and notifications.
6. Release: workflows, `xtask` release helpers, size check, static Linux binaries, smoke test.
7. Documentation, release notes, guide citations, and the removal of TypeScript (FR-026).

The branch merges to main once, after phase 7 (spec Assumptions).

## R26. Guide source citations

**Decision**: The 968 `// debaser:src/<file>.ts:<lines>` citations in 24 guide pages are re-pointed to the Rust sources in phase 7 with the guide tooling's evolve mode, and the drift check (`guide-drift.yml`) must pass before the merge. The pages that describe building debaser (`pages/user/install.adoc:49-53` and others, `README.md:104-111,329-339`, `docs/guide/baseline.yaml:11`) are rewritten for Cargo.

**Rationale**: Citations that point at deleted files would break the drift check and mislead readers.
