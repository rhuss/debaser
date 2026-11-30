import type { Context } from "../../core/context";
import { listOf } from "../../core/context";
import { Explained, Usage } from "../../core/errors";
import { resolveRef } from "../../core/order";
import * as patchlist from "../../core/patchlist";
import { display, sameSource } from "../../plugins/sources/parse";
import type { IO } from "../main";
import type { Outcome } from "../outcome";
import { named } from "./add";
import type { Options } from "./index";

/** The 0-based live index `remove` names: `--index <n>`, or a source argument. */
function target(ctx: Context, list: patchlist.PatchList, o: Options): number {
  if (o.index !== null) {
    if (o.positional[0] !== undefined) throw new Usage("remove takes a source or --index <n>, not both");
    if (!/^\d+$/.test(o.index)) throw new Usage("--index takes a position number as in list (3)");
    return resolveRef(list.patches, o.index, list.upstream.repo);
  }
  const named_ = named(ctx, o.positional[0], list.upstream.repo),
    // The same source however it is spelled (URL form, repository case), as `add` compares.
    found = list.patches.findIndex(p => sameSource(p.source, named_.source));
  if (found < 0) {
    const arg = o.positional[0]!,
      n = Number(arg);
    if (/^\d+$/.test(arg) && n >= 1 && n <= list.patches.length)
      throw new Explained(`${named_.shown} is not in the list; did you mean --index ${n} (${display(list.patches[n - 1].source)})?`);
    throw new Explained(`${named_.shown} is not in the list`);
  }
  return found;
}

/** Moves a patch to the retired list with today's date and a reason (FR-003). */
export async function run(ctx: Context, o: Options, io: IO): Promise<Outcome> {
  const list = listOf(ctx),
    index = target(ctx, list, o);
  const shown = display(list.patches[index].source);
  let reason = o.reason;
  if (!reason) reason = io.ask?.(`Why is ${shown} retired? `)?.trim() ?? null;
  if (!reason) throw new Explained(`removing ${shown} needs --reason`);
  const [patch] = list.patches.splice(index, 1);
  list.retired.push({ ...patch, retired: ctx.now().toISOString().slice(0, 10), reason });
  patchlist.save(ctx.dir, list);
  return { code: 0, lines: [`retired ${shown}: ${reason}`] };
}
