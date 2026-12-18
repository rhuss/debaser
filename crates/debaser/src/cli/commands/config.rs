//! `debaser config` (spec 015, contracts/cli.md): show every setting with its
//! value and source, or one subtree; `set` and `unset` change one key.
//!
//! The registry in `core::settings` decides what a key is and what its value
//! may be; this command decides what to show and what to refuse. Reading takes
//! no lock, so `debaser config` answers while a run is going; `set` and
//! `unset` take the run lock themselves (research R5).

use std::path::{Path, PathBuf};

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result};
use crate::core::paths::Paths;
use crate::core::settings;
use crate::views::settings::{SettingsView, lines as settings_lines};

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    match o.positionals.first().map(String::as_str) {
        Some("set") => set(ctx, o),
        Some("unset") => unset(ctx, o),
        _ => show(ctx, o),
    }
}

/// `debaser config [<key path>] [--json]`: the display, or the JSON map.
fn show(ctx: &Context, o: &Options) -> Result<Outcome> {
    let list = ctx
        .list
        .as_ref()
        .ok_or_else(|| Error::msg("no patch list yet; create one with debaser add <source>"))?;
    let prefix = o.positionals.first().map(String::as_str);
    if let Some(prefix) = prefix
        && !settings::prefix_exists(prefix)
    {
        return Err(Error::msg(format!(
            "no setting starts with \"{prefix}\"; known prefixes: {}",
            settings::known_prefixes().join(", ")
        )));
    }
    let tree = default_tree(&ctx.home);
    let patch_list = Paths::new(&ctx.dir).patch_list();
    let view = SettingsView {
        list,
        patch_list: &patch_list,
        tree: &tree,
        prefix,
        color: ctx.color,
        columns: ctx.columns,
    };
    let lines = settings_lines(&view);
    Ok(Outcome::new(Exit::Ok, lines))
}

/// The build worktree beside the checkout, when `tree` is not set.
fn default_tree(home: &Path) -> PathBuf {
    let name = home
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    home.parent().unwrap_or(home).join(format!("{name}-debaser"))
}

fn set(_ctx: &mut Context, _o: &Options) -> Result<Outcome> {
    Err(Error::msg("config set is not implemented yet"))
}

fn unset(_ctx: &mut Context, _o: &Options) -> Result<Outcome> {
    Err(Error::msg("config unset is not implemented yet"))
}
