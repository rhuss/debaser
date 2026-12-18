//! `debaser config` (spec 015, contracts/cli.md): show every setting with its
//! value and source, or one subtree; `set` and `unset` change one key.
//!
//! The registry in `core::settings` decides what a key is and what its value
//! may be; this command decides what to show and what to refuse. Reading takes
//! no lock, so `debaser config` answers while a run is going; `set` and
//! `unset` take the run lock themselves (research R5).

use std::path::Path;

use serde_json::{Map, Value, json};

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
    if o.json {
        return Ok(Outcome {
            json: Some(settings_json(list, prefix)),
            ..Outcome::default()
        });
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

/// The `--json` document (contracts/json.md): every shown setting mapped to
/// its effective value and its source, in display order.
fn settings_json(list: &PatchList, prefix: Option<&str>) -> Value {
    let show = |key: &str| prefix.is_none_or(|p| settings::matches_prefix(key, p));
    let mut doc = Map::new();
    for key in [
        "branch",
        "base_recipe",
        "rebase",
        "tree",
        "publish.remote",
        "publish.branch",
        "harness.kind",
        "harness.command",
        "harness.timeout",
        "harness.attempts",
    ] {
        if show(key)
            && let Some(setting) = settings::find(key)
        {
            doc.insert(key.to_string(), json_entry(setting, list));
        }
    }
    let tasks_shown =
        prefix.is_none_or(|p| settings::matches_prefix("harness.tasks", p) || p.starts_with("harness.tasks."));
    if tasks_shown {
        let mut tasks = Map::new();
        for task in settings::tasks_with_entries(list) {
            let mut entry = Map::new();
            // Include the leaves the prefix asks for.
            for leaf in ["kind", "command"] {
                let key = format!("harness.tasks.{task}.{leaf}");
                if leaf_shown(key.as_str(), prefix)
                    && let Some(setting) = settings::find(&key)
                {
                    entry.insert(leaf.to_string(), json_entry(setting, list));
                }
            }
            if !entry.is_empty() {
                tasks.insert(task.to_string(), Value::Object(entry));
            }
        }
        let source = if tasks.is_empty() { "default" } else { "set" };
        doc.insert(
            "harness.tasks".to_string(),
            json!({ "value": Value::Object(tasks), "source": source }),
        );
    }
    Value::Object(doc)
}

/// Whether a task leaf is inside the prefix.
fn leaf_shown(key: &str, prefix: Option<&str>) -> bool {
    prefix.is_none_or(|p| settings::matches_prefix(key, p))
}

/// One setting's `{value, source}` object.
fn json_entry(setting: &settings::Setting, list: &PatchList) -> Value {
    let value = setting.value(list).unwrap_or(Value::Null);
    let source = if setting.is_set(list) { "set" } else { "default" };
    json!({ "value": value, "source": source })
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
    let old = shown_in(ctx, setting, &list);
    let mut warnings = Vec::new();
    // A kind change keeps an existing command, at the top level and in a task.
    if key.ends_with(".kind") && command_for_kind_key(&list, key).is_some() {
        warnings.push("warning: a custom command is still set; it wins over the profile".to_string());
    }
    setting.set(&mut list, value)?;
    let new = shown_in(ctx, setting, &list);
    if let Some(kind) = setting
        .value(&list)
        .as_ref()
        .and_then(|v| v.as_str())
        .filter(|_| profile_key)
        && profiles::builtin(kind).is_some()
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
    lines.extend(warnings.iter().map(|w| warning_line(ctx, w)));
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
    // `branch` always stays in the file: at the default it is already unset.
    let at_default =
        !setting.is_set(&list) || (key == "branch" && list.branch == crate::core::patchlist::DEFAULT_BRANCH);
    if at_default {
        let value = shown_in(ctx, setting, &list);
        return Ok(Outcome::new(
            Exit::Ok,
            vec![format!("{key}  {value} (already the default)")],
        ));
    }
    let old = shown_in(ctx, setting, &list);
    setting.unset(&mut list)?;
    let new = shown_in(ctx, setting, &list);
    patchlist::save(&ctx.dir, &list)?;
    let mut lines = vec![format!("{key}  {old} → {new} (default)")];
    if key == "branch" {
        lines.push(warning_line(
            ctx,
            "warning: the integration branch changes; builds, worktrees and pushes follow the new name",
        ));
    }
    if key.ends_with(".kind") && kind_without_command(&list, key) {
        lines.push(warning_line(ctx, "warning: a command without a kind means plain"));
    }
    Ok(Outcome::new(Exit::Ok, lines))
}

/// The command a kind key's entry still holds, at the top level or in a task.
fn command_for_kind_key<'a>(list: &'a PatchList, key: &str) -> Option<&'a Vec<String>> {
    if key == "harness.kind" {
        return list.harness.as_ref()?.command.command.as_ref();
    }
    let task = key.strip_prefix("harness.tasks.")?.strip_suffix(".kind")?;
    list.harness.as_ref()?.tasks.as_ref()?.get(task)?.command.as_ref()
}

/// Whether a kind key's entry now has a command but no kind (`plain`).
fn kind_without_command(list: &PatchList, key: &str) -> bool {
    if key == "harness.kind" {
        let Some(h) = list.harness.as_ref() else {
            return false;
        };
        return h.command.kind.is_none() && h.command.command.is_some();
    }
    let Some(task) = key
        .strip_prefix("harness.tasks.")
        .and_then(|rest| rest.strip_suffix(".kind"))
    else {
        return false;
    };
    list.harness
        .as_ref()
        .and_then(|h| h.tasks.as_ref())
        .and_then(|t| t.get(task))
        .is_some_and(|entry| entry.kind.is_none() && entry.command.is_some())
}

/// A warning line, colored on a terminal (FR-023).
fn warning_line(ctx: &Context, text: &str) -> String {
    format!(
        "  {}",
        crate::live::term::paint(text, Some(crate::live::term::Tone::Yellow), ctx.color)
    )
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
        Kind::Count => match bare_number(text) {
            Some(n) if n >= 1 => Ok(serde_json::json!(n)),
            _ => Err(Error::msg(format!("{key} must be a whole number, at least 1"))),
        },
        // A bare number of seconds is stored as a number, as FR-016 says.
        Kind::Duration => match bare_number(text) {
            Some(n) => Ok(serde_json::json!(n)),
            None => Ok(Value::String(text.to_string())),
        },
        _ => Ok(Value::String(text.to_string())),
    }
}

/// `text` as a whole number when it is digits only. `str::parse` alone would
/// also take a leading `+`, which the patch list's own check refuses.
fn bare_number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// `shown`, with the effective defaults a change line must name: `auto` for
/// the base recipe and the build directory beside the main worktree.
fn shown_in(ctx: &Context, setting: &settings::Setting, list: &PatchList) -> String {
    if !setting.is_set(list) {
        match setting.key {
            "base_recipe" => return "auto".to_string(),
            "tree" => return default_tree(ctx),
            _ => {}
        }
    }
    shown(setting, list)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::duration::Timeout;
    use crate::core::patchlist::{HarnessCommand, HarnessConfig, HarnessTasks, Upstream, create};

    fn list() -> PatchList {
        create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
        })
    }

    #[test]
    fn the_json_document_maps_every_setting_to_its_value_and_source_in_order() {
        let l = list();
        let doc = settings_json(&l, None);
        let keys: Vec<&str> = doc.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "branch",
                "base_recipe",
                "rebase",
                "tree",
                "publish.remote",
                "publish.branch",
                "harness.kind",
                "harness.command",
                "harness.timeout",
                "harness.attempts",
                "harness.tasks",
            ]
        );
        assert_eq!(doc["branch"], json!({ "value": "debaser", "source": "set" }));
        assert_eq!(doc["base_recipe"], json!({ "value": null, "source": "default" }));
        assert_eq!(doc["rebase"], json!({ "value": "all", "source": "set" }));
        assert_eq!(doc["tree"], json!({ "value": null, "source": "default" }));
        assert_eq!(doc["publish.remote"], json!({ "value": null, "source": "default" }));
        assert_eq!(doc["harness.kind"], json!({ "value": null, "source": "default" }));
        assert_eq!(doc["harness.command"], json!({ "value": null, "source": "default" }));
        assert_eq!(doc["harness.timeout"], json!({ "value": "15m", "source": "default" }));
        assert_eq!(doc["harness.attempts"], json!({ "value": 3, "source": "default" }));
        assert_eq!(doc["harness.tasks"], json!({ "value": {}, "source": "default" }));
    }

    #[test]
    fn a_profile_expands_to_its_argv_and_a_task_keeps_both_leaves() {
        let mut l = list();
        l.harness = Some(HarnessConfig {
            command: HarnessCommand {
                command: None,
                kind: Some("claude".into()),
            },
            timeout: Some(Timeout::Text("1h30m".into())),
            attempts: None,
            tasks: Some(HarnessTasks {
                check: Some(HarnessCommand {
                    command: None,
                    kind: Some("pi".into()),
                }),
                ..Default::default()
            }),
        });
        let doc = settings_json(&l, None);
        assert_eq!(doc["harness.kind"], json!({ "value": "claude", "source": "set" }));
        assert_eq!(
            doc["harness.command"],
            json!({ "value": crate::harness::profiles::builtin("claude").unwrap(), "source": "default" })
        );
        assert_eq!(doc["harness.timeout"], json!({ "value": "1h30m", "source": "set" }));
        assert_eq!(
            doc["harness.tasks"]["value"]["check"]["kind"],
            json!({ "value": "pi", "source": "set" })
        );
        assert_eq!(
            doc["harness.tasks"]["value"]["check"]["command"],
            json!({ "value": crate::harness::profiles::builtin("pi").unwrap(), "source": "default" })
        );
        assert_eq!(doc["harness.tasks"]["source"], json!("set"));
        // A bare number of seconds stays a number in the document.
        l.harness.as_mut().unwrap().timeout = Some(Timeout::Seconds(90.0));
        assert_eq!(settings_json(&l, None)["harness.timeout"]["value"], json!(90));
    }

    #[test]
    fn a_prefix_filters_the_document_to_the_matching_keys() {
        let mut l = list();
        l.harness = Some(HarnessConfig {
            command: HarnessCommand {
                command: None,
                kind: Some("claude".into()),
            },
            timeout: None,
            attempts: None,
            tasks: Some(HarnessTasks {
                check: Some(HarnessCommand {
                    command: Some(vec!["./fix".into()]),
                    kind: None,
                }),
                ..Default::default()
            }),
        });
        let branch = settings_json(&l, Some("branch"));
        assert_eq!(branch.as_object().unwrap().len(), 1);
        assert!(branch.get("branch").is_some());
        let harness = settings_json(&l, Some("harness"));
        assert!(harness.get("harness.kind").is_some());
        assert!(harness.get("branch").is_none());
        let leaf = settings_json(&l, Some("harness.tasks.check.kind"));
        assert_eq!(leaf["harness.tasks"]["value"]["check"].as_object().unwrap().len(), 1);
        assert!(leaf["harness.tasks"]["value"]["check"].get("kind").is_some());
        assert!(leaf["harness.tasks"]["value"]["check"].get("command").is_none());
    }
}
