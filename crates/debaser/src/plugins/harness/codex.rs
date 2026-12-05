//! The Codex adapter (port of `src/plugins/harness/codex.ts`).

use std::collections::HashSet;

use serde_json::Value;

use super::json::{Json, State, act, field, is, js_trim, json_lines, num, obj, one_line, say, string};
use super::{Feed, HarnessAdapter, HarnessKind, StreamParser, Usage, has, with};

/// Codex: `--json` (after `exec` when present). Text from `agent_message`
/// items, activity from commands and file changes (each item once), tokens from
/// `turn.completed.usage` (input already includes the cached input).
pub static CODEX: HarnessAdapter = HarnessAdapter::new(HarnessKind::Codex, args, parser);

fn args(command: &[String]) -> Vec<String> {
    if has(command, "--json") {
        return command.to_vec();
    }
    let Some(exec) = command.iter().position(|a| a == "exec") else {
        return with(command, &["--json"]);
    };
    let mut out = command[..=exec].to_vec();
    out.push("--json".into());
    out.extend_from_slice(&command[exec + 1..]);
    out
}

fn parser() -> Box<dyn StreamParser> {
    let mut seen: HashSet<String> = HashSet::new();
    Box::new(json_lines(move |event: &Json, out: &mut Feed, s: &mut State| {
        let kind = string(event.get("type"));
        if kind.starts_with("item.") {
            let Some(item) = obj(event.get("item")) else {
                return;
            };
            // Codex reports an item when it starts and again when it completes; show it once.
            let id = item.get("id").and_then(Value::as_str);
            if id.is_some_and(|id| seen.contains(id)) {
                return;
            }
            let before = out.text.len();
            let item_type = item.get("type");
            if is(item_type, "agent_message") {
                say(out, string(item.get("text")));
            } else if is(item_type, "command_execution") {
                act(out, one_line(string(item.get("command"))));
            } else if is(item_type, "file_change") {
                let first = obj(item.get("changes").and_then(Value::as_array).and_then(|c| c.first()));
                act(out, js_trim(&format!("edit {}", string(field(first, "path")))));
            }
            if let Some(id) = id
                && out.text.len() > before
            {
                seen.insert(id.to_string());
            }
        } else if kind == "turn.completed" {
            let u = obj(event.get("usage"));
            if u.is_some() {
                s.add(Usage {
                    input: num(field(u, "input_tokens")),
                    output: num(field(u, "output_tokens")),
                });
            }
        }
    }))
}
