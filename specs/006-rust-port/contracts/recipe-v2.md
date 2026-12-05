# Contract: Recipe format v2 and `debaser recipe`

Covers FR-027 to FR-033, User Story 6 and part (b) of FR-002a. The research decisions behind it are R10 to R12 in [research.md](../research.md).

## Where recipes come from

Layers, lowest first. Each layer extends the one below it.

| Layer id | Source | Notes |
|---|---|---|
| `base:<name>` | built-in base recipe | chosen as described under "Choosing the base" |
| `project:<owner/repo>` | built-in project recipe whose `repository` matches the patch list's upstream | at most one |
| `repo:.debaser/recipe.toml@<sha7>` | the file at the upstream tip | used only once trusted (`debaser trust`), unchanged from 0.1.2 |
| `local` | `<dir>/recipe.toml` | the user's own layer |

Layer ids appear in `debaser recipe` output and in error messages. 0.1.2 called the lowest layer `generic:<name>`. v2 renames it to `base:<name>` (FR-002a, b).

## Choosing the base

The first of these that applies:

1. `base_recipe` in the patch list
2. `base` in the highest layer that sets it (local, then repository, then project)
3. the one base recipe whose `detect_files` exist at the upstream tip
4. no base, which is allowed when at least one other layer exists

When step 3 finds several matches, or no layer exists at all, debaser refuses with the 0.1.2 wording, using the v2 key names: `name one with "base_recipe" in the patch list`.

## Keys

All keys are optional unless marked otherwise. Unknown keys are refused (FR-030).

| Key | Type | Meaning | Allowed in |
|---|---|---|---|
| `version` | integer, **required**, must be `2` | recipe format version | all |
| `name` | string | the base recipe's name, which `base` and `base_recipe` refer to | built-in base recipes only |
| `repository` | string `owner/repo` | the upstream this project recipe applies to | built-in project recipes only |
| `detect_files` | array of paths | files at the upstream tip that select this base recipe automatically | built-in base recipes only |
| `base` | string | the base recipe this file builds on | project, repository, local |
| `project` | string | the project's short name used in reports and prompts (default: the repository name) | all |
| `replace_steps` | boolean | drop all inherited steps and use only this layer's | project, repository, local |
| `temporary_files` | array of globs | files the build leaves behind that are never part of a fix | all |
| `[dependencies]` | table | how dependencies are installed | all |
| `dependencies.step` | string | the step that installs dependencies; it runs only when needed | all |
| `dependencies.when_changed` | array of paths | the step runs again when one of these files changed | all |
| `dependencies.marker` | path | the step also runs when this path is missing | all |
| `[artifact]` | table | what the build produces and where it goes | all |
| `artifact.path` | path | where the build writes the artifact; `{artifact}` in a command stands for it | all |
| `artifact.install_to` | path | where a successful build installs the artifact | all |
| `artifact.after_install` | command (array of strings) | runs after the install, for example to reload a service; `[]` switches an inherited one off | all |
| `[[steps]]` | array of tables | the checks and the build, in order | all |
| `steps[].name` | string, **required** | unique within the merged recipe; a step with an inherited name replaces it in place | all |
| `steps[].run` | command, **required** | the command as an argument array; `{artifact}`, `{root}` and `{tests}` are filled in | all |
| `steps[].parser` | `bun-test`, `tsc`, `cargo-test` or `generic` | how failures are read from the log (default `generic`) | all |
| `steps[].timeout` | positive number of seconds | the step fails after this time | all |
| `steps[].before` / `steps[].after` | step name | where a new step goes among the inherited ones (one of them) | all |
| `steps[].tests` | array of strings | what `{tests}` stands for on a full run (default: all tests) | all |
| `[prompts.<name>]` | table | replaces one harness prompt; `<name>` is `conflict`, `check`, `acceptance`, `rebase_conflict`, `rebase_check` or `handoff` | all |
| `prompts.<name>.text` | string | the prompt text | all (exactly one of `text` and `file`) |
| `prompts.<name>.file` | path | a Markdown file with the prompt text, relative to the recipe file | all (exactly one of `text` and `file`) |

The merge rules are those of 0.1.2 under the new names. Steps merge by name. `replace_steps` clears the inherited steps. `[dependencies]` and `[artifact]` merge key by key. `temporary_files` are combined across layers. Provenance is recorded for every value.

## Example

```toml
#:schema https://ro14nd.de/debaser/schemas/recipe-2.json
# Project recipe for tals/corgi (Bun/TypeScript plus Zig).
version = 2
repository = "tals/corgi"
base = "bun-ts"
project = "corgi"

[artifact]
path = "dist/corgi-debaser"
install_to = "dist/corgi-custom"
after_install = ["./dist/corgi-custom", "reload"]

[[steps]]
name = "typecheck"
run = ["bun", "typecheck.ts"]
parser = "tsc"

# The unit tests need the native layer built first.
[[steps]]
name = "native"
run = ["bun", "build.ts", "--native-only"]
before = "test"

[[steps]]
name = "test"
run = ["bun", "test", "{tests}", "--timeout", "60000"]
parser = "bun-test"
tests = ["src"]

[[steps]]
name = "build"
run = ["bun", "build.ts", "--outfile", "{artifact}"]
```

## Error messages (FR-030, FR-031)

Every recipe error is printed as debaser errors always are: the first line is prefixed with `debaser: `, and explanation lines are indented by two spaces. Exit code 1.

| Case | First line | Explanation lines |
|---|---|---|
| TOML syntax | `<file>:<line>:<col>: <parser message>` | `  see debaser recipe schema` |
| unknown key | `<file>:<line>:<col>: unknown key <path>` | `  did you mean <closest>?` when the edit distance is at most 2, then `  see debaser recipe schema` |
| wrong type | `<file>:<line>:<col>: <path> must be <expected>` | none |
| missing required key | `<file>: <path> is required` | none |
| `prompts.<name>` with both or neither of `text` and `file` | `<file>:<line>:<col>: prompts.<name> needs exactly one of text and file` | none |
| no `version` | `<file> uses the recipe format of debaser 0.1.x` | `  rewrite it in the current format: debaser recipe schema prints it,`<br>`  and https://ro14nd.de/debaser/ describes each key` |
| `version` above 2 | `<file>: version <n> is newer than this debaser understands (2); upgrade debaser` | none |
| a key in a layer where it is not allowed | `<file>:<line>:<col>: <key> is only allowed in <layers>` | none |

`<file>` is the path as 0.1.2 prints it: the local path, `.debaser/recipe.toml at <sha7>` for the repository layer, or `<name> recipe` for built-in ones. `<path>` uses dots and indices (`steps[2].parser`).

## `debaser recipe schema` (FR-029)

- Usage line, added to the usage text after the `recipe [--json]` entry:

  ```text
    recipe schema         print the JSON Schema of recipe files
  ```

- Prints `schemas/recipe-2.json` (embedded at build time) to standard output byte for byte; the file ends in a newline, so `debaser recipe schema > recipe-2.json` reproduces it. Exit code 0.
- Takes no options. Extra arguments are a usage error (exit 1, 0.1.2 wording).
- Needs no repository, debaser directory, lock or git, and skips the 0.1.x check.

## `debaser recipe` and `debaser recipe --json` (FR-002a, b)

The plain output keeps the 0.1.2 layout (`views/recipe.ts`), with v2 key names and layer ids. The JSON keeps the 0.1.2 structure and the tool-wide naming rule (see "Naming rule" below): output keys are camelCase.

| 0.1.2 key | v2 key |
|---|---|
| `generic` | `base` |
| `projectName` | `project` |
| `install` | `dependencies` (`{step, whenChanged, marker}`) |
| `artifact` `{output, install}` | `artifact` `{path, installTo, afterInstall}` |
| `afterBuild` | `artifact.afterInstall` |
| `leftovers` | `temporaryFiles` |
| `prompts` (name to layer) | unchanged |
| `untrustedRepoRecipe` | unchanged |
| `layers`, `layerSources`, `steps[] + layer`, `provenance`, `config` | unchanged |

Steps keep their fields as single words (`name`, `run`, `parser`, `timeout`, `before`, `after`, `tests`, `layer`). Provenance keys use the recipe file spelling, for example `artifact.install_to` and `dependencies.when_changed`, because they name keys the user writes.

## Naming rule

One rule for the whole tool:

- Files people write and files debaser stores use `snake_case`: recipes (TOML), `patches.json` and the state files.
- JSON that debaser prints (`--json`) uses `camelCase`, as all 0.1.2 output does.
- Paths that name a key in a file use the file's spelling: provenance keys and the key paths in error messages (`steps[2].parser`, `artifact.install_to`).

## Published schemas

| File in repository | URL | Content |
|---|---|---|
| `schemas/recipe-2.json` | `https://ro14nd.de/debaser/schemas/recipe-2.json` | JSON Schema (draft 2020-12) of one recipe file |
| `schemas/patches-2.json` | `https://ro14nd.de/debaser/schemas/patches-2.json` | JSON Schema of `patches.json` v2 |

Both are generated by `cargo xtask schema`, and CI fails when the committed file differs from the generated one. The guide site copies them to `/schemas/`.
