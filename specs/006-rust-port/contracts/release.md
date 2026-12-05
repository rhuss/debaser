# Contract: Build, size check and release pipeline

Covers FR-023, FR-034 (formerly FR-025), FR-026, User Story 5, SC-001 and SC-008. The decision is R19 in [research.md](../research.md). The asset and channel contracts of spec 005 (`specs/005-release-pipeline/contracts/assets.md`, `channels.md`) stay in force unchanged.

## What stays

- Tag format `v<version>`, the guard's rules (tag equals the source version, commit on `origin/main`, green CI for that commit, no existing release).
- Asset names `debaser-<version>-<os>-<arch>` for linux-amd64, linux-arm64, darwin-arm64 and darwin-amd64.
- `SHA256SUMS` lines `<hex>  <name>` in that target order.
- Channel triggers, repositories and package names: the Homebrew tap formula, the COPR SRPM that repackages both Linux binaries, and AUR `debaser-bin`.

## What changes

| Place | 0.1.2 | This release |
|---|---|---|
| version source | `package.json` `version` | `Cargo.toml` `[workspace.package] version` |
| build step | `setup-bun`, `bun install --frozen-lockfile`, `bun run build` | pinned Rust toolchain, `cargo build --release --locked --target <triple>` |
| Linux targets | glibc Bun binary | `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` (static) |
| macOS targets | Bun binary | `aarch64-apple-darwin`, `x86_64-apple-darwin` |
| platform smoke test | `bun test tests/smoke/binary.test.ts` | `cargo test --test smoke` with `DEBASER_BINARY=<path>`, `DEBASER_EXPECTED_VERSION`, `DEBASER_EXPECTED_TARGET` |
| size check | none | `cargo xtask size-check <binary>` in CI and in the release build job |
| release helpers | `bun scripts/release/version.ts`, `render.ts`, `bun -e` in `guard.sh` | `cargo xtask release parse-tag`, `is-prerelease`, `is-newer`, `sums`, `render` |
| channel workflows | `setup-bun` and `bun scripts/release/...` | the same steps calling `cargo xtask release ...` |
| naming, hashing, rendering | in the `publish` job, so a dry run never reached them | a read-only `assemble` job that runs in dry runs too and uploads `release-files`; `publish` downloads them (FR-034) |
| guard in a dry run | refuses a commit off `origin/main` or without a green `ci.yml` run | only warns about those two, so a branch can be tried before merge; tag, version and existing-release checks still refuse (FR-034) |

## Size check (FR-023)

```text
cargo xtask size-check <binary> [--limit-mb 10]
```

- Exit 0 and one line `<binary>: <size> MB (limit 10 MB)` when the binary is at most 10 MB (10 × 1024 × 1024 bytes).
- Exit 1 and `<binary> is <size> MB, over the limit of 10 MB` otherwise.

## CI (`ci.yml`)

Runs on `ubuntu-latest` and `macos-latest` for every push to main and every pull request:

1. `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`
2. `cargo test --workspace` (unit, integration, schema and smoke tests)
3. `cargo build --release`, then `cargo xtask size-check target/release/debaser`
4. `cargo xtask schema --check` (FR-028), `cargo xtask inventory check` (FR-012a)
5. While TypeScript exists: install Bun 1.4.4, `bun run build`, then the parity suite in compare mode against `dist/debaser`. The existing Bun jobs keep running until the removal step.
6. After removal: the parity suite in check mode.

## Removal step (FR-026)

These are deleted: `src/**/*.ts`, `tests/**/*.ts`, `scripts/release/*.ts`, `scripts/test-parallel.sh`, `package.json`, `bun.lock`, `bunfig.toml`, `tsconfig.json`, and the Bun steps in every workflow. These are rewritten for Cargo: `README.md` (from source, development), `docs/release.md` and the guide's build pages. The parity suite switches to check mode in the same change.
