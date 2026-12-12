# Brainstorm: Port debaser from TypeScript/Bun to Rust

**Date:** 2026-11-30
**Status:** spec-created (specs/006-rust-port, merged in 9cd2d0b)

## Problem Framing

debaser ships as a `bun build --compile` binary. The 0.1.2 release assets are 90 to 110 MB per platform (85 MB locally), almost all of it the embedded Bun runtime. Trimming TypeScript cannot fix that; only a language that compiles to native code without a bundled runtime can. A Rust build of a tool this shape (spawns `git` and `gh`, parses TOML and JSON, draws ANSI text) typically lands at 3 to 6 MB.

The codebase is a good port candidate: about 11.4k lines of production TypeScript, zero npm runtime dependencies, and only a small set of Bun APIs (`Bun.spawn`/`spawnSync`, `Bun.TOML`, `Bun.Glob`, `Bun.stringWidth`, `Bun.which`, `Bun.sleep`, a `Worker` for the live view). The 9.5k lines of tests import internal modules, so they do not carry over as they are; only `tests/smoke/binary.test.ts` drives the compiled binary.

**Success:** a user upgrading from 0.1.x to the Rust release notices a much smaller download, faster startup on quick commands, and faster builds with many patches. Commands, flags, output, the live view, built-in recipes and the release channels behave as before.

**Failure even if it works:** output that drifts from today's (wording, layout, colors, live-view behavior); a port that stalls halfway and leaves two implementations to maintain; a binary that grows back toward tens of MB through heavy dependencies.

**Non-goals:** new features (feature freeze until the port catches up); a headless/CI mode (later, but the port must not block it); reading 0.1.x files; replacing `git` with an in-process library.

## Approaches Considered

### A: Rust, translating the terminal drawing as it is (chosen)
`render.ts`, `screen.ts` and `term.ts` are pure functions from state to ANSI lines and translate almost line for line. The live-view `Worker` becomes a drawing thread. Few, small dependencies; the hand-written argument parser is kept.
- Pros: smallest binary (about 3 to 6 MB); output can match exactly; Rust enums and exhaustive `match` map onto the TypeScript discriminated unions (`LiveEvent`, run state, stop reasons, outcomes); the event stream stays the boundary a later headless mode plugs into; release runners are already native per target, so no cross-compile tooling is needed.
- Cons: a full rewrite of code and tests during a feature freeze; the maintainer is newer to Rust than to TypeScript.

### B: Rust with a terminal UI framework (ratatui)
- Pros: screen handling comes ready-made.
- Cons: frameworks own the whole screen and redraw by cells, while today's view mixes in-place drawing with normally scrolling output; matching output exactly means fighting the framework. Assumes an interactive terminal, so a CI/headless path would be a second output stack anyway.

### C: Go
- Pros: easier to read and learn, fast compiles, trivial cross-compiles, easy concurrency.
- Cons: larger binary (about 8 to 12 MB); no sum types, so the many tagged unions become interfaces and type switches without exhaustiveness checks, losing safety TypeScript has today. Its concurrency strength matters little for a mostly single-threaded CLI.

### Dropped
- Stay on Bun, or move to Deno or a Node single executable: all embed a JavaScript runtime and cannot get below about 50 MB.
- gitoxide for read-only git queries: faster for many small lookups, but adds a few MB and cannot merge, rebase or replay rerere resolutions, so `git` stays regardless. Two git implementations for a small gain.

## Decision

Approach A in Rust: a faithful, feature-frozen port that keeps commands and output identical, starts afresh with new on-disk file formats, and takes two language-independent performance wins (fewer git processes, parallel fetches) along the way. Rust over Go for binary size and for enums with exhaustive matching, which fit a codebase built on tagged unions.

## Key Requirements

**Stated by the user:**
- Language: Rust.
- Feature freeze: no new features ship until the Rust version matches the TypeScript one; afterwards TypeScript is removed.
- Commands, flags and output (plain output, live view, stops, handoffs, cards) stay the same.
- No backward compatibility for on-disk files: `patches.json`, `run.json`, `trust.json`, `timings.json`, `manifest.json`, recipe files and report `result.json` may get new schemas. The Rust release does not read anything 0.1.x left behind.
- Choose the most performant approach.
- A headless/CI mode is planned later; the port must fit it.

**Proposed by Claude (with reasons):**
- *One feature branch, one spec.* The freeze removes any reason to run both implementations side by side.
- *Output parity is a test, not a promise.* Scripted scenarios run against both the TypeScript and the Rust binary and their output is compared. The existing `docs/behavior-contract.md` approach carries over: keep the scenarios that describe what users see, drop or rewrite those that pin file formats.
- *Upgrade break is documented:* finish or roll back any stopped run before upgrading, then run `debaser init` again.
- *Performance in scope:* batch git queries (`for-each-ref`, `cat-file --batch`, skip unneeded `status`, see inbox item `lighter-list-inspection`) and fetch independent patches in parallel. Parallel fetches change the live view (several fetches in progress at once); that is the one allowed output difference, and the parity comparison must account for it.
- *Headless is a design constraint, not scope:* the event stream stays the only link between a run and its output, and every interactive prompt (trust prompt, live-view questions) goes through one place a later flag can answer.
- *Small dependency footprint:* TOML/JSON, Unicode width and segmentation, terminal size; no TUI framework, no git library. Binary size is checked in CI so it does not creep back up.
- *Release pipeline from spec 005 stays:* only the build step changes; the asset names, checksums and channels (Homebrew tap, release binaries, COPR, AUR) stay.

## Open Questions
- Static Linux builds (musl) or glibc? musl gives container-proof binaries; check size and DNS/TLS behavior (debaser itself does no networking, `git` and `gh` do).
- How do COPR and AUR build packages today, from the release binary or from source? A source build now needs a Rust toolchain.
- How are the built-in recipe TOML files embedded (`include_str!` at compile time is the obvious path)?
- What do the new file schemas look like, and do they carry a version field from day one?
- Exact rules for the output comparison: which parts are masked (timestamps, durations, paths, commit ids) and how the live view is captured for comparison.
- How is parallel fetching bounded (number of concurrent fetches) and how are fetch failures reported when several run at once?
- Does `bun test`-style test layout map onto Rust unit tests beside modules plus integration tests under `tests/` driving the binary, and what replaces the fake `gh` and stub harnesses of the test world?
- Which minimum Rust version and edition does the project pin?
