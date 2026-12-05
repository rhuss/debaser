# Contract: State files v2, the upgrade check and the refusal message

Covers FR-017 to FR-020, User Story 4 and the edge cases about mixed and newer files. The field-level layouts are in [data-model.md](../data-model.md). The decisions are R13 and R14 in [research.md](../research.md).

## Layout (unchanged from 0.1.2, FR-017a)

```text
<dir>/                          --dir > DEBASER_DIR > <git-common-dir>/debaser
├── patches.json                v2
├── recipe.toml                 user input, recipe format v2 (not state)
├── trust.json                  v2
├── run.json                    v2, only while a run is stopped or running
├── timings.json                v2
├── manifest.json               v2
├── lock                        0.1.2 content, no version (on purpose)
├── work/                       unchanged
└── reports/
    ├── latest -> <id>          unchanged
    ├── <YYYYMMDD-HHMMSS>[-n]/  report.md (unchanged), result.json (v2 envelope), logs, prompts, handoffs (unchanged)
    └── rollback-<stamp>/       unchanged
```

`<absolute-git-dir>/debaser-installed` and the artifact's `.prev` copy stay where 0.1.2 puts them.

## Versions

| File | 0.1.x | This release | Newer |
|---|---|---|---|
| `patches.json` | `version` 1 | `version` 2 | > 2 |
| `run.json` | no `version` | `version` 2 | > 2 |
| `trust.json` | `version` 1 | `version` 2 | > 2 |
| `timings.json` | `version` 1 | `version` 2 | > 2 |
| `manifest.json` | `version` 1 | `version` 2 | > 2 |
| `reports/latest/result.json` | top-level `version` 1 | envelope `version` 2 | > 2 |
| `recipe.toml` (any layer) | no `version` key | `version = 2` | > 2 |

A file that is missing is fine. A file that cannot be parsed as JSON is reported as in 0.1.2 (`<path>: expected an object` and similar) and is not taken for 0.1.x.

## When the check runs

`upgrade::check(dir)` runs once per command, after argument parsing and directory resolution, and before the lock is taken or any file is read for real. It is skipped for `--version`, `--help`, usage errors and `recipe schema`. It reads the files above only to look at their version.

## Refusal: 0.1.x state found (FR-018, FR-019)

Exit code 1. Nothing in `<dir>` is created, changed or removed. The text goes to standard error (two-space explanation lines, as for every debaser error):

```text
debaser: <dir> holds state from debaser 0.1.x (<file> has version <v>), which this version does not read
  finish or roll back any stopped run with debaser 0.1.x before upgrading
  to start afresh, move the old directory aside and add your patches again:
    mv <dir-q> <aside-q>
    debaser add <source>
```

When `<dir>/recipe.toml` exists, two more lines follow:

```text
  then copy your local recipe back and rewrite it in the current recipe format (debaser recipe schema):
    cp <aside-q>/recipe.toml <dir-q>/recipe.toml
```

Placeholders:

- `<file>` is the first 0.1.x file found, in the table order above.
- `<v>` is its version, or `none` when the field is missing.
- `<dir-q>` and `<aside-q>` are the paths quoted for a POSIX shell: bare when they contain only `[A-Za-z0-9_./-]`, single-quoted otherwise.
- `<aside>` is `<dir>.0.1`. When that path exists, debaser uses `<dir>.0.1-2`, `<dir>.0.1-3` and so on, the first free name.
- `--dir` or `DEBASER_DIR` does not change the commands, because `<dir>` is already absolute.

## Refusal: file from a newer debaser

Exit code 1. This is the 0.1.2 wording, with the version this release understands:

```text
debaser: <path>: version <n> is newer than this debaser understands (2); upgrade debaser
```

## Downgrade to 0.1.2

0.1.2 loads `patches.json` before any other state file. It refuses `version` 2 with its own message (`... is newer than this debaser understands (1); upgrade debaser`) before it reads or writes `trust.json` or `timings.json`, so a downgrade cannot overwrite the new files.

## Writes

Every JSON state file is written to `<path>.tmp-<pid>` in the same directory and then renamed over the target. The `reports/latest` link is created as `latest.tmp-<pid>` and renamed over `latest`. `report.md` and the logs are written in place, as in 0.1.2, because they are not read back.

## Release notes and README (FR-020)

The first Rust release (0.2.0) carries this block in its release notes and in the README's upgrade section:

1. With debaser 0.1.x, finish (`debaser continue`) or roll back (`debaser rollback`) any stopped run.
2. Save your patch list for reference: `debaser list --json > patches-0.1.json`.
3. Upgrade debaser.
4. Move the old directory aside as debaser's message shows, and add your patches again with `debaser add`.
5. Rewrite any recipe (`<dir>/recipe.toml`, `.debaser/recipe.toml` in your repository) in the new format. `debaser recipe schema` prints the format.
6. Recipe steps that read `DEBASER_MANIFEST` must read the v2 manifest (see the guide).
