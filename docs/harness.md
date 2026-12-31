# Agent harnesses

debaser can hand merge conflicts, failing checks, failing acceptance checks
and own-branch rebases to an AI agent. It always checks the agent's result
itself before accepting it, and every accepted change becomes its own commit
(`Resolved-By: harness` on a merge, `Fixed-By: harness` on a fix).

For a build, the agent runs in the build directory (`../<checkout>-debaser`
by default, see the README), and its prompt names it. Own-branch rebases run
in throwaway worktrees.

## Configuration

The harness lives in the `harness` section of `patches.json`:

```json
"harness": {
  "kind": "claude",
  "timeout": "15m",
  "attempts": 3,
  "tasks": {
    "rebase": { "kind": "pi" }
  }
}
```

- `kind` names an agent: `claude`, `codex`, `pi`, `opencode` or `plain`.
  A named agent runs its built-in call, so no command has to be written (the
  table below lists them). `plain` has no built-in call and needs a
  `command`; a `command` without a `kind` means `plain`. A harness with
  neither a `kind` nor a `command` means no agent.
- `command` replaces the built-in call, and the kind's adapter still reads
  the output. It is the command you write, with `{prompt_file}` standing for
  the prompt file debaser writes. The prompt path is also in
  `DEBASER_PROMPT`, and `DEBASER_TASK` names the task (`conflict`, `check`,
  `acceptance`, `rebase-conflict`, `rebase-check`). Standard input is closed.
- The adapter adds only the flags that turn on the agent's event stream; it
  never adds or translates permission flags. The log keeps readable text, the
  raw stream is kept as `prompts/NN-<task>.jsonl`, and token counts go into
  the report. `plain` logs the output as it comes and records tokens as
  unknown.
- `timeout` (default `15m`) ends the harness and every process it started.
  Write whole seconds (`900`), or integer `s`, `m` and `h` units, also
  combined (`90s`, `10m`, `1h30m`).
- `attempts` (default 3) bounds the tries per problem; the whole run stops
  with exit code 5 once the harness has made attempts × (steps + acceptance
  checks) fixes and a step still fails.
- `tasks` names a different agent per task (`conflict`, `check`,
  `acceptance`, `rebase`); each falls back to the top-level harness. A task
  entry that sets `command` without its own `kind` uses the `plain` adapter,
  not the top-level kind; limits always come from the top level.

`debaser config set harness.kind <name>` chooses an agent, and
`debaser config` shows the effective call and whether each value is a
built-in default or set. The config command writes the same file.

## Built-in calls

A named agent runs exactly this call. Debaser appends only the agent's
streaming flags.

| Kind | Call |
| --- | --- |
| `claude` | `claude -p "Follow the instructions in {prompt_file}" --allowedTools Read,Edit,Write,Grep,Glob --setting-sources user --strict-mcp-config` |
| `codex` | `codex exec --sandbox workspace-write --skip-git-repo-check "Follow the instructions in {prompt_file}"` |
| `pi` | `pi -p --no-approve --tools read,edit,bash "@{prompt_file}"` |
| `opencode` | `opencode --standalone run --auto "Follow the instructions in {prompt_file}"`, with `OPENCODE_CONFIG_PROJECT_DISABLE=1` in its environment |
| `plain` | none; a command is required |

The base allowed set is deliberately small: read, edit, write, glob and grep.
pi's call grants read, edit and bash; codex and opencode take no allow-list.
The built-in calls run in the build directory, which holds the merged
third-party patches, so they pin what that tree may grant: claude loads only
your user-level settings (`--setting-sources user`) and starts no MCP servers
(`--strict-mcp-config`), so a `.claude/settings.json` or `.mcp.json` inside
the build tree cannot widen the tool set, run hooks or start servers, and
codex keeps its sandbox. opencode has no flag that skips a project config, so
its call runs a private server (`--standalone`) and sets
`OPENCODE_CONFIG_PROJECT_DISABLE=1` there, which ignores the build tree's
`opencode.json` (commands, MCP servers). The flag matters because a plain
`opencode run` attaches to the shared background service, whose environment
comes from the service process and not from the call, so the env pin alone
would be a no-op while a service is running (verified against OpenCode 2.5.1).
pi's call passes `--no-approve`, which ignores project-local files for the
run, so the build tree's `.pi` files stay unloaded whatever pi's saved trust
says; without the flag, pi's trust lookup walks up through parent
directories, and a build tree inside a repository you trusted would load them
(verified against pi 1.9.1).
A custom `command` runs without these flags and that added environment, and
decides itself what it loads.
Project-specific commands (test runners, type checkers, package managers) are
not part of a built-in call. Add them with `command`.

## Custom commands

A `command` replaces the built-in call and keeps the adapter. Grant each
agent what it needs and no more.

### claude

```json
{ "command": ["claude", "-p", "Follow the instructions in {prompt_file}", "--allowedTools", "Read,Edit,Grep,Glob,Bash(bun test:*),Bash(bunx tsc:*)"], "kind": "claude" }
```

debaser adds `--output-format stream-json --verbose`. Put the prompt before
`--allowedTools`: that option takes several values, so a prompt after it is read
as one more tool name and claude gets no prompt ("Input must be provided either
through stdin or as a prompt argument").

### codex

```json
{ "command": ["codex", "exec", "--sandbox", "workspace-write", "--skip-git-repo-check", "Follow the instructions in {prompt_file}"], "kind": "codex" }
```

debaser adds `--json` after `exec`.

### pi

```json
{ "command": ["pi", "-p", "--tools", "read,edit,bash", "@{prompt_file}"], "kind": "pi" }
```

debaser adds `--mode json`. pi reads standard input when it is a pipe; debaser
closes it, so pi takes the prompt from the file.

### opencode

```json
{ "command": ["opencode", "run", "--auto", "--agent", "debaser-fixer", "Follow the instructions in {prompt_file}"], "kind": "opencode" }
```

debaser adds `--format json`. Unattended runs need `--auto`, which you put in
the command; define the `debaser-fixer` agent with the tools and permissions
you allow.

### Any other command

```json
{ "command": ["./scripts/my-agent.sh", "{prompt_file}"] }
```

Its output is logged line by line; tokens are unknown.

A harness command that is not executable is a warning, and the run behaves
as without a harness (exit 2 at a conflict, 3 at a failing check). A harness
that runs but exits non-zero without an acceptable result (for example an
expired login) uses up its attempts at once: the run stops with exit 5,
naming its exit code and last output line, and `debaser continue` asks it
again.

## What debaser accepts

- **Conflicts**: no conflict markers left, only the conflicted files changed,
  nothing committed by the agent. Files resolved by recorded resolutions
  (rerere) stay resolved and staged across attempts.
- **Fixes**: something changed. A commit the agent made is undone with its
  changes kept, and debaser commits them as `debaser: fix <step> (agent)`.
  Every step then runs again from the first.
- A rejected attempt is undone to the state before it and retried from there.
- Fixes on the integration branch are never carried into the next build;
  the patches they point at get handoff prompts in the report instead.
