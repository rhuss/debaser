//! The `debaser config` display (spec 015, contracts/cli.md "Display"): a key
//! column, the effective value, and a `default` (dimmed) or `set` (plain)
//! marker, in sections. Off a terminal the words stay and the styling goes.
//!
//! The view renders a [`PatchList`] alone; it starts no git process and reads
//! no file (plan.md "Performance Goals").

use std::path::Path;

use serde_json::Value;

use crate::core::duration;
use crate::core::patchlist::PatchList;
use crate::core::settings::{self, find, matches_prefix};
use crate::harness::profiles;
use crate::live::term::{self, Tone};
use crate::live::width::width;

/// The column the values start in, after the key.
const KEY_COL: usize = 14;
/// The narrowest a value line may be before it wraps.
const MIN_ROOM: usize = 24;

/// What the display shows.
pub struct SettingsView<'a> {
    pub list: &'a PatchList,
    pub patch_list: &'a Path,
    /// The build directory's effective value, as written or as the default.
    pub tree: &'a str,
    /// Only the settings whose key path starts with this prefix.
    pub prefix: Option<&'a str>,
    pub color: bool,
    pub columns: Option<u16>,
}

/// The display's lines, ready to print.
pub fn lines(v: &SettingsView) -> Vec<String> {
    let wide = v.columns.map_or(80, usize::from).max(MIN_ROOM + KEY_COL);
    let show = |key: &str| v.prefix.is_none() || matches_prefix(key, v.prefix.unwrap_or_default());
    let mut out = Vec::new();

    // The settings at the patch list's top level, as one block.
    if show("upstream") {
        let up = &v.list.upstream;
        out.extend(row(
            "upstream",
            &format!("{} · remote {} · branch {}", up.repo, up.remote, up.branch),
            Some(Marker::Set),
            v.color,
            wide,
        ));
    }
    if show("branch") {
        out.extend(setting_row(v, "branch", "branch", wide));
    }
    if show("base_recipe") {
        let value = find("base_recipe")
            .and_then(|s| s.value(v.list))
            .unwrap_or_else(|| serde_json::json!("auto"));
        out.extend(row(
            "base_recipe",
            &plain(&value),
            Some(marker(v.list, "base_recipe")),
            v.color,
            wide,
        ));
    }
    if show("rebase") {
        out.extend(setting_row(v, "rebase", "rebase", wide));
    }
    if show("tree") {
        let value = match find("tree").and_then(|s| s.value(v.list)) {
            Some(value) => plain(&value),
            None => v.tree.to_string(),
        };
        out.extend(row("tree", &value, Some(marker(v.list, "tree")), v.color, wide));
    }
    if show("publish") || show("publish.remote") || show("publish.branch") {
        // A key-path prefix for one leaf shows that leaf and its own source.
        match v.prefix {
            Some("publish.remote") => {
                let value = match &v.list.publish {
                    None => "none".to_string(),
                    Some(p) => p.remote.clone().unwrap_or_else(|| "origin".into()),
                };
                out.extend(row(
                    "publish.remote",
                    &value,
                    Some(marker(v.list, "publish.remote")),
                    v.color,
                    wide,
                ));
            }
            Some("publish.branch") => {
                let value = v
                    .list
                    .publish
                    .as_ref()
                    .map(|p| p.branch.clone())
                    .unwrap_or_else(|| "none".into());
                out.extend(row(
                    "publish.branch",
                    &value,
                    Some(marker(v.list, "publish.branch")),
                    v.color,
                    wide,
                ));
            }
            _ => {
                let (value, source) = match &v.list.publish {
                    None => ("none".to_string(), Marker::Default),
                    Some(p) => (
                        format!("{}/{}", p.remote.as_deref().unwrap_or("origin"), p.branch),
                        Marker::Set,
                    ),
                };
                out.extend(row("publish", &value, Some(source), v.color, wide));
            }
        }
    }

    // The harness section, one block of its own.
    let harness_keys: Vec<String> = settings::known_keys()
        .into_iter()
        .filter(|k| k.starts_with("harness."))
        .map(String::from)
        .collect();
    let any_harness = harness_keys.iter().any(|k| show(k)) || show("harness");
    if any_harness {
        if !out.is_empty() {
            out.push(String::new());
        }
        // The header names the section; a leaf prefix shows only its row.
        let header = v.prefix.is_none() || v.prefix == Some("harness") || v.prefix == Some("harness.kind");
        let kind = find("harness.kind").and_then(|s| s.value(v.list));
        match kind {
            None => {
                if header {
                    out.push("harness  no agent".to_string());
                } else if show("harness.command") {
                    // The command leaf alone still answers: there is none.
                    out.extend(row(
                        "  command",
                        "none",
                        Some(marker(v.list, "harness.command")),
                        v.color,
                        wide,
                    ));
                }
            }
            Some(_) => {
                if header {
                    out.push("harness".to_string());
                }
                if show("harness.kind") {
                    out.extend(setting_row(v, "harness.kind", "  kind", wide));
                }
                if show("harness.command") {
                    let value = find("harness.command")
                        .and_then(|s| s.value(v.list))
                        .and_then(|v| v.as_array().map(|a| profiles::join(&argv(a))));
                    if let Some(value) = value {
                        out.extend(row(
                            "  command",
                            &value,
                            Some(marker(v.list, "harness.command")),
                            v.color,
                            wide,
                        ));
                    }
                }
            }
        }
        if show("harness.timeout") {
            out.extend(setting_row(v, "harness.timeout", "  timeout", wide));
        }
        if show("harness.attempts") {
            out.extend(setting_row(v, "harness.attempts", "  attempts", wide));
        }
        let tasks = settings::tasks_with_entries(v.list);
        let task_shown = |task: &str| {
            show("harness.tasks")
                || show(&format!("harness.tasks.{task}.kind"))
                || show(&format!("harness.tasks.{task}.command"))
        };
        // A single task leaf answers with that leaf's own value and source.
        let leaf = v
            .prefix
            .filter(|p| p.starts_with("harness.tasks.") && find(p).is_some());
        if let Some(key) = leaf {
            let value = find(key)
                .and_then(|s| s.value(v.list))
                .map(|value| plain(&value))
                .unwrap_or_else(|| "none".into());
            let label = format!("  {}", key.trim_start_matches("harness.tasks."));
            out.extend(row(&label, &value, Some(marker(v.list, key)), v.color, wide));
        } else if show("harness.tasks") || v.prefix.is_some_and(|p| p.starts_with("harness.tasks.")) {
            let listed: Vec<&&str> = tasks.iter().filter(|t| task_shown(t)).collect();
            if listed.is_empty() {
                out.extend(row("  tasks", "(none)", Some(Marker::Default), v.color, wide));
            } else {
                for task in listed {
                    let call = find(&format!("harness.tasks.{task}.command"))
                        .and_then(|s| s.value(v.list))
                        .and_then(|v| v.as_array().map(|a| profiles::join(&argv(a))))
                        .unwrap_or_else(|| "(none)".into());
                    out.extend(row(
                        "  tasks",
                        &format!("{task}  {call}"),
                        Some(Marker::Set),
                        v.color,
                        wide,
                    ));
                }
            }
        }
    }

    if v.prefix.is_none() {
        if !out.is_empty() {
            out.push(String::new());
        }
        // The path reaches the terminal as text, never as escape codes
        // (spec 013); the path itself stays what it is for file access.
        out.push(format!(
            "{:<KEY_COL$}{}",
            "patch list",
            term::printable(&v.patch_list.display().to_string())
        ));
    }
    out
}

fn argv(value: &[Value]) -> Vec<String> {
    value.iter().filter_map(|v| v.as_str().map(String::from)).collect()
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Array(_) => profiles::join(&argv(value.as_array().map(Vec::as_slice).unwrap_or_default())),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marker {
    Default,
    Set,
}

fn marker(list: &PatchList, key: &str) -> Marker {
    match find(key) {
        Some(setting) if setting.is_set(list) => Marker::Set,
        _ => Marker::Default,
    }
}

/// A setting row, with its effective value and marker. `label` is the key as
/// the display shows it (the harness leaves are indented under `harness`).
fn setting_row(v: &SettingsView, key: &str, label: &str, wide: usize) -> Vec<String> {
    let Some(setting) = find(key) else {
        return Vec::new();
    };
    let value = match setting.value(v.list) {
        None => "none".to_string(),
        Some(value) => match key {
            "harness.timeout" => duration::render(
                v.list
                    .harness
                    .as_ref()
                    .and_then(|h| h.timeout.as_ref())
                    .map_or(duration::DEFAULT_SECONDS, duration::seconds),
            ),
            _ => plain(&value),
        },
    };
    row(label, &value, Some(marker(v.list, key)), v.color, wide)
}

/// One key/value row, wrapped to `wide`, with the marker right-aligned. A
/// value line that leaves no room puts the marker on its own line.
fn row(key: &str, value: &str, marker: Option<Marker>, color: bool, wide: usize) -> Vec<String> {
    // Values come from the patch list: they reach the terminal as text, never
    // as escape codes (spec 013).
    let value = &term::printable(value);
    let marker_text = marker.map(|m| match m {
        Marker::Default => "default",
        Marker::Set => "set",
    });
    let marker_shown = marker.map(|m| match m {
        Marker::Default => term::paint("default", Some(Tone::Dim), color),
        Marker::Set => "set".to_string(),
    });
    let room = wide
        .saturating_sub(KEY_COL)
        .saturating_sub(marker_text.map_or(0, str::len) + 1);
    let room = room.max(MIN_ROOM);
    let mut lines = wrap(value, room);
    let first = lines.remove(0);
    let mut out = vec![format!("{}{}", pad(key), first)];
    for part in lines {
        out.push(format!("{}{}", " ".repeat(KEY_COL), part));
    }
    if let (Some(text), Some(text_shown)) = (marker_text, marker_shown) {
        let last = out.last_mut().expect("a row has a line");
        let need = width(last) + 1 + text.len();
        if need <= wide {
            last.push_str(&" ".repeat(wide - width(last) - text.len()));
            last.push_str(&text_shown);
        } else {
            out.push(format!("{}{}", " ".repeat(KEY_COL), text_shown));
        }
    }
    out
}

fn pad(key: &str) -> String {
    if key.chars().count() >= KEY_COL {
        format!("{key} ")
    } else {
        format!("{key:<KEY_COL$}")
    }
}

/// Breaks `text` at spaces into lines of at most `room` cells. A single word
/// longer than `room` stays whole: a command is never cut.
fn wrap(text: &str, room: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split(' ') {
        if current.is_empty() {
            current = word.to_string();
        } else if width(&current) + 1 + width(word) <= room {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(std::mem::take(&mut current));
            current = word.to_string();
        }
    }
    lines.push(current);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::Upstream;

    fn list() -> PatchList {
        crate::core::patchlist::create(Upstream {
            repo: "tals/corgi".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        })
    }

    fn view<'a>(list: &'a PatchList, tree: &'a str) -> SettingsView<'a> {
        SettingsView {
            list,
            patch_list: Path::new("/r/.git/debaser/patches.json"),
            tree,
            prefix: None,
            color: false,
            columns: Some(80),
        }
    }

    #[test]
    fn a_list_without_a_harness_shows_the_defaults_marked_as_such() {
        let l = list();
        let out = lines(&view(&l, "../corgi-debaser")).join("\n");
        for expected in [
            "upstream      tals/corgi · remote upstream · branch main",
            "branch        debaser",
            "base_recipe   auto",
            "rebase        all",
            "tree          ../corgi-debaser",
            "publish       none",
            "harness  no agent",
            "  timeout     15m",
            "  attempts    3",
            "patch list    /r/.git/debaser/patches.json",
        ] {
            assert!(out.contains(expected), "missing {expected:?} in\n{out}");
        }
        // Branch at its default reads as a default, though the file holds it.
        assert!(
            out.lines()
                .any(|l| l.starts_with("branch        debaser") && l.ends_with("default"))
        );
        // The timeout and attempts defaults are marked default.
        assert!(
            out.lines()
                .any(|l| l.contains("  timeout     15m") && l.ends_with("default"))
        );
        assert!(
            out.lines()
                .any(|l| l.contains("  attempts    3") && l.ends_with("default"))
        );
        assert!(
            out.lines()
                .any(|l| l.contains("  tasks       (none)") && l.ends_with("default"))
        );
    }

    #[test]
    fn a_harness_set_with_a_custom_command_is_marked_set_and_its_call_is_shown() {
        let mut l = list();
        l.harness = Some(crate::core::patchlist::HarnessConfig {
            command: crate::core::patchlist::HarnessCommand {
                command: None,
                kind: Some("claude".into()),
            },
            timeout: Some(crate::core::duration::Timeout::Text("1h30m".into())),
            attempts: Some(2),
            tasks: None,
        });
        let out = lines(&view(&l, "../build")).join("\n");
        assert!(out.contains("  kind        claude"), "{out}");
        assert!(
            out.contains("claude -p \"Follow the instructions in {prompt_file}\""),
            "{out}"
        );
        assert!(out.contains("--allowedTools Read,Edit,Write,Grep,Glob"), "{out}");
        assert!(
            out.lines()
                .any(|l| l.starts_with("  kind        claude") && l.ends_with("set"))
        );
        assert!(
            out.lines()
                .any(|l| l.contains("  timeout     1h30m") && l.ends_with("set"))
        );
        // The built-in call is a default, not a written command: the command
        // row, wrapped over several lines, ends with the marker.
        let command_row: Vec<&str> = out
            .lines()
            .skip_while(|l| !l.starts_with("  command"))
            .take_while(|l| l.starts_with("  command") || l.starts_with("              "))
            .collect();
        assert!(
            command_row.last().is_some_and(|l| l.trim_end().ends_with("default")),
            "{out}"
        );
        assert!(command_row.iter().any(|l| l.contains("--setting-sources")), "{out}");
        assert!(command_row.iter().any(|l| l.contains("--strict-mcp-config")), "{out}");
        // A written command reads as set.
        let mut custom = l.clone();
        custom.harness.as_mut().unwrap().command.command = Some(vec!["my-agent".into(), "-p".into()]);
        let shown = lines(&view(&custom, "../build")).join("\n");
        assert!(
            shown
                .lines()
                .any(|l| l.starts_with("  command     my-agent -p") && l.trim_end().ends_with("set")),
            "{shown}"
        );
        // A task that names its own agent is listed with its call, wrapped
        // over as many lines as the call needs.
        l.harness.as_mut().unwrap().tasks = Some(crate::core::patchlist::HarnessTasks {
            check: Some(crate::core::patchlist::HarnessCommand {
                command: None,
                kind: Some("pi".into()),
            }),
            ..Default::default()
        });
        let out = lines(&view(&l, "../build")).join("\n");
        assert!(out.contains("  tasks       check"), "{out}");
        let task_row: Vec<&str> = out
            .lines()
            .skip_while(|l| !l.starts_with("  tasks"))
            .take_while(|l| l.starts_with("  tasks") || l.starts_with("              "))
            .collect();
        assert!(
            task_row
                .iter()
                .any(|l| l.contains("check  pi -p --no-approve --tools read,edit,bash")),
            "{out}"
        );
        assert!(task_row.iter().any(|l| l.contains("@{prompt_file}")), "{out}");
        assert!(task_row.last().is_some_and(|l| l.trim_end().ends_with("set")), "{out}");
    }

    #[test]
    fn the_patch_list_footer_prints_its_path_as_text() {
        let l = list();
        let mut v = view(&l, "../build");
        v.patch_list = Path::new("/r/a\u{1b}[31mb/patches.json");
        let out = lines(&v).join("\n");
        assert!(!out.contains('\u{1b}'), "{out:?}");
        assert!(out.contains("/r/a[31mb/patches.json"), "{out:?}");
    }

    #[test]
    fn a_prefix_shows_only_that_subtree() {
        let l = list();
        let mut v = view(&l, "../build");
        v.prefix = Some("harness");
        let out = lines(&v).join("\n");
        assert!(out.starts_with("harness  no agent"), "{out}");
        assert!(!out.contains("branch"), "{out}");
        assert!(!out.contains("patch list"), "{out}");
        v.prefix = Some("branch");
        assert_eq!(lines(&v).len(), 1);
        assert!(lines(&v)[0].starts_with("branch        debaser"));
    }

    #[test]
    fn off_a_terminal_the_markers_stay_and_on_one_defaults_are_dimmed() {
        let l = list();
        let plain = lines(&view(&l, "../build")).join("\n");
        assert!(!plain.contains('\u{1b}'), "{plain}");
        let mut v = view(&l, "../build");
        v.color = true;
        let colored = lines(&v).join("\n");
        assert!(colored.contains("\u{1b}[2mdefault\u{1b}[0m"), "{colored}");
        assert!(!colored.contains("\u{1b}[2mset\u{1b}[0m"), "set stays plain");
    }
}
