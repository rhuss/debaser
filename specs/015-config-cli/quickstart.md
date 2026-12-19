# Quickstart: Config CLI and harness profiles

End-to-end checks that prove the feature works. Run from a test checkout with a patch list already created by `debaser add`.

## 1. Read the configuration

```bash
debaser config
```

Expected: every setting with a value and a `default` or `set` marker; `harness` shows `no agent` on a list without a harness, with `timeout 15m` and `attempts 3` marked default.

```bash
debaser config harness
debaser config --json | jq '.["harness.kind"]'
```

Expected: the subtree only, and `{"value": null, "source": "default"}`.

## 2. Choose an agent

```bash
debaser config set harness.kind claude
```

Expected: `harness.kind (none) → claude`, followed by the expanded call

```
claude -p "Follow the instructions in {prompt_file}" --allowedTools Read,Edit,Write,Grep,Glob --setting-sources user --strict-mcp-config
```

and a warning when `claude` is not on `PATH`.

```bash
debaser config set harness.command "claude-private -p {prompt_file} --allowedTools Read,Edit"
debaser config --json | jq '.["harness.command"]'
```

Expected: the custom argv with `source: set`, and a run would start `claude-private`.

```bash
debaser config set harness.kind codex
```

Expected: the kind changes, the custom command stays, and a warning says a custom command is still set.

```bash
debaser config set harness.kind plain
```

Expected: accepted, because the custom command is still set and wins; a
`plain` agent runs that command. The built-in call has no part in it.

```bash
debaser config unset harness.command
```

Expected: refused, because `plain` without a command has no call; the file is
unchanged. Clearing the kind first, or keeping a command, resolves it.

```bash
debaser config set harness.kind nonsense
```

Expected: refused, listing `claude, codex, pi, opencode, plain`.

## 3. Durations

```bash
debaser config set harness.timeout 10m
debaser config set harness.timeout 1h30m
debaser config --json | jq -r '.["harness.timeout"].value'
debaser config set harness.timeout ten
```

Expected: `10m` and `1h30m` are accepted and displayed as such; `ten` is refused.

A patch list that still has `timeout_seconds` fails to load with `harness.timeout_seconds is now harness.timeout`.

## 4. Refusals

```bash
debaser config set upstream.repo acme/widget
debaser config set harness.attempts 0
debaser config set harness.timout 10m
debaser config unset harness.timeout
```

Expected: the first names `debaser add`; the second names the accepted shape; the third lists the known keys; the fourth shows the value going back to `15m (default)`.

## 5. Write safety

```bash
debaser config unset harness.kind      # with a custom command still set
debaser config                         # command runs as plain
debaser config unset harness.command   # no agent left
```

Expected: the first leaves a command without a kind (plain adapter); the last leaves `no agent`, and the file loads.

While another debaser command holds the lock:

```bash
debaser config set harness.attempts 5
```

Expected: refused as a concurrent run, file untouched.

## 6. Build with a profile

```bash
debaser config set harness.kind claude
debaser build
```

Expected: section 5 left no agent, so the kind is set again first; on a conflict, the agent runs with the effective call; the stop and log name the same command the display shows. `harness.timeout` appears by name in the timeout stop.

## 7. Checks

```bash
cargo test
cargo test --features slow-tests --test integration config::
cargo test --features slow-tests --test integration harness::
cargo test --features slow-tests --test parity
cargo xtask schema --check
cargo xtask schema check-guide
cargo xtask inventory check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --check
```

Expected: all pass; only the parity scenarios touched on purpose differ.
