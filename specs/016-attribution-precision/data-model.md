# Data Model

## Run state (persisted)

`Fix` and `StopFailure` get one optional field:

| Field | Type | Meaning |
|---|---|---|
| `unattributed` | `"not-reproduced"` or `"no-patch-named"`, absent otherwise | why `attribution` is empty |

Absent in older state files. An absent value with an empty attribution reads as `no-patch-named`. The field is left out when empty, so other state files do not change.

## In memory

- **FailedTest**: `file: Option<String>`, `name: String`. In `ParsedFailure.failures`.
- **Selection**: `Narrowed { files, counting: Vec<FailedTest> }` or `Full`.
- **SelectedRun**: `Passed`, `Failed`, or `Conflict`, plus the log path. A run counts for a test when the test is in its parsed failures (narrowed) or the step failed (full).
- **Attributed**: `found: Vec<Attribution>`, `unattributed: Option<Unattributed>`.

`Attribution` does not change. A patch in two pairs has two `build-clash` entries. Equal entries are kept once.

## Flow

```text
before tree -> reproduce -> not reproduced: stop, "not-reproduced"
            -> search    -> no merge: FR-018
            -> found patch alone -> fails: build-drift
                                 -> passes or conflicts: pairs
            -> pair fails: build-clash of two
            -> none: build-clash of the found patch and all candidates (FR-008)
```
