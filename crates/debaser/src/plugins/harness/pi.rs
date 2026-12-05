//! The pi adapter (port of `src/plugins/harness/pi.ts`).

use super::json::{Json, State, act, field, is, joined, json_lines, num, obj, say, string, target, truthy};
use super::{Feed, HarnessAdapter, HarnessKind, StreamParser, Usage, has, with};

/// pi: `--mode json`. Text from assistant `message_end` events, activity from
/// `tool_execution_start`, tokens summed over assistant messages only; a last
/// assistant `stopReason` of error, aborted or length is an in-stream failure.
pub static PI: HarnessAdapter = HarnessAdapter::new(HarnessKind::Pi, args, parser);

/// The stop reasons that mean the agent did not finish.
fn failing(stop: &str) -> bool {
    matches!(stop, "error" | "aborted" | "length")
}

fn args(command: &[String]) -> Vec<String> {
    if has(command, "--mode") {
        command.to_vec()
    } else {
        with(command, &["--mode", "json"])
    }
}

fn parser() -> Box<dyn StreamParser> {
    Box::new(json_lines(event))
}

fn event(event: &Json, out: &mut Feed, s: &mut State) {
    let kind = event.get("type");
    if is(kind, "message_end") {
        let message = obj(event.get("message"));
        if !is(field(message, "role"), "assistant") {
            return;
        }
        let content = field(message, "content");
        for item in content.and_then(|c| c.as_array()).into_iter().flatten() {
            let part = obj(Some(item));
            if is(field(part, "type"), "text") {
                say(out, string(field(part, "text")));
            }
        }
        let u = obj(field(message, "usage"));
        if u.is_some() {
            s.add(Usage {
                input: num(field(u, "input")) + num(field(u, "cacheRead")) + num(field(u, "cacheWrite")),
                output: num(field(u, "output")),
            });
        }
        let stop = string(field(message, "stopReason"));
        s.fail(failing(stop).then(|| {
            let error = field(message, "errorMessage");
            let detail = if truthy(error) {
                format!(": {}", string(error))
            } else {
                String::new()
            };
            format!("pi stopped: {stop}{detail}")
        }));
    } else if is(kind, "tool_execution_start") {
        act(
            out,
            &joined(
                string(event.get("toolName")),
                target(obj(event.get("args")), &["command", "path", "pattern"]),
            ),
        );
    }
}
