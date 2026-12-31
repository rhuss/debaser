# Release pipeline

A release starts with a tag and ends with four platform binaries plus a
`SHA256SUMS` file on the GitHub release. The Homebrew channel workflow then
feeds the tap from that release. mise reads the release assets directly and
needs no automation.

The Fedora COPR and AUR channels are off, because neither the COPR project nor
the AUR package exists yet. To turn one on, create its account and secret (see
below), run `gh workflow enable channel-copr.yml` or
`gh workflow enable channel-aur.yml`, and add it to the "Start the channel
workflows" step of `release.yml`.

## Tag contract

- A release triggers on a tag `v<version>`, for example `v0.1.0`.
- The version after `v` must be a semantic version and must equal `version`
  under `[workspace.package]` in `Cargo.toml`. That field is the single source:
  the `debaser` crate inherits it, and the binary prints it for
  `debaser --version` (`CARGO_PKG_VERSION`).
- A version with a hyphen before any build metadata (`v0.2.0-rc.1`) is a
  pre-release. A hyphen only inside build metadata (`v0.2.0+ci-1`) is stable.
  A pre-release publishes the same four binaries and checksums as a pre-release
  entry, and no stable channel moves.
- The tagged commit must be contained in `origin/main` and must have a
  successful `ci.yml` push run for exactly that commit. A refused release is
  retried for the same tag without moving it.
- A release for a version that already exists is refused. Published assets are
  never replaced or removed.

## Versions between releases

Between releases, `main` carries the next version with a `-dev` suffix, for
example `0.2.1-dev` after `0.2.0`. A development build prints the commit it
was built from as build metadata, `debaser 0.2.1-dev+5274919`, with `.dirty`
appended when the crate's sources differ from that commit
(`crates/debaser/build.rs`). A release version prints exactly as tagged.

To release, set `version` to the release version (`0.2.1`) in a commit on
`main`, tag that commit `v0.2.1`, and once the release is out, move `main` to
the next development version (`0.2.2-dev`). Never tag a `-dev` version: it
would pass the guard and publish a pre-release named after it.

`cargo xtask release` (`xtask/src/release/`) owns the rules, and
`scripts/release/guard.sh` applies them in the `guard` job. The guard reads the
version with `cargo metadata --no-deps --format-version 1` and `jq`.
`cargo test -p xtask` covers the rules and the templates, and
`cargo test -p xtask --features slow-tests` adds the guard's refusals (they
run `cargo` themselves, so they belong to the slow test tier); none needs a
network.

## What the release publishes

| Asset | Platform |
|---|---|
| `debaser-<version>-linux-amd64` | Linux x86_64 |
| `debaser-<version>-linux-arm64` | Linux arm64 |
| `debaser-<version>-darwin-arm64` | macOS Apple silicon |
| `debaser-<version>-darwin-amd64` | macOS Intel |
| `SHA256SUMS` | checksums for the four binaries |

Each binary is built with Cargo on a native runner:

| Asset | Runner | Rust target |
|---|---|---|
| `linux-amd64` | `ubuntu-24.04` | `x86_64-unknown-linux-musl` |
| `linux-arm64` | `ubuntu-24.04-arm` | `aarch64-unknown-linux-musl` |
| `darwin-arm64` | `macos-15` | `aarch64-apple-darwin` |
| `darwin-amd64` | `macos-15-intel` | `x86_64-apple-darwin` |

The toolchain is the one pinned in `rust-toolchain.toml`, and the build is
`cargo build --release --locked --target <triple>`. The Linux binaries are
static (musl). Before a binary is uploaded, its runner checks it:

- `cargo xtask size-check` refuses a binary over 10 MB.
- `cargo test --test smoke` runs `crates/debaser/tests/smoke.rs` against that
  exact file (`DEBASER_BINARY`). It checks the version against the tag
  (`DEBASER_EXPECTED_VERSION`), the runner and the binary's own header against
  the target (`DEBASER_EXPECTED_TARGET`, and no dynamic loader on Linux), add,
  build and status in a test world, a warm start under 100 ms, the live view
  under `script`, and the untrusted-recipe refusal.
- On Linux, the binary must print `debaser <version>` inside `busybox:1.36`.

The job summary shows how long `cargo build --release` took for each target.
A release is published only when all four builds and platform checks passed;
a partial release is never published.

## Required secrets and repositories

All secrets are repository secrets owned by the maintainer. Each channel holds
only the credentials listed for it and never prints one.

| Secret | Used by | Purpose |
|---|---|---|
| `HOMEBREW_TAP_TOKEN` | `channel-homebrew.yml` | Fine-grained token allowed to write `rhuss/homebrew-tap` |
| `COPR_CONFIG` | `channel-copr.yml` | Contents of the maintainer's `~/.config/copr` |
| `AUR_SSH_KEY` | `channel-aur.yml` | SSH private key registered with the AUR account |

The release workflow itself uses the built-in `GITHUB_TOKEN`: `contents: write`
to create the release and `actions: write` to start the channel workflows. No
stored secret is needed for that.

| Repository or account | Used by | Notes |
|---|---|---|
| `rhuss/homebrew-tap` | Homebrew | Branch `main`, formula at `Formula/debaser.rb` |
| COPR project `rhuss/debaser` | Fedora | Built from an SRPM that carries both Linux assets and the checksum file; the buildroot needs no network |
| AUR package `debaser-bin` | Arch | Pushed over SSH to `aur.archlinux.org` |
| mise | mise | No repository and no credential; the README shows the tool definition |

## Maintainer-owned prerequisites

The pipeline is not complete until each of these exists. None of them is
created by the workflows.

- A `LICENSE` file and `license` under `[workspace.package]` in `Cargo.toml`
  (today `MIT`). Package publication is refused while either is missing
  (FR-019). Which license the project uses is the maintainer's choice; the
  code does not pick one.
- The Homebrew tap repository and the token that writes it.
- The COPR project and its API credentials.
- The AUR package name and an SSH key registered with AUR.
- Each secret in the table above.

## Local validation

These run without any credential or published release:

```bash
cargo test -p xtask --features slow-tests
cargo build --release
cargo xtask size-check target/release/debaser
DEBASER_BINARY=target/release/debaser DEBASER_EXPECTED_VERSION=0.2.0 cargo test --test smoke
cargo xtask release render --version 0.2.0 --sums <dir-with-SHA256SUMS> --out /tmp/packaging
```

The render call reads `Cargo.toml` and `LICENSE` from the repository root and
refuses when no license is recorded. Without `DEBASER_BINARY`, the smoke test
checks `target/release/debaser` when it is at least as new as the test build's
debug binary, and the debug binary otherwise.

`cargo xtask release` also has `matches-tag`, `compare`, `is-newer` and
`asset-name`; `cargo xtask release --help` lists them.

## Dry run

`release.yml` takes two `workflow_dispatch` inputs: `tag` (required) and
`dry_run` (default `false`). The jobs are `guard`, `build` (four platforms),
`assemble` and `publish`. `assemble` has no write permission: it names the four
assets, writes and checks `SHA256SUMS`, and renders the channel packaging from
them. A dry run runs everything up to and including `assemble` and skips
`publish`, so it produces the release files (artifact `release-files`) without
creating a release.

In a dry run the guard still refuses a malformed tag, a tag that does not match
`Cargo.toml` and an existing release. The two checks about where the commit
comes from (contained in `origin/main`, a green `ci.yml` push run) only print
`guard: dry run, a release would be refused: ...`, so a branch can be tried
before it is merged. The tag does not have to exist.

```bash
gh workflow run release.yml -f dry_run=true -f tag=v0.2.0
# A branch before merge:
gh workflow run release.yml --ref <branch> -f dry_run=true -f tag=v0.2.0
gh run watch
```

A tag push publishes automatically. A manual dispatch with `dry_run=false`
publishes too: that is how a release refused before it existed (the guard, a
missing test run, a failed build, a failed platform check) is retried for the
same tag without moving it.

Once `gh release create` has made the release, a retry stops at the
existing-release check, because published assets are never replaced. If a
release exists but is incomplete (asset upload failed), delete it first and
rerun for the same tag:

```bash
gh release delete v0.1.0 --yes
gh workflow run release.yml -f dry_run=false -f tag=v0.1.0
```

```bash
git tag v0.1.0
git push origin v0.1.0

# Retry the same tag without moving it:
gh workflow run release.yml -f dry_run=false -f tag=v0.1.0
```

## How the channels start

After publishing, the release workflow starts the three channel workflows itself
with `workflow_dispatch`. A release created with the built-in `GITHUB_TOKEN` does
not raise `release: published` for other workflows, so depending on that event
alone would leave every channel waiting for a maintainer. The
`release: published` trigger stays as a safety net for a release created by
hand. A pre-release starts no channel.

## Channel retries

Every `channel-*.yml` workflow also runs on demand with a `tag` input. A retry
downloads the same release assets, never rebuilds them, and refuses to move a
channel backwards. A release whose channel update failed stays available; run
that one workflow alone.

```bash
gh workflow run channel-homebrew.yml -f tag=v0.1.0
gh workflow run channel-copr.yml -f tag=v0.1.0
gh workflow run channel-aur.yml -f tag=v0.1.0
```

A pre-release tag is a no-op for every channel: the job exits without pushing.

A channel run checks out the release's tag and calls `cargo xtask release`
there. Tags before `v0.2.0` have no `xtask`; retry those with the workflow as
it was at the tag, for example
`gh workflow run channel-homebrew.yml --ref v0.1.3 -f tag=v0.1.3`.

## mise

mise reads the release assets directly, so it needs no workflow and no
credential. The definition the README shows, repeated here so the operator guide
and the user-facing install list agree:

```toml
[tools."http:debaser"]
version = "0.1.0"
url = 'https://github.com/rhuss/debaser/releases/download/v{{ version }}/debaser-{{ version }}-{{ os(macos="darwin") }}-{{ arch(x64="amd64") }}'
bin = "debaser"
```

mise serves any exact version, stable or pre-release. It is not a stable
channel, so a pre-release reaches early testers through mise alone.

## Verification status before the first release

What was checked locally, and what still needs a published release.

- **Rules and templates**: `cargo test -p xtask --features slow-tests` covers tag parsing, the
  pre-release rule, asset names, the downgrade comparison, checksum formatting,
  license refusal, every template's rendered text and the guard's refusals.
- **Template rendering**: `cargo xtask release render --version 0.1.0
  --sums <dir> --out <dir>` wrote all four files with no placeholder left, and
  `sha256sum -c SHA256SUMS` passed on the synthetic checksum file. Rendering
  again with `--arch arm64` produced `arch: arm64`.
- **FR-019 guard**: rendering refuses with `no license in Cargo.toml` when the
  field is missing. The project records `MIT`, so the rendered
  formula carries `license "MIT"` and the RPM spec `License: MIT`.
- **Workflows**: `actionlint` reports no issues on the release and channel
  workflows.
- **COPR source RPM**: `rpmbuild -bs` ran in an `ubuntu:24.04` container with
  rpm 4.18. The SRPM bundles both Linux assets, `SHA256SUMS` and `LICENSE`, so
  the Fedora buildroot needs no network and both architectures build from the
  one SRPM.
- **Dry run of the Rust build (spec 006, quickstart step 9)**: run
  [47390588682](https://github.com/rhuss/debaser/actions/runs/47390588682) on
  2026-12-04, dispatched from branch `006-rust-port` at commit `5b9a64f` with
  `dry_run=true` and `tag=v0.2.0` (no tag pushed). Result: success in 10 min
  47 s, inside the 20-minute budget. The guard warned (dry run) that the commit
  is not on `origin/main` and has no green `ci.yml` push run, and refused
  nothing else. `publish` was skipped. The caches were cold, so these are
  first-run times:

  | Job | Rust target | `cargo build --release` | Job | Size |
  |---|---|---|---|---|
  | `build (linux-amd64)` | `x86_64-unknown-linux-musl` | 51 s | 1 min 50 s | 3.22 MB |
  | `build (linux-arm64)` | `aarch64-unknown-linux-musl` | 68 s | 2 min 07 s | 2.57 MB |
  | `build (darwin-arm64)` | `aarch64-apple-darwin` | 112 s | 3 min 32 s | 2.38 MB |
  | `build (darwin-amd64)` | `x86_64-apple-darwin` | 316 s | 9 min 01 s | 2.90 MB |

  `guard` took 46 s and `assemble` 50 s. The macOS Intel build is the
  critical path. Every size check and smoke test (42 tests) passed, and both
  Linux binaries printed `debaser 0.2.0` in `busybox:1.36`. `assemble` wrote
  the four assets `debaser-0.2.0-<os>-<arch>` and a `SHA256SUMS` that passed
  `sha256sum -c`, and rendered the channel files without a Bun step. Rendering
  again from the downloaded `release-files` artifact gave `license "MIT"` in
  the formula, `License: MIT` in the RPM spec and `license=('MIT')` in the
  PKGBUILD.
- **Install commands (SC-007)**: not run, because no channel exists yet. AUR
  needs Arch's package build tools, COPR needs a Fedora system, and the Homebrew
  formula needs a Mac or a Linux machine with Homebrew. Check each after the
  first release and record the result here.

## Release audit

Run after each release. The queries answer the measurable outcomes directly.

```bash
# SC-003 and SC-004: every platform job passed and the binary reports the tag.
gh run list --workflow release.yml --limit 10 --json databaseId,conclusion,displayTitle
gh run view <run-id> --json jobs --jq '.jobs[] | "\(.name): \(.conclusion)"'
gh release view "v<version>" --json assets --jq '.assets[].name'

# SC-006: the version each stable channel serves (newest or previous only).
brew info --json=v2 rhuss/tap/debaser | jq -r '.formulae[0].versions.stable'
curl -fsS 'https://copr.fedorainfracloud.org/api_3/build/list?ownername=rhuss&projectname=debaser&state=succeeded&limit=1000' |
  jq -r '[.items[].source_package.version] | map(sub("-[^-]+$"; "")) | unique | .[]' | sort -V | tail -1
rm -rf /tmp/aur-check
git clone --depth 1 ssh://aur@aur.archlinux.org/debaser-bin.git /tmp/aur-check
sed -n 's/^pkgver=//p' /tmp/aur-check/PKGBUILD

# SC-008: no stable channel may carry a pre-release version. Test each served
# version rather than looking for a hyphen: build metadata may contain one.
cargo xtask release is-prerelease "<version>"   # must print false
```

Also check the release run's wall time against SC-002's 20-minute budget, and
that the release page lists exactly four binaries plus `SHA256SUMS`.

## Fixes to 0.1.x during the Rust port

While the Rust port (spec 006) is open, the TypeScript implementation is
frozen. Only 0.1.x fixes change its behavior (FR-012b). Every 0.1.x fix
released in that time also adds a parity scenario, so the port cannot lose it:

1. Write `crates/debaser/tests/parity/scenarios/fix-<topic>.toml`, a scenario
   that fails on the unfixed build and passes on the fixed one.
2. Record its expected results from the fixed TypeScript build with
   `cargo xtask parity record --reference <binary> --filter fix-<topic>`.
   The port branch no longer has the TypeScript tree (T132), and the test
   hooks the scenarios need exist only on that branch, so build the reference
   from its last TypeScript commit (`4a26da8`) with the fix applied: check
   that commit out in a separate worktree, apply the fix, run
   `bun install --frozen-lockfile && bun run build`, and pass its
   `dist/debaser`.
3. Add `fix-<topic>` to `crates/debaser/tests/parity/enabled.txt` once the
   Rust side passes it.

The pull request template carries the same rule as a checkbox.
