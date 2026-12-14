# JSON contract: optional additions only (FR-022)

Every existing key keeps its name, type and place. The keys below are new and appear only when they have something to say; a reader that ignores them sees the documents of today. `run.json` is internal (data-model.md).

## `result.json` and `build --json` / `rebase --json`

An entry of `patches` for an own patch (it has `rebase`) gains, after `rebase` and `replacedLocal`:

| Key | Type | When | Meaning |
|---|---|---|---|
| `fixes` | array of strings | the branch's result has agent fixes not pushed before this run (`RebaseResult.review`) | full ids of the agent's fix commits on the branch, oldest first |
| `fixesAccepted` | boolean | with `fixes` | the fixes are accepted (a held branch: `false`) |

```json
{
  "source": { "kind": "branch", "name": "fix-jump-to-blocked" },
  "display": "fix-jump-to-blocked",
  "state": "merged",
  "rebase": "rebased",
  "fixes": ["1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b"],
  "fixesAccepted": false,
  "merges": true,
  "checks": "pass",
  "acceptance": "none"
}
```

`exitCode` and `outcome` keep their rules; a run whose only unpushed branches were held exits 0 (`outcome` as for any successful run).

## `status --json`

`patches[].rebaseDetail` of kind `pending` keeps `command` (the raw `git push` command, as today) and gains:

| Key | Type | When | Meaning |
|---|---|---|---|
| `fixes` | array of strings | the branch has recorded agent fixes still on it | full ids, oldest first |
| `fixesAccepted` | boolean | with `fixes` | accepted (by naming, a yes or `--accept-fixes`) but not pushed yet |

```json
{ "kind": "pending", "command": "git push --force-with-lease=refs/heads/mine:9a2b6c2… origin a72911b…:refs/heads/mine", "fixes": ["1a2b3c4d…"], "fixesAccepted": false }
```

The document gains a top-level key, last, only when the build branch waits for a push (research R6):

| Key | Type | Meaning |
|---|---|---|
| `unpushedBuild` | object `{ "branch": string, "commit": string }` | the build branch and the tip its last `build --push` could not push |

## `debaser push`

No JSON output: `--json` is not accepted (a usage error, as for any option a command does not take).
