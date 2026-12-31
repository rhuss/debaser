# Contract: `debaser config --json`

One JSON object on standard output. Each key is a setting's key path; each value is an object with `value` and `source`.

```json
{
  "branch":        { "value": "debaser",       "source": "default" },
  "base_recipe":   { "value": "auto",          "source": "default" },
  "rebase":        { "value": "all",           "source": "set" },
  "tree":          { "value": "../corgi-debaser", "source": "default" },
  "publish.remote":{ "value": null,            "source": "default" },
  "publish.branch":{ "value": null,            "source": "default" },
  "harness.kind":  { "value": "claude",        "source": "set" },
  "harness.command":{ "value": ["claude", "-p", "Follow the instructions in {prompt_file}", "--allowedTools", "Read,Edit,Write,Grep,Glob", "--setting-sources", "user", "--strict-mcp-config"], "source": "default" },
  "harness.timeout":{ "value": "15m",          "source": "default" },
  "harness.attempts":{ "value": 3,             "source": "default" },
  "harness.tasks": { "value": {},              "source": "default" }
}
```

Rules:

- Key order follows the settings table, not alphabetical order.
- `value` is the effective value: the profile-expanded argv for `harness.command` (an array of strings), the timeout as the patch list stores it (a duration string such as `"1h30m"`, or a whole number of seconds) with the rendered default `"15m"` when no value is set, `"auto"` for `base_recipe` and the build directory beside the checkout for `tree` when they are not set, and `null` when a setting has no effective value (no publishing, no agent).
- `source` is `default` or `set`, by presence in the patch list. `branch` is always in the file, so it is `set` only when it differs from `debaser`.
- `harness.tasks` is an object keyed by task name, each with `kind` and `command` in the same `{value, source}` shape; a task that sets nothing is absent.
- `debaser config --json <prefix>` prints the same shape with only the matching keys.
- The document is stable enough for scripts: keys are added only for new settings, and existing keys keep their names and shapes.
