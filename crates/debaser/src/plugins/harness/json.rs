//! JSON-lines stream parsing shared by the streaming adapters (port of
//! `src/plugins/harness/json.ts`), and the line buffer every parser uses.
//!
//! The helpers mirror JavaScript where 0.1.2's output depends on it: property
//! reads that may find nothing (`o?.[k]`), `typeof` checks, truthiness, and
//! `trim`, whose whitespace set differs from Rust's `char::is_whitespace`.

use serde_json::{Map, Value};

use super::{Feed, StreamParser, Usage};

/// A JSON object, as an event or one of its parts.
pub type Json = Map<String, Value>;

/// `obj(v)`: `v` when it is an object (not an array, not null).
pub fn obj(v: Option<&Value>) -> Option<&Json> {
    v.and_then(Value::as_object)
}

/// `o?.[key]`: the property, or nothing when `o` is no object or lacks it.
pub fn field<'a>(o: Option<&'a Json>, key: &str) -> Option<&'a Value> {
    o.and_then(|o| o.get(key))
}

/// `str(v)`: `v` when it is a string, otherwise "".
pub fn string(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}

/// `num(v)`: `v` when it is a finite number, otherwise 0.
pub fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(0.0)
}

/// `v === s` for a string `s`.
pub fn is(v: Option<&Value>, s: &str) -> bool {
    v.and_then(Value::as_str) == Some(s)
}

/// JavaScript truthiness of a JSON value (`undefined` is `None`).
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

pub use crate::core::text::{js_space, js_trim, js_trim_end};

/// `oneLine(s)`: the first line with something on it, trimmed; "" when none.
pub fn one_line(s: &str) -> &str {
    s.split('\n')
        .find(|l| !js_trim(l).is_empty())
        .map(js_trim)
        .unwrap_or("")
}

/// Text lines go to the log; the last one is the agent's latest activity.
pub fn say(out: &mut Feed, text: &str) {
    let mut last = "";
    for l in text.split('\n') {
        let trimmed = js_trim_end(l);
        if js_trim(trimmed).is_empty() {
            continue;
        }
        out.text.push(trimmed.to_string());
        last = js_trim(trimmed);
    }
    if !last.is_empty() {
        out.activity.push(last.to_string());
    }
}

/// A tool or command: logged with an arrow, and reported as activity.
pub fn act(out: &mut Feed, what: &str) {
    if what.is_empty() {
        return;
    }
    out.text.push(format!("→ {what}"));
    out.activity.push(what.to_string());
}

/// The first string among an input's usual target fields, on one line.
pub fn target<'a>(input: Option<&'a Json>, keys: &[&str]) -> &'a str {
    let first = keys
        .iter()
        .map(|k| field(input, k))
        .find(|v| matches!(v, Some(Value::String(_))))
        .flatten();
    one_line(string(first))
}

/// `${a} ${b}`.trim(): a tool name and its target, as one activity.
pub fn joined(a: &str, b: &str) -> String {
    js_trim(&format!("{a} {b}")).to_string()
}

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// The child's stdout split into lines at b'\n', each decoded as 0.1.2's
/// streaming `TextDecoder` decoded the stream: a byte order mark at the very
/// start is dropped, and invalid bytes become U+FFFD (maximal subparts, as
/// `String::from_utf8_lossy`). A newline byte never sits inside a UTF-8
/// sequence, so decoding line by line equals decoding the whole stream, also
/// when a character is split across chunks.
#[derive(Debug, Default)]
pub struct LineBuffer {
    buffer: Vec<u8>,
    started: bool,
}

impl LineBuffer {
    /// Drops a leading byte order mark once enough bytes are in to tell;
    /// false while the buffer could still be the start of one.
    fn start(&mut self, end: bool) -> bool {
        if self.started {
            return true;
        }
        if !end && self.buffer.len() < BOM.len() && BOM.starts_with(&self.buffer) {
            return false;
        }
        if self.buffer.starts_with(BOM) {
            self.buffer.drain(..BOM.len());
        }
        self.started = true;
        true
    }

    /// Adds a chunk and takes out the lines it completed (without their "\n").
    pub fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buffer.extend_from_slice(chunk);
        if !self.start(false) {
            return Vec::new();
        }
        // Only the new bytes can hold a newline; earlier ones were searched already.
        let from = self.buffer.len().saturating_sub(chunk.len());
        let Some(at) = self.buffer[from..].iter().rposition(|&b| b == b'\n') else {
            return Vec::new();
        };
        let last = from + at;
        let rest = self.buffer.split_off(last + 1);
        let done = std::mem::replace(&mut self.buffer, rest);
        done[..last]
            .split(|&b| b == b'\n')
            .map(|l| String::from_utf8_lossy(l).into_owned())
            .collect()
    }

    /// Takes out what is left after the last "\n" (the stream has ended).
    pub fn rest(&mut self) -> String {
        self.start(true);
        let rest = std::mem::take(&mut self.buffer);
        String::from_utf8_lossy(&rest).into_owned()
    }
}

/// The running totals an event handler reports to (the `state` of `jsonLines`).
#[derive(Debug, Default)]
pub struct State {
    total: Option<Usage>,
    failure: Option<String>,
}

impl State {
    /// Adds one message's or step's tokens to the call's total.
    pub fn add(&mut self, u: Usage) {
        let (input, output) = self.total.map_or((0.0, 0.0), |t| (t.input, t.output));
        self.total = Some(Usage {
            input: input + u.input,
            output: output + u.output,
        });
    }

    /// Sets (or, with `None`, clears) the in-stream failure.
    pub fn fail(&mut self, reason: Option<String>) {
        self.failure = reason;
    }
}

/// A JSON-lines stream parser: `event` handles each JSON object; lines that are
/// not JSON objects pass through as text. Input is split on "\n" only.
pub struct JsonLines<E> {
    lines: LineBuffer,
    state: State,
    event: E,
}

/// The parser of `jsonLines(event)`.
pub fn json_lines<E>(event: E) -> JsonLines<E>
where
    E: FnMut(&Json, &mut Feed, &mut State) + Send,
{
    JsonLines {
        lines: LineBuffer::default(),
        state: State::default(),
        event,
    }
}

impl<E> JsonLines<E>
where
    E: FnMut(&Json, &mut Feed, &mut State) + Send,
{
    fn line(&mut self, raw: &str, out: &mut Feed) {
        let text = raw.strip_suffix('\r').unwrap_or(raw);
        if js_trim(text).is_empty() {
            return;
        }
        // JSON.parse differs from serde_json only on numbers beyond f64 (JSON.parse
        // gives Infinity), lone surrogate escapes and nesting deeper than 128;
        // such a line passes through as text here.
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(json)) => (self.event)(&json, out, &mut self.state),
            _ => say(out, text),
        }
    }
}

impl<E> StreamParser for JsonLines<E>
where
    E: FnMut(&Json, &mut Feed, &mut State) + Send,
{
    fn feed(&mut self, chunk: &[u8]) -> Feed {
        let mut out = Feed::default();
        for raw in self.lines.push(chunk) {
            self.line(&raw, &mut out);
        }
        out
    }

    fn flush(&mut self) -> Feed {
        let mut out = Feed::default();
        let rest = self.lines.rest();
        self.line(&rest, &mut out);
        out
    }

    fn usage(&self) -> Option<Usage> {
        self.state.total
    }

    fn failed(&self) -> Option<&str> {
        self.state.failure.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_decode_as_the_streaming_text_decoder_did() {
        let mut lines = LineBuffer::default();
        // A byte order mark split across chunks is dropped, a character split
        // across chunks is joined.
        assert!(lines.push(b"\xEF\xBB").is_empty());
        assert!(lines.push(b"\xBFa\xC3").is_empty());
        assert_eq!(lines.push(b"\xA9\n\nb"), ["aé", ""]);
        // A cut sequence before a newline is one U+FFFD; the newline stays.
        assert_eq!(lines.push(b"\xE2\x82\nc\xF0\x9F\x98"), ["b\u{fffd}"]);
        assert_eq!(lines.rest(), "c\u{fffd}");
        // A byte order mark after the start is text.
        let mut later = LineBuffer::default();
        assert_eq!(later.push(b"x\xEF\xBB\xBFy\n"), ["x\u{feff}y"]);
    }

    #[test]
    fn trim_uses_javascript_whitespace() {
        assert_eq!(js_trim("\u{feff} x\u{3000}"), "x");
        assert_eq!(js_trim("\u{85}x\u{85}"), "\u{85}x\u{85}");
        assert_eq!(js_trim_end(" x \r\n"), " x");
        assert_eq!(one_line("\n  \n  bun test  \nmore"), "bun test");
        let mut out = Feed::default();
        say(&mut out, "  first  \n\u{feff}\n  last  ");
        assert_eq!(out.text, ["  first", "  last"]);
        assert_eq!(out.activity, ["last"]);
    }

    #[test]
    fn usage_counts_that_are_missing_or_not_numbers_count_as_zero() {
        let event: Value = serde_json::json!({"a": 2.5, "b": "7", "c": null, "e": 1e300});
        let o = obj(Some(&event));
        assert_eq!(num(field(o, "a")), 2.5);
        assert_eq!(num(field(o, "b")), 0.0);
        assert_eq!(num(field(o, "c")), 0.0);
        assert_eq!(num(field(o, "d")), 0.0);
        assert_eq!(num(field(o, "e")), 1e300);
        assert!(!truthy(field(o, "c")) && truthy(field(o, "b")) && !truthy(Some(&Value::from(0))));
    }
}
