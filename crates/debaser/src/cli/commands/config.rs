//! `debaser config` (spec 015, contracts/cli.md): show every setting with its
//! value and source, or one subtree; `set` and `unset` change one key.
//!
//! The registry in `core::settings` decides what a key is and what its value
//! may be; this command decides what to show and what to refuse. Reading takes
//! no lock, so `debaser config` answers while a run is going; `set` and
//! `unset` take the run lock themselves (research R5).

use std::path::Path;

use serde_json::Value;

use crate::cli::args::{Options, no_more};
use crate::cli::outcome::Outcome;
use crate::core::clock;
use crate::core::context::Context;
use crate::core::duration;
use crate::core::errors::{Error, Exit, Result};
use crate::core::lock;
use crate::core::patchlist::{self, PatchList};
use crate::core::paths::{Paths, resolve};
use crate::core::settings::{self, Kind};
use crate::core::shellwords;
use crate::harness::profiles;
use crate::proc::which_in;
use crate::views::settings::{SettingsView, lines as settings_lines};

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    match o.positionals.first().map(String::as_str) {
        Some("set") => set(ctx, o),
        Some("unset") => unset(ctx, o),
        _ => show(ctx, o),
    }
}

/// `debaser config [<key path>]`: the display.
fn show(ctx: &Context, o: &Options) -> Result<Outcome> {
    let list = patch_list(ctx)?;
    if o.positionals.len() > 1 {
        no_more(&o.positionals[1..])?;
    }
    let prefix = o.positionals.first().map(String::as_str);
    if let Some(prefix) = prefix
        && !settings::prefix_exists(prefix)
    {
        return Err(Error::msg(format!(
            "no setting starts with \"{prefix}\"; known prefixes: {}; known key paths: {}",
            settings::known_prefixes().join(", "),
            settings::known_keys().join(", ")
        )));
    }
    let tree = default_tree(ctx);
    let patch_list = Paths::new(&ctx.dir).patch_list();
    let view = SettingsView {
        list,
        patch_list: &patch_list,
        tree: &tree,
        prefix,
        color: ctx.color,
        columns: ctx.columns,
    };
    Ok(Outcome::new(Exit::Ok, settings_lines(&view)))
}

/// `debaser config set <key> <value>`, or the profiles for a kind with no value.
fn set(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    if o.positionals.len() > 3 {
        no_more(&o.positionals[3..])?;
    }
    let key = o
        .positionals
        .get(1)
        .map(String::as_str)
        .ok_or_else(|| Error::Usage("config set needs a key".into()))?;
    let profile_key = matches!(
        settings::find(key).map(|s| s.kind),
        Some(Kind::Profile | Kind::TaskProfile)
    );
    if profile_key && o.positionals.get(2).is_none() {
        return Ok(Outcome::new(Exit::Ok, profile_list(ctx)));
    }
    let text = o
        .positionals
        .get(2)
        .ok_or_else(|| Error::Usage(format!("config set {key} needs a value")))?;
    let setting = known_setting(key)?;
    let value = parse_value(setting.key, setting.kind, text)?;

    let _lock = lock::acquire(&ctx.dir, "config set", &clock::now_iso())?;
    let mut list = loaded(ctx)?;
    let old = shown(setting, &list);
    let mut warnings = Vec::new();
    if key == "harness.kind"
        && let Some(command) = list.harness.as_ref().and_then(|h| h.command.command.as_ref())
        && !command.is_empty()
    {
        warnings.push("warning: a custom command is still set; it wins over the profile".to_string());
    }
    setting.set(&mut list, value)?;
    let new = shown(setting, &list);
    if let Some(kind) = setting
        .value(&list)
        .as_ref()
        .and_then(|v| v.as_str())
        .filter(|_| profile_key)
        && !on_path(ctx, kind)
    {
        warnings.push(format!("warning: {kind} is not on PATH; the value is saved"));
    }
    if key == "branch" {
        warnings.push(
            "warning: the integration branch changes; builds, worktrees and pushes follow the new name".to_string(),
        );
    }
    patchlist::save(&ctx.dir, &list)?;
    let mut lines = vec![format!("{key}  {old} → {new}")];
    if profile_key && let Some(call) = expanded_call(&list, key) {
        lines.push(format!("  command  {call}"));
    }
    lines.extend(warnings.iter().map(|w| format!("  {w}")));
    Ok(Outcome::new(Exit::Ok, lines))
}

/// `debaser config unset <key>`: back to the built-in default.
fn unset(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    if o.positionals.len() > 2 {
        no_more(&o.positionals[2..])?;
    }
    let key = o
        .positionals
        .get(1)
        .map(String::as_str)
        .ok_or_else(|| Error::Usage("config unset needs a key".into()))?;
    let setting = known_setting(key)?;
    let _lock = lock::acquire(&ctx.dir, "config unset", &clock::now_iso())?;
    let mut list = loaded(ctx)?;
    if !setting.is_set(&list) {
        let value = shown(setting, &list);
        return Ok(Outcome::new(
            Exit::Ok,
            vec![format!("{key}  {value} (already the default)")],
        ));
    }
    let old = shown(setting, &list);
    setting.unset(&mut list)?;
    let new = shown(setting, &list);
    patchlist::save(&ctx.dir, &list)?;
    let mut lines = vec![format!("{key}  {old} → {new} (default)")];
    if matches!(setting.kind, Kind::Profile | Kind::TaskProfile)
        && list.harness.as_ref().and_then(|h| h.command.command.as_ref()).is_some()
        && list.harness.as_ref().is_some_and(|h| h.command.kind.is_none())
    {
        lines.push("  warning: a command without a kind means plain".to_string());
    }
    Ok(Outcome::new(Exit::Ok, lines))
}

/// The profiles FR-019 lists for a kind with no value: one line each, with
/// whether an agent that runs an executable is found.
fn profile_list(ctx: &Context) -> Vec<String> {
    profiles::known()
        .iter()
        .map(|(name, description)| {
            let status = if profiles::builtin(name).is_some() {
                if on_path(ctx, name) { "available" } else { "not on PATH" }
            } else {
                "no built-in call"
            };
            format!("{name:<10}{description:<68}{status}")
        })
        .collect()
}

fn on_path(ctx: &Context, name: &str) -> bool {
    which_in(name, ctx.env.get("PATH").map(String::as_str).unwrap_or("")).is_some()
}

/// The setting for `key`, or a refusal that names its owner or the known keys.
fn known_setting(key: &str) -> Result<&'static settings::Setting> {
    if let Some(setting) = settings::find(key) {
        return Ok(setting);
    }
    let Some(owner) = settings::owner(key) else {
        return Err(Error::msg(format!(
            "unknown setting {key}; known key paths: {}",
            settings::known_keys().join(", ")
        )));
    };
    if key.starts_with("upstream.") {
        Err(Error::msg(format!(
            "{key} belongs to debaser add; use debaser add --upstream <owner/repo>"
        )))
    } else {
        Err(Error::msg(format!("{key} belongs to {owner}")))
    }
}

/// The stored value a `set` takes, from the one command-line argument.
fn parse_value(key: &str, kind: Kind, text: &str) -> Result<Value> {
    match kind {
        Kind::Command | Kind::TaskCommand => {
            let argv = shellwords::split(text).map_err(|reason| Error::msg(format!("{key}: {reason}")))?;
            Ok(serde_json::json!(argv))
        }
        Kind::Count => match text.parse::<u64>() {
            Ok(n) if n >= 1 => Ok(serde_json::json!(n)),
            _ => Err(Error::msg(format!("{key} must be a whole number, at least 1"))),
        },
        // A bare number of seconds is stored as a number, as FR-016 says.
        Kind::Duration => match text.parse::<u64>() {
            Ok(n) => Ok(serde_json::json!(n)),
            Err(_) => Ok(Value::String(text.to_string())),
        },
        _ => Ok(Value::String(text.to_string())),
    }
}

/// How a value reads in the change line: commands as a line, durations in
/// their units, anything absent as `(none)`.
fn shown(setting: &settings::Setting, list: &PatchList) -> String {
    let Some(value) = setting.value(list) else {
        return "(none)".to_string();
    };
    match setting.kind {
        Kind::Command | Kind::TaskCommand => value
            .as_array()
            .map(|argv| {
                profiles::join(
                    &argv
                        .iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap_or_else(|| value.to_string()),
        Kind::Duration => match &value {
            Value::String(text) => duration::parse(text)
                .map(duration::render)
                .unwrap_or_else(|_| text.clone()),
            Value::Number(n) => duration::render(n.as_f64().unwrap_or_default()),
            other => other.to_string(),
        },
        _ => match value {
            Value::String(text) => text,
            other => other.to_string(),
        },
    }
}

/// The expanded call of the harness after a change, for the kind rows.
fn expanded_call(list: &PatchList, key: &str) -> Option<String> {
    let command_key = if key == "harness.kind" {
        "harness.command".to_string()
    } else {
        key.replace(".kind", ".command")
    };
    settings::find(&command_key).and_then(|s| s.value(list)).and_then(|v| {
        v.as_array().map(|argv| {
            profiles::join(
                &argv
                    .iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect::<Vec<_>>(),
            )
        })
    })
}

fn patch_list(ctx: &Context) -> Result<&PatchList> {
    ctx.list
        .as_ref()
        .ok_or_else(|| Error::msg("no patch list yet; create one with debaser add <source>"))
}

fn loaded(ctx: &Context) -> Result<PatchList> {
    patchlist::load(&ctx.dir)?.ok_or_else(|| Error::msg("no patch list yet; create one with debaser add <source>"))
}

/// The build worktree beside the main worktree, as the display shows it:
/// `../<checkout>-debaser`. The main worktree is the parent of the shared git
/// directory, which the command's snapshot already knows (no extra git call).
fn default_tree(ctx: &Context) -> String {
    let main = ctx
        .snapshot()
        .ok()
        .map(|snap| resolve(&ctx.cwd, snap.common_dir()))
        .and_then(|git| git.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| ctx.home.clone());
    let name = main
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("../{name}-debaser")
}
