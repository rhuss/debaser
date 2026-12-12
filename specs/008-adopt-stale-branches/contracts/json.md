# Contract: JSON output

Two additions, both present only when a branch was moved or is an older copy (FR-010). Every other key, value and order stays as it is; a run or `status` without a diverged own branch prints exactly what it printed before.

## `build --json` and a build's `result.json`: `replacedLocal`

A string, the local branch's commit before the run took origin's copy, on the entry of the patch whose branch was moved, wherever an output already lists that patch, whichever phase moved it (the rebase phase, or with `--rebase off` the step after the fetch). It sits right after `rebase` when the entry has one, otherwise where `rebase` would be (after `state`, `pr` or `link`), and before `merges`.

A build that moved `fix-jump-to-blocked`, which was then already on upstream:

```json
"patches": [
  {
    "source": {
      "kind": "branch",
      "name": "fix-jump-to-blocked"
    },
    "display": "fix-jump-to-blocked",
    "state": "merged",
    "rebase": "current",
    "replacedLocal": "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b",
    "merges": true,
    "checks": "pass",
    "acceptance": "none"
  }
]
```

The same with `--rebase off` (no `rebase` key):

```json
{
  "source": {
    "kind": "branch",
    "name": "fix-jump-to-blocked"
  },
  "display": "fix-jump-to-blocked",
  "state": "merged",
  "replacedLocal": "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b",
  "merges": true,
  "checks": "pass",
  "acceptance": "none"
}
```

Every entry naming the moved branch carries it (a branch patch and a PR opened from that branch alike). A held older copy, a failed move and a real divergence add nothing: their entries are as today, with the commit merged visible in the report.

### A rebase run's `patches`

Unchanged (revision 2026-12-12): a rebase run has no plan, so its `patches` lists only retired patches, as before, whether or not it moved a branch. No entries are added for moved patches; the move shows in the plain output and in `report.md`.

## `status --json`: `stale`

For an own branch that is an older copy of origin's, checked out in a worktree or not:

```json
{
  "display": "fix-jump-to-blocked",
  "pr": null,
  "pinned": null,
  "merges": true,
  "conflicts": [],
  "rebase": "stale",
  "rebaseDetail": {
    "kind": "stale"
  },
  "behind": 0,
  "checks": "pass",
  "acceptance": "none"
}
```

`merges`, `conflicts` and `behind` describe origin's commit, the one the next run merges. A real divergence keeps `"rebase": "diverged"`, `"rebaseDetail": {"kind": "diverged"}`. The full list of `rebase` values becomes `current`, `pending`, `behind`, `worktree`, `diverged`, `stale`, `checking`, `other`, or `null`.

## Exit codes

Unchanged; `exitCode` in a result follows the run as before.
