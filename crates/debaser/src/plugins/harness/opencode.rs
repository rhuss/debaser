//! The opencode adapter (port of `src/plugins/harness/opencode.ts`).

use super::json::{Json, State, act, field, is, joined, json_lines, num, obj, say, string, target};
use super::{Feed, HarnessAdapter, HarnessKind, StreamParser, Usage, has, with};

/// opencode: `--format json`. Text from `text` events, activity from
/// `tool_use`, tokens summed over `step_finish` (cache in input, reasoning in
/// output); an `error` event is an in-stream failure.
pub static OPENCODE: HarnessAdapter = HarnessAdapter::new(HarnessKind::Opencode, args, parser);

fn args(command: &[String]) -> Vec<String> {
    if has(command, "--format") {
        command.to_vec()
    } else {
        with(command, &["--format", "json"])
    }
}

fn parser() -> Box<dyn StreamParser> {
    Box::new(json_lines(event))
}

fn event(event: &Json, out: &mut Feed, s: &mut State) {
    let kind = event.get("type");
    let part = obj(event.get("part"));
    if is(kind, "text") {
        say(out, string(field(part, "text")));
    } else if is(kind, "tool_use") {
        let input = obj(field(obj(field(part, "state")), "input"));
        act(
            out,
            &joined(
                string(field(part, "tool")),
                target(input, &["command", "path", "filePath", "pattern"]),
            ),
        );
    } else if is(kind, "step_finish") {
        let t = obj(field(part, "tokens"));
        let cache = obj(field(t, "cache"));
        if t.is_some() {
            s.add(Usage {
                input: num(field(t, "input")) + num(field(cache, "read")) + num(field(cache, "write")),
                output: num(field(t, "output")) + num(field(t, "reasoning")),
            });
        }
    } else if is(kind, "error") {
        let e = obj(event.get("error"));
        // `a || b || c`: the first that is not "".
        let message = [
            string(field(obj(field(e, "data")), "message")),
            string(field(e, "message")),
            string(field(e, "name")),
        ]
        .into_iter()
        .find(|m| !m.is_empty())
        .unwrap_or("error event");
        say(out, &format!("error: {message}"));
        s.fail(Some(format!("opencode error: {message}")));
    }
}
