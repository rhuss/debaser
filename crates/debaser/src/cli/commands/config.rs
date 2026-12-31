//! `debaser config` (spec 015, contracts/cli.md): show every setting with its
//! value and source, or one subtree; `set` and `unset` change one key.
//!
//! The registry in `core::settings` decides what a key is and what its value
//! may be; this command decides what to show and what to refuse. Reading takes
//! no lock, so `debaser config` answers while a run is going; `set` and
//! `unset` take the run lock themselves (research R5).

use serde_json::{Map, Value, json};

use crate::cli::args::{Options, no_more};
use crate::cli::outcome::Outcome;
use crate::core::clock;
use crate::core::context::Context;
use crate::core::duration;
use crate::core::errors::{Error, Exit, Result};
use crate::core::lock;
use crate::core::patchlist::{self, PatchList};
use crate::core::paths::Paths;
use crate::core::runstate::load_run;
use crate::core::settings::{self, Kind};
use crate::core::shellwords;
use crate::core::tree;
use crate::git::git::{is_ancestor, rev_parse};
use crate::harness::profiles;
use crate::proc::which_in;
use crate::publish::target::destination_problem;
use crate::run::taken_over;
use crate::run::r#where::in_progress;
use crate::views::settings::{SettingsView, lines as settings_lines};

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    match o.positionals.first().map(String::as_str) {
        // `--json` is a read flag: a change prints its own line, and the
        // refusal comes before anything runs, the profile listing included.
        Some("set") | Some("unset") if o.json => Err(Error::Usage(
            "config set and config unset take no --json; --json is a read flag".into(),
        )),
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
            json: Some(settings_json(list, prefix, &default_tree(ctx))),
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
fn settings_json(list: &PatchList, prefix: Option<&str>, tree: &str) -> Value {
    let show = |key: &str| prefix.is_none_or(|p| settings::matches_prefix(key, p));
    let mut doc = Map::new();
    // The top-level settings in table order; the task leaves nest below.
    for setting in settings::SETTINGS
        .iter()
        .filter(|s| !s.key.starts_with("harness.tasks."))
    {
        if show(setting.key) {
            doc.insert(setting.key.to_string(), json_entry(setting, list, tree));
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
                    entry.insert(leaf.to_string(), json_entry(setting, list, tree));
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

/// One setting's `{value, source}` object. The base recipe and the build
/// directory show their effective defaults, as the display does.
fn json_entry(setting: &settings::Setting, list: &PatchList, tree: &str) -> Value {
    let value = setting.value(list).unwrap_or_else(|| match setting.key {
        "base_recipe" => json!("auto"),
        "tree" => json!(tree),
        _ => Value::Null,
    });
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
    // An unknown or command-owned key is refused before a missing value is.
    let setting = known_setting(key)?;
    let profile_key = matches!(setting.kind, Kind::Profile | Kind::TaskProfile);
    if profile_key && o.positionals.get(2).is_none() {
        return Ok(Outcome::new(Exit::Ok, profile_list(ctx)));
    }
    let text = o
        .positionals
        .get(2)
        .ok_or_else(|| Error::Usage(format!("config set {key} needs a value")))?;
    let value = parse_value(setting.key, setting.kind, text)?;

    let _lock = lock::acquire(&ctx.dir, "config set", &clock::now_iso())?;
    refuse_bound_keys_while_stopped(ctx, key)?;
    let mut list = loaded(ctx)?;
    let current_branch = list.branch.clone();
    let old = shown_in(ctx, setting, &list);
    let mut warnings = Vec::new();
    // A kind change keeps an existing command, at the top level and in a task.
    if key.ends_with(".kind") && command_for_kind_key(&list, key).is_some() {
        warnings.push("warning: a custom command is still set; it wins over the profile".to_string());
    }
    setting.set(&mut list, value)?;
    refuse_publish_destination(ctx, key, &list)?;
    refuse_branch_takeover(ctx, key, &current_branch, &list)?;
    let new = shown_in(ctx, setting, &list);
    // A custom command replaces the kind's executable, so only a kind that
    // runs its own built-in call needs to be found.
    if let Some(kind) = setting
        .value(&list)
        .as_ref()
        .and_then(|v| v.as_str())
        .filter(|_| profile_key)
        && profiles::builtin(kind).is_some()
        && command_for_kind_key(&list, key).is_none()
        && !on_path(ctx, kind)
    {
        warnings.push(format!("warning: {kind} is not on PATH; the value is saved"));
    }
    if key == "branch" {
        warnings.push(branch_change_warning());
    }
    save(ctx, setting, &current_branch, &list)?;
    let mut lines = vec![format!("{key}  {old} → {new}")];
    if profile_key && let Some(call) = expanded_call(&list, key) {
        // The call reaches the terminal as text, never as escape codes
        // (spec 013); the saved argv and the JSON output keep the raw value.
        lines.push(format!("  command  {}", crate::live::term::printable(&call)));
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
    refuse_bound_keys_while_stopped(ctx, key)?;
    let mut list = loaded(ctx)?;
    // `branch` always stays in the file; `is_set` counts it at the default as unset.
    if !setting.is_set(&list) {
        let value = shown_in(ctx, setting, &list);
        return Ok(Outcome::new(
            Exit::Ok,
            vec![format!("{key}  {value} (already the default)")],
        ));
    }
    let old = shown_in(ctx, setting, &list);
    let current_branch = list.branch.clone();
    setting.unset(&mut list)?;
    refuse_publish_destination(ctx, key, &list)?;
    refuse_branch_takeover(ctx, key, &current_branch, &list)?;
    let new = shown_in(ctx, setting, &list);
    save(ctx, setting, &current_branch, &list)?;
    let mut lines = vec![format!("{key}  {old} → {new} (default)")];
    if key == "branch" {
        lines.push(warning_line(ctx, &branch_change_warning()));
    }
    if key.ends_with(".kind") && kind_without_command(&list, key) {
        lines.push(warning_line(ctx, "warning: a command without a kind means plain"));
    }
    Ok(Outcome::new(Exit::Ok, lines))
}

/// Saves the change of `setting` that `list` holds, and only that: the rest
/// of the document stays as it was written (FR-024). The refs a new `branch` takes over are marked
/// first, so the next build compares them with the upstream it fetches: the
/// tracking ref [`refuse_branch_takeover`] trusts can be stale.
fn save(ctx: &Context, setting: &settings::Setting, old_branch: &str, list: &PatchList) -> Result<()> {
    let changed = list.branch != old_branch;
    if changed {
        taken_over::mark(&ctx.home, &list.branch)?;
    }
    patchlist::edit(&ctx.dir, |text| setting.edit(text, list))?;
    if changed {
        taken_over::forget(&ctx.home, old_branch);
    }
    Ok(())
}

/// Refuses to change the keys a stopped run is bound to. `continue` and
/// `rollback` work on the integration branch the list names, which must stay
/// the one the stopped run started on. The publish target is bound the same
/// way while the run asked to publish: the saved `--publish` consent covers
/// the target the run started with, so `continue` cannot publish to a changed
/// one without asking again (spec 009, FR-006). A target the run did not ask
/// to publish may still change: without `--publish`, the question `continue`
/// asks names the target it would publish to.
fn refuse_bound_keys_while_stopped(ctx: &Context, key: &str) -> Result<()> {
    if !matches!(key, "branch" | "publish.branch" | "publish.remote") {
        return Ok(());
    }
    let Some(run) = load_run(&ctx.dir)? else {
        return Ok(());
    };
    if key == "branch" || run.publish.as_ref().is_some_and(|p| p.requested) {
        return Err(in_progress(&run));
    }
    Ok(())
}

/// Refuses a change that leaves the publish target on the upstream branch or
/// on the integration branch `--push` force-pushes, by the same remote-aware
/// rule the publish preflight applies, so `build` is not left refusing.
fn refuse_publish_destination(ctx: &Context, key: &str, list: &PatchList) -> Result<()> {
    if !matches!(key, "branch" | "publish.branch" | "publish.remote") || list.publish.is_none() {
        return Ok(());
    }
    let remote = ctx.upstream_remote().unwrap_or_else(|_| list.upstream.remote.clone());
    let Some(problem) = destination_problem(&ctx.home, list, &remote) else {
        return Ok(());
    };
    // A new target starts on origin; another remote comes after its branch.
    let hint = if key == "publish.branch" && list.publish.as_ref().is_some_and(|p| p.remote.is_none()) {
        "; for another remote, set publish.branch to a placeholder, then publish.remote, then publish.branch"
    } else {
        ""
    };
    Err(Error::msg(format!("{problem}; nothing was changed{hint}")))
}

/// Refuses a `branch` change onto refs the repository already has: `build`
/// resets `<branch>` and `finish` replaces `<branch>-prev` with its own backup
/// or deletes it, so taking a name whose refs hold commits the upstream does
/// not have would silently drop the user's work. The refs of the branch
/// debaser runs now are its own, whatever they hold, and a ref the upstream
/// already contains loses nothing a fetch does not bring back. The comparison
/// goes through the upstream's remote-tracking ref; without one, what a ref
/// holds cannot be told from the upstream, so an existing ref is refused
/// rather than risked, and fetching the upstream lets the change be
/// re-evaluated.
fn refuse_branch_takeover(ctx: &Context, key: &str, current: &str, list: &PatchList) -> Result<()> {
    if key != "branch" {
        return Ok(());
    }
    let new = list.branch.as_str();
    if new == current {
        return Ok(());
    }
    let remote = ctx.upstream_remote().unwrap_or_else(|_| list.upstream.remote.clone());
    let upstream = format!("refs/remotes/{remote}/{}", list.upstream.branch);
    // A missing tracking ref makes `git merge-base --is-ancestor` fail without
    // deciding anything: reachability is unknown, not safe.
    let tracked = rev_parse(&ctx.home, &upstream).is_some();
    for name in [new, &format!("{new}-prev")] {
        let r#ref = format!("refs/heads/{name}");
        if rev_parse(&ctx.home, &r#ref).is_none() {
            continue;
        }
        if tracked && is_ancestor(&ctx.home, &r#ref, &upstream) {
            continue;
        }
        // The names come from the patch list: shown, never executed, so
        // control characters are stripped like every other displayed value.
        let (name, new) = (crate::live::term::printable(name), crate::live::term::printable(new));
        let upstream = crate::live::term::printable(&upstream);
        let refusal = if tracked {
            format!(
                "{name} already holds commits the upstream does not have, and a build resets {new} \
                 and replaces {new}-prev; rename the ref or set another branch; nothing was changed"
            )
        } else {
            format!(
                "{name} exists and the upstream's tracking ref {upstream} does not, so no \
                 comparison against the upstream was possible, and a build resets {new} and \
                 replaces {new}-prev; rename the ref or set another branch; fetching the \
                 upstream lets the change be re-evaluated; nothing was changed"
            )
        };
        return Err(Error::msg(refusal));
    }
    Ok(())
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

/// What a `branch` change warns: the new name applies from the next build on,
/// but a worktree that already exists keeps its checkout, and a build
/// directory on the old branch refuses until it is switched or replaced
/// (core::tree).
fn branch_change_warning() -> String {
    "warning: the integration branch changes; existing worktrees are not switched: \
     switch the build worktree to the new branch, or set another path as \"tree\""
        .to_string()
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
    // The rename is never silent, on the command line either (FR-017).
    if key.ends_with("timeout_seconds") && key.starts_with("harness.") {
        return Err(Error::msg(format!(
            "{key} is now harness.timeout (a duration: {})",
            duration::SHAPES
        )));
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
    let text = match setting.key {
        "base_recipe" if !setting.is_set(list) => "auto".to_string(),
        "tree" if !setting.is_set(list) => default_tree(ctx),
        _ => shown(setting, list),
    };
    // Values come from the patch list: text, never escape codes (spec 013).
    crate::live::term::printable(&text)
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
            Value::Number(n) => n.as_u64().map(duration::render).unwrap_or_else(|| n.to_string()),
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
        .and_then(|snap| tree::main_worktree(snap).ok())
        .unwrap_or_else(|| ctx.home.clone());
    tree::default_tree(&main)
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
            pin: None,
        })
    }

    #[test]
    fn the_json_document_maps_every_setting_to_its_value_and_source_in_order() {
        let l = list();
        let doc = settings_json(&l, None, "../widget-debaser");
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
        assert_eq!(doc["branch"], json!({ "value": "debaser", "source": "default" }));
        assert_eq!(doc["base_recipe"], json!({ "value": "auto", "source": "default" }));
        assert_eq!(doc["rebase"], json!({ "value": "all", "source": "set" }));
        assert_eq!(
            doc["tree"],
            json!({ "value": "../widget-debaser", "source": "default" })
        );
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
        let doc = settings_json(&l, None, "../widget-debaser");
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
        l.harness.as_mut().unwrap().timeout = Some(Timeout::Seconds(90));
        assert_eq!(
            settings_json(&l, None, "../widget-debaser")["harness.timeout"]["value"],
            json!(90)
        );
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
        let branch = settings_json(&l, Some("branch"), "../widget-debaser");
        assert_eq!(branch.as_object().unwrap().len(), 1);
        assert!(branch.get("branch").is_some());
        let harness = settings_json(&l, Some("harness"), "../widget-debaser");
        assert!(harness.get("harness.kind").is_some());
        assert!(harness.get("branch").is_none());
        let leaf = settings_json(&l, Some("harness.tasks.check.kind"), "../widget-debaser");
        assert_eq!(leaf["harness.tasks"]["value"]["check"].as_object().unwrap().len(), 1);
        assert!(leaf["harness.tasks"]["value"]["check"].get("kind").is_some());
        assert!(leaf["harness.tasks"]["value"]["check"].get("command").is_none());
    }
}
