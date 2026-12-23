//! The settings table (spec 015, research R4): one row per key path in
//! `patches.json`, with its type, its effective value, its provenance and the
//! get/set/unset operations over [`PatchList`].
//!
//! The display, `config set`, `config unset`, `--json` and the "known keys"
//! error all take their key paths from this one table. Each key's read, write
//! and removal is a `match` arm below, so a new key needs an arm in `get`,
//! `value`, `write` and `remove` as well as its row. Provenance is
//! presence-based: a key the file holds is `set`, even when it equals the
//! default; a key it does not hold is `default`.

use serde_json::{Value, json};

use crate::core::duration::{self, Timeout};
use crate::core::errors::{Error, Result};
use crate::core::json_edit;
use crate::core::patchlist::{
    DEFAULT_ATTEMPTS, DEFAULT_BRANCH, HARNESS_TASKS, HarnessCommand, HarnessConfig, HarnessTasks, MAX_ATTEMPTS,
    PatchList, RebaseMode, field_order, is_branch_name, is_remote_name,
};
use crate::harness::profiles;
use crate::recipes::builtin;

/// The type of a setting: what a value must look like and how it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Branch,
    Recipe,
    Rebase,
    Path,
    Remote,
    PublishBranch,
    Profile,
    Command,
    Duration,
    Count,
    TaskProfile,
    TaskCommand,
}

/// One configurable key path.
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    pub key: &'static str,
    pub kind: Kind,
}

/// Every setting, in display order.
pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "branch",
        kind: Kind::Branch,
    },
    Setting {
        key: "base_recipe",
        kind: Kind::Recipe,
    },
    Setting {
        key: "rebase",
        kind: Kind::Rebase,
    },
    Setting {
        key: "tree",
        kind: Kind::Path,
    },
    Setting {
        key: "publish.remote",
        kind: Kind::Remote,
    },
    Setting {
        key: "publish.branch",
        kind: Kind::PublishBranch,
    },
    Setting {
        key: "harness.kind",
        kind: Kind::Profile,
    },
    Setting {
        key: "harness.command",
        kind: Kind::Command,
    },
    Setting {
        key: "harness.timeout",
        kind: Kind::Duration,
    },
    Setting {
        key: "harness.attempts",
        kind: Kind::Count,
    },
    Setting {
        key: "harness.tasks.conflict.kind",
        kind: Kind::TaskProfile,
    },
    Setting {
        key: "harness.tasks.conflict.command",
        kind: Kind::TaskCommand,
    },
    Setting {
        key: "harness.tasks.check.kind",
        kind: Kind::TaskProfile,
    },
    Setting {
        key: "harness.tasks.check.command",
        kind: Kind::TaskCommand,
    },
    Setting {
        key: "harness.tasks.acceptance.kind",
        kind: Kind::TaskProfile,
    },
    Setting {
        key: "harness.tasks.acceptance.command",
        kind: Kind::TaskCommand,
    },
    Setting {
        key: "harness.tasks.rebase.kind",
        kind: Kind::TaskProfile,
    },
    Setting {
        key: "harness.tasks.rebase.command",
        kind: Kind::TaskCommand,
    },
];

/// The setting named `key`.
pub fn find(key: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|s| s.key == key)
}

/// Every key path, for a refusal that teaches.
pub fn known_keys() -> Vec<&'static str> {
    SETTINGS.iter().map(|s| s.key).collect()
}

/// The group prefixes `config <prefix>` accepts, for a refusal.
pub fn known_prefixes() -> Vec<&'static str> {
    vec!["harness", "harness.tasks", "publish"]
}

/// Whether `key` is `prefix` or lies below it.
pub fn matches_prefix(key: &str, prefix: &str) -> bool {
    key == prefix || key.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('.'))
}

/// Whether any setting lies below `prefix`.
pub fn prefix_exists(prefix: &str) -> bool {
    SETTINGS.iter().any(|s| matches_prefix(s.key, prefix))
}

/// The command that owns `key`, when the config command must not touch it.
pub fn owner(key: &str) -> Option<&'static str> {
    let below = |root: &str| matches_prefix(key, root);
    if key == "$schema" || key == "version" || key.is_empty() {
        return Some("the patch list's format");
    }
    if below("upstream") {
        return Some("debaser add");
    }
    if below("patches") {
        return Some("debaser add, remove or move");
    }
    if below("retired") {
        return Some("debaser remove");
    }
    None
}

/// The tasks that name their own agent, in `HARNESS_TASKS` order.
pub fn tasks_with_entries(list: &PatchList) -> Vec<&'static str> {
    let Some(tasks) = list.harness.as_ref().and_then(|h| h.tasks.as_ref()) else {
        return Vec::new();
    };
    HARNESS_TASKS.into_iter().filter(|t| tasks.get(t).is_some()).collect()
}

impl Setting {
    /// The value the file holds for this key, or `None` when the key is absent
    /// (the built-in default applies).
    pub fn get(&self, list: &PatchList) -> Option<Value> {
        let (task, leaf) = task_leaf(self.key);
        if let Some(task) = task {
            let entry = list
                .harness
                .as_ref()
                .and_then(|h| h.tasks.as_ref())
                .and_then(|t| t.get(task))?;
            return match leaf {
                Leaf::Kind => entry.kind.clone().map(Value::String),
                Leaf::Command => entry.command.clone().map(|c| json!(c)),
            };
        }
        match self.key {
            "branch" => Some(json!(list.branch)),
            "base_recipe" => list.base_recipe.clone().map(Value::String),
            "rebase" => list.rebase.map(|m| json!(m.as_str())),
            "tree" => list.tree.clone().map(Value::String),
            "publish.remote" => list.publish.as_ref().and_then(|p| p.remote.clone()).map(Value::String),
            "publish.branch" => list.publish.as_ref().map(|p| json!(p.branch)),
            "harness.kind" => list
                .harness
                .as_ref()
                .and_then(|h| h.command.kind.clone())
                .map(Value::String),
            "harness.command" => list
                .harness
                .as_ref()
                .and_then(|h| h.command.command.clone())
                .map(|c| json!(c)),
            "harness.timeout" => list
                .harness
                .as_ref()
                .and_then(|h| h.timeout.as_ref())
                .map(|t| serde_json::to_value(t).expect("a timeout is JSON")),
            "harness.attempts" => list.harness.as_ref().and_then(|h| h.attempts).map(|a| json!(a)),
            _ => None,
        }
    }

    /// The effective value, including the built-in default. `None` only when
    /// the setting has no value in the current state.
    pub fn value(&self, list: &PatchList) -> Option<Value> {
        let (task, leaf) = task_leaf(self.key);
        if let Some(task) = task {
            // A task without an entry (or with one that names nothing)
            // inherits the top-level harness, so its effective value is the
            // top-level one; `get` stays presence-based, so the entry itself
            // stays what the file holds (spec 015, settings table).
            let entry = list
                .harness
                .as_ref()
                .and_then(|h| h.tasks.as_ref())
                .and_then(|t| t.get(task))
                .filter(|own| own.kind.is_some() || own.command.is_some());
            let Some(entry) = entry else {
                let top = find(match leaf {
                    Leaf::Kind => "harness.kind",
                    Leaf::Command => "harness.command",
                })?;
                return top.value(list);
            };
            return match leaf {
                Leaf::Kind => Some(match &entry.kind {
                    Some(kind) => json!(kind),
                    None => json!("plain"),
                }),
                Leaf::Command => match &entry.command {
                    Some(command) => Some(json!(command)),
                    None => entry.kind.as_deref().and_then(profiles::builtin).map(|c| json!(c)),
                },
            };
        }
        match self.key {
            "rebase" => Some(json!(list.rebase.map(RebaseMode::as_str).unwrap_or("all"))),
            "publish.remote" => list
                .publish
                .as_ref()
                .map(|p| json!(p.remote.as_deref().unwrap_or("origin"))),
            "harness.kind" => match list.harness.as_ref() {
                None => None,
                Some(h) => match &h.command.kind {
                    Some(kind) => Some(json!(kind)),
                    None => h.command.command.as_ref().map(|_| json!("plain")),
                },
            },
            "harness.command" => match list.harness.as_ref() {
                None => None,
                Some(h) => match &h.command.command {
                    Some(command) => Some(json!(command)),
                    None => h.command.kind.as_deref().and_then(profiles::builtin).map(|c| json!(c)),
                },
            },
            "harness.timeout" => Some(
                self.get(list)
                    .unwrap_or_else(|| json!(duration::render(duration::DEFAULT_SECONDS))),
            ),
            "harness.attempts" => Some(self.get(list).unwrap_or_else(|| json!(DEFAULT_ATTEMPTS))),
            _ => self.get(list),
        }
    }

    /// Whether the file holds this key (provenance `set`). `branch` is always
    /// in the file, so it counts as set only when it differs from the default.
    pub fn is_set(&self, list: &PatchList) -> bool {
        if self.key == "branch" {
            return list.branch != DEFAULT_BRANCH;
        }
        self.get(list).is_some()
    }

    /// Validates `value` for this key and writes it. A write that would leave
    /// the patch list unloadable is refused and changes nothing (FR-025).
    pub fn set(&self, list: &mut PatchList, value: Value) -> Result<()> {
        let before = list.clone();
        if let Err(e) = self.write(list, value) {
            *list = before;
            return Err(e);
        }
        if let Err(e) = check(list) {
            *list = before;
            return Err(e);
        }
        Ok(())
    }

    /// Removes the value so the built-in default applies again, pruning a
    /// group that becomes empty. A write that would not load is refused.
    pub fn unset(&self, list: &mut PatchList) -> Result<()> {
        // The branch names the publish target; dropping it while an explicit
        // remote is set would silently drop the remote too (FR-024).
        if self.key == "publish.branch" && list.publish.as_ref().is_some_and(|p| p.remote.is_some()) {
            return Err(Error::msg(
                "publish.branch is needed while publish.remote is set; unset publish.remote first",
            ));
        }
        let before = list.clone();
        self.remove(list);
        if let Err(e) = check(list) {
            *list = before;
            return Err(e);
        }
        Ok(())
    }

    /// The patch list `text` with this key as `list` holds it after [`set`] or
    /// [`unset`], and everything else as it was written.
    ///
    /// [`set`]: Setting::set
    /// [`unset`]: Setting::unset
    pub fn edit(&self, text: &str, list: &PatchList) -> Result<String> {
        let path: Vec<&str> = self.key.split('.').collect();
        match self.get(list) {
            Some(value) => json_edit::set(text, &path, &value, field_order),
            // A publish target without its branch does not load.
            None if self.key == "publish.branch" => json_edit::remove(text, &["publish"]),
            None => json_edit::remove(text, &path),
        }
        .ok_or_else(|| Error::msg("the patch list is not a JSON object"))
    }

    fn write(&self, list: &mut PatchList, value: Value) -> Result<()> {
        let (task, leaf) = task_leaf(self.key);
        if let Some(task) = task {
            let entry = task_mut(list, task);
            match leaf {
                Leaf::Kind => entry.kind = Some(profile(&value, self.key)?),
                Leaf::Command => entry.command = Some(command(&value, self.key)?),
            }
            prune_harness(list);
            return Ok(());
        }
        match self.key {
            "branch" => list.branch = branch(&value, self.key)?,
            "base_recipe" => list.base_recipe = Some(recipe(&value, self.key)?),
            "rebase" => list.rebase = Some(rebase(&value, self.key)?),
            "tree" => list.tree = Some(path(&value, self.key)?),
            "publish.remote" => {
                let remote = remote(&value, self.key)?;
                let Some(publish) = list.publish.as_mut() else {
                    return Err(Error::msg(
                        "publish.remote needs publish.branch first: a publish target starts with its branch",
                    ));
                };
                publish.remote = Some(remote);
            }
            "publish.branch" => {
                let name = publish_branch(&value, self.key)?;
                let remote = list.publish.as_ref().and_then(|p| p.remote.clone());
                list.publish = Some(crate::core::patchlist::PublishTarget { remote, branch: name });
            }
            "harness.kind" => harness_of(list).command.kind = Some(profile(&value, self.key)?),
            "harness.command" => harness_of(list).command.command = Some(command(&value, self.key)?),
            "harness.timeout" => harness_of(list).timeout = Some(timeout(&value, self.key)?),
            "harness.attempts" => harness_of(list).attempts = Some(count(&value, self.key)?),
            _ => return Err(Error::msg(format!("{} is not a setting", self.key))),
        }
        Ok(())
    }

    fn remove(&self, list: &mut PatchList) {
        let (task, leaf) = task_leaf(self.key);
        if let Some(task) = task {
            if let Some(entry) = task_entry_mut(list, task) {
                match leaf {
                    Leaf::Kind => entry.kind = None,
                    Leaf::Command => entry.command = None,
                }
                prune_task(list, task);
            }
            prune_harness(list);
            return;
        }
        match self.key {
            "branch" => list.branch = DEFAULT_BRANCH.to_string(),
            "base_recipe" => list.base_recipe = None,
            "rebase" => list.rebase = None,
            "tree" => list.tree = None,
            "publish.remote" => {
                if let Some(publish) = list.publish.as_mut() {
                    publish.remote = None;
                }
            }
            "publish.branch" => list.publish = None,
            "harness.kind" => {
                if let Some(h) = list.harness.as_mut() {
                    h.command.kind = None;
                }
                prune_harness(list);
            }
            "harness.command" => {
                if let Some(h) = list.harness.as_mut() {
                    h.command.command = None;
                }
                prune_harness(list);
            }
            "harness.timeout" => {
                if let Some(h) = list.harness.as_mut() {
                    h.timeout = None;
                }
                prune_harness(list);
            }
            "harness.attempts" => {
                if let Some(h) = list.harness.as_mut() {
                    h.attempts = None;
                }
                prune_harness(list);
            }
            _ => {}
        }
    }
}

/// Whether a task key names the kind or the command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaf {
    Kind,
    Command,
}

/// The task a key path names and which leaf, or `None` for a top-level key.
fn task_leaf(key: &str) -> (Option<&'static str>, Leaf) {
    let Some(rest) = key.strip_prefix("harness.tasks.") else {
        return (None, Leaf::Kind);
    };
    let Some((task, leaf)) = rest.split_once('.') else {
        return (None, Leaf::Kind);
    };
    let task = HARNESS_TASKS.into_iter().find(|t| *t == task);
    let leaf = if leaf == "kind" { Leaf::Kind } else { Leaf::Command };
    (task, leaf)
}

fn harness_of(list: &mut PatchList) -> &mut HarnessConfig {
    list.harness.get_or_insert_with(|| HarnessConfig {
        command: HarnessCommand::default(),
        timeout: None,
        attempts: None,
        tasks: None,
    })
}

fn task_entry_mut<'a>(list: &'a mut PatchList, task: &str) -> Option<&'a mut HarnessCommand> {
    let h = list.harness.as_mut()?;
    let tasks = h.tasks.get_or_insert_with(HarnessTasks::default);
    match task {
        "conflict" => tasks.conflict.as_mut(),
        "check" => tasks.check.as_mut(),
        "acceptance" => tasks.acceptance.as_mut(),
        "rebase" => tasks.rebase.as_mut(),
        _ => None,
    }
}

fn task_mut<'a>(list: &'a mut PatchList, task: &str) -> &'a mut HarnessCommand {
    let h = harness_of(list);
    let tasks = h.tasks.get_or_insert_with(HarnessTasks::default);
    match task {
        "conflict" => tasks.conflict.get_or_insert_with(HarnessCommand::default),
        "check" => tasks.check.get_or_insert_with(HarnessCommand::default),
        "acceptance" => tasks.acceptance.get_or_insert_with(HarnessCommand::default),
        "rebase" => tasks.rebase.get_or_insert_with(HarnessCommand::default),
        _ => unreachable!("a task key names a known task"),
    }
}

/// Drops a task entry whose last leaf is gone.
fn prune_task(list: &mut PatchList, task: &str) {
    let Some(h) = list.harness.as_mut() else {
        return;
    };
    let Some(tasks) = h.tasks.as_mut() else {
        return;
    };
    let slot = match task {
        "conflict" => &mut tasks.conflict,
        "check" => &mut tasks.check,
        "acceptance" => &mut tasks.acceptance,
        "rebase" => &mut tasks.rebase,
        _ => return,
    };
    if slot.as_ref().is_some_and(|c| c.kind.is_none() && c.command.is_none()) {
        *slot = None;
    }
}

/// Drops `tasks` when it is empty and `harness` when nothing is left in it.
fn prune_harness(list: &mut PatchList) {
    let Some(h) = list.harness.as_mut() else {
        return;
    };
    if h.tasks.as_ref().is_some_and(HarnessTasks::is_empty) {
        h.tasks = None;
    }
    if h.command.kind.is_none()
        && h.command.command.is_none()
        && h.timeout.is_none()
        && h.attempts.is_none()
        && h.tasks.is_none()
    {
        list.harness = None;
    }
}

/// Runs the loader's checks on the list a write produced (FR-025).
fn check(list: &PatchList) -> Result<()> {
    let raw = serde_json::to_value(list).map_err(|e| Error::msg(e.to_string()))?;
    crate::core::patchlist::validate(&raw, "").map(|_| ()).map_err(|e| {
        let text = e.to_string();
        Error::msg(text.trim_start_matches(": ").to_string())
    })
}

fn shape(key: &str, what: &str) -> Error {
    Error::msg(format!("{key} must be {what}"))
}

fn text(value: &Value, key: &str, what: &str) -> Result<String> {
    match value {
        Value::String(s) if !s.trim().is_empty() => Ok(s.clone()),
        _ => Err(shape(key, what)),
    }
}

fn branch(value: &Value, key: &str) -> Result<String> {
    let name = text(value, key, "a branch name")?;
    if !is_branch_name(&name) {
        return Err(shape(key, "a valid branch name"));
    }
    Ok(name)
}

fn recipe(value: &Value, key: &str) -> Result<String> {
    let name = text(value, key, "a built-in base recipe name")?;
    let names = builtin::base_names();
    if !names.contains(&name.as_str()) {
        return Err(Error::msg(format!(
            "{key} must name a built-in base recipe ({}), not {name}",
            names.join(", ")
        )));
    }
    Ok(name)
}

fn rebase(value: &Value, key: &str) -> Result<RebaseMode> {
    value
        .as_str()
        .and_then(RebaseMode::parse)
        .ok_or_else(|| shape(key, "one of all, conflicting, off"))
}

fn path(value: &Value, key: &str) -> Result<String> {
    text(value, key, "a non-empty path to the build directory")
}

fn remote(value: &Value, key: &str) -> Result<String> {
    let name = text(value, key, "the name of a git remote")?;
    if !is_remote_name(&name) {
        return Err(shape(key, "the name of a git remote"));
    }
    Ok(name)
}

/// A publish branch is any valid branch name here: whether it collides with
/// the upstream or integration branch depends on where its remote pushes, which
/// the command checks with the publish preflight's rule after the write.
fn publish_branch(value: &Value, key: &str) -> Result<String> {
    branch(value, key)
}

fn profile(value: &Value, key: &str) -> Result<String> {
    let name = text(value, key, "one of the profile names")?;
    if profiles::is_known(&name) {
        Ok(name)
    } else {
        Err(Error::msg(format!(
            "{key} must be one of {}",
            profiles::names().join(", ")
        )))
    }
}

/// A command as the loader accepts it: strings, the first naming the program;
/// a quoted empty argument after it stays (`--label ""`).
fn command(value: &Value, key: &str) -> Result<Vec<String>> {
    let argv = match value {
        Value::Array(items) => items
            .iter()
            .map(|item| item.as_str().map(String::from))
            .collect::<Option<Vec<String>>>()
            .filter(|argv| argv.first().is_some_and(|program| !program.is_empty())),
        _ => None,
    };
    argv.ok_or_else(|| shape(key, "a command line that names a program"))
}

fn timeout(value: &Value, key: &str) -> Result<Timeout> {
    duration::from_json(value).map_err(|reason| Error::msg(format!("{key} {reason}")))
}

fn count(value: &Value, key: &str) -> Result<u64> {
    match value.as_u64().filter(|n| *n >= 1) {
        // The runner counts attempts in 32 bits.
        Some(n) if n > u64::from(MAX_ATTEMPTS) => Err(shape(key, &format!("at most {MAX_ATTEMPTS}"))),
        Some(n) => Ok(n),
        None => Err(shape(key, "a whole number, at least 1")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::Upstream;

    fn list() -> PatchList {
        crate::core::patchlist::create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        })
    }

    fn set(list: &mut PatchList, key: &str, value: Value) -> Result<()> {
        find(key).unwrap().set(list, value)
    }

    #[test]
    fn every_key_gets_sets_and_unsets() {
        let mut l = list();
        for setting in SETTINGS {
            assert!(find(setting.key).is_some(), "{}", setting.key);
        }
        // The bootstrap writes branch and rebase: they read as set.
        assert_eq!(find("branch").unwrap().get(&l), Some(json!("debaser")));
        assert_eq!(find("rebase").unwrap().get(&l), Some(json!("all")));

        set(&mut l, "branch", json!("integration")).unwrap();
        assert_eq!(l.branch, "integration");
        set(&mut l, "base_recipe", json!("rust-cargo")).unwrap();
        assert_eq!(l.base_recipe.as_deref(), Some("rust-cargo"));
        set(&mut l, "rebase", json!("off")).unwrap();
        assert_eq!(l.rebase, Some(RebaseMode::Off));
        set(&mut l, "tree", json!("../build")).unwrap();
        assert_eq!(l.tree.as_deref(), Some("../build"));
        set(&mut l, "publish.branch", json!("release")).unwrap();
        assert_eq!(l.publish.as_ref().map(|p| p.branch.as_str()), Some("release"));
        set(&mut l, "publish.remote", json!("downstream")).unwrap();
        assert_eq!(l.publish.as_ref().and_then(|p| p.remote.as_deref()), Some("downstream"));
        set(&mut l, "harness.kind", json!("claude")).unwrap();
        assert_eq!(l.harness.as_ref().unwrap().command.kind.as_deref(), Some("claude"));
        set(&mut l, "harness.command", json!(["my-agent", "-p"])).unwrap();
        assert_eq!(
            l.harness.as_ref().unwrap().command.command,
            Some(vec!["my-agent".into(), "-p".into()])
        );
        set(&mut l, "harness.timeout", json!("1h30m")).unwrap();
        assert_eq!(l.harness.as_ref().unwrap().timeout, Some(Timeout::Text("1h30m".into())));
        set(&mut l, "harness.attempts", json!(2)).unwrap();
        assert_eq!(l.harness.as_ref().unwrap().attempts, Some(2));
        // Every task's leaves set, read back from their own entry and from no
        // other, so a mis-routed task arm fails here.
        for (task, kind) in HARNESS_TASKS.into_iter().zip(["pi", "codex", "opencode", "claude"]) {
            set(&mut l, &format!("harness.tasks.{task}.kind"), json!(kind)).unwrap();
            set(
                &mut l,
                &format!("harness.tasks.{task}.command"),
                json!([format!("./fix-{task}")]),
            )
            .unwrap();
            let entry = l
                .harness
                .as_ref()
                .unwrap()
                .tasks
                .as_ref()
                .unwrap()
                .get(task)
                .cloned()
                .unwrap_or_else(|| panic!("{task} has no entry"));
            assert_eq!(entry.kind.as_deref(), Some(kind), "{task}");
            assert_eq!(entry.command, Some(vec![format!("./fix-{task}")]), "{task}");
        }

        // Unsetting returns every value to its default and prunes groups.
        for key in [
            "base_recipe",
            "tree",
            "harness.tasks.conflict.command",
            "harness.tasks.conflict.kind",
            "harness.tasks.check.command",
            "harness.tasks.check.kind",
            "harness.tasks.acceptance.command",
            "harness.tasks.acceptance.kind",
            "harness.tasks.rebase.command",
            "harness.tasks.rebase.kind",
            "publish.remote",
            "publish.branch",
            "harness.command",
            "harness.kind",
            "harness.timeout",
            "harness.attempts",
        ] {
            find(key).unwrap().unset(&mut l).unwrap();
            assert!(!find(key).unwrap().is_set(&l), "{key}");
        }
        assert_eq!(l.base_recipe, None);
        assert_eq!(l.tree, None);
        assert_eq!(l.publish, None);
        assert_eq!(l.harness, None);
        find("rebase").unwrap().unset(&mut l).unwrap();
        assert_eq!(l.rebase, None);
        find("branch").unwrap().unset(&mut l).unwrap();
        assert_eq!(l.branch, DEFAULT_BRANCH);
    }

    /// On a document debaser wrote itself, editing the text gives what saving
    /// the whole list gives, for every key: the same place, order and layout.
    #[test]
    fn editing_a_saved_document_equals_saving_the_changed_list() {
        use crate::core::json::to_pretty;
        let value = |setting: &Setting| match setting.kind {
            Kind::Branch | Kind::PublishBranch | Kind::Remote | Kind::Path => json!("name"),
            Kind::Recipe => json!("rust-cargo"),
            Kind::Rebase => json!("off"),
            Kind::Profile | Kind::TaskProfile => json!("claude"),
            Kind::Command | Kind::TaskCommand => json!(["agent", "-p", "a \"b\""]),
            Kind::Duration => json!("1h30m"),
            Kind::Count => json!(2),
        };
        // publish.remote needs its branch first.
        let mut forward: Vec<&Setting> = SETTINGS.iter().filter(|s| s.key != "publish.remote").collect();
        forward.push(find("publish.remote").unwrap());
        let mut backward = forward.clone();
        backward.reverse();
        let mut l = list();
        let mut text = to_pretty(&l);
        let mut check = |setting: &Setting, l: &PatchList| {
            text = setting.edit(&text, l).unwrap();
            assert_eq!(text, to_pretty(l), "{}", setting.key);
        };
        for order in [&forward, &backward] {
            for setting in order {
                setting.set(&mut l, value(setting)).unwrap();
                check(setting, &l);
            }
            for setting in &backward {
                setting.unset(&mut l).unwrap();
                check(setting, &l);
            }
            find("publish.branch").unwrap().set(&mut l, json!("name")).unwrap();
            check(find("publish.branch").unwrap(), &l);
        }
    }

    #[test]
    fn provenance_is_presence_based_not_value_based() {
        let mut l = list();
        // Rebase is in the bootstrap, so it is set. Branch is always in the
        // file and counts as set only when it differs from the default.
        assert!(!find("branch").unwrap().is_set(&l));
        l.branch = "integration".into();
        assert!(find("branch").unwrap().is_set(&l));
        l.branch = DEFAULT_BRANCH.into();
        assert!(find("rebase").unwrap().is_set(&l));
        // Keys the file does not hold are defaults, even when the value equals one.
        assert!(!find("harness.attempts").unwrap().is_set(&l));
        set(&mut l, "harness.attempts", json!(3)).unwrap();
        assert!(find("harness.attempts").unwrap().is_set(&l));
        // A kind alone expands to its built-in call, which stays a default.
        set(&mut l, "harness.kind", json!("claude")).unwrap();
        assert!(find("harness.kind").unwrap().is_set(&l));
        assert!(!find("harness.command").unwrap().is_set(&l));
        assert_eq!(
            find("harness.command").unwrap().value(&l),
            Some(json!(profiles::builtin("claude").unwrap()))
        );
        // A command without a kind means plain, a default.
        set(&mut l, "harness.command", json!(["./fix"])).unwrap();
        find("harness.kind").unwrap().unset(&mut l).unwrap();
        assert!(!find("harness.kind").unwrap().is_set(&l));
        assert_eq!(find("harness.kind").unwrap().value(&l), Some(json!("plain")));
        // With the command gone too there is no agent at all.
        find("harness.command").unwrap().unset(&mut l).unwrap();
        assert_eq!(find("harness.kind").unwrap().value(&l), None);
        assert_eq!(find("harness.command").unwrap().value(&l), None);
        assert_eq!(find("harness.timeout").unwrap().value(&l), Some(json!("15m")));
        assert_eq!(find("harness.attempts").unwrap().value(&l), Some(json!(3)));
        assert_eq!(find("publish.remote").unwrap().value(&l), None);
        assert_eq!(find("base_recipe").unwrap().value(&l), None);
    }

    #[test]
    fn a_task_without_an_entry_shows_the_top_level_harness_as_its_value() {
        let mut l = list();
        set(&mut l, "harness.kind", json!("claude")).unwrap();
        // No entry: the value is the inherited top-level one, the source default.
        assert_eq!(
            find("harness.tasks.check.kind").unwrap().value(&l),
            Some(json!("claude"))
        );
        assert!(!find("harness.tasks.check.kind").unwrap().is_set(&l));
        assert_eq!(
            find("harness.tasks.check.command").unwrap().value(&l),
            Some(json!(profiles::builtin("claude").unwrap()))
        );
        // An entry of its own still wins, and its presence is what `is_set` reads.
        set(&mut l, "harness.tasks.check.kind", json!("pi")).unwrap();
        assert_eq!(find("harness.tasks.check.kind").unwrap().value(&l), Some(json!("pi")));
        assert!(find("harness.tasks.check.kind").unwrap().is_set(&l));
        // Clearing the last leaf returns the inherited value, not `(none)`.
        find("harness.tasks.check.kind").unwrap().unset(&mut l).unwrap();
        assert_eq!(
            find("harness.tasks.check.kind").unwrap().value(&l),
            Some(json!("claude"))
        );
        assert_eq!(
            find("harness.tasks.check.command").unwrap().value(&l),
            Some(json!(profiles::builtin("claude").unwrap()))
        );
    }

    #[test]
    fn setting_publish_branch_creates_the_target_and_remote_needs_one() {
        let mut l = list();
        assert!(set(&mut l, "publish.remote", json!("downstream")).is_err());
        set(&mut l, "publish.branch", json!("release")).unwrap();
        assert_eq!(
            find("publish.remote").unwrap().value(&l),
            Some(json!("origin")),
            "a target without a remote uses origin"
        );
        assert!(!find("publish.remote").unwrap().is_set(&l));
        assert_eq!(find("publish.branch").unwrap().value(&l), Some(json!("release")));
    }

    #[test]
    fn every_value_is_validated_and_a_refused_write_changes_nothing() {
        let mut l = list();
        let before = l.clone();
        for (key, value) in [
            ("branch", json!("bad..name")),
            ("base_recipe", json!("nope")),
            ("rebase", json!("sometimes")),
            ("tree", json!("")),
            ("publish.branch", json!("-oops")),
            ("harness.kind", json!("nonsense")),
            ("harness.command", json!([])),
            ("harness.timeout", json!("ten")),
            ("harness.attempts", json!(0)),
            ("harness.tasks.check.kind", json!("nonsense")),
        ] {
            assert!(set(&mut l, key, value).is_err(), "{key}");
            assert_eq!(l, before, "{key} changed the list");
        }
        assert_eq!(
            set(&mut l, "harness.attempts", json!(0)).unwrap_err().to_string(),
            "harness.attempts must be a whole number, at least 1"
        );
        assert_eq!(
            set(&mut l, "harness.attempts", json!(4294967296u64))
                .unwrap_err()
                .to_string(),
            "harness.attempts must be at most 4294967295"
        );
        // A quoted empty argument after the program is kept; an empty program is not.
        set(&mut l, "harness.command", json!(["agent", "--label", ""])).unwrap();
        assert!(set(&mut l, "harness.command", json!(["", "x"])).is_err());
    }

    #[test]
    fn a_write_that_would_not_load_is_refused_and_named() {
        let mut l = list();
        // A kind of plain with no command would not load.
        let err = set(&mut l, "harness.kind", json!("plain")).unwrap_err();
        assert!(
            err.to_string()
                .contains("harness.command is required when kind is plain"),
            "{err}"
        );
        assert!(l.harness.is_none());
        // Clearing the command while the kind is plain leaves no call either.
        set(&mut l, "harness.command", json!(["./fix"])).unwrap();
        set(&mut l, "harness.kind", json!("plain")).unwrap();
        let err = find("harness.command").unwrap().unset(&mut l).unwrap_err();
        assert!(
            err.to_string()
                .contains("harness.command is required when kind is plain"),
            "{err}"
        );
        assert!(find("harness.command").unwrap().is_set(&l));
        // A task entry whose last leaf goes is dropped, not left empty.
        set(&mut l, "harness.tasks.check.kind", json!("pi")).unwrap();
        find("harness.tasks.check.kind").unwrap().unset(&mut l).unwrap();
        assert!(l.harness.as_ref().unwrap().tasks.is_none());
        // A timeout is written under its new key, never the old one.
        set(&mut l, "harness.timeout", json!("10m")).unwrap();
        let text = serde_json::to_string(&l).unwrap();
        assert!(text.contains("\"timeout\":\"10m\""), "{text}");
        assert!(!text.contains("timeout_seconds"), "{text}");
    }

    #[test]
    fn a_command_owned_key_names_its_owner_and_an_unknown_prefix_is_not_a_setting() {
        assert_eq!(owner("upstream.repo"), Some("debaser add"));
        assert_eq!(owner("version"), Some("the patch list's format"));
        assert_eq!(owner("patches"), Some("debaser add, remove or move"));
        assert_eq!(owner("retired"), Some("debaser remove"));
        assert_eq!(owner("branch"), None);
        assert_eq!(owner("harness.timout"), None);
        assert!(prefix_exists("harness"));
        assert!(prefix_exists("harness.tasks"));
        assert!(prefix_exists("publish"));
        assert!(prefix_exists("branch"));
        assert!(!prefix_exists("harness.timout"));
        assert!(matches_prefix("harness.kind", "harness"));
        assert!(!matches_prefix("harness.kind", "harness.tasks"));
        assert_eq!(known_prefixes(), ["harness", "harness.tasks", "publish"]);
        assert_eq!(known_keys().len(), 18);
    }
}
