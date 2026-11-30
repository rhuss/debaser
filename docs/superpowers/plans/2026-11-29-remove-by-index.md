# Remove by Index Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let `debaser remove` retire a patch by its position in `list` with `--index <n>`, without changing what any existing spelling means.

**Architecture:** `remove` gains one option, `--index`, whose value is resolved by the existing `resolveRef` position branch in `src/core/order.ts`. The source argument keeps its current parser and meaning, so a bare number still names a PR. A source number that is absent as a PR but valid as a position gets an error hint pointing at `--index`.

**Tech Stack:** TypeScript on Bun. CLI parsing in `src/cli/args.ts`, integration tests with `bun test`, typecheck with `tsc --noEmit`.

**Spec:** `brainstorm/07-remove-by-index.md`

## Global Constraints

- The index is 1-based and counts live patches only, exactly like `list`'s `#` column and `move`.
- `--index` accepts digits only; `#12`, `owner/repo#12`, a URL or a branch name is a usage error.
- `--index` and a positional source are mutually exclusive.
- One patch per call; `--index` is not repeatable.
- Existing behavior is unchanged: `remove 12`, `remove #12`, `remove owner/repo#12`, URLs and branch names still name sources.
- The reason prompt and the `retired <shown>: <reason>` output are unchanged.
- No new runtime dependencies.
- No em-dashes or en-dashes in any prose or doc text.

## Review Focus

1. `remove 2` when PR 2 is in the list and position 2 also exists: must retire PR 2, not the patch at position 2. Test in Task 1.
2. `remove --index #2` (or a branch name or URL): must refuse as non-numeric instead of falling back to source parsing. Test in Task 1.
3. `--index` at 1, N, 0 and N+1: 1 and N retire; 0 and N+1 refuse with `position N is out of range 1..M`. Test in Task 1.
4. `--index 1` together with a positional source: usage error and nothing retired. Test in Task 1.
5. A bare number that is not a PR in the list and also not a valid position, or an empty live list: a plain "not in the list" error, no hint and no crash. Test in Task 2.

---

### Task 1: `remove --index`

**Files:**
- Modify: `src/cli/commands/index.ts:23-45` (Options type), `src/cli/commands/index.ts:55-83` (reader), `src/cli/commands/index.ts:88` (remove verb)
- Modify: `src/cli/commands/remove.ts:1-26`
- Modify: `src/cli/usage.ts:10-11`
- Modify: `README.md:154-159` and `README.md:292`
- Test: `tests/integration/patchlist.test.ts` (append after the test `remove finds the patch however its source is spelled`)

**Interfaces:**
- Produces: `Options.index: string | null` (`null` when the verb does not accept `--index` or it was not given).
- Produces: internal `target(ctx: Context, list: patchlist.PatchList, o: Options): number`, the 0-based live index `remove` names, throwing `Usage` or `Explained`.
- Consumes: `resolveRef(patches: Patch[], arg: string, upstreamRepo: string): number` from `src/core/order.ts`, which reads a digits-only string as a 1-based position and refuses an out-of-range one with `position N is out of range 1..M`.

- [ ] **Step 1: Write the failing tests**

Append to `tests/integration/patchlist.test.ts`:

```ts
test("remove --index retires the patch at that position, as list numbers it", async () => {
  const w = world();
  configure(w, ["#5", "#7", "my-branch"]);
  const removed = await run(w, "remove", "--index", "2", "--reason", "not needed");
  expect(removed.code).toBe(0);
  expect(removed.out).toContain("retired acme/widget#7: not needed");
  const saved = load(dirOf(w));
  expect(saved.patches.map(p => display(p.source))).toEqual(["acme/widget#5", "my-branch"]);
  expect(saved.retired).toHaveLength(1);
  expect(saved.retired[0]).toMatchObject({ reason: "not needed" });

  const equals = await run(w, "remove", "--index=1", "--reason", "also not");
  expect(equals.code).toBe(0);
  expect(equals.out).toContain("retired acme/widget#5: also not");
  expect(load(dirOf(w)).patches.map(p => display(p.source))).toEqual(["my-branch"]);
});

test("remove --index refuses an out-of-range, non-numeric or combined target, changing nothing", async () => {
  const w = world();
  configure(w, ["#5", "#7"]);
  const outOfRange = await run(w, "remove", "--index", "9", "--reason", "x");
  expect(outOfRange.code).toBe(1);
  expect(outOfRange.err).toContain("position 9 is out of range 1..2");
  const zero = await run(w, "remove", "--index", "0", "--reason", "x");
  expect(zero.code).toBe(1);
  expect(zero.err).toContain("position 0 is out of range 1..2");
  const source = await run(w, "remove", "--index", "#2", "--reason", "x");
  expect(source.code).toBe(1);
  expect(source.err).toContain("--index takes a position number");
  const both = await run(w, "remove", "#5", "--index", "1", "--reason", "x");
  expect(both.code).toBe(1);
  expect(both.err).toContain("remove takes a source or --index <n>, not both");
  expect(load(dirOf(w)).patches).toHaveLength(2);
});

test("a bare number to remove still means a PR, not a position", async () => {
  const w = world();
  configure(w, ["#5", "my-branch", "#2"]);
  const removed = await run(w, "remove", "2", "--reason", "landed");
  expect(removed.code).toBe(0);
  expect(removed.out).toContain("retired acme/widget#2: landed");
  expect(load(dirOf(w)).patches.map(p => display(p.source))).toEqual(["acme/widget#5", "my-branch"]);
});
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `bun test tests/integration/patchlist.test.ts`

Expected: the three new tests fail because `--index` is currently an unexpected argument (exit 1 for the position test). The existing remove tests pass.

- [ ] **Step 3: Add `index` to the options**

In `src/cli/commands/index.ts`:

- Add `index: string | null;` to `Options` next to `reason`.
- In the reader's options object, add `index: has("index") ? option(args, "index") : null,`.
- Change the `remove` verb to `remove: { ...reader(["reason", "index"], 1), run: remove.run },`.

- [ ] **Step 4: Resolve the target in `remove`**

In `src/cli/commands/remove.ts`:

- Import `resolveRef` from `../../core/order` and `Usage` from `../../core/errors` (together with `Explained`).
- Add this function above `run`:

```ts
/** The 0-based live index `remove` names: `--index <n>`, or a source argument. */
function target(ctx: Context, list: patchlist.PatchList, o: Options): number {
  if (o.index !== null) {
    if (o.positional[0] !== undefined) throw new Usage("remove takes a source or --index <n>, not both");
    if (!/^\d+$/.test(o.index)) throw new Usage("--index takes a position number as in list (3)");
    return resolveRef(list.patches, o.index, list.upstream.repo);
  }
  const named_ = named(ctx, o.positional[0], list.upstream.repo),
    found = list.patches.findIndex(p => sameSource(p.source, named_.source));
  if (found < 0) throw new Explained(`${named_.shown} is not in the list`);
  return found;
}
```

- Replace the first three statements of `run` with:

```ts
const list = listOf(ctx),
  index = target(ctx, list, o);
const shown = display(list.patches[index].source);
```

The reason handling, `splice`, retired entry and save stay as they are.

- [ ] **Step 5: Update the usage text**

In `src/cli/usage.ts`, replace the `remove` entry with:

```text
  remove <source> --reason <text>
  remove --index <n> --reason <text>
                        retire a patch by source, or with --index by its
                        position in list (3); a bare number stays a PR
```

- [ ] **Step 6: Update the README**

At `README.md:157-159`, after the existing `remove <source> --reason <text>` sentence, add: `remove --index <n> --reason <text>` retires the patch at position n, as `list` numbers it; a bare number given to `remove` still names a PR, and when no such PR is in the list debaser hints at `--index`.

In the command table at `README.md:292`, replace the row with two rows:

```markdown
| `remove <source> --reason <text>` | retire a patch by source |
| `remove --index <n> --reason <text>` | retire the patch at position n in `list` |
```

- [ ] **Step 7: Run the tests and the typecheck**

Run: `bun test tests/integration/patchlist.test.ts`

Expected: all tests in the file pass, including the three new ones.

Run: `bun run typecheck`

Expected: no output, exit 0.

- [ ] **Step 8: Commit**

```bash
git add brainstorm/00-overview.md brainstorm/07-remove-by-index.md src/cli/commands/index.ts src/cli/commands/remove.ts src/cli/usage.ts README.md tests/integration/patchlist.test.ts
git commit -m "feat(cli): remove a patch by position with --index" -m "Assisted-By: 🤖 Claude Code"
```

---

### Task 2: Hint at `--index` for a bare number

**Files:**
- Modify: `src/cli/commands/remove.ts` (the `found < 0` branch of `target`)
- Test: `tests/integration/patchlist.test.ts`

**Interfaces:**
- Consumes: `target(ctx, list, o)` and its source branch from Task 1; `display(s: Source): string` is already imported from `../../plugins/sources/parse`.

- [ ] **Step 1: Write the failing test**

Append to `tests/integration/patchlist.test.ts`:

```ts
test("a bare number that is not a PR but a valid position hints at --index", async () => {
  const w = world();
  configure(w, ["#5", "#7"]);
  const hinted = await run(w, "remove", "2", "--reason", "x");
  expect(hinted.code).toBe(1);
  expect(hinted.err).toContain("acme/widget#2 is not in the list; did you mean --index 2 (acme/widget#7)?");
  const outOfRange = await run(w, "remove", "9", "--reason", "x");
  expect(outOfRange.code).toBe(1);
  expect(outOfRange.err).toContain("acme/widget#9 is not in the list");
  expect(outOfRange.err).not.toContain("did you mean");
  expect(load(dirOf(w)).patches).toHaveLength(2);

  const empty = world();
  configure(empty, []);
  const none = await run(empty, "remove", "1", "--reason", "x");
  expect(none.code).toBe(1);
  expect(none.err).toContain("acme/widget#1 is not in the list");
  expect(none.err).not.toContain("did you mean");
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `bun test tests/integration/patchlist.test.ts`

Expected: the new test fails on the first hint assertion; the error currently stops at `acme/widget#2 is not in the list`.

- [ ] **Step 3: Add the hint**

In `src/cli/commands/remove.ts`, replace the `found < 0` line in `target` with:

```ts
  if (found < 0) {
    const arg = o.positional[0]!,
      n = Number(arg);
    if (/^\d+$/.test(arg) && n >= 1 && n <= list.patches.length)
      throw new Explained(`${named_.shown} is not in the list; did you mean --index ${n} (${display(list.patches[n - 1].source)})?`);
    throw new Explained(`${named_.shown} is not in the list`);
  }
```

- [ ] **Step 4: Run the tests to verify they pass**

Run: `bun test tests/integration/patchlist.test.ts`

Expected: all tests in the file pass, including the new hint test.

- [ ] **Step 5: Run the full suite and the typecheck**

Run: `bun test`

Expected: all tests pass.

Run: `bun run typecheck`

Expected: no output, exit 0.

- [ ] **Step 6: Commit**

```bash
git add src/cli/commands/remove.ts tests/integration/patchlist.test.ts
git commit -m "feat(cli): hint at --index when remove gets a bare number" -m "Assisted-By: 🤖 Claude Code"
```
