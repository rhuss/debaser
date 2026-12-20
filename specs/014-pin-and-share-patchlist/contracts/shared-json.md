# Contract: the shared patch list file (`schemas/shared-1.json`)

Field rules are in [data-model.md](../data-model.md#sharedlist-new-file-schemasshared-1json). Example of a pinned export with every patch kind and a recipe override:

```json
{
  "$schema": "https://ro14nd.de/debaser/schemas/shared-1.json",
  "version": 1,
  "upstream": {
    "url": "https://github.com/acme/widget.git",
    "branch": "main",
    "pin": { "commit": "3f2a1b0c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a", "tag": "v1.2.3" }
  },
  "branch": "debaser",
  "base_recipe": "bun-ts",
  "patches": [
    {
      "source": { "kind": "pr", "repo": "acme/widget", "number": 109 },
      "description": "Faster startup",
      "added": "2026-11-02",
      "acceptance": { "run": ["{output}", "--version"], "match": "widget \\d+" }
    },
    {
      "source": { "kind": "fork-branch", "repo": "other/widget", "branch": "voice/dictation" },
      "description": "Voice dictation",
      "added": "2026-11-20",
      "pin": "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678"
    },
    {
      "source": { "kind": "fork-branch", "repo": "me/widget", "branch": "fix-jump-to-blocked" },
      "description": "own branch, shared from the fork",
      "added": "2026-12-01"
    }
  ],
  "recipe": {
    "text": "[steps]\nafter_build = [\"./scripts/install.sh\"]\n\n[prompts.conflict]\nfile = \"prompts/conflict.md\"\n",
    "prompts": { "prompts/conflict.md": "Resolve conflicts by keeping upstream's API.\n" }
  }
}
```

An unpinned export has no `upstream.pin`. A list without a local recipe has no `recipe`.

Never present: `harness`, `tree`, `publish`, `rebase`, `retired`, the upstream remote name, any credential, any `file://` path.
The one exception is an absolute local path inside the inlined recipe text or a prompt file: it travels as it is, and `export` warns that the receiver may need to change it ([cli.md](cli.md), FR-011).

Compatibility: later debaser versions MUST read version 1 files. A file with a higher version is refused by this debaser with the version it found.
