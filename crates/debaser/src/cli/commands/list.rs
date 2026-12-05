//! `debaser list` (port of `src/cli/commands/list.ts`): the patch list in
//! merge order, or the retired patches, under the configuration header.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Exit, Result};
use crate::core::patchlist::Patch;
use crate::core::tree::config_info;
use crate::git::remotes::{Direction, remote_target};
use crate::plugins::sources::parse::display;
use crate::views::config::config_header;
use crate::views::list::{ListOpts, render};

/// How `list` and the lists printed after a change render the live patches:
/// own branches link into the fork; only a terminal shows links.
fn shown_as(ctx: &Context) -> Result<ListOpts> {
    let list = ctx.list_of()?;
    let snap = ctx.snapshot()?;
    Ok(ListOpts {
        upstream: format!("{}/{}", ctx.upstream_remote()?, list.upstream.branch),
        fork: (ctx.color && snap.has_remote("origin")).then(|| remote_target(snap, "origin", Direction::Push)),
        color: ctx.color,
        columns: ctx.columns,
        ..ListOpts::default()
    })
}

/// The numbered live list (by default the saved one), with the patches at
/// the 0-based `marked` indices marked (spec 003, FR-004, FR-008).
pub fn ordered(ctx: &Context, marked: &[usize], patches: Option<&[Patch]>) -> Result<Vec<String>> {
    let list = ctx.list_of()?;
    let o = ListOpts {
        marked: marked.iter().copied().collect::<BTreeSet<_>>(),
        ..shown_as(ctx)?
    };
    Ok(render(patches.unwrap_or(&list.patches), &list.retired, &o))
}

pub fn run(ctx: &Context, o: &Options) -> Result<Outcome> {
    let list = ctx.list_of()?;
    // Read only: the command's snapshot answers every question (R16).
    let snap = ctx.snapshot()?;
    let config = config_info(ctx, snap)?;
    let mut lines = config_header(&config, ctx.color, &list.branch, snap.branch_exists(&list.branch));
    lines.push(String::new());
    let shown = ListOpts {
        retired: o.retired,
        verbose: o.verbose,
        ..shown_as(ctx)?
    };
    lines.extend(render(&list.patches, &list.retired, &shown));
    let with = |v: Value, extra: &[(&str, Value)]| {
        let mut v = v;
        if let Value::Object(map) = &mut v {
            for (k, x) in extra {
                map.insert((*k).to_string(), x.clone());
            }
        }
        v
    };
    let patches: Vec<Value> = list
        .patches
        .iter()
        .map(|p| {
            with(
                json!(p),
                &[
                    ("display", json!(display(&p.source))),
                    ("hasCheck", json!(p.acceptance.is_some())),
                ],
            )
        })
        .collect();
    let retired: Vec<Value> = list
        .retired
        .iter()
        .map(|p| with(json!(p), &[("display", json!(display(&p.patch.source)))]))
        .collect();
    Ok(Outcome {
        json: Some(json!({
            "config": config,
            "upstream": list.upstream,
            "branch": list.branch,
            "patches": patches,
            "retired": retired,
        })),
        ..Outcome::new(Exit::Ok, lines)
    })
}
