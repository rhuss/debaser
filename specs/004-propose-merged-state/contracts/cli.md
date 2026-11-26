# CLI Contract: `move --propose` merged-upstream notes

Unchanged: arguments, exit codes, the proposal layout, `--fetch`, `--yes`.

New output of `move --propose` without `--fetch`, on stdout, one line before the proposal, at most once per run:

| Situation | Line |
|---|---|
| `gh` unavailable (not installed, not logged in, timed out, other error) and at least one upstream PR fell back | `note: PR states unavailable (<reason>); a PR squash-merged since the last build may be test-merged` |
| `gh` available, some PRs could not be read | `note: PR state unavailable for <#a, #b>; using the last build's report for them` |
| no unpinned upstream PR, or every lookup answered | no line |

`<reason>` is one of `gh not installed`, `gh not logged in`, `gh timed out`, or the first line of `gh`'s error, else `gh failed`.

On stderr, as with `--fetch`, for an answered PR merged on GitHub whose merge commit is not in the last fetch:

```
debaser: note: <#n>: the PR is merged, but not into the fetched <branch>; merging it
```

Skip rule shown in the proposal's skipped list (unchanged layout): a PR answered as merged with its merge commit in the last fetched upstream is listed as skipped.
