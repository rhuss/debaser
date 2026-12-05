---

description: "Task list for porting debaser to Rust"
---

# Tasks: Port debaser to Rust

**Input**: Design documents from `/specs/006-rust-port/`

**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md), [data-model.md](./data-model.md), [contracts/](./contracts/), [quickstart.md](./quickstart.md)

**Tests**: Required. The spec mandates the parity suite (FR-010 to FR-012b), the inventories (FR-012, FR-012a), schema checks (FR-028, SC-010, SC-011) and the measured outcomes (SC-004 to SC-007). Each implementation task that ports a TypeScript module also ports that module's tests (`<module>.test.ts`) as Rust unit tests in the same file (`#[cfg(test)] mod tests`) and updates the module's rows in `docs/test-inventory.md` to `carried` or `dropped` with a reason (R20).

**Organization**: Grouped by user story. The order follows the plan's phases (R25): setup and foundation first, then US1 (plain parity), US2 (live view), US3 (performance), US4 (upgrade break), US6 (recipes), US5 (release), polish.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependency on unfinished tasks)
- **[Story]**: The user story the task belongs to (US1 to US6)

## Path Conventions

- Rust CLI: `crates/debaser/src/`, tests in `crates/debaser/tests/`
- Tooling: `xtask/src/`
- TypeScript reference (until T132): `src/`, `tests/`
- Each TypeScript module `src/<dir>/<name>.ts` maps to `crates/debaser/src/<dir>/<name>.rs` (hyphens become underscores)

## Porting rules (apply to every port task)

- Output must match 0.1.2 byte for byte except for FR-002a. Copy message strings from the TypeScript source verbatim.
- Use `js_round` and `utf16_len` (T017) wherever the TypeScript code uses `Math.round`, `.length` or `padEnd` on display text (R8).
- `--json` structs keep 0.1.2 field order and null-versus-omitted behavior (R9).
- All time reads go through `core::clock` (T014). All child processes go through `proc` (T018).
- Every question goes through `ask::Asker` (T030). Every output goes through `cli::output::Output` (T029), with no direct `print!` in run logic (FR-021, FR-022).
- When a task names the TypeScript file to port, read that file and its test file first.

## Global Constraints

Every task inherits these values. They are copied from the spec and must not be changed by a task.

- Minimum git version: 2.38, as in 0.1.2 (FR-009). Message: `git 2.38 or newer is required (found <v>)`.
- Exit codes: 0 success, 1 usage or precondition, 2 conflict, 3 step fails only on the patched tree, 4 upstream broken, 5 harness out of attempts, 6 acceptance check fails, 129/130/143 ended by SIGHUP/SIGINT/SIGTERM (FR-004).
- Binary size: at most 10 MB (10 × 1024 × 1024 bytes) per platform; CI and the release fail above it (FR-023).
- No full-screen terminal UI framework, no in-process git implementation (FR-024). `git` and `gh` are always run as child processes (FR-009).
- Fetch concurrency: a fixed default of 8 (at least 4 per FR-013), not a user setting; `DEBASER_TEST_FETCH_JOBS` is a test hook only.
- State files: `"version": 2`; a file with no version or version 1 is 0.1.x (FR-017); file names, directory layout and printed paths unchanged (FR-017a).
- Recipe files: `version = 2` required (FR-027); schema `$id` `https://ro14nd.de/debaser/schemas/recipe-2.json`.
- Allowed output differences from 0.1.2: only those of FR-002a (fetch frames, recipe-format output, the `recipe schema` usage line, `--version`, a command named like a JavaScript object property, an ssh fetch that cannot ask on the terminal).
- Toolchain: Rust 1.93.0, edition 2024. Release version: 0.2.0.
- Platforms: linux-amd64, linux-arm64 (static musl), darwin-arm64, darwin-amd64; asset names `debaser-<version>-<os>-<arch>` (FR-025).

## Interfaces

Shared names that tasks define and later tasks use. A task that defines one of these must use exactly this name and signature; a task that consumes one may rely on it. Signatures are Rust; `Result<T>` means `Result<T, crate::core::errors::Error>`.

| Defined in | Interface |
|---|---|
| T013 `core/errors.rs` | `enum Exit { Ok = 0, Usage = 1, Conflict = 2, Step = 3, Upstream = 4, Harness = 5, Acceptance = 6, Hup = 129, Int = 130, Term = 143 }`; `enum Error { Explained { message: String, lines: Vec<String>, exit: Exit }, Usage(String), Io(std::io::Error) }`; `fn report_error(err: &Error, out: &Output)` |
| T014 `core/clock.rs` | `fn now_ms() -> u64`; `fn now_iso() -> String`; `fn monotonic_ms() -> u64`; `fn count_event()` |
| T015 `core/json.rs` | `struct JsNumber(pub f64)` (implements `Serialize`); `fn to_pretty<T: Serialize>(v: &T) -> String`; `fn write_json_atomic<T: Serialize>(path: &Path, v: &T) -> Result<()>` |
| T016 `core/paths.rs` | `type Env = std::collections::BTreeMap<String, String>` (the process environment, captured once in `main` and passed down, so tests can inject one); `fn resolve_dir(dir: Option<&str>, env: &Env, cwd: &Path, common_dir: Option<&Path>) -> Result<PathBuf>`; `struct Paths` with `fn patch_list(&self)`, `local_recipe`, `trust`, `run`, `lock`, `timings`, `manifest`, `work`, `reports`, `latest`, `start_artifact`, each `-> PathBuf` |
| T017 `core/text.rs` | `fn js_round(x: f64) -> i64`; `fn utf16_len(s: &str) -> usize`; `fn pad_end_utf16(s: &str, len: usize) -> String`; `fn clean(s: &str) -> String` |
| T018 `proc/mod.rs` | `struct Cmd` (builder: `new(program)`, `args`, `cwd`, `env`, `stdin`, `timeout`); `fn run(cmd: &Cmd) -> Result<ProcOutput>` with `ProcOutput { code: Option<i32>, signal: Option<i32>, stdout: Vec<u8>, stderr: Vec<u8>, timed_out: bool }`; `fn spawn_group(cmd: &Cmd) -> Result<GroupChild>` with `GroupChild::{wait, kill_group, stdout_lines}`; `fn which(name: &str) -> Option<PathBuf>`; for T100: `struct Canceller` (`new`, `cancel`, `cancelled`) and `fn run_in_group(cmd: &Cmd, cancel: Option<&Canceller>) -> Result<ProcOutput>` (a child run to its end in its own process group, killed by an interruption or the canceller) |
| T019 `proc/interrupt.rs` | `fn on_interrupt(f: Box<dyn FnOnce() + Send>) -> InterruptGuard` (guard removes on drop); `fn install_signal_thread()`; `fn stop_if_interrupted(out: &ProcOutput) -> Result<()>` |
| T020 `git/git.rs` | `fn git(cwd: &Path, args: &[&str]) -> ProcOutput`; `fn must(cwd: &Path, args: &[&str]) -> Result<String>`; `fn rev_parse(cwd: &Path, rev: &str) -> Option<String>`; `fn require_version(cwd: &Path) -> Result<()>`; for T100: `fn fetch_refs(cwd: &Path, from: &str, refspecs: &[&str], cancel: Option<&Canceller>) -> Option<String>` (every fetch: one process group, no `FETCH_HEAD`, no gc or maintenance; `fetch(cwd, from, refspec)` is one refspec of it) |
| T025 `core/patchlist.rs` | `struct PatchList`, `struct Patch`, `struct RetiredPatch`, `enum Source { Branch {..}, Pr {..}, ForkBranch {..} }` (re-exported by `plugins::sources`), `struct AcceptanceCheck`, `struct HarnessCommand`, `enum RebaseMode { All, Conflicting, Off }`; `fn load(dir: &Path) -> Result<Option<PatchList>>` (`None` before the first `add`); `fn save(dir: &Path, list: &PatchList) -> Result<()>` |
| T026 `core/runstate.rs` | `struct RunState` (with `accept_attempts: BTreeMap<String, u32>` at the top level, data-model.md "Run state"), `enum Phase`, `struct PlannedPatch`, `struct Stop { code, snapshot }` (`snapshot` is `git::snapshot::Snapshot`) and `RunState.stop_failure: Option<StopFailure>` (0.1.2's `stopFailure`: set by every stop, kept by `continue`); `RunState.rebased: Option<Vec<RebaseResult>>` (`None` until a rebase phase ran); `fn RunState::merge_cursor(&self) -> usize`; `fn RunState::step(&self) -> Option<&str>`; `fn load_run(dir: &Path) -> Result<Option<RunState>>`; `fn save_run(dir: &Path, run: &RunState) -> Result<()>`; `fn clear_run(dir: &Path) -> Result<()>` |
| T027 `timings/mod.rs` | `type Items = BTreeMap<String, u64>`; `struct Timing { active_ms, items, harness_ms, open }` (kept in the run state) with `tick`, `pause`, `resume`, `start_item`, `end_item(t, key, now_ms, except_ms) -> u64` and `harness_call`, each taking `&mut Timing` and `now_ms: u64`; `enum Command { Build, Rebase }`; `struct History`, `struct HistoryRun`; `fn load_history(dir: &Path) -> History`; `fn record(dir: &Path, run: HistoryRun) -> Result<()>`; `fn history_run(t: &Timing, command: Command, partial: bool, finished_at_iso: String) -> HistoryRun`; `struct Estimate { total_ms: Option<f64>, left_ms: Option<f64>, ahead_ms: Option<f64>, last: Option<HistoryRun> }` and `fn estimate(h: &History, command: Command, planned: &[String], done: &Items, active_ms: u64) -> Estimate` (the 0.1.2 median rules; `f64` because a median can end in .5, so consumers round with `js_round`); `fn harness_median(h: &History, command: Command) -> Option<f64>` |
| T028 `recipes/format.rs` | `struct RecipeFile`, `struct Step`, `struct Dependencies`, `struct Artifact`, `struct PromptOverride { text: Option<String>, file: Option<String> }`, `enum ParserName`, `enum PromptName` |
| T029 `live/events.rs`, `cli/output.rs`, `core/context.rs` | `enum RunEvent { Begin {..}, Stage {..}, Item {..}, Retry {..}, Harness {..}, Log { text: String }, Estimate {..}, End {..} }`; `enum Stage`; `type Sink = Box<dyn Fn(RunEvent) + Send + Sync>`; `fn send(sink: Option<&Sink>, e: RunEvent)` (counts the event for the test clock); `fn signal(ctx: &Context, e: RunEvent)`; `fn activity(sink: Option<&Sink>, call: HarnessRef) -> Option<impl Fn(&str)>` (not counted); `struct Output` (`Clone`) with `fn out(&self, bytes: &[u8])`, `fn err(&self, bytes: &[u8])`, `fn progress(&self, line: &str)`, `fn echo(&self, bytes: &[u8])`; `struct Context { repo, home, dir, list, env, output, asker: Box<dyn Asker>, on_progress, on_echo, on_task, sink: Option<Sink>, color, columns, trust_recipe, offers_trust_recipe }` with `fn progress`, `fn echo`, `fn task`, `fn list_of(&self) -> Result<&PatchList>` and `fn upstream_remote(&self) -> Result<String>` (a view replaces the `on_*` hooks) |
| T030 `ask/mod.rs` | `enum Question { TrustRecipe { repo, path, sha7, text, changed: bool }, ForcePush { branches: Vec<String> }, MovePick { count: usize }, MoveTarget { count: usize }, MoveAnother, ApplyProposal }` with `fn text(&self) -> String` (the 0.1.2 wording); `enum Answer { Yes, No, Number(usize), Finish }`; `trait Asker: Send + Sync { fn ask(&self, q: &Question) -> Result<Answer>; fn ask_logged(&self, q: &Question) -> Result<(Answer, Option<String>)> (the answer as typed, for a verbose view's log; default `None`); fn terminal(&self) -> bool { true } }` |
| T034 `steps/glob.rs` | `struct Glob`; `fn Glob::new(pattern: &str) -> Glob`; `fn Glob::matches(&self, path: &str) -> bool` |
| T037 `recipes/resolve.rs` | `struct Layer { id: String, file: RecipeFile, base_dir: Option<PathBuf> }`; `struct EffectiveRecipe { base, project, steps, dependencies, artifact, temporary_files, prompts, provenance, layers }`; `struct ResolveInput<'a> { patch_list: &'a PatchList, dir: &'a Path, checkout: &'a Path, repo_layer: Option<Layer>, exists: Option<&'a dyn Fn(&str) -> bool> }` (port of `ResolveInput` in `src/recipes/resolve.ts`); `fn resolve_recipe(input: &ResolveInput) -> Result<EffectiveRecipe>` |
| T059 / T098 `git/query.rs` | `struct RepoSnapshot`; `fn RepoSnapshot::load(cwd: &Path) -> Result<RepoSnapshot>` (the `rev-parse` call, "not inside a git repository" outside one; `top_level`, `common_dir`, `git_dir`, `head_ref`); `fn fresh(&self) -> RepoSnapshot` (refs, worktrees and merges read again; for code that changes them); `fn ref_sha(&self, name: &str) -> Option<&str>` (full names under `refs/heads`, `refs/remotes`, `refs/debaser`); `fn commit(&self, rev: &str) -> Option<String>` (any revision, git asked only for what the refs don't answer); `fn branch_exists(&self, name: &str) -> bool`; `fn has_remote(&self, remote: &str) -> bool`; `fn remote_url(&self, remote: &str, push: bool) -> Option<&str>`; `struct Worktree { path: PathBuf, head: Option<String>, branch: Option<String>, locked: bool }` (one `worktree list --porcelain` entry); `fn worktrees(&self) -> &[Worktree]`, `worktree_at`, `checked_out_in`; `fn merge_check(&self, base, commit) -> Result<MergeResult>` (asked once) and `fn merge_checks(&self, base, commits: &[&str])` (one `merge-tree --stdin`, git 2.40+). The command's snapshot is `Context::snapshot()` (set at start by `cli::main`) |
| T061 `run/fetch.rs` | `fn fetch_phase(ctx: &mut Context, run: &mut RunState, jobs: usize) -> Result<()>` (`&mut` because it resolves the run recipe onto the context); for T100: `fn jobs(env: &Env) -> usize` (`DEBASER_TEST_FETCH_JOBS`, else `JOBS = 8`), and the sources' fetch split around their one `git fetch` (`plugins::sources::FetchSpec { from, refspec }`, `parse::fetch_spec`, `parse::fetched_source`; `FetchContext` carries the snapshot for the remotes) |
| T039 `cli/args.rs` | `struct Options { dir: Option<String>, json: bool, verbose: bool, push: bool, rebase: Option<RebaseMode>, in_worktree: bool, trust_recipe: bool, skip_branch: bool, fetch: bool, retired: bool, yes: bool, propose: bool, index: Option<String>, reason: Option<String>, description: Option<String>, pin: Option<String>, upstream: Option<String>, after: Option<String>, before: Option<String>, positionals: Vec<String> }` (the union of the flags in `src/cli/commands/index.ts:110-122`; `index` stays text because `remove` checks it after its other checks, as 0.1.2 does); `fn parse(argv: &[String]) -> Result<(String, Options)>` |
| T068 `report/report.rs`, T069 `report/handoff.rs` | `struct MergeCheck { display, clean: Option<bool>, files }` and `struct Handoff` (defined in `report/handoff.rs`, as in `src/report/handoff.ts`, and re-exported by `report/report.rs`); `struct InstalledArtifact { installed: Option<String>, previous: Option<String> }`; `fn write_report(ctx: &Context, run: &mut RunState, code: Exit, reason: &[String], artifact: Option<&InstalledArtifact>) -> Result<Vec<String>>` (0.1.2's `writeReport`: it saves the fix attributions it works out into the run state and returns the handoff paths a stop prints); `fn write_handoffs(ctx: &Context, run: &RunState, merge_check: &[MergeCheck]) -> Result<Vec<String>>`; `fn last_build_result(reports: &Path) -> Option<serde_json::Value>` (the unwrapped result document) |
| T104 `core/upgrade.rs` | `fn check(dir: &Path) -> Result<()>` |
| T029 `live/events.rs`, `cli/outcome.rs` | `struct Outcome { code: Exit, lines: Vec<String>, brief: Option<Vec<String>>, handoffs: Option<u32>, artifact: Option<String>, json: Option<serde_json::Value>, report: Option<String>, result: Option<serde_json::Value> }` (port of `src/cli/outcome.ts`); `fn end_from_outcome(outcome: &Outcome, report: Option<&Path>, active_ms: Option<u64>) -> RunEvent` (strips `debaser:? ` from the first line, `src/live/events.ts:91`) |
| T030 `ask/mod.rs`, T091 `ask/live.rs` | `struct TerminalAsker` (`TerminalAsker::stdin(out)`; adds Bun `prompt`'s space after `TrustRecipe` and `ForcePush`), `struct NoTerminalAsker { offers_trust_recipe: bool }` (`terminal()` is false), `struct LiveAsker` (`LiveAsker::new(live: Live, inner: Box<dyn Asker>)`; it asks through `Live::ask_with`), each `impl Asker` |
| T073, T090 `cli/commands/mod.rs` | `Command` (re-exports `live::events::BeginCommand`, the commands with a live view; `Command::of(verb)`); `struct Shown` (the live view or the rollback checklist, with the warnings collected from progress; `fn abandon(self)` restores the terminal without a card); `fn start_view(ctx: &mut Context, verb: &Verb, opts: &Options) -> Option<Shown>` (`None` on the plain path); `fn end_view(ctx: &Context, verb: &Verb, view: Option<Shown>, opts: &Options, outcome: Outcome) -> Exit` (`opts` for `--json`, which 0.1.2 kept on its session); `fn fail_view(ctx: &Context, verb: &Verb, view: Option<Shown>, err: &Error) -> bool` (0.1.2's `failView`) |
| T083 `live/width.rs` | `fn width(s: &str) -> usize`; `fn fit(s: &str, room: usize) -> String`; `fn cut(s: &str, room: usize) -> String` |
| T082 `live/term.rs` | `fn sync(on: bool) -> &str`; `fn cursor(show: bool) -> &str`; `enum TabState { On, Error, Off }` and `fn tab_progress(state: TabState, percent: Option<f64>) -> String`; `fn notify(body: &str) -> String`; `fn scroll_region(top: usize, bottom: Option<usize>) -> String`; `fn restore() -> String`; `fn stage_color(stage: Stage) -> &str` |
| T084 `live/render.rs` | `struct FrameOpts { width: usize, now_ms: u64, color: bool, verbose: bool, rows: Option<usize> }` and `fn frame(s: &LiveState, o: &FrameOpts) -> Vec<String>`; `fn card(s: &LiveState, width: usize, color: bool) -> Vec<String>`; `struct OutcomeEnd<'a> { ok, headline: &str, lines: &[String], report: Option<&str> }`, `struct OutcomeOpts<'a> { width, color, command: Option<&str>, took_ms: Option<u64> }` and `fn outcome_card(e: &OutcomeEnd, o: &OutcomeOpts) -> Vec<String>`; `enum TaskState`, `struct TaskLine { id, state, detail, started_ms: u64, ms: Option<u64> }` and `fn task_frame(command: &str, branch: Option<&str>, tasks: &[TaskLine], width: usize, now_ms: u64, color: bool) -> Vec<String>`; `fn done_line(ok: bool, artifact: Option<&str>, width: usize, color: bool) -> Vec<String>`; `fn timeline(s: &LiveState, width: usize, color: bool, now_ms: Option<u64>) -> Timeline`; `fn clock(ms: f64) -> String`; `fn spinner(now_ms: f64) -> &str`; `fn problems(s: &LiveState) -> bool` |
| T085 `live/state.rs` | `struct LiveState`; `fn apply(state: &LiveState, event: &RunEvent, now_ms: u64) -> LiveState`; `fn initial() -> LiveState`; `fn rebase_item(r: &RebaseResult, ms: Option<u64>) -> RunEvent` and `fn rebase_summary(results: &[RebaseResult]) -> String` (moved here from `run/rebase_phase.rs`); for T090: `struct Planning`, `fn planned_keys`, `fn live_estimate(run, list, steps, history, &Planning) -> Estimate`, `fn stages_of(run, after_build: bool, rebasing: Option<bool>) -> Vec<Stage>`, `struct FromRun` and `fn from_run(run, list, steps, &FromRun) -> Vec<RunEvent>` |
| T086 `live/screen.rs` | `struct ScreenIo { write: Box<dyn FnMut(&str) + Send>, rows: Box<dyn Fn() -> usize + Send>, cols: Box<dyn Fn() -> usize + Send> }`; `struct Screen` with `fn new(io: ScreenIo, verbose: bool)`, `draw(&mut self, lines: &[String])`, `room`, `log`, `keep`, `suspend`, `resume`, `finish(&mut self, card: &[String])`, `restore(&self) -> String` |
| T087 `live/view.rs` | `struct View` (`new(ViewOptions)`, `event(&mut self, e, at: Option<u64>)`, `tick`, `resized`, `ask(&mut self, question: &str)`, `answered(&mut self, answer: Option<&str>)`, `finish(&mut self, e) -> Result<(), String>`, `pinned`); `fn pinned(verbose, rows) -> bool`; `fn plain(e) -> Vec<String>`; `fn restore_text(pinned_rows: Option<usize>) -> String`; `fn fallback(e, pinned_rows: Option<usize>) -> String`; `fn end_card(e, &OutcomeOpts) -> Vec<String>`; `enum ToView { Event, Ask, Answered, Finish }`; `struct Shared` (`write`, `take_over`); `fn serve(rx, Serve, make)`; `type Writer`; `fn stdout_writer() -> Writer` (the only raw terminal writer, FR-021); `fn winsize() -> Option<(u16, u16)>`; `fn terminal_size() -> (rows, cols)`; `const FRAME_MS: u64 = 100` |
| T088 `live/live.rs` | `struct LiveOptions { command: BeginCommand, verbose: bool, color: bool }` (terminal size is read by the view itself); `struct Live` (`Clone`); `fn Live::start(opts: LiveOptions) -> Live` (`start_with(opts, LiveIo)` for tests, and `inline(opts, InlineIo)` in unit tests only); `fn Live::sink(&self) -> Sink`; `fn Live::send(&self, e: RunEvent)`; `fn Live::received(&self) -> Option<RunEvent>`; `fn Live::ask_with<T>(&self, question: &str, ask: impl FnOnce() -> (T, Option<String>)) -> T`; `fn Live::finish(self, end: RunEvent) -> bool`; `fn Live::abandon(self)` |
| T089 `live/task_view.rs` | `struct TaskViewOptions { write, rows, cols, color, command, branch, now, hooks, frames }`; `struct TaskView` (`Clone`) with `start(command, branch, color)` (on standard output, restore registered), `new`, `task(&self, id, state: core::context::TaskState, detail: &str)`, `finish(&self, e: &RunEvent)`, `abandon(self)` |
| T090 `run/live.rs` | `fn begin(ctx, run, stages: Vec<Stage>) -> Result<()>`; `fn fetched(ctx, run: &mut RunState, patches: Option<usize>) -> Result<()>`; `fn send_estimate(ctx, run: &mut RunState) -> Result<()>`; `fn replay(ctx, run, command: BeginCommand) -> Result<()>`; `fn stages_for(ctx, run, rebasing: bool) -> Vec<Stage>`; `fn upstream_of`, `patch_links`, `step_links` (the timing history is kept on `Context.live_history`) |

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: The Cargo workspace beside the TypeScript tree, building and checked in CI.

- [x] T001 Create the Cargo workspace in `Cargo.toml`:
  - members `crates/debaser` and `xtask`
  - `[workspace.package]` with `version = "0.2.0"`, `edition = "2024"`, `rust-version = "1.93"`, `license = "MIT"` (moved from `package.json`, matching `LICENSE`)
  - `[profile.release]` with `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`

  Also create `rust-toolchain.toml` pinning `1.93.0`, with components `rustfmt` and `clippy` and targets `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, `aarch64-apple-darwin` and `x86_64-apple-darwin`.
- [x] T002 Create `crates/debaser/Cargo.toml` with:
  - runtime deps: `serde` (derive), `serde_json` (`preserve_order`), `toml`, `sha2`, `libc`, `signal-hook`, `unicode-width`, `unicode-segmentation`, `regex-lite`
  - an optional `schemars` dep behind the feature `schema = ["dep:schemars"]`
  - dev-deps `jsonschema`, `vt100`
  - a `[[test]] name = "parity"` with `harness = false`

  Create `crates/debaser/src/main.rs`, which calls `debaser::cli::main()` and exits with its code, and `crates/debaser/src/lib.rs`, which declares the module tree from plan.md (`cli`, `core`, `proc`, `git`, `github`, `plugins`, `recipes`, `run`, `steps`, `harness`, `report`, `timings`, `views`, `ask`, `live`) with empty `mod.rs` files.
- [x] T003 Create `xtask/Cargo.toml` (depends on `debaser` with feature `schema`, `serde_json`, `sha2`) and `xtask/src/main.rs` with a subcommand dispatcher: `schema`, `size-check`, `inventory`, `parity`, `release`. Add the cargo alias `xtask = "run --quiet --package xtask --"` in `.cargo/config.toml`.
- [x] T004 [P] Add `/target` to `.gitignore` and create `rustfmt.toml` (`max_width = 120`). Add workspace lint settings in `Cargo.toml` (`[workspace.lints.clippy]` with `all = "warn"`).
- [x] T005 [P] Implement `cargo xtask size-check <binary> [--limit-mb 10]` in `xtask/src/size_check.rs`, with the exact messages of contracts/release.md: `<binary>: <size> MB (limit 10 MB)` with exit 0, or `<binary> is <size> MB, over the limit of 10 MB` with exit 1, where 10 MB is `10 * 1024 * 1024` bytes. Add unit tests for both cases.
- [x] T006 Add a `rust` job to `.github/workflows/ci.yml` on `ubuntu-latest` and `macos-latest`. It runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --release` and `cargo xtask size-check target/release/debaser`. Keep the existing Bun job unchanged.

**Checkpoint**: `cargo build` produces an empty `debaser` binary, and CI runs both the Bun and the Rust jobs.

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Test hooks in TypeScript, the inventory, the Rust core every command needs, and the parity harness. No user story starts before this phase is done.

### TypeScript test hooks and reference data (freeze setup, R17)

- [x] T007 Add `src/core/clock.ts` to the TypeScript tree.
  - It exports `now(): Date` and `monotonic(): number`. With `DEBASER_TEST_CLOCK=<epoch-ms>` set, both return `start + step × events`, where `step` comes from `DEBASER_TEST_CLOCK_STEP` (default 1000) and `events` is a counter that `src/live/events.ts` `signal()` increments for each run event. Unset, they return the real time.
  - Route every time read through it: `ctx.now` in `src/cli/main.ts`, `src/core/lock.ts:45`, `src/live/live.ts:187`, `src/live/worker.ts:53`, and the `performance.now` calls in `src/harness/invoke.ts:119`, `src/run/accept.ts:176` and `src/rebase/rebase.ts:455,707`.
  - Add `src/core/clock.test.ts`: an unset hook returns the real time, and a set hook advances only per event.
- [x] T008 Add `DEBASER_TEST_FRAMES=events` to `src/live/worker.ts` and `src/live/live.ts`: no `setInterval` ticks, no 100 ms redraw throttle, and a draw after every event and at finish. Add a test in `src/live/live.test.ts` showing that the hook draws exactly once per event.
- [x] T009 [P] Write `scripts/gen-corpora.ts`, a temporary script that T132 removes. It writes two files:
  - `crates/debaser/tests/data/width-corpus.json`: `[{text, width}]` from `Bun.stringWidth`, covering ASCII, CJK, emoji, ZWJ sequences, variation selectors, combining marks, SGR sequences and OSC 8 links.
  - `crates/debaser/tests/data/glob-corpus.json`: `[{pattern, path, matches}]` from `Bun.Glob`, covering `*`, `**`, `?`, `[...]` and `{a,b}`.

  Run the script and commit both files.
- [x] T010 [P] Implement `cargo xtask inventory init` in `xtask/src/inventory.rs`. It scans `src/`, `tests/` and `scripts/` for `*.test.ts` and extracts every `test("…")` and `test.skipIf(...)("…")` title. It writes `docs/test-inventory.md` as the table of contracts/parity.md, with reference `<file> :: <title>` and status `pending`. Run it and commit the generated file.
- [x] T011 Implement `cargo xtask inventory check [--allow-pending]` in `xtask/src/inventory.rs`, for both `docs/test-inventory.md` and `docs/behavior-contract.md`, following contracts/parity.md "Inventories":
  - the status must be `carried`, `dropped` or (only with `--allow-pending`) `pending`
  - each carried target must exist, either in `cargo test --workspace -- --list` or as a `parity:<id>` scenario file, with `+` joining several targets
  - each dropped row needs a reason
  - while `src/` exists, every TypeScript test needs a row

  Add unit tests. Add `cargo xtask inventory check --allow-pending` to the CI `rust` job.
- [x] T012 [P] Add the section "Fixes to 0.1.x during the Rust port" to `docs/release.md` (FR-012b): every 0.1.x fix released while this feature is open adds a parity scenario under `crates/debaser/tests/parity/scenarios/fix-<topic>.toml`, recorded from the fixed TypeScript build and listed in `enabled.txt` once the Rust side passes. Add the same rule as a checkbox to `.github/pull_request_template.md` (create it if missing).

### Rust core

- [x] T013 [P] Port `src/core/errors.ts` to `crates/debaser/src/core/errors.rs`:
  - an `Exit` enum (0 success, 1 usage or precondition, 2 conflict, 3 step, 4 upstream, 5 harness, 6 acceptance, 129 SIGHUP, 130 SIGINT, 143 SIGTERM)
  - `Explained {message, lines}` and `Usage` error types
  - `report_error(&Error, &mut Output)`, which prints `debaser: <message>` plus the explanation lines exactly as `src/cli/main.ts:105`
- [x] T014 [P] Implement `crates/debaser/src/core/clock.rs` with the semantics of T007: `now_ms()`, `now_iso()` (UTC `YYYY-MM-DDTHH:MM:SS.mmmZ` formatted by hand from epoch milliseconds) and `monotonic_ms()`. The event counter is incremented by the event emitter (T029). Unit tests cover ISO formatting, including leap years, and the hook.
- [x] T015 [P] Implement `crates/debaser/src/core/json.rs`:
  - `JsNumber`, which formats like JavaScript `Number.toString` (`3`, not `3.0`; `0.1`; exponent forms)
  - `to_pretty(&T) -> String`, matching `JSON.stringify(v, null, 2)` plus `\n`
  - `write_json_atomic(path, &T)`, which writes `<path>.tmp-<pid>` and renames it over `path`

  Unit tests compare against strings produced by JavaScript.
- [x] T016 [P] Port `src/core/paths.ts` to `crates/debaser/src/core/paths.rs`: `resolve_dir` (`--dir` > `DEBASER_DIR` > `<git-common-dir>/debaser`, relative paths taken from the cwd) and every path in the `paths` table, including `lock`, `work/artifact.start` and `reports/latest`. Port the tests in `src/core/paths.test.ts`.
- [x] T017 [P] Implement `crates/debaser/src/core/text.rs`: `js_round(f64) -> i64` (.5 toward positive infinity), `utf16_len(&str)`, `pad_end_utf16(&str, usize)`, and `clean()`, which strips escapes and turns control characters into spaces (`src/live/render.ts:43-45`). Add unit tests.
- [x] T018 Implement `crates/debaser/src/proc/mod.rs` (R5):
  - `run(cmd) -> ProcOutput {code, signal, stdout, stderr, timed_out}` with optional timeout, cwd, env and stdin (named `ProcOutput` so it never clashes with `cli::output::Output`)
  - `spawn_group(cmd)`, which uses `process_group(0)` and returns a handle with `kill_group()` (via `libc::killpg`) and streaming stdout and stderr
  - `which(name)` over `PATH`

  Add unit tests: a timeout kills the whole group, and environment variables reach the child.
- [x] T019 Implement `crates/debaser/src/proc/interrupt.rs` (R7):
  - a global cleanup registry, `on_interrupt(Box<dyn FnOnce()>) -> Guard`, run newest first
  - a `signal-hook` thread that maps SIGINT to 130, SIGTERM to 143 and SIGHUP to 129, runs the cleanups and exits
  - `stop_if_interrupted(&ProcOutput)`, with the rules of `src/git/git.ts:31`: signal SIGINT, SIGTERM or SIGHUP, or exit 130 or 143, counts as an interrupt, and a timeout does not
  - a panic hook that runs the terminal-restore cleanup

  Add `crates/debaser/tests/signals.rs` with a fixture binary mode that checks the exit codes.
- [x] T020 Port the git runner of `src/git/git.ts` to `crates/debaser/src/git/git.rs`:
  - `git(cwd, args)`, `must`, `rev_parse`
  - `fetch` and `fetch_remote` with a 900 s timeout plus `GIT_TERMINAL_PROMPT=0` and `GIT_HTTP_LOW_SPEED_*`
  - `push` and `ls_remote`
  - the version check: minimum 2.38, message `git 2.38 or newer is required (found <v>)`, run where 0.1.2 runs it (the locking commands, `build`, the rebase phase)
  - `interrupt` wiring to T019

  Port `src/git/git.test.ts`.
- [x] T021 [P] Port `src/git/refs.ts` (`update-ref --stdin`), `src/git/remotes.ts` (push URL, remote targets, `withoutCredentials`), `src/git/worktree.ts`, `src/git/index.ts` and `src/git/merge.ts` to `crates/debaser/src/git/{refs,remotes,worktree,index,merge}.rs`, with their tests.
- [x] T022 [P] Port `src/git/snapshot.ts` to `crates/debaser/src/git/snapshot.rs`. A file's hash is the first 16 hex digits of its SHA-256, or `missing` or `other` (data-model.md Snapshot). Port `src/git/rebase.ts` (the git-level rebase helpers and `ssh -G`) to `crates/debaser/src/git/rebase.rs`.
- [x] T023 [P] Port `src/github/gh.ts` to `crates/debaser/src/github/gh.rs`:
  - locate `gh` with `proc::which`
  - run `gh pr view <n> --repo <r> --json state,title,body,mergeCommit,headRepositoryOwner,headRepository,headRefName,url` with a 60 s timeout and `GH_PROMPT_DISABLED=1`
  - cache results per command, and return `None` on any failure
- [x] T024 [P] Port `src/core/lock.ts` to `crates/debaser/src/core/lock.rs`, keeping the 0.1.2 content `{pid, command, startedAt}` with no version:
  - create the file with `O_EXCL`
  - when it exists, wait up to 20×25 ms for the holder's JSON
  - a file with no JSON that is younger than 2 s means "another command is starting"
  - a live holder (`kill(pid, 0)`, with EPERM counting as alive) is refused
  - a dead holder's lock is taken over, with up to 3 tries
  - release on drop and through the interrupt registry

  Port `src/core/lock.test.ts`.
- [x] T025 Implement the patch list v2 in `crates/debaser/src/core/patchlist.rs`, following data-model.md "Patch list":
  - `$schema` (written as `https://ro14nd.de/debaser/schemas/patches-2.json`), `version: 2`, `upstream {repo, remote, branch}`, `branch`, `base_recipe?`, `rebase?` (`all` | `conflicting` | `off`), `harness? {command, kind?, timeout_seconds?, attempts?, tasks?}`, `tree?`, `patches`, `retired`
  - `Source` tagged by `kind` (`branch {name}`, `pr {repo, number}`, `fork-branch {repo | url, branch}`)
  - `Patch {source, description, added, pin?, acceptance? {run, exit?, match?, timeout?}}`, and `RetiredPatch` adding `retired` and `reason`
  - the validation of `src/core/patchlist.ts:112-167` with its wording under v2 names: `upstream.repo must be owner/repo`, `branch must differ from upstream.branch`, `harness.kind must be one of …`, and so on
  - `load`, plus `save` via `write_json_atomic`
  - `#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]` with doc comments and examples on every field

  Port `src/core/patchlist.test.ts`, dropping the tests that pin 0.1.x format details, with a reason.
- [x] T026 [P] Implement the run state v2 in `crates/debaser/src/core/runstate.rs`, following data-model.md "Run state":
  - fields `version: 2`, `command`, `started_at`, `report_dir`, `start {tip, head, branch, artifact, tree}`, `upstream {ref, tip}`, `push`, `plan`, `merged`, `events`, `conflicts`, `fixes`, `acceptance`, `stop {code, snapshot, failure?}`, `harness {calls, current?, uses}`, `timing`, `rebased`
  - `Phase` tagged by `name`: `rebase {targets, cursor, stop}`, `merge {cursor}`, `verify {step, attempts}`, `accept {cursor, attempts}`, `report`, `rollback`
  - `load_run`, `save_run` (atomic) and `clear_run`
- [x] T027 [P] Port `src/timings/timings.ts` to `crates/debaser/src/timings/mod.rs` with v2 `{version: 2, runs: [{command, finished_at, partial, active_ms, items, harness_ms}]}`, at most 20 runs, the 0.1.2 median and estimate rules, and an atomic write. Port `src/timings/timings.test.ts` (16 tests).
- [x] T028 Implement the recipe v2 types in `crates/debaser/src/recipes/format.rs`, following contracts/recipe-v2.md "Keys":
  - every key, with the stated types and with `deny_unknown_fields`
  - `version` required and equal to `2`
  - `steps[].name` and `steps[].run` required
  - `parser` one of `bun-test`, `tsc`, `cargo-test`, `generic`
  - `timeout` a positive number of seconds
  - `prompts.<name>` one of `conflict`, `check`, `acceptance`, `rebase_conflict`, `rebase_check`, `handoff`, with exactly one of `text` and `file`
  - doc comments and `#[schemars(example = …)]` on every field, behind the `schema` feature
- [x] T029 Implement the run events and the output sink.
  - `crates/debaser/src/live/events.rs`: `RunEvent` with the variants and fields of data-model.md "Run event", `Stage`, `signal()` (which increments the clock's event counter) and `end_from_outcome()` (which strips `debaser:? ` as `src/live/events.ts:91` does).
  - `crates/debaser/src/cli/output.rs`: `Output`, the single writer for stdout and stderr, with the plain sink (progress goes to stderr as `debaser: <line>\n`, child echo to stderr raw, outcome lines to stdout).
  - `crates/debaser/src/core/context.rs`: `Context {dir, repo, env, now, progress, echo, sink, asker, task}`, ported from `src/core/context.ts`.
- [x] T030 [P] Implement `crates/debaser/src/ask/mod.rs`:
  - `Question` with the variants of data-model.md "Question": `TrustRecipe`, `ForcePush`, `MovePick`, `MoveTarget`, `MoveAnother`, `ApplyProposal`
  - `Answer` and the `Asker` trait
  - a `TerminalAsker`, which uses a line reader that keeps signals working, as `src/cli/lines.ts` does
  - a `NoTerminalAsker`, which refuses with the 0.1.2 hints

  Port `src/cli/lines.test.ts`.
- [x] T031 [P] Port the source plugins `src/plugins/sources/{types,registry,parse,github,pr,fork-branch,branch}.ts` to `crates/debaser/src/plugins/sources/`:
  - the parse order `pr`, `fork_branch`, `branch`
  - `display`, `slug`, `private_ref` (`refs/debaser/<repo>/pull/<n>`, `refs/debaser/<where>/heads/<b>`), `fetch`, `head_repository` and `link`
  - `DEBASER_GITHUB` replacing `https://github.com`

  Port their tests.
- [x] T032 [P] Port the harness adapters `src/plugins/harness/{types,registry,json,claude,codex,pi,opencode,plain}.ts` to `crates/debaser/src/plugins/harness/`: `HarnessAdapter {kind, args, parser}` and the JSONL stream parsers with usage and failure detection. Port `src/plugins/harness/adapters.test.ts`.
- [x] T033 [P] Port the failure parsers `src/plugins/parsers/{types,registry,bun-test,tsc,cargo-test,generic}.ts` to `crates/debaser/src/plugins/parsers/` using `regex-lite`, with `for_step()` falling back to `generic`. Port their tests.
- [x] T034 [P] Implement `crates/debaser/src/steps/glob.rs`, a matcher supporting `*`, `**`, `?`, `[...]` and `{a,b}` (R22). Add a test that checks every entry of `tests/data/glob-corpus.json`.
- [x] T035 Implement recipe validation in `crates/debaser/src/recipes/validate.rs`, with the messages of the contracts/recipe-v2.md "Error messages" table:
  - TOML syntax errors with `<file>:<line>:<col>`, from `toml` spans
  - unknown keys with `did you mean <closest>?` when the edit distance is at most 2 (a hand-written Levenshtein)
  - wrong types and missing required keys
  - a missing `version` gives the 0.1.x message, and `version` above 2 gives the newer message
  - keys allowed only in certain layers
  - the `see debaser recipe schema` hint lines

  Add one unit test per table row.
- [x] T036 [P] Rewrite the four built-in recipes in v2 as `crates/debaser/src/recipes/builtin/{bun-ts,rust-cargo,rtk-ai-rtk,tals-corgi}.toml`, using the 0.1.2 files in `src/recipes/builtin/` and the mapping in research.md R10.
  - Base recipes set `name` and `detect_files`. Project recipes set `repository`.
  - Keep every step, command and order.

  Embed them in `crates/debaser/src/recipes/builtin/mod.rs` with `include_str!`.
- [x] T037 Port `src/recipes/resolve.ts`, `src/recipes/load.ts` and the merge logic to `crates/debaser/src/recipes/{resolve,load,merge}.rs`:
  - the layers `base:<name>`, `project:<owner/repo>`, `repo:.debaser/recipe.toml@<sha7>` and `local`
  - the base choice order of contracts/recipe-v2.md "Choosing the base", with the refusal wording using `base_recipe`
  - the merge rules: steps merge by name with `before`/`after`, `replace_steps`, `dependencies` and `artifact` merge key by key, `temporary_files` are combined, and an empty `after_install` turns off an inherited one
  - provenance under v2 paths
  - `prompts.<name>.file` read relative to the recipe file

  Port `src/recipes/resolve.test.ts` (11 tests), rewriting the recipes in them in v2.
- [x] T038 [P] Port `src/recipes/trust.ts` to `crates/debaser/src/recipes/trust.rs` with `trust.json` v2 `{version: 2, trusted: {<owner/repo>: {sha256, trusted_at}}}`. The hash is SHA-256 over the raw `.debaser/recipe.toml` text, then `\0<path>\0<content>` for each sorted `prompts.<name>.file`. Also port `read_repo_recipe` (`git show <tip>:.debaser/recipe.toml`) and the trust question through `Asker`.
- [x] T039 Port `src/cli/args.ts`, `src/cli/usage.ts` and `src/cli/main.ts` to `crates/debaser/src/cli/{args,usage,main}.rs`.
  - Copy the exact usage text, plus the `recipe schema` line after `recipe [--json]` (contracts/recipe-v2.md).
  - The global `--dir` accepts `--x v` and `--x=v`. `--version`/`-V` prints `debaser <version>\n` from `env!("CARGO_PKG_VERSION")`. `help`, `--help` and `-h` print to stdout with exit 0. No command prints usage to stderr with exit 1.
  - Keep the per-verb option whitelist of `src/cli/commands/index.ts:110-122`.
  - Commands that take the lock: `add`, `remove`, `move`, `build`, `rebase`, `continue`, `rollback`, `trust`.
  - Port the CLI parsing tests.
- [x] T040 [P] Port `src/core/order.ts`, `src/core/tree.ts` and `src/views/config.ts` to `crates/debaser/src/core/{order,tree}.rs` and `crates/debaser/src/views/config.rs`, with `BuildDirectory {path, recorded, exists, ours, in_place, branch, modified}`. Port `src/core/order.test.ts` (17 tests).
- [x] T041 Implement `cargo xtask lint` in `xtask/src/lint.rs` and add it to the CI `rust` job. It fails when:
  - `print!`, `println!`, `eprint!`, `eprintln!`, `std::io::stdout` or `std::io::stderr` appear in `crates/debaser/src/` outside `cli/output.rs`, `live/view.rs`, `live/live.rs` and `live/task_view.rs` (FR-021)
  - `std::io::stdin` or `read_line` appear outside `ask/` (FR-022)
  - `Cargo.lock` contains any of `ratatui`, `crossterm`, `termion`, `cursive`, `git2`, `gix`, `libgit2-sys` (FR-024)

  Add unit tests with small fixture trees.

### Parity harness (R18, contracts/parity.md)

- [x] T042 Port `tests/support/world.ts` to `crates/debaser/tests/support/world.rs`:
  - a scratch root per test
  - bare repos `<root>/github/acme/widget.git` and `me/widget.git`, a seeded base commit, and a clone with remotes `upstream` and `origin`
  - `DEBASER_GITHUB=file://<root>/github` and `DEBASER_DIR=""`
  - `GIT_AUTHOR_DATE` and `GIT_COMMITTER_DATE` derived from the scenario clock
  - setup actions: `pull_request`, `own_pull_request`, `fork_branch`, `own_branch`, `upstream_moves`, `stub_gh`, `no_gh`, `stub_harness` (`take_theirs`, `fix_broken`, `claude_stream`, `keep_args`, `argv`), `stub_steps`, `break_step`, `remote_delay`, `interrupt_after`, `repo_recipe` (commits `.debaser/recipe.toml` to upstream: the `v1` text for the reference binary's world, the `v2` text for the Rust binary's world)

  No helper writes debaser state files.
- [x] T043 [P] Implement `crates/debaser/tests/support/pty.rs` (open a pseudo-terminal with `libc::openpty` at the given cols and rows, run the binary attached to it, feed answers, collect raw bytes) and `crates/debaser/tests/support/mask.rs`, which applies the four masking steps of contracts/parity.md "Masking" in order. Add unit tests for the masks.
- [x] T044 Implement the parity runner in `crates/debaser/tests/parity.rs` (custom harness):
  - load `tests/parity/scenarios/*.toml` with the format of contracts/parity.md
  - pick `recipe.v1` for the reference binary and `recipe.v2` for the Rust binary
  - record per run: stdout, stderr, exit code, `report.md`, handoff, fix and prompt `.md` files, the set of log paths, and the pty bytes plus the final `vt100` screen
  - modes: compare (`DEBASER_PARITY_REFERENCE`) and check (`tests/parity/expected/`)
  - the allowed differences `fetch-frames`, `recipe-format`, `usage` and `version`, as named exceptions
  - `[recipe]` written as the local recipe for both binaries; a scenario with `[repo_recipe]` must carry `tags = ["recipe-format"]` or the runner rejects it, and its output is compared after masking 7 to 40 digit hex ids as `<SHA>` and removing the recipe text shown by the trust prompt (contracts/parity.md "Scenario file")
  - set `DEBASER_TEST_FRAMES=events`, `DEBASER_TEST_CLOCK` and `DEBASER_TEST_FETCH_JOBS=1` for every run
  - name filtering, and readable diffs
  - `crates/debaser/tests/parity/enabled.txt`: one scenario id per line. Compare and check modes run only listed scenarios unless `DEBASER_PARITY_ALL=1`; the runner fails when a listed id has no scenario file. Each story's final parity task adds its scenario ids, so CI stays green while the port proceeds
  - pty resize: a run step may carry `resize = [{ after_event = <n>, cols = <c>, rows = <r> }]`; the runner applies `TIOCSWINSZ` and sends `SIGWINCH` after the n-th event
- [x] T045 [P] Implement `cargo xtask parity record --reference <binary> [--filter <id>]` in `xtask/src/parity.rs`. It writes `crates/debaser/tests/parity/expected/<id>/<n>.{stdout,stderr,code,report.md,pty,files}`.
- [x] T046 Add `crates/debaser/tests/parity/scenarios/selfcheck.toml` (add a PR, then build). Run compare mode with the TypeScript binary as both reference and subject (`DEBASER_PARITY_ALL=1`): the runner must report no differences on two consecutive runs. This proves the hooks make output deterministic. Add the TypeScript parity compare step to `.github/workflows/ci.yml` (`bun run build`, then `DEBASER_PARITY_REFERENCE=dist/debaser cargo test --test parity`), which runs only the scenarios in `enabled.txt` (empty at this point).

**Checkpoint**: The foundation compiles. TypeScript-against-TypeScript parity is stable. Story work can start.

---

## Phase 3: User Story 1 - Same tool, small download (Priority: P1) 🎯 MVP

**Goal**: Every command gives 0.1.2's plain output, `--json`, files and exit codes, without the live view.

**Independent Test**: The parity suite in compare mode passes for every non-terminal scenario.

### Parity scenarios for User Story 1

Write each scenario file, then record its expected results from TypeScript with T045. In every scenario's `covers`, list the `docs/behavior-contract.md` rows it covers.

- [x] T047 [P] [US1] Scenarios for the CLI surface in `crates/debaser/tests/parity/scenarios/cli-*.toml`: `--version`, `-V`, `--help`, `help`, no command, an unknown command, an unknown option, a missing argument, `--dir` in both forms, and `DEBASER_DIR`.
- [x] T048 [P] [US1] Scenarios for patch list editing in `crates/debaser/tests/parity/scenarios/patches-*.toml`:
  - `add` for every source form in the usage text (123, #123, owner/repo#12, a PR URL, owner/repo:branch, a tree URL, `<git url>#branch=<name>`, a local branch), with `--pin`, `--upstream`, `--description`, `--after` and `--before`
  - `remove` by source and with `--index`, plus the bare-number hint
  - `move` with `--after` and `--before`, with numbered answers, and with `--propose`, `--yes` and `--fetch`
  - `list` with `--retired`, `--verbose` and `--json`
  - an empty patch list for `list`, `list --json` and `move`
- [x] T049 [P] [US1] Scenarios for `status` and `status --json` in `crates/debaser/tests/parity/scenarios/status-*.toml`: an empty patch list, clean, upstream moved, conflicting patch, merged PR, pinned patch, own branch to rebase, while a run is stopped, and while another command holds the lock.
- [x] T050 [P] [US1] Scenarios for successful builds in `crates/debaser/tests/parity/scenarios/build-*.toml`:
  - a PR, a fork branch and an own branch
  - `--json`, `--in-worktree`, `--push`, `--rebase all|conflicting|off`
  - an install step with dependency triggers
  - an artifact install and an after-install command
  - recipe steps that read `DEBASER_MANIFEST`
  - an empty patch list (upstream only)
  - a step that writes bytes that are not valid UTF-8 to its output (plain output passes them through unchanged)
- [x] T051 [P] [US1] Scenarios for stops in `crates/debaser/tests/parity/scenarios/stop-*.toml`:
  - a conflict without a harness (exit 2, log path, prompt file)
  - a step failing only on the patched tree (3)
  - upstream broken (4)
  - the harness running out of attempts (5)
  - a failing acceptance check (6)
  - each followed by `continue` and by `rollback`
- [x] T052 [P] [US1] Scenarios for harness runs in `crates/debaser/tests/parity/scenarios/harness-*.toml`: conflict resolved by the harness, check fixed by the harness, a Claude stream with token usage, rerere replay, handoff files, and verification failures.
- [x] T053 [P] [US1] Scenarios for `rebase` in `crates/debaser/tests/parity/scenarios/rebase-*.toml`: `rebase`, `rebase --skip-branch`, `continue --skip-branch`, a force-push question answered yes and no, a refused push, and pending branches in worktrees.
- [x] T054 [P] [US1] Scenarios for preconditions in `crates/debaser/tests/parity/scenarios/precondition-*.toml`: `gh` missing, `git` too old (via a wrapper reporting 2.37), not a git repository, an untrusted repository recipe without a terminal (the `--trust-recipe` hint; uses `[repo_recipe]` and `tags = ["recipe-format"]`), a locked directory, and a modified build directory.

### Implementation for User Story 1

- [x] T055 [US1] Port `src/views/list.ts` and `src/cli/commands/list.ts` to `crates/debaser/src/views/list.rs` and `crates/debaser/src/cli/commands/list.rs`. Keep the `list --json` shape `{config, upstream, branch, patches: [Patch + {display, hasCheck}], retired: [RetiredPatch + {display}]}` with the 0.1.2 key names.
- [x] T056 [US1] Port `src/cli/commands/add.ts` and `src/cli/commands/remove.ts` to `crates/debaser/src/cli/commands/{add,remove}.rs`: dates via `clock::now_iso()[..10]`, `--index` handling, and the bare-number hint.
- [x] T057 [US1] Port `src/cli/commands/move.ts`, `src/run/propose.ts` and `src/views/propose.ts` to `crates/debaser/src/cli/commands/move_cmd.rs`, `crates/debaser/src/run/propose.rs` and `crates/debaser/src/views/propose.rs`. The numbered prompts use `Question::MovePick`, `MoveTarget` and `MoveAnother`, the proposal uses `ApplyProposal`, and the list and proposal are printed through `Output`. Keep the 0.1.2 wording, including `answer a number from 1 to n`.
- [x] T058 [US1] Port `src/cli/commands/trust.ts` to `crates/debaser/src/cli/commands/trust.rs`, asking through `Question::TrustRecipe`.
- [x] T059 [US1] Port `src/views/status.ts`, `src/cli/commands/status.ts` and `src/report/order-note.ts` to `crates/debaser/src/views/status.rs`, `crates/debaser/src/cli/commands/status.rs` and `crates/debaser/src/report/order_note.rs`. Keep the `status --json` shape `{config, run, running, upstream {name, tip, newCommitsSinceBuild}, patches: [{display, pr, pinned, merges, conflicts, rebase, rebaseDetail, behind, checks, acceptance}], note}`. Use the repository query API that T098 and T099 later batch: add `crates/debaser/src/git/query.rs` with per-call implementations now.
- [x] T060 [US1] Port `src/run/common.ts`, `src/run/preflight.ts`, `src/run/known.ts` and `src/run/where.ts` to `crates/debaser/src/run/`:
  - report directory names `YYYYMMDD-HHMMSS[-n]` from `clock::now_iso()`
  - `save` with timings ticks, and `ask` with timings paused
  - preflight checks with 0.1.2 wording
- [x] T061 [US1] Port `src/run/fetch.ts` and the fetch part of `src/run/build.ts` to `crates/debaser/src/run/fetch.rs`:
  - fetch upstream, then load the run recipe from the upstream tip
  - fetch patches through a coordinator that buffers each patch's notes, warnings and result, and releases them in patch-list order
  - concurrency is 1 in this task (T100 adds the pool)
  - the pinned-commit fallback with `warning: <msg>; using the pinned commit`
  - the failure text `nothing was reset; fix the source or remove the patch, then build`
- [x] T062 [US1] Port `src/run/mergeloop.ts`, `src/run/harness-merge.ts` and `src/run/harness-common.ts` to `crates/debaser/src/run/{mergeloop,harness_merge,harness_common}.rs`: merges, conflict records `{patch, files, by}`, and rerere replay.
- [x] T063 [P] [US1] Port `src/steps/{commands,run,install,isolated,attribute}.ts` and `src/run/leftover.ts` to `crates/debaser/src/steps/` and `crates/debaser/src/run/leftover.rs`:
  - `{artifact}`, `{root}` and `{tests}` filling (v2 placeholder `{artifact}`)
  - step logs at the 0.1.2 paths (`steps/<step>.log`, `-flaky-N`, `-failed-N`)
  - the dependency step re-run rules (`when_changed`, `marker`)
  - the `<absolute-git-dir>/debaser-installed` stamp
  - isolated worktrees, build-drift and build-clash attribution
  - temporary-file matching via T034 plus the built-in `.bun-build` pattern

  Port their tests.
- [x] T064 [P] [US1] Port `src/harness/{invoke,prompts,select,verify}.ts` to `crates/debaser/src/harness/`:
  - prompt files `prompts/NN-<task>.{md,log,jsonl}`
  - `DEBASER_TASK` and `DEBASER_PROMPT`
  - templates from `crates/debaser/src/prompts/*.md` (copied from `src/prompts/`) via `include_str!`, with recipe `prompts.<name>` overrides
  - process-group kill on interrupt

  Port `src/harness/verify.test.ts`.
- [x] T065 [US1] Port `src/run/verifyloop.ts`, `src/run/harness-fix.ts` and `src/run/harness-resume.ts` to `crates/debaser/src/run/`, with fix records `{step, commit, by, files, log?, acceptance?, attribution?}` and the attempt limits.
- [x] T066 [US1] Port `src/run/accept.ts` to `crates/debaser/src/run/accept.rs`: acceptance checks with `DEBASER_ARTIFACT`, logs at `acceptance/<slug>[-flaky].log`, the results `pass`, `fail`, `flaky`, `none`, `skipped` and `fixed`, and harness tries per check kept across reruns.
- [x] T067 [US1] Implement the manifest v2 in `crates/debaser/src/report/manifest.rs`:
  - `{version: 2, upstream {repo, branch, commit}, commit, fork_url, patches: [{source, display, commit, pinned}]}` (data-model.md "Manifest")
  - `fork_url` without credentials (port `withoutCredentials`)
  - an atomic write
  - the environment `DEBASER_PATCHES`, `DEBASER_COMMIT`, `DEBASER_FORK_URL` and `DEBASER_MANIFEST` with their 0.1.2 values
- [x] T068 [US1] Port `src/report/report.ts` to `crates/debaser/src/report/report.rs`:
  - `report.md` text byte for byte
  - `result.json` as the v2 envelope `{version: 2, result: <0.1.2 result document with its own version 1>}`
  - the `reports/latest` link replaced via a temporary name and rename
  - pruning to 10 rollback reports
  - `last_build_result()` reading the envelope
- [x] T069 [P] [US1] Port `src/report/handoff.ts` to `crates/debaser/src/report/handoff.rs` (`handoffs/<slug>.md` with template filling).
- [x] T070 [US1] Port `src/run/stop.ts`, `src/run/resume.ts`, `src/run/finish.ts` and `src/run/end.ts` to `crates/debaser/src/run/`:
  - the stop messages, log paths and ready-to-run prompts
  - `fix-<step>.md` and `fix-conflict.md`
  - exit codes 2 to 6
  - `continue` resuming the stopped phase
  - finish recording timings and clearing `run.json`
- [x] T071 [US1] Port `src/run/rollback.ts` to `crates/debaser/src/run/rollback.rs`: return to the last successful build, `rollback-install.log`, and `reports/rollback-<stamp>/` for rollbacks without a stopped run. The TaskView checklist is wired in T089, and plain progress goes through `Output` here.
- [x] T072 [US1] Port `src/rebase/{select,pending,push,rebase}.ts` and `src/run/rebase-phase.ts` to `crates/debaser/src/rebase/` and `crates/debaser/src/run/rebase_phase.rs`:
  - `assess` and `select` for own branches
  - todo-editor rebases with `DEBASER_DROP`, `GIT_SEQUENCE_EDITOR` and `work/todo-editor.sh`
  - rebase worktrees under `work/rebase-<slug>/`
  - `push --force-with-lease`
  - the force-push question via `Question::ForcePush`
  - the interrupt cleanup message, which goes through `Output` instead of a direct stderr write (`rebase-phase.ts:70`)
- [x] T073 [US1] Port `src/run/build.ts` and `src/cli/commands/{build,rebase,continue,rollback,index}.ts` plus `src/cli/outcome.ts` to `crates/debaser/src/run/build.rs` and `crates/debaser/src/cli/commands/`:
  - the plain `start_view`/`end_view` paths: `--json` prints the result document to stdout and the summary to stderr, and outcome lines go to stdout
  - the no-view decision of `index.ts:123`: no view when a sink is set, with `--json`, or without color and inline mode; color means stdout is a TTY, `NO_COLOR` is unset and `TERM` is not `dumb`

  The live branch is stubbed until T090.
- [x] T074 [US1] Port the TypeScript integration tests `tests/integration/{build,stops,acceptance,handoffs}.test.ts` that the scenarios of T047 to T054 do not cover to `crates/debaser/tests/integration/{build,stops,acceptance,handoffs}.rs` using the test world. Mark the covered ones in `docs/test-inventory.md` as carried to `parity:<id>`, the rest as carried to the new Rust tests or dropped with a reason.
- [x] T075 [P] [US1] Same as T074 for `tests/integration/{harness,rebase}.test.ts` into `crates/debaser/tests/integration/{harness,rebase}.rs`.
- [x] T076 [P] [US1] Same as T074 for `tests/integration/{tree,status,order,patchlist}.test.ts` into `crates/debaser/tests/integration/{tree,status,order,patchlist}.rs`. The skipped performance test `tests/integration/order-perf.test.ts` becomes an `#[ignore]` test in `crates/debaser/tests/integration/order.rs`.
- [x] T077 [P] [US1] Same as T074 for `tests/integration/{config,rename,recipes}.test.ts` into `crates/debaser/tests/integration/{config,rename,recipes}.rs`, with recipes rewritten in v2. Mark `tests/independence.test.ts` as dropped in `docs/test-inventory.md`, with its purpose as the reason.
- [x] T078 [US1] Add the ids of all US1 scenarios (T047 to T054) to `crates/debaser/tests/parity/enabled.txt`. Run compare mode on macOS and Linux and fix every difference. Record any genuine 0.1.2 bug found along the way in `specs/006-rust-port/parity-notes.md`, ported as is, not fixed.

**Checkpoint**: With plain output, the Rust binary matches TypeScript for every US1 scenario. This is the MVP.

---

## Phase 4: User Story 2 - The live view looks and behaves the same (Priority: P1)

**Goal**: Live view, task view, notifications and signal behavior on a terminal are identical to 0.1.2.

**Independent Test**: Every terminal scenario passes in compare mode, plus the cadence and signal tests.

### Tests for User Story 2

- [x] T079 [P] [US2] Scenarios with `tty` in `crates/debaser/tests/parity/scenarios/live-*.toml`:
  - `build`, `rebase` and `continue` at 100x40, 80x24 and 60x15
  - `--verbose` pinned (24 rows or more) and inline (fewer than 20 rows)
  - a stop with an end card
  - a question asked during the live view (trust, force push); the trust scenario uses `[repo_recipe]` and `tags = ["recipe-format"]`
  - patch titles with CJK, emoji and combining marks
  - `NO_COLOR=1` and `TERM=dumb` (no live view)
  - a run longer than 60 s of test-clock time (OSC 9 notification)
  - `rollback` with and without `--verbose` (task view and outcome card)
  - a resize from 100x40 to 80x24 and back during a pinned and an inline view (spec edge case)
  - a very narrow terminal (30x10)
  - a step whose output is not valid UTF-8, shown in the verbose log
- [x] T080 [P] [US2] Add `crates/debaser/tests/live_cadence.rs`: with a stub step that blocks for 2 s under a pty and no test hooks, the raw output shows a spinner frame change at least every 200 ms (User Story 2, scenario 2).
- [x] T081 [P] [US2] Extend `crates/debaser/tests/signals.rs`: SIGINT, SIGTERM and SIGHUP during a live build exit with 130, 143 and 129. The pty stream ends with the restore sequence (show cursor, `OSC 9;4;0`, `ESC7 ESC[r ESC8`, `?2026l`), the lock file is gone, and child process groups are dead. Also cover:
  - SIGTERM while one fetch hangs (`remote_delay` of 60 s) and others have finished: exit 143 within 2 s, every fetch process group killed, lock released, nothing reset (spec edge case)
  - SIGINT while a question waits for an answer (trust prompt, live and plain): exit 130 and terminal restored

### Implementation for User Story 2

- [x] T082 [P] [US2] Port `src/live/term.ts` to `crates/debaser/src/live/term.rs`, with every escape helper byte for byte:
  - SGR codes, `rgb` truecolor, `gradient` with `mix` using `js_round`
  - OSC 8 links with ST
  - DEC 2026 synchronized output
  - cursor hide/show and save/restore, the scroll region, `CUP`, `CSI nA`, `CSI 2K`, `CSI 0J`
  - OSC 9;4 progress and OSC 9 notifications (line breaks to spaces, control characters dropped)
  - `restore()`

  Port `src/live/term.test.ts`.
- [x] T083 [P] [US2] Implement `crates/debaser/src/live/width.rs`: `width(&str)`, which skips CSI and OSC 8 and measures grapheme clusters with Bun's rules; `fit` and `cut` at `room-1` with `…`. Add a test that checks every entry of `tests/data/width-corpus.json` (R8).
- [x] T084 [US2] Port `src/live/render.ts` to `crates/debaser/src/live/render.rs`:
  - `frame`, `card`, `outcome_card`, `task_frame`, `done_line`, `timeline`, `clock` and `spinner`
  - spinner glyphs `⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏` at 80 ms and turning glyphs `◐◓◑◒` at 200 ms
  - the background band `48;2;41;46;66` re-applied after every reset
  - the `wrap` rules of `render.ts:95`
  - `Seg` lines painted at the end

  Port `src/live/render.test.ts` (28 tests).
- [x] T085 [US2] Port `src/live/state.ts` to `crates/debaser/src/live/state.rs`: the pure reducer `apply(state, event, now_ms)`, at most 500 log lines, and `activity` as the last non-blank log line. Port `src/live/state.test.ts` (20 tests).
- [x] T086 [US2] Port `src/live/screen.ts` to `crates/debaser/src/live/screen.rs`:
  - inline drawing: move up over the previous frame, recompute rows as `ceil(width/cols)` per old line, room `rows-1`
  - pinned drawing: push the screen into scrollback with `rows` newlines, scroll region `top+1..rows`, room `rows-5`, log lines through `tidy()` (keep only SGR and OSC 8, tabs to 8), clear and redraw on resize, replay the log and print the card on finish
  - suspend and resume around questions

  Port `src/live/screen.test.ts` (25 tests).
- [x] T087 [US2] Implement the drawing thread in `crates/debaser/src/live/view.rs`, porting `src/live/worker.ts` (R6):
  - `pinned = verbose && rows >= 20`
  - a 100 ms tick that re-reads the size via `TIOCGWINSZ`, with a 24x80 default
  - an event redraw only if the last draw is at least 100 ms old
  - skip the redraw when `cols x rows + frame` is unchanged
  - tab progress, with the error state after a failure
  - the notifications `debaser: <q> (waiting)` and the end notice of `worker.ts:192` after 60 000 ms
  - `DEBASER_TEST_FRAMES=events` support
  - a stdout mutex and EAGAIN retries (200 × 5 ms)
- [x] T088 [US2] Port `src/live/live.ts` to `crates/debaser/src/live/live.rs`:
  - `start`, which picks the drawing thread or inline mode
  - `ask` with the request/acknowledge handshake (wait up to 2000 ms)
  - `finish`, which waits up to 3000 ms and otherwise takes over with `fallback` lines
  - the terminal-restore cleanup registered with the interrupt registry, plus `CSI rows;1H\n` when pinned

  Port `src/live/live.test.ts` (21 tests).
- [x] T089 [P] [US2] Port `src/live/task-view.ts` to `crates/debaser/src/live/task_view.rs` (the rollback checklist on the main thread with a 100 ms timer). Port `src/live/task-view.test.ts`.
- [x] T090 [US2] Port `src/run/live.ts` (`begin`, the fetch `stage`, `estimate`, `replay` for `continue`, `fetched`) to `crates/debaser/src/run/live.rs`. Wire the live branch of `start_view` in `crates/debaser/src/cli/commands/mod.rs`:
  - progress becomes `Log` events with `debaser: <line>\n`, and `warning:` lines are collected for the card
  - echo is decoded with a streaming UTF-8 decoder
  - `ask` goes through `Live::ask`
  - failures print `outcome_card` to stderr on a TTY
- [x] T091 [US2] Implement `LiveAsker` in `crates/debaser/src/ask/live.rs`. It keeps each question and answer for the replayed log, as `worker.ts:78-95` does.
- [x] T092 [US2] Add the ids of the US2 scenarios (T079) to `crates/debaser/tests/parity/enabled.txt`. Run compare mode on macOS and Linux and fix every difference, reading the `vt100` screen diffs first and the escaped-byte diffs second.

**Checkpoint**: The terminal experience is indistinguishable from 0.1.2.

---

## Phase 5: User Story 3 - Builds with many patches finish sooner (Priority: P2)

**Goal**: Parallel patch fetches and batched git queries (R15, R16).

**Independent Test**: `fetch_timing` and `git_process_count` pass, and the parity suite still passes with `DEBASER_TEST_FETCH_JOBS=1`.

### Tests for User Story 3

- [x] T093 [P] [US3] Add `crates/debaser/tests/fetch_timing.rs`: eight patches on eight remotes with `remote_delay` of 1 s each. The fetch phase (`stage fetch` start to done, measured from the real clock in the plain log) takes less than 3 s (SC-004).
- [x] T094 [P] [US3] Add `crates/debaser/tests/git_process_count.rs`. A `git` wrapper first on `PATH` logs each call. For a ten-patch list, `list` and `status` (without `--fetch`) start at most half the git processes of 0.1.2. Record the 0.1.2 counts from the reference binary while it exists and keep them as constants afterwards (SC-006).
- [x] T095 [P] [US3] Add `crates/debaser/tests/integration/fetch_failures.rs`:
  - two failing patches: the first in list order is reported with the 0.1.2 wording
  - a later patch failing before an earlier one finishes: debaser waits for the earlier patches, cancels the rest, and shows no notes from later patches
  - plain output in both cases equals the sequential run (FR-015)
- [x] T096 [P] [US3] Add `crates/debaser/tests/integration/fetch_stress.rs`: 16 patches on 4 remotes with grouping and concurrency 8. All refs are correct, `FETCH_HEAD` is untouched, and no `gc` runs.
- [x] T097 [P] [US3] Add `crates/debaser/tests/integration/live_parallel_fetch.rs`: under a pty with `DEBASER_TEST_FETCH_JOBS=8`, the fetch section shows several in-progress items at once, and finished items are listed in patch-list order (User Story 3, scenario 2).

### Implementation for User Story 3

- [x] T098 [US3] Implement `RepoSnapshot` in `crates/debaser/src/git/query.rs`. It is loaded lazily once per command from four calls:
  - `git rev-parse --show-toplevel --git-common-dir --absolute-git-dir --symbolic-full-name HEAD`
  - `git for-each-ref --format=%(objectname) %(refname) refs/heads refs/remotes refs/debaser`
  - `git config --get-regexp ^remote\.`
  - `git worktree list --porcelain`

  It answers ref lookups, branch existence, remote URLs and worktrees.
- [x] T099 [US3] Switch `crates/debaser/src/core/tree.rs`, `crates/debaser/src/git/remotes.rs`, `crates/debaser/src/cli/commands/list.rs` and `crates/debaser/src/cli/commands/status.rs` to `RepoSnapshot`. In `status`:
  - replace `merge-base` plus `rev-list --count` with one `rev-list --count <patch>..<upstream>`
  - compute the own-branch merge-tree once
  - use `merge-tree --stdin` for all patches when git is 2.40 or newer
  - run `gh pr view` lookups on parallel threads, keeping output order
- [x] T100 [US3] Extend the fetch coordinator in `crates/debaser/src/run/fetch.rs` (R15):
  - a scoped pool of 8 workers, or `DEBASER_TEST_FETCH_JOBS`
  - patches with the same remote URL grouped into one `git fetch` with several refspecs
  - `--no-write-fetch-head` and `-c gc.auto=0 -c maintenance.auto=false`
  - cancellation of the remaining jobs via `kill_group` once the first failure in list order is known
  - no reset before every job has finished or been cancelled
- [x] T101 [US3] Emit one fetch `Item` start and done event per patch as jobs start and finish. Release buffered notes and warnings in list order. Make sure `crates/debaser/src/live/state.rs` and `render.rs` show several in-progress fetch items (FR-014).

**Checkpoint**: The fetch phase is bounded by the slowest fetch, and `list` and `status` start at most half the git processes of 0.1.2.

---

## Phase 6: User Story 4 - A clear break when upgrading from 0.1.x (Priority: P2)

**Goal**: debaser detects 0.1.x state, changes nothing, and tells the user exactly what to do (contracts/state-files.md).

**Independent Test**: `tests/upgrade.rs` passes for every command against a 0.1.x directory.

### Tests for User Story 4

- [x] T102 [P] [US4] Generate a 0.1.x fixture with the TypeScript binary: a directory holding `patches.json`, `trust.json`, `timings.json`, `manifest.json`, a stopped `run.json`, `reports/latest/result.json` and a local `recipe.toml`. Commit it under `crates/debaser/tests/data/v01-dir/`, with `crates/debaser/tests/data/v01-dir/README.md` explaining how it was made.
- [x] T103 [US4] Add `crates/debaser/tests/upgrade.rs`. For each command (`add`, `remove`, `move`, `list`, `build`, `rebase`, `continue`, `rollback`, `status`, `recipe`, `trust`) against a copy of the fixture, check:
  - exit 1 and the exact message of contracts/state-files.md
  - the hashes of every file unchanged, and no `lock` created

  Also cover:
  - `--version`, `--help` and `recipe schema` working
  - each state file alone triggering the check, in table order
  - a missing `version` printing `none`
  - aside names `.0.1`, then `.0.1-2`, then `.0.1-3`
  - shell quoting of paths with spaces
  - the two local-recipe lines
  - `version` 3 printing the newer message
  - a truncated or non-JSON `patches.json` or `run.json` getting the loader's error (`<path>: expected an object` and similar), not the 0.1.x refusal
  - leftover `patches.json.tmp-12345`, `run.json.tmp-12345` and `reports/latest.tmp-12345` files (from a crash during an atomic write) ignored by the upgrade check, `list`, `status` and `build`, which behave as if the files were absent
  - after running the printed `mv`, `debaser add` creating a fresh v2 directory and leaving the moved directory untouched

### Implementation for User Story 4

- [x] T104 [US4] Implement `crates/debaser/src/core/upgrade.rs`, `check(dir) -> Result<(), Explained>`:
  - read only the `version` field of the files in contracts/state-files.md "Versions", in table order
  - leave parse errors to the normal loaders
  - build the 0.1.x message: `<file>`, `<v>` or `none`, `<dir-q>` and `<aside-q>` (bare when the path matches `[A-Za-z0-9_./-]+`, single-quoted otherwise), the first free aside name, and the optional local-recipe lines
  - build the newer-version message with `(2)`
- [x] T105 [US4] Call `upgrade::check` in `crates/debaser/src/cli/main.rs` after argument parsing and directory resolution and before the lock is taken or any state is read. Skip it for `--version`, `--help`, usage errors and `recipe schema`.
- [x] T106 [P] [US4] Write the upgrade section of `README.md` and the release notes draft `docs/release-notes/0.2.0.md` with the six steps of contracts/state-files.md "Release notes and README", including the v2 manifest note for steps that read `DEBASER_MANIFEST`.

**Checkpoint**: Upgrading from 0.1.x fails safely and clearly.

---

## Phase 7: User Story 6 - Writing a recipe is easy for people and agents (Priority: P2)

**Goal**: The recipe format v2 with a published schema, `debaser recipe schema`, helpful errors, and v2 `recipe` output.

**Independent Test**: `tests/recipe_schema.rs` passes, `debaser recipe schema` equals `schemas/recipe-2.json`, and the guide's recipes validate.

### Tests for User Story 6

- [x] T107 [P] [US6] Create the recipe corpora in `crates/debaser/tests/data/recipes/valid/*.toml` and `crates/debaser/tests/data/recipes/invalid/*.toml`. The valid corpus covers every key at least once. The invalid corpus covers one file per error row of contracts/recipe-v2.md, plus wrong enum values, both `text` and `file`, and neither.
- [x] T108 [US6] Add `crates/debaser/tests/recipe_schema.rs`:
  - `debaser recipe schema` stdout equals `schemas/recipe-2.json` plus a newline, with exit 0, run from an empty temporary directory that is not a git repository
  - every property in `schemas/recipe-2.json` and `schemas/patches-2.json` has a non-empty `description` and at least one `examples` entry (SC-011)
  - every valid corpus file, every built-in recipe and every guide example passes both `jsonschema` and the debaser loader
  - every invalid corpus file fails both
  - extra arguments to `recipe schema` are a usage error
- [x] T109 [P] [US6] Add scenarios tagged `recipe-format` in `crates/debaser/tests/parity/scenarios/recipe-*.toml`: `recipe`, `recipe --json`, a local recipe with a typo, a 0.1.x local recipe, a 0.1.x repository recipe at the upstream tip (refused before any trust question), and a recipe with `version = 3`. Pin the Rust output under `crates/debaser/tests/parity/expected-v2/` and add their ids to `crates/debaser/tests/parity/enabled.txt` once T112 and T113 are done.

### Implementation for User Story 6

- [x] T110 [US6] Implement `cargo xtask schema [--check]` in `xtask/src/schema.rs`:
  - generate draft 2020-12 schemas from `RecipeFile` and `PatchList` with `schemars`
  - set `$id` to `https://ro14nd.de/debaser/schemas/recipe-2.json` and `.../patches-2.json`
  - write `schemas/recipe-2.json` and `schemas/patches-2.json` with a trailing newline
  - `--check` fails when a committed file differs from the generated one

  Run it, commit the files, and add `cargo xtask schema --check` to the CI `rust` job.
- [x] T111 [US6] Implement `debaser recipe schema` in `crates/debaser/src/cli/commands/recipe.rs`. It prints `include_str!("../../../../../schemas/recipe-2.json")` as it is (the file ends in a newline; run 17 dropped the extra newline T111 first printed), takes no options, and needs no repository, directory, lock or git (FR-029).
- [x] T112 [US6] Port `src/views/recipe.ts` and the rest of `src/cli/commands/recipe.ts` to `crates/debaser/src/views/recipe.rs` and `crates/debaser/src/cli/commands/recipe.rs`, with v2 names and layer ids (`base:<name>`):
  - plain output in the 0.1.2 layout
  - `--json` in camelCase with the key mapping of contracts/recipe-v2.md (`base`, `project`, `dependencies {step, whenChanged, marker}`, `artifact {path, installTo, afterInstall}`, `temporaryFiles`, `prompts`, `untrustedRepoRecipe`, `layers`, `layerSources`, `steps[] + layer`, `provenance` with keys in recipe file spelling such as `artifact.install_to`, `config`)
  - the untrusted note with the 0.1.2 wording
- [x] T113 [US6] Make a 0.1.x repository recipe fail with the FR-031 message before any trust question or hash. In `crates/debaser/src/recipes/trust.rs` and `crates/debaser/src/recipes/load.rs`, check the version before asking `TrustRecipe`. Name the file `.debaser/recipe.toml at <sha7>`.
- [x] T114 [P] [US6] Update the guide recipe pages for v2:
  - `docs/guide/content/**/recipe-toml.adoc`, `recipes.adoc`, `steps.adoc` and `harness.adoc` (prompts)
  - `patches-json.adoc` (v2 keys, `$schema`)
  - a page for `manifest.json` v2 (data-model.md "Manifest")

  Mention the `#:schema` line and `debaser recipe schema` in each recipe example.
- [x] T115 [US6] Implement `cargo xtask schema check-guide` in `xtask/src/schema.rs`. It extracts every `[source,toml]` block starting with `version = 2` from `docs/guide/content/**/*.adoc` and validates it with the debaser loader (FR-033). Add it to the CI `rust` job.
- [x] T116 [P] [US6] Publish the schemas on the guide site: copy `schemas/*.json` to the site output under `/schemas/` in `.github/workflows/guide-pages.yml` (or the guide build in `docs/guide/Makefile`), so `https://ro14nd.de/debaser/schemas/recipe-2.json` serves the file.
- [x] T117 [US6] Add a "Rollout" section to `docs/release-notes/0.2.0.md` for the maintainer: record the corgi patch list with 0.1.2 (`debaser list --json`), rewrite corgi's `.debaser/recipe.toml` (if present) in v2 using `crates/debaser/src/recipes/builtin/tals-corgi.toml` as the model, re-add the patches with the new binary, and check that `list` shows the same order (spec Assumptions). The edits in the corgi repository happen at rollout, outside this feature.

**Checkpoint**: An agent can write a valid recipe from `debaser recipe schema` alone, and errors point at the exact spot.

---

## Phase 8: User Story 5 - Releases ship the new binary through the same channels (Priority: P3)

**Goal**: The release pipeline builds Rust binaries with the same names, checksums and channels (contracts/release.md).

**Independent Test**: A `workflow_dispatch` dry run with a test tag (quickstart.md step 9).

### Tests for User Story 5

- [x] T118 [P] [US5] Port `tests/smoke/binary.test.ts` to `crates/debaser/tests/smoke.rs`. It uses `DEBASER_BINARY` (default `target/release/debaser`), `DEBASER_EXPECTED_VERSION` and `DEBASER_EXPECTED_TARGET`, and checks:
  - version and usage
  - add, build and status in a world
  - a warm start under 100 ms
  - the live view under `script` (macOS `script -q /dev/null`, Linux `script -qec`)
  - the untrusted-recipe refusal
- [x] T119 [P] [US5] Port the release-helper tests `scripts/release/{cli,guard,render,version}.test.ts` (66 tests) to unit tests in `xtask/src/release/*.rs`, updating `docs/test-inventory.md`.

### Implementation for User Story 5

- [x] T120 [US5] Port `scripts/release/version.ts` and `scripts/release/render.ts` to `xtask/src/release/{version,render}.rs` with the subcommands `cargo xtask release parse-tag`, `is-prerelease`, `is-newer`, `sums <dir> <version>` and `render`:
  - `SHA256SUMS` lines `<hex>  <name>` in the order linux-amd64, linux-arm64, darwin-arm64, darwin-amd64
  - the license is read from `license` under `[workspace.package]` in `Cargo.toml` (`MIT`); rendering still refuses when that field or the `LICENSE` file is missing, as `render.ts:162-164` does, and a test checks that the rendered formula contains `license "MIT"` and the RPM spec `License: MIT`
- [x] T121 [US5] Update `scripts/release/guard.sh` to read the version from `Cargo.toml` `[workspace.package] version`, via `cargo metadata --no-deps --format-version 1` and `jq`, instead of `package.json`, and to call `cargo xtask release` instead of `bun`.
- [x] T122 [US5] Update the `build` job in `.github/workflows/release.yml`:
  - the matrix gains `target` (`x86_64-unknown-linux-musl` on `ubuntu-24.04`, `aarch64-unknown-linux-musl` on `ubuntu-24.04-arm`, `aarch64-apple-darwin` on `macos-15`, `x86_64-apple-darwin` on `macos-15-intel`)
  - replace `setup-bun`, `bun install` and `bun run build` with the pinned toolchain and `cargo build --release --locked --target ${{ matrix.target }}`
  - cache `~/.cargo/registry`, `~/.cargo/git` and `target/` with `actions/cache`, keyed by `matrix.target` and the hash of `Cargo.lock`, and print the build step's duration in the job summary (research R19, spec 005's 20-minute budget)
  - run `cargo xtask size-check`, then `cargo test --test smoke` with `DEBASER_BINARY`, `DEBASER_EXPECTED_VERSION` and `DEBASER_EXPECTED_TARGET`
  - on the Linux runners, also run `docker run --rm -v "$PWD/target/${{ matrix.target }}/release:/b:ro" busybox:1.36 /b/debaser --version` and fail unless it prints `debaser <version>` (User Story 5, scenario 3)
  - upload `target/<triple>/release/debaser` as the artifact `debaser-<target>`
  - in the publish job, replace `bun scripts/release/version.ts sums` with `cargo xtask release sums`
- [x] T123 [P] [US5] In `.github/workflows/channel-homebrew.yml`, `channel-copr.yml` and `channel-aur.yml`, replace `setup-bun` and the `bun scripts/release/{render,version}.ts` calls with `cargo xtask release render` and `is-newer`, leaving every other step unchanged.
- [x] T124 [US5] Update `docs/release.md`: the version source is `Cargo.toml`, the build is Cargo, local validation uses `cargo test -p xtask` and `cargo xtask size-check`, and the asset table is unchanged. Then run the dry run of quickstart.md step 9 and record the result in `docs/release.md`.

**Checkpoint**: A tag produces four small binaries through the unchanged channels.

---

## Phase 9: Polish and Cross-Cutting Concerns

- [x] T125 [P] Write `scripts/measure-startup.sh`: `hyperfine` with warm-up for a warm `--version`, and `sudo purge` before each run for cold starts on macOS. Run it on the maintainer's machine and record the results in `specs/006-rust-port/measurements.md` (SC-005: warm under 20 ms, cold under 100 ms).
- [x] T126 Rewrite `docs/behavior-contract.md` (FR-012): each of the 141 rows becomes `carried` (pointing at Rust tests or `parity:<id>`) or `dropped` (with a reason tied to the file-format break, SC-003).
- [x] T127 Finish `docs/test-inventory.md`: no `pending` rows remain. Remove `--allow-pending` from the CI step (SC-009).
- [x] T128 [P] Port the remaining TypeScript tests that are not yet carried (any `src/**/*.test.ts` without a Rust counterpart, for example `src/cli/commands/*.test.ts` and `src/report/*.test.ts`) to Rust unit tests, or mark them dropped with a reason in `docs/test-inventory.md`.
- [x] T129 [P] Update the guide pages that describe building debaser: `docs/guide/content/**/pages/user/install.adoc:49-53,76,112,119`, `pages/index.adoc:77-79,138`, `pages/user/index.adoc:31`, and `docs/guide/baseline.yaml:11` (replace `bun-tested` with `rust-toolchain: 1.93.0`). Rewrite the "From source" and "Development" sections of `README.md:104-111,329-339` for Cargo.
- [x] T130 **Skipped** by the maintainer (2026-12-05): the guide will be regenerated from scratch, with the project branding, instead of re-pointing its citations (see parity-notes.md Run 17). Original task: Re-point the 968 `// debaser:src/<file>.ts:<lines>` citations in the 24 guide pages to `crates/debaser/src/<dir>/<file>.rs:<lines>`, using the guide tooling's evolve mode (R26). Run `uv run tools/guide/drift.py --check` in `docs/guide` until it reports no drift.
- [x] T131 Check that `crates/debaser/tests/parity/enabled.txt` lists every scenario file (`DEBASER_PARITY_ALL=1` gives the same result as the default run), then run `cargo xtask parity record` one last time so `crates/debaser/tests/parity/expected/` holds the final TypeScript results. Switch CI to check mode (drop `DEBASER_PARITY_REFERENCE` and the Bun build step).
- [x] T132 Remove the TypeScript implementation (FR-026): `src/`, `tests/`, `scripts/release/*.ts`, `scripts/test-parallel.sh`, `scripts/gen-corpora.ts`, `package.json`, `bun.lock`, `bunfig.toml`, `tsconfig.json`, and the Bun jobs in `.github/workflows/ci.yml`. In `cargo xtask inventory check`, drop the "every TypeScript test has a row" rule now that `src/` is gone.
- [x] T133 Run every step of `specs/006-rust-port/quickstart.md` on macOS and Linux. Run `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check`, and confirm the release binary size with `cargo xtask size-check`.

---

## Dependencies and Execution Order

### Phase dependencies

- **Setup (Phase 1)**: no dependencies.
- **Foundational (Phase 2)**: depends on Setup. Blocks all stories. Within it:
  - T007 and T008 come before T046.
  - T042 to T045 come before T046.
  - T025 to T028 come before T035 to T038.
  - T039 needs T013 and T029.
- **US1 (Phase 3)**: depends on Foundational. This is the MVP.
- **US2 (Phase 4)**: depends on US1 (it needs the build engine and `start_view`).
- **US3 (Phase 5)**: depends on US1 (T059 and T061). It can run alongside US2, except T101, which touches `live/state.rs` and `render.rs` after T084 and T085.
- **US4 (Phase 6)**: depends only on Foundational (T025 to T027, T039). It can run alongside US1. T102 needs the TypeScript binary.
- **US6 (Phase 7)**: depends on Foundational (T028, T035 to T038). T112 and T109 need US1's command wiring (T073). Otherwise it runs alongside US1.
- **US5 (Phase 8)**: depends on Setup and a working binary (US1). T119 and T120 can start any time after Setup.
- **Polish (Phase 9)**: depends on all stories. T131 comes before T132, and T132 is the last code change.
- **Needs the TypeScript binary, so must finish before T132**: T009 (corpora), T010 (inventory init), T046 (self-check), T094 (0.1.2 process counts), T102 (0.1.x fixture), T131 (final recording), and every compare-mode run in T078, T092 and T109.

### Story completion order

```text
Setup -> Foundational -> US1 (MVP) -> US2 -> US3
                     \-> US4 (parallel with US1)
                     \-> US6 (parallel with US1; T109/T112 after T073)
                         US5 after US1
All -> Polish (T131 -> T132 last)
```

### Parallel opportunities

- **Setup**: T004, T005 and T006.
- **Foundational**: T013 to T017, T021 to T024, T030 to T034 and T040 touch separate files. T009 and T010 run in parallel with the Rust core.
- **US1**: the scenario tasks T047 to T054 are all independent. T063, T064 and T069 can run while T060 to T062 proceed.
- **US2**: T082 and T083 first, then T084 to T086 in parallel, then T087 and T088.
- **US3**: T093 to T097 together.
- **US4 and US6**: in parallel with US1.

## Parallel Example: User Story 1

```bash
# One agent per scenario group:
Task: "T047 Scenarios for the CLI surface in crates/debaser/tests/parity/scenarios/cli-*.toml"
Task: "T048 Scenarios for patch list editing in crates/debaser/tests/parity/scenarios/patches-*.toml"
Task: "T050 Scenarios for successful builds in crates/debaser/tests/parity/scenarios/build-*.toml"
Task: "T051 Scenarios for stops in crates/debaser/tests/parity/scenarios/stop-*.toml"

# Independent engine modules:
Task: "T063 Port steps/* to crates/debaser/src/steps/"
Task: "T064 Port harness/* to crates/debaser/src/harness/"
Task: "T069 Port report/handoff.ts to crates/debaser/src/report/handoff.rs"
```

## Implementation Strategy

### MVP first (User Story 1)

1. Phase 1 Setup and Phase 2 Foundational, including stable TypeScript-against-TypeScript parity (T046).
2. Phase 3: every plain-output scenario matches TypeScript.
3. **Stop and validate**: the Rust binary is already a working, much smaller debaser for piped use and scripts.

### Incremental delivery on the branch

The branch merges to main only once, after Phase 9 (spec Assumptions). Increments are internal milestones:

1. US1 gives plain parity (MVP).
2. US2 gives terminal parity.
3. US3 brings the performance wins.
4. US4 and US6 add the deliberate format changes (and can land earlier, alongside US1).
5. US5 makes it releasable.
6. Polish removes TypeScript and finishes the docs.

### Notes

- Commit after each task or logical group.
- Never change TypeScript behavior during the freeze. T007 and T008 add hooks only. 0.1.x bug fixes add a parity scenario (FR-012b).
- Explain each Rust concept the first time it appears in a review or summary, per the maintainer's global instructions.
