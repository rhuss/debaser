# Quickstart: Validating the Rust port

How to check, on a developer machine, that the port meets the spec. Details live in the contracts: [parity](./contracts/parity.md), [state files](./contracts/state-files.md), [recipe v2](./contracts/recipe-v2.md), [release](./contracts/release.md).

## Prerequisites

- Rust toolchain from `rust-toolchain.toml` (installed automatically by `rustup` on first `cargo` call)
- git 2.38 or newer
- `hyperfine` for the startup measurement (`brew install hyperfine`)

## 1. Build and size (SC-001, FR-023)

```bash
cargo build --release
cargo xtask size-check target/release/debaser
```

Expected: one line reporting a size well under 10 MB (about 2 to 4 MB).

## 2. Parity against 0.1.2 (SC-002)

```bash
cargo test --test parity
```

The TypeScript tree is gone (T132), so the suite runs in check mode against the results recorded from the TypeScript build (`crates/debaser/tests/parity/expected/`, final recording in T131). A debaser 0.1.x binary built with the test hooks can still be compared directly with `DEBASER_PARITY_REFERENCE=<binary>`.

Expected: every scenario passes. A failure prints the scenario id, the run step, and a diff of the masked output (frames as `vt100` screens and escaped bytes).

## 3. Inventories (SC-003, SC-009)

```bash
cargo xtask inventory check
```

Expected: exit 0. Every behavior-contract row and every row of the test inventory (the TypeScript tests of 0.1.x) is carried or dropped, and every carried target exists.

## 4. Upgrade break (SC-007, User Story 4)

```bash
# with debaser 0.1.x on PATH as debaser-0.1, and target/release/debaser as an absolute path
cd "$(mktemp -d)" && git init -q up
git -C up -c user.name=demo -c user.email=demo@example.com -c commit.gpgsign=false commit -q --allow-empty -m init && git -C up branch -q feature
git clone -q up demo && cd demo && git remote add upstream ../up && git fetch -q upstream
debaser-0.1 add feature                                  # any 0.1.x state will do
find .git/debaser -type f -exec shasum {} + > /tmp/before.txt
target/release/debaser list; echo "exit $?"
find .git/debaser -type f -exec shasum {} + | diff /tmp/before.txt - && echo unchanged
```

Expected: `exit 1`, the refusal message with the exact `mv` command (contracts/state-files.md), and `unchanged`. Run the printed `mv`, then `debaser add` works and creates a v2 `patches.json`. The integration test `upgrade::refuses_every_command_on_01x_state` automates this for every command.

## 5. Recipe schema (SC-010, SC-011, User Story 6)

```bash
target/release/debaser recipe schema | diff - schemas/recipe-2.json && echo same
cargo xtask schema --check
cargo test -p debaser --test recipe_schema
```

Expected: `same`, then exit 0, then all schema tests pass. The tests cover descriptions and examples on every key, built-in and guide recipes passing the schema and the loader, and invalid recipes failing both.

To try the error messages, put a typo in a local recipe of a repository that has a patch list (for example the `demo` clone of step 4 after its `mv` and `debaser add feature`):

```bash
printf 'version = 2\n[[steps]]\nname = "test"\nrun = ["true"]\nparsr = "tsc"\n' > .git/debaser/recipe.toml
target/release/debaser recipe
```

Expected: `debaser: <dir>/recipe.toml:5:1: unknown key steps[0].parsr`, then `did you mean steps[0].parser?` and `see debaser recipe schema`, exit 1.

## 6. Parallel fetch (SC-004)

```bash
cargo test --test fetch_timing -- --nocapture
```

Expected: eight patches on eight remotes with a one-second delay each finish the fetch phase in under three seconds. The test prints the measured time.

## 7. Fewer git processes (SC-006)

```bash
cargo test --test git_process_count -- --nocapture
```

Expected: for a ten-patch list, `list` and `status` each start at most half the git processes 0.1.2 starts. The 0.1.2 counts were recorded against the reference binary before T132 and are kept in the test.

## 8. Startup (SC-005)

```bash
scripts/measure-startup.sh target/release/debaser
```

Expected: warm `--version` under 20 ms and cold under 100 ms on the maintainer's macOS machine. Record the output in `specs/006-rust-port/measurements.md`.

## 9. Release dry run (SC-008, User Story 5)

Run the release workflow with `workflow_dispatch`, `dry_run: true` and a test tag. Expected:

- four assets named `debaser-<version>-<os>-<arch>`
- `SHA256SUMS` that passes `sha256sum -c`
- the size check passing on every runner
- the channel files rendering without a Bun step, with `license "MIT"` in the formula and `License: MIT` in the RPM spec
- the build job's duration per target, which must keep the whole run inside spec 005's 20-minute budget (SC-002 of spec 005)
