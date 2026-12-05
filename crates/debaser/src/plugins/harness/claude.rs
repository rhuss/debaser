//! The Claude Code adapter (port of `src/plugins/harness/claude.ts`).

use super::json::{Json, State, act, field, is, joined, json_lines, num, obj, say, string, target};
use super::{Feed, HarnessAdapter, HarnessKind, StreamParser, Usage, has, with};

/// Claude Code: `--output-format stream-json --verbose`. Text from `assistant`
/// events, activity from `tool_use` items, tokens from `result.usage` with the
/// cache tokens counted as input.
pub static CLAUDE: HarnessAdapter = HarnessAdapter::new(HarnessKind::Claude, args, parser);

fn args(command: &[String]) -> Vec<String> {
    if has(command, "--output-format") {
        command.to_vec()
    } else {
        with(command, &["--output-format", "stream-json", "--verbose"])
    }
}

fn parser() -> Box<dyn StreamParser> {
    Box::new(json_lines(event))
}

fn event(event: &Json, out: &mut Feed, s: &mut State) {
    let kind = event.get("type");
    if is(kind, "assistant") {
        let content = field(obj(event.get("message")), "content");
        for item in content.and_then(|c| c.as_array()).into_iter().flatten() {
            let part = obj(Some(item));
            if is(field(part, "type"), "text") {
                say(out, string(field(part, "text")));
            }
            if is(field(part, "type"), "tool_use") {
                let input = obj(field(part, "input"));
                act(
                    out,
                    &joined(
                        string(field(part, "name")),
                        target(input, &["file_path", "command", "pattern"]),
                    ),
                );
            }
        }
    } else if is(kind, "result") {
        let u = obj(event.get("usage"));
        if u.is_some() {
            s.add(Usage {
                input: num(field(u, "input_tokens"))
                    + num(field(u, "cache_creation_input_tokens"))
                    + num(field(u, "cache_read_input_tokens")),
                output: num(field(u, "output_tokens")),
            });
        }
    }
}
