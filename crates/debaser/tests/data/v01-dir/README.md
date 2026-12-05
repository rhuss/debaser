# A debaser directory written by debaser 0.1.x

`tests/upgrade.rs` copies this directory into a test world's `.git/debaser` (without this README) and checks that every command of the port refuses it with the upgrade message of `specs/006-rust-port/contracts/state-files.md`, changing nothing.

## What it holds

| File | Version | Written by |
|---|---|---|
| `patches.json` | 1 | `add feature-a`, `add feature-b` |
| `run.json` | none | the second `build`, stopped at `typecheck` (exit 3) |
| `trust.json` | 1 | the first `build --trust-recipe` (the repository recipe) |
| `timings.json` | 1 | the first `build`, which finished |
| `manifest.json` | 1 | the second `build`, before its steps |
| `reports/latest/result.json` | 1 | the second `build`; `latest` links to `20261104-100000-2` |
| `recipe.toml` | none (0.1.x recipe format) | the test world's stub recipe, the user's local recipe |

The first build's report (`reports/20261104-100000`) is kept too. The build directory (`work/`) is left out: it is a checkout, and the upgrade check never reads it.

Paths inside the files (`/private/tmp/dbw-…`) point at the test world the fixture was made in, which no longer exists. Nothing reads them, because the upgrade check looks only at each file's `version`.

## How it was made

With the TypeScript build of debaser 0.1.3 (`bun run build`, which wrote `dist/debaser` while the TypeScript tree existed) on 2026-12-04, from the repository root. To make it again, build a 0.1.x reference from commit `4a26da8`, the last with the TypeScript tree (see `docs/release.md`, "Fixes to 0.1.x during the Rust port"), and pass its absolute path:

```bash
DEBASER_PARITY_REFERENCE=/path/to/0.1.x/debaser DEBASER_V01_FIXTURE_OUT=/tmp/v01-dir \
  cargo test --test upgrade -- --ignored regenerate_the_0_1_x_fixture
```

The ignored test `regenerate_the_0_1_x_fixture` builds a test world (`tests/support/world.rs`, format v1) with the stub recipe as the local recipe, commits a repository recipe upstream, and creates two own branches: `feature-a` (adds `a.txt`) and `feature-b` (adds `b.txt` saying `BROKEN`, which makes `typecheck` fail). Then it runs, with the parity test hooks (fixed clock, one fetch at a time):

```text
debaser add feature-a --description "the first feature"     # exit 0
debaser build --trust-recipe                                  # exit 0
debaser add feature-b                                         # exit 0
debaser build                                                 # exit 3, stopped
```

It checks the version of each state file, then copies `.git/debaser` without `work/` to `DEBASER_V01_FIXTURE_OUT`, which must not exist yet. To replace the fixture, copy that directory over this one and keep this README.

The test needs the TypeScript build, so it can't run once `src/` is removed (T132). The fixture stays as it is from then on.
