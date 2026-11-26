import { expect, test } from "bun:test";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Context } from "../../core/context";
import type { Proposal } from "../../core/order";
import { create, save, type Patch } from "../../core/patchlist";
import type { IO } from "../main";
import { proposed } from "./move";

const patch = (name: string): Patch => ({ source: { kind: "branch", name }, description: name, added: "2026-11-26" });

test("a proposal that verifies with more conflicts keeps the current order, even with --yes, and still shows what no order avoids", async () => {
  const dir = mkdtempSync(join(tmpdir(), "debaser-move-")),
    list = { ...create({ repo: "acme/widget", remote: "upstream", branch: "main" }), patches: ["a", "b", "c"].map(patch) };
  save(dir, list);
  const was = readFileSync(join(dir, "patches.json"), "utf8"),
    ctx = { dir, list, line: async () => "y" } as unknown as Context,
    io = { out: () => {}, err: () => {} } as unknown as IO,
    // The pure ordering moved c first, but merging that order conflicted more (FR-016).
    proposal: Proposal = {
      current: [0, 1, 2],
      proposed: [0, 1, 2],
      reasons: [],
      unavoidable: [{ a: 0, b: 1, files: ["x.ts"] }],
      upstream: [{ index: 2, files: ["u.ts"] }],
      skipped: [],
      counts: { current: 1, proposed: 2 },
      kept: true,
    },
    compute = () => ({ proposal, names: ["a", "b", "c"], notes: [] });
  for (const yes of [true, false]) {
    const r = await proposed(ctx, { fetch: false, yes }, io, compute);
    expect(r.code).toBe(0);
    expect(r.lines.at(-1)).toBe("the proposed order merges with more conflicts than the current one; the current order stays");
    expect(r.lines).toContain("    a and b: x.ts");
    expect(r.lines).toContain("    c: u.ts");
    expect(r.lines).toContain("  conflicts: current order 1, proposed order 2");
    expect(readFileSync(join(dir, "patches.json"), "utf8")).toBe(was);
  }
});

test("a fallback note is the first line printed, whatever the outcome", async () => {
  const note = "note: x",
    base: Proposal = {
      current: [0, 1, 2],
      proposed: [0, 1, 2],
      reasons: [],
      unavoidable: [],
      upstream: [],
      skipped: [],
      counts: { current: 0, proposed: 0 },
      kept: false,
    },
    moved: Proposal = { ...base, proposed: [1, 0, 2], reasons: ["#1 a after #2 b: why"], counts: { current: 1, proposed: 0 } },
    cases: { why: string; proposal: Proposal; yes: boolean; line?: () => Promise<string>; last: string }[] = [
      { why: "kept", proposal: { ...moved, counts: { current: 0, proposed: 1 }, kept: true }, yes: true, last: "the current order stays" },
      { why: "already best", proposal: base, yes: false, last: "the current order is already the best order found" },
      { why: "off a terminal", proposal: moved, yes: false, last: "run debaser move --propose --yes to apply it" },
      { why: "declined", proposal: moved, yes: false, line: async () => "n", last: "the order is unchanged" },
      { why: "applied", proposal: moved, yes: true, last: "next: debaser build" },
    ];
  for (const c of cases) {
    const dir = mkdtempSync(join(tmpdir(), "debaser-move-")),
      list = { ...create({ repo: "acme/widget", remote: "upstream", branch: "main" }), patches: ["a", "b", "c"].map(patch) };
    save(dir, list);
    let printed = "";
    const ctx = { dir, repo: dir, list, line: c.line } as unknown as Context,
      io = { out: (text: string) => void (printed += text), err: () => {} } as unknown as IO,
      r = await proposed(ctx, { fetch: false, yes: c.yes }, io, () => ({ proposal: c.proposal, names: ["a", "b", "c"], notes: [note] })),
      shown = (printed + r.lines.join("\n")).split("\n");
    expect(r.code).toBe(0);
    expect(shown[0]).toBe(note);
    expect(shown.filter(line => line === note)).toHaveLength(1);
    expect(shown.at(-1)).toEndWith(c.last);
  }
});
