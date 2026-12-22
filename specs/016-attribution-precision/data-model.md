# Data Model

## Run state (persisted)

`Fix` and `StopFailure` get one optional field:

| Field | Type | Meaning |
|---|---|---|
| `unattributed` | `"not-reproduced"`, `"no-patch-named"` or `"unclear"`, absent otherwise | why `attribution` is empty |

Absent in older state files. An absent value with an empty attribution is from before this feature, which searched no merges; it is worded `no merged patch touches a file the failure names`. The field is left out when empty, so other state files do not change.

| Case with nothing handed off | Reason |
|---|---|
| neither the narrowed nor the full run fails | `not-reproduced` |
| the first merged patch passes alone | `not-reproduced` |
| no merge shows it, no merged patch touches a named file | `no-patch-named` |
| no merge shows it, only one patch was merged | `unclear` |
| the step is not in the recipe | `unclear`, nothing runs |
| several tests end empty for different reasons | `unclear` |

If any test is attributed, there is no reason.

## In memory

- **FailedTest**: `file: Option<String>`, `name: String`. In `ParsedFailure.failures`.
- **Selection**: `Narrowed { files, counting: Vec<FailedTest> }` or `Full`.
- **SelectedRun**: `Passed`, `Failed`, or `Conflict`, plus the log path. A run counts for a test when the test is in its parsed failures (narrowed) or the step failed (full).
- **Attributed**: `found: Vec<Attribution>`, `unattributed: Option<Unattributed>`.

`Attribution` does not change. A patch in two pairs has two `build-clash` entries. Equal entries are kept once. Entries are ordered drift first, then clashes, each in merge order; `others` is in merge order too.

- **Clash group**: the set of `patch` and `others` of an entry. Entries with the same set are one group, also across fixes. `clash_groups(&[Attribution]) -> Vec<ClashGroup { handed: Vec<String>, members: Vec<String> }>` in `steps/attribute.rs` is used by `cause` and by `attribution_summary`.

## Interfaces

```rust
// plugins/parsers/mod.rs
pub struct FailedTest { pub file: Option<String>, pub name: String }

// steps/isolated.rs
pub struct Selected { pub outcome: Isolated, pub log: PathBuf, pub tree: PathBuf }
pub fn run_selected(ctx: &Context, run: &RunState, name: &str, base: &str, refs: &[String],
    step: &Step, tests: Option<&[String]>) -> Result<Selected>;

// steps/attribute/search.rs: indices into the merges, None when no merge shows it
pub fn walk<T: Clone + PartialEq>(points: usize, wanted: &[T],
    run: impl FnMut(usize, &[T]) -> Result<Vec<T>>) -> Result<Vec<Option<usize>>>;
pub fn bisect(points: usize, fails: impl FnMut(usize) -> Result<bool>) -> Result<Option<usize>>;

// steps/attribute.rs
pub struct Attributed { pub found: Vec<Attribution>, pub unattributed: Option<Unattributed> }
// attribute(...) and attribute_live(...) take `before: &str` in place of `fix_files`

// live/events.rs
pub enum AttributePhase { Reproduce, Search, Alone, Pair }
// AttributeProgress { step, phase: Option<AttributePhase>, patch, other, index, total }
```

`tree` is the path the step ran in, which the parser needs as its root; the worktree is gone by then.

## Names of runs

Logs are `isolated/<name>-<step>.log`, worktrees `isolated-<name>`. `<k>` is the number of the fix, or `stop`.

| Run | Name |
|---|---|
| reproduce, narrowed or full | `attribute-<k>-reproduce`, `attribute-<k>-reproduce-full` |
| search | `attribute-<k>-at-<merge>` |
| alone | `attribute-<k>-alone-<merge>` |
| pair | `attribute-<k>-pair-<merge>-<other merge>` |

Timing items are `attribute-rerun:<sequence>:<fix>:<step>:<name>`.

## Flow

```text
before tree -> reproduce -> not reproduced: stop, "not-reproduced"
            -> search    -> no merge: FR-018
            -> found patch alone -> fails: build-drift
                                 -> passes or conflicts: pairs
            -> pair fails: build-clash of two
            -> none: build-clash of the found patch and all candidates (FR-008)
```
