# Contract: What Attribution Says

`<n>` is a position, `<total>` the known maximum.

## Plain output (stderr, prefix `debaser: `)

| Phase | Line |
|---|---|
| reproduce, narrowed | `running <step> on the tree before the fix, only the failing files` |
| reproduce, full | `running <step> on the tree before the fix` |
| at a stop | the same with `on the stopped tree` |
| search | `running <step> at the merge of <patch> (<n> of <total>)` |
| alone | `running <step> with <patch> alone on upstream` |
| pair | `running <step> with <patch> and <other> on upstream (<n> of <total>)` |
| not reproduced | `the <step> failure did not reproduce; not attributed` |
| no patch named | `no merge shows the <step> failure and no merged patch touches a file it names; not attributed` |

For a walk, `<total>` is the number of merges. For a bisection, `<n>` counts the runs and `<total>` is the maximum number of runs, written `run <n> of at most <total>`.

## `attribute` row

`<step>: reproducing`, `<step>: merge <n> of <total> · <patch>`, `<step>: <patch> alone`, `<step>: pair <n> of <total> · <patch> + <other>`.

Result: `drift: #1`, `clash between 2 patches`, `clashes: 2 groups`, `not attributed`, joined as today. Each pair is one group. Two entries that name each other are one group.

## Stop cause

Drift first, then each clash on its own, joined with `; `:
`#1 fails alone on upstream; #2 and #3 only together; #4 and #5 only together`.

## report.md, fix without a handoff

- `(the failure did not reproduce; no handoff)`
- `(no merge shows the failure and no merged patch touches a file it names; no handoff)`

The agent prompt of a stop gives the same reasons after `not worked out: `.
