# Contract: `debaser config`

## Forms

| Invocation | Effect |
|---|---|
| `debaser config` | every setting, its effective value and its source |
| `debaser config <prefix>` | only the settings whose key path starts with the prefix |
| `debaser config --json` | the same map as JSON (see `json.md`) |
| `debaser config set <key> <value>` | validate, write, print the change |
| `debaser config unset <key>` | remove the value, print the change |
| `debaser config set harness.kind` | list the profiles with a one-line description and availability |

## Display

Plain output on a terminal that takes colors (colors depend on theme; text shown plain here):

```
upstream      tals/corgi · remote upstream · branch main            set
branch        debaser                                               set
rebase        all                                                   set
tree          ../corgi-debaser                                      default
publish       none                                                  default

harness
  kind        claude                                                default
  command     claude -p "Follow the instructions in {prompt_file}" --allowedTools Read,Edit,Write,Grep,Glob --setting-sources user --strict-mcp-config
                                                                     default
  timeout     15m                                                   default
  attempts    3                                                     default
  tasks       (none)                                                default

patch list    .git/debaser/patches.json
```

- Source markers: `default` dimmed, `set` plain; off a terminal the words stay and the styling goes.
- A harness with no kind and no command reads `harness  no agent` plus the timeout and attempts defaults.
- `harness command` wraps to the terminal width; the full argv prints as one value in `--json`.
- A task that names its own kind or command is listed under `tasks` with its effective call.
- An unknown prefix is refused: `debaser config: no setting starts with "harness.timout"; known prefixes: harness, harness.tasks, publish`.

## Set and unset

```
$ debaser config set harness.kind claude
harness.kind  (none) → claude
  command  claude -p "Follow the instructions in {prompt_file}" --allowedTools Read,Edit,Write,Grep,Glob --setting-sources user --strict-mcp-config
  warning: claude is not on PATH; the value is saved
```

```
$ debaser config set harness.timeout 10m
harness.timeout  15m → 10m
```

```
$ debaser config unset harness.timeout
harness.timeout  10m → 15m (default)
```

```
$ debaser config set upstream.repo acme/widget
debaser config: upstream.repo belongs to debaser add; use debaser add --upstream <owner/repo>
```

```
$ debaser config set harness.attempts 0
debaser config: harness.attempts must be a whole number, at least 1
```

## Errors

| Case | Behavior |
|---|---|
| unknown key | refused, lists the known key paths |
| command-owned key | refused, names the owning command |
| invalid value | refused with the expected shape; the file is untouched |
| unterminated quote or empty argv | refused, quoting rule described |
| `--json` with `set` or `unset` | refused as a usage error before anything runs, the profile listing included |
| another command holds the lock | refused as a concurrent run (same exit as other commands) |
| no patch list | refused: `no patch list yet; create one with debaser add <source>` |
| result would not load | refused, names what is missing or invalid |
| `branch` set or unset onto a name whose own refs exist, either with local commits the upstream does not have or without a tracking ref to compare against | refused, names the ref; the file is untouched |

## Exit codes

0 on success, including an `unset` of a value that was never set (reported as already the default); 1 for every refusal (unknown key, bad value, missing argument, the lock, a load refusal), as debaser's other commands use 1 for usage and precondition errors. Exit 2 stays reserved for a stop at a merge conflict.
