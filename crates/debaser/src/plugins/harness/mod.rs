//! Harness adapters (port of `src/plugins/harness/`).
//!
//! An adapter knows one agent CLI: the flags that turn on its event stream and
//! how to read that stream into log text, activity, token usage and an
//! in-stream failure (contracts/plugins.md).

pub mod claude;
pub mod codex;
pub mod json;
pub mod opencode;
pub mod pi;
pub mod plain;
pub mod registry;

use serde::{Deserialize, Serialize};

/// Tokens one harness call used. The counts are JavaScript numbers in 0.1.2
/// (summed from whatever the stream reports), so they stay `f64`; print them
/// through `core::json`, which writes `51000`, not `51000.0`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Usage {
    pub input: f64,
    pub output: f64,
}

/// The adapters debaser ships, by the name a patch list's `harness.kind` uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HarnessKind {
    Claude,
    Codex,
    Pi,
    Opencode,
    Plain,
}

impl HarnessKind {
    /// The kind's name: `claude`, `codex`, `pi`, `opencode` or `plain`.
    pub fn as_str(self) -> &'static str {
        match self {
            HarnessKind::Claude => "claude",
            HarnessKind::Codex => "codex",
            HarnessKind::Pi => "pi",
            HarnessKind::Opencode => "opencode",
            HarnessKind::Plain => "plain",
        }
    }

    /// The kind of that name, if debaser has an adapter for it.
    pub fn from_name(name: &str) -> Option<HarnessKind> {
        registry::get(name).map(HarnessAdapter::kind)
    }
}

/// What one `feed` or `flush` read: readable log lines and activity lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Feed {
    pub text: Vec<String>,
    pub activity: Vec<String>,
}

/// Reads an agent's output stream as it arrives (contracts/plugins.md).
///
/// It takes the child's stdout bytes as they come. 0.1.2 decoded them with a
/// streaming `TextDecoder` before feeding strings; the parsers here do that
/// decoding themselves, line by line: a leading UTF-8 byte order mark is
/// dropped and invalid bytes become U+FFFD, exactly as that decoder did.
pub trait StreamParser: Send {
    /// Raw chunks in; complete lines' readable text and activity out (buffered by "\n").
    fn feed(&mut self, chunk: &[u8]) -> Feed;
    /// Whatever is left in the buffer at the end of the stream.
    fn flush(&mut self) -> Feed;
    /// Token usage; `None` when unknown (plain).
    fn usage(&self) -> Option<Usage>;
    /// An in-stream failure reason (pi stopReason, opencode error), or `None`.
    fn failed(&self) -> Option<&str>;
}

/// One agent CLI: its kind, the flags it needs and its stream parser.
#[derive(Debug)]
pub struct HarnessAdapter {
    kind: HarnessKind,
    args: fn(&[String]) -> Vec<String>,
    parser: fn() -> Box<dyn StreamParser>,
}

impl HarnessAdapter {
    const fn new(kind: HarnessKind, args: fn(&[String]) -> Vec<String>, parser: fn() -> Box<dyn StreamParser>) -> Self {
        HarnessAdapter { kind, args, parser }
    }

    /// The adapter's kind.
    pub fn kind(&self) -> HarnessKind {
        self.kind
    }

    /// The user's command plus only the flags that turn on the event stream (FR-017).
    pub fn args(&self, command: &[String]) -> Vec<String> {
        (self.args)(command)
    }

    /// A fresh parser for one call's output.
    pub fn parser(&self) -> Box<dyn StreamParser> {
        (self.parser)()
    }
}

/// `command.includes(flag)`: whether one argument is exactly `flag`.
fn has(command: &[String], flag: &str) -> bool {
    command.iter().any(|a| a == flag)
}

/// `[...command, ...extra]`.
fn with(command: &[String], extra: &[&str]) -> Vec<String> {
    command
        .iter()
        .cloned()
        .chain(extra.iter().map(|s| s.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::claude::CLAUDE;
    use super::codex::CODEX;
    use super::opencode::OPENCODE;
    use super::pi::PI;
    use super::plain::PLAIN;
    use super::registry::{get, names};
    use super::*;
    use crate::core::json::value_to_compact;
    use serde_json::{Value, json};

    fn v(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    /// The test's `lines(...)`: each event as one JSON line (strings as they are), newline-terminated.
    fn lines(events: &[Value]) -> Vec<u8> {
        let mut out: Vec<String> = events
            .iter()
            .map(|e| match e {
                Value::String(s) => s.clone(),
                other => value_to_compact(other),
            })
            .collect();
        out.push(String::new());
        out.join("\n").into_bytes()
    }

    fn feed(text: &[&str], activity: &[&str]) -> Feed {
        Feed {
            text: v(text),
            activity: v(activity),
        }
    }

    #[test]
    fn adapters_add_only_the_flags_that_turn_on_their_event_stream() {
        assert_eq!(
            CLAUDE.args(&v(&["claude-private", "-p"])),
            v(&["claude-private", "-p", "--output-format", "stream-json", "--verbose"])
        );
        assert_eq!(
            CLAUDE.args(&v(&["claude", "-p", "--output-format", "json"])),
            v(&["claude", "-p", "--output-format", "json"])
        );
        assert_eq!(
            CODEX.args(&v(&["codex", "exec", "-"])),
            v(&["codex", "exec", "--json", "-"])
        );
        assert_eq!(CODEX.args(&v(&["codex-wrap", "-"])), v(&["codex-wrap", "-", "--json"]));
        assert_eq!(
            CODEX.args(&v(&["codex", "exec", "--json", "-"])),
            v(&["codex", "exec", "--json", "-"])
        );
        assert_eq!(
            PI.args(&v(&["pi", "-p", "--no-approve", "@x.md"])),
            v(&["pi", "-p", "--no-approve", "@x.md", "--mode", "json"])
        );
        assert_eq!(
            OPENCODE.args(&v(&["opencode", "--standalone", "run", "--auto"])),
            v(&["opencode", "--standalone", "run", "--auto", "--format", "json"])
        );
        assert_eq!(PLAIN.args(&v(&["x", "-p"])), v(&["x", "-p"]));
        assert_eq!(names(), vec!["claude", "codex", "pi", "opencode", "plain"]);
        assert!(std::ptr::eq(get("pi").unwrap(), &PI));
    }

    #[test]
    fn claude_stream_gives_text_tool_activity_and_summed_usage() {
        let mut parser = CLAUDE.parser();
        let assistant = value_to_compact(&json!({
            "type": "assistant",
            "message": {
                "content": [
                    {"type": "text", "text": "Keeping both import blocks."},
                    {"type": "tool_use", "name": "Edit", "input": {"file_path": "src/controller.ts"}},
                ],
            },
        }));
        let result = value_to_compact(&json!({
            "type": "result",
            "subtype": "success",
            "usage": {
                "input_tokens": 1200,
                "cache_creation_input_tokens": 300,
                "cache_read_input_tokens": 49500,
                "output_tokens": 7400,
            },
        }));
        let stream = format!("{assistant}\n{result}\n");
        // ASCII only, so bytes are UTF-16 code units and `/ 2` floors like `slice`.
        let cut = assistant.len() / 2;
        assert_eq!(parser.feed(&stream.as_bytes()[..cut]), Feed::default());
        let second = parser.feed(&stream.as_bytes()[cut..]);
        assert_eq!(
            second.text,
            v(&["Keeping both import blocks.", "→ Edit src/controller.ts"])
        );
        assert_eq!(
            second.activity,
            v(&["Keeping both import blocks.", "Edit src/controller.ts"])
        );
        assert_eq!(
            parser.usage(),
            Some(Usage {
                input: 51000.0,
                output: 7400.0
            })
        );
        assert_eq!(parser.failed(), None);
    }

    #[test]
    fn codex_json_gives_text_commands_and_usage_each_item_once() {
        let mut parser = CODEX.parser();
        let parsed = parser.feed(&lines(&[
            json!({"type": "item.started", "item": {"id": "1", "type": "command_execution", "command": "bun test\nmore"}}),
            json!({"type": "item.completed", "item": {"id": "1", "type": "command_execution", "command": "bun test"}}),
            json!({"type": "item.completed", "item": {"id": "2", "type": "agent_message", "text": "Fixed the import."}}),
            json!({"type": "item.completed", "item": {"id": "3", "type": "file_change", "changes": [{"path": "src/a.ts"}]}}),
            json!({"type": "turn.completed", "usage": {"input_tokens": 800, "cached_input_tokens": 200, "output_tokens": 90}}),
            json!("not json"),
        ]));
        assert_eq!(
            parsed.text,
            v(&["→ bun test", "Fixed the import.", "→ edit src/a.ts", "not json"])
        );
        assert_eq!(
            parsed.activity,
            v(&["bun test", "Fixed the import.", "edit src/a.ts", "not json"])
        );
        assert_eq!(
            parser.usage(),
            Some(Usage {
                input: 800.0,
                output: 90.0
            })
        );
    }

    #[test]
    fn pi_gives_assistant_text_tool_activity_usage_of_assistant_messages_and_a_failed_stop() {
        let mut parser = PI.parser();
        let parsed = parser.feed(&lines(&[
            json!({"type": "message_end", "message": {"role": "user", "content": [{"type": "text", "text": "the prompt"}], "usage": {"input": 999}}}),
            json!({"type": "tool_execution_start", "toolName": "bash", "args": {"command": "bun test"}}),
            json!({"type": "tool_execution_start", "toolName": "edit", "args": {"path": "src/a.ts"}}),
            json!({
                "type": "message_end",
                "message": {
                    "role": "assistant",
                    "content": [{"type": "text", "text": "Done."}],
                    "usage": {"input": 100, "cacheRead": 50, "cacheWrite": 10, "output": 20},
                    "stopReason": "stop",
                },
            }),
            json!({"type": "agent_settled"}),
        ]));
        assert_eq!(parsed.text, v(&["→ bash bun test", "→ edit src/a.ts", "Done."]));
        assert_eq!(parsed.activity, v(&["bash bun test", "edit src/a.ts", "Done."]));
        assert_eq!(
            parser.usage(),
            Some(Usage {
                input: 160.0,
                output: 20.0
            })
        );
        assert_eq!(parser.failed(), None);
        parser.feed(&lines(&[json!({
            "type": "message_end",
            "message": {
                "role": "assistant",
                "content": [],
                "usage": {"input": 1, "output": 1},
                "stopReason": "error",
                "errorMessage": "rate limited",
            },
        })]));
        assert_eq!(parser.failed(), Some("pi stopped: error: rate limited"));
        assert_eq!(
            parser.usage(),
            Some(Usage {
                input: 161.0,
                output: 21.0
            })
        );
        // Input is split on newlines only: a line separator (U+2028) inside text stays in it.
        let crlf = PI.parser().feed(&lines(&[json!({
            "type": "message_end",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "a\u{2028}b"}]},
        })]));
        assert_eq!(crlf.text, v(&["a\u{2028}b"]));
    }

    #[test]
    fn opencode_gives_text_tool_activity_step_tokens_with_cache_and_reasoning_and_an_error_event() {
        let mut parser = OPENCODE.parser();
        let parsed = parser.feed(&lines(&[
            json!({"type": "text", "part": {"text": "Looking at it."}}),
            json!({"type": "tool_use", "part": {"tool": "bash", "state": {"input": {"command": "bun test"}}}}),
            json!({"type": "step_finish", "part": {"tokens": {"input": 100, "output": 30, "reasoning": 5, "cache": {"read": 40, "write": 2}}}}),
            json!({"type": "step_finish", "part": {"tokens": {"input": 10, "output": 3, "reasoning": 0, "cache": {"read": 0, "write": 0}}}}),
        ]));
        assert_eq!(parsed.text, v(&["Looking at it.", "→ bash bun test"]));
        assert_eq!(parsed.activity, v(&["Looking at it.", "bash bun test"]));
        assert_eq!(
            parser.usage(),
            Some(Usage {
                input: 152.0,
                output: 38.0
            })
        );
        assert_eq!(parser.failed(), None);
        parser.feed(&lines(&[
            json!({"type": "error", "error": {"name": "ProviderAuthError", "data": {"message": "not signed in"}}}),
        ]));
        assert_eq!(parser.failed(), Some("opencode error: not signed in"));
    }

    #[test]
    fn plain_output_passes_through_tokens_unknown_and_a_last_line_without_a_newline_is_flushed() {
        let mut parser = PLAIN.parser();
        assert_eq!(parser.feed(b"one\ntw"), feed(&["one"], &[]));
        assert_eq!(parser.feed(b"o\n\nthree"), feed(&["two"], &[]));
        assert_eq!(parser.flush(), feed(&["three"], &[]));
        assert_eq!(parser.usage(), None);
        assert_eq!(parser.failed(), None);
    }
}
