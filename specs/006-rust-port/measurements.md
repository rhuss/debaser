# Measurements: Port debaser to Rust

## Startup time (SC-005)

**Target**: `debaser --version` completes in under 20 ms warm and under 100 ms cold on the maintainer's macOS machine (0.1.2: about 35 ms and 320 ms).

**Result**: met. Warm 4.4 ms, cold 8.7 ms (means).

### How it was measured

```bash
cargo build --release --locked
scripts/measure-startup.sh target/release/debaser dist/debaser | tee target/startup/summary.txt
```

- Warm: hyperfine without a shell (`--shell=none`), 20 warm-up runs, then 200 runs.
- Cold: 20 runs; before each, `sync && sudo purge` drops the file cache, then one hyperfine run times the start.
- Floor: 200 warm runs of `/usr/bin/true`, the cost of starting any process on this machine.
- Reference: `dist/debaser`, the TypeScript build of 0.1.3 (`bun run build`), measured the same way and not checked.
- Raw data: hyperfine's JSON exports in `target/startup/` (`checked-*`, `reference-*`, `floor-warm.json`, one file per cold run in `*-cold-runs/`).

### Setup

| | |
|---|---|
| Date | 2026-12-04, run by the maintainer in a terminal of their own |
| Machine | Apple M4 Pro, 48 GB, macOS 26.7.3 |
| Tool | hyperfine 2.0.0 |
| Checked binary | `target/release/debaser`, 0.2.0, 2.49 MB, built from `b7c6d03` (`aarch64-apple-darwin`, release profile) |
| Reference binary | `dist/debaser`, 0.1.3, 89.7 MB (Bun compile) |

### Results (wall clock, ms)

| Binary | Start | Mean | Stddev | Min | Max | Limit |
|---|---|---|---|---|---|---|
| 0.2.0 (Rust) | warm | 4.4 | 0.6 | 3.7 | 8.6 | < 20 |
| 0.2.0 (Rust) | cold | 8.7 | 2.0 | 6.6 | 13.5 | < 100 |
| 0.1.3 (TypeScript) | warm | 18.1 | 0.8 | 16.7 | 22.1 | |
| 0.1.3 (TypeScript) | cold | 134.1 | 23.0 | 107.8 | 177.1 | |
| `/usr/bin/true` (floor) | warm | 3.0 | 0.5 | 2.4 | 4.9 | |

The Rust binary starts about 4 times faster warm and about 15 times faster cold than 0.1.3. Warm, it is 1.4 ms above the floor of starting any process.

### Notes

- Measured inside a Claude Code session, the same machine shows a floor of about 13 ms (`/usr/bin/true`) and about 15 ms warm for `debaser --version`: the session's sandbox adds the cost to every process start. The values above come from a plain terminal.
- The first maintainer run stopped at the cold half: hyperfine runs its `--prepare` command without the terminal, where macOS's per-terminal sudo ticket does not apply. The script now drops the cache itself before each cold run (`d7debcb`).
- The spec's 0.1.2 values (35 ms and 320 ms) come from an earlier measurement; the 0.1.3 numbers here come from the same script, machine and session as the Rust ones.
