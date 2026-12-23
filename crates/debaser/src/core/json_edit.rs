//! Changing one key in a JSON text and nothing else (issue #25): what the user
//! wrote around it, from unknown fields to spacing and number spellings, stays
//! byte for byte.
//!
//! The text must be valid JSON whose root is an object: callers parse it first.

use serde_json::{Map, Value};

use crate::core::json::{value_to_compact, value_to_pretty};

/// The order new keys are written in, by the path of the object that holds them.
pub type Order = fn(&[&str]) -> &'static [&'static str];

/// One `"key": value` of an object, as byte positions in the text.
struct Member {
    key: String,
    start: usize,
    value: usize,
    end: usize,
}

/// An object in the text: its `{`, its `}` and what is between.
struct Object {
    open: usize,
    close: usize,
    members: Vec<Member>,
}

impl Object {
    /// The last member named `key`: the one a parser takes.
    fn position(&self, key: &str) -> Option<usize> {
        self.members.iter().rposition(|m| m.key == key)
    }

    /// The whitespace before member `i`.
    fn gap<'a>(&self, text: &'a str, i: usize) -> &'a str {
        let before = &text[..self.members[i].start];
        &before[before.trim_end_matches(is_space).len()..]
    }
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// The first position from `at` that holds no whitespace.
fn skip(text: &str, at: usize) -> usize {
    let rest = text.get(at..).unwrap_or("");
    text.len() - rest.trim_start_matches(is_space).len()
}

/// The position after the string that starts at `at`.
fn string_end(text: &str, at: usize) -> Option<usize> {
    let mut escaped = false;
    for (i, b) in text.bytes().enumerate().skip(at + 1) {
        match b {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// The position after the value that starts at `at`.
fn value_end(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    match bytes.get(at)? {
        b'"' => string_end(text, at),
        b'{' | b'[' => {
            let mut depth = 0;
            let mut i = at;
            loop {
                match bytes.get(i)? {
                    b'"' => {
                        i = string_end(text, i)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => depth -= 1,
                    _ => {}
                }
                i += 1;
                if depth == 0 {
                    return Some(i);
                }
            }
        }
        _ => {
            let rest = &text[at..];
            Some(at + rest.find([',', '}', ']', ' ', '\t', '\r', '\n']).unwrap_or(rest.len()))
        }
    }
}

/// The object whose `{` is at `open`.
fn object(text: &str, open: usize) -> Option<Object> {
    let bytes = text.as_bytes();
    if *bytes.get(open)? != b'{' {
        return None;
    }
    let mut members = Vec::new();
    let mut at = skip(text, open + 1);
    while *bytes.get(at)? != b'}' {
        let start = at;
        let key_end = string_end(text, start)?;
        let key = serde_json::from_str(text.get(start..key_end)?).ok()?;
        // Over the colon.
        let value = skip(text, skip(text, key_end) + 1);
        let end = value_end(text, value)?;
        members.push(Member { key, start, value, end });
        at = skip(text, end);
        if *bytes.get(at)? == b',' {
            at = skip(text, at + 1);
        }
    }
    Some(Object {
        open,
        close: at,
        members,
    })
}

/// How the document is laid out.
struct Style {
    newline: &'static str,
    /// One level of indentation; `None` when the document is on one line.
    unit: Option<String>,
    colon: &'static str,
}

impl Style {
    fn of(text: &str, root: &Object) -> Style {
        let first = root.members.first();
        let gap = first.map_or("\n  ", |_| root.gap(text, 0));
        let tight = first.is_some_and(|m| text[m.start..m.value].ends_with(':'));
        Style {
            newline: if gap.contains("\r\n") { "\r\n" } else { "\n" },
            unit: gap.rfind('\n').map(|i| gap[i + 1..].to_string()),
            colon: if tight { ":" } else { ": " },
        }
    }

    /// `value` as it is written in a member whose line is indented by `pad`,
    /// or on one line when the member shares its line with others.
    fn value(&self, value: &Value, pad: Option<&str>) -> String {
        let (Some(unit), Some(pad)) = (&self.unit, pad) else {
            return value_to_compact(value);
        };
        let pretty = value_to_pretty(value);
        let mut out = String::new();
        // A JSON string holds no raw line break, so every line is layout.
        for (i, line) in pretty.trim_end().split('\n').enumerate() {
            let content = line.trim_start_matches(' ');
            if i > 0 {
                out.push_str(self.newline);
                out.push_str(pad);
                out.push_str(&unit.repeat((line.len() - content.len()) / 2));
            }
            out.push_str(content);
        }
        out
    }

    fn member(&self, key: &str, value: &Value, pad: Option<&str>) -> String {
        format!("{}{}{}", Value::from(key), self.colon, self.value(value, pad))
    }
}

/// The indentation in the whitespace before a member that starts a line.
fn pad(gap: &str) -> Option<&str> {
    gap.rfind('\n').map(|i| &gap[i + 1..])
}

fn replaced(text: &str, from: usize, to: usize, with: &str) -> String {
    format!("{}{with}{}", &text[..from], &text[to..])
}

/// `value` below the keys `path`: `{"a": {"b": value}}`.
fn nested(path: &[&str], value: &Value) -> Value {
    path.iter().rev().fold(value.clone(), |inner, key| {
        Value::Object(Map::from_iter([(key.to_string(), inner)]))
    })
}

/// `text` with the key at `path` set to `value`. A key that is there keeps its
/// place; a new one comes where `order` puts it. `None` when the text is not
/// a JSON object.
pub fn set(text: &str, path: &[&str], value: &Value, order: Order) -> Option<String> {
    let mut holder = object(text, skip(text, 0))?;
    let style = Style::of(text, &holder);
    // The indentation of the line `holder` closes on.
    let mut outer = Some(String::new());
    for (depth, key) in path.iter().enumerate() {
        let rest = &path[depth + 1..];
        let Some(i) = holder.position(key) else {
            let member = nested(rest, value);
            return Some(insert(
                text,
                &holder,
                &style,
                outer,
                key,
                &member,
                order(&path[..depth]),
            ));
        };
        let (at, end) = (holder.members[i].value, holder.members[i].end);
        let own = pad(holder.gap(text, i)).map(str::to_string);
        if rest.is_empty() || !text[at..].starts_with('{') {
            return Some(replaced(
                text,
                at,
                end,
                &style.value(&nested(rest, value), own.as_deref()),
            ));
        }
        holder = object(text, at)?;
        outer = own;
    }
    None
}

fn insert(
    text: &str,
    holder: &Object,
    style: &Style,
    outer: Option<String>,
    key: &str,
    value: &Value,
    order: &[&str],
) -> String {
    if holder.members.is_empty() {
        let own = match (&style.unit, &outer) {
            (Some(unit), Some(outer)) => Some(format!("{outer}{unit}")),
            _ => None,
        };
        let member = style.member(key, value, own.as_deref());
        let inside = match (own, outer) {
            (Some(own), Some(outer)) => format!("{nl}{own}{member}{nl}{outer}", nl = style.newline),
            _ => member,
        };
        return replaced(text, holder.open + 1, holder.close, &inside);
    }
    let rank = |k: &str| order.iter().position(|o| *o == k);
    let after = holder
        .members
        .iter()
        .rposition(|m| rank(&m.key).is_some_and(|r| Some(r) < rank(key)));
    let gap = holder.gap(text, after.unwrap_or(0));
    let own = pad(gap);
    let member = style.member(key, value, own);
    let gap = match own {
        Some(own) => format!("{}{own}", style.newline),
        // On one line: as between the members there are.
        None if holder.members.len() > 1 => holder.gap(text, 1).to_string(),
        None => style.colon[1..].to_string(),
    };
    match after {
        Some(i) => {
            let end = holder.members[i].end;
            replaced(text, end, end, &format!(",{gap}{member}"))
        }
        None => {
            let start = holder.members[0].start;
            replaced(text, start, start, &format!("{member},{gap}"))
        }
    }
}

/// `text` without the key at `path`, and without the objects this leaves
/// empty. `None` when the text is not a JSON object.
pub fn remove(text: &str, path: &[&str]) -> Option<String> {
    let mut text = text.to_string();
    let mut path = path;
    // A key can be there more than once. When an object goes, the ones of the
    // same name it hid go too: nothing in them was ever read.
    while let Some((keys, from, to)) = member_span(&text, path)? {
        text.replace_range(from..to, "");
        path = &path[..keys];
    }
    Some(text)
}

/// What to cut to remove the key at `path`, after how many of its keys name
/// what goes; `Some(None)` when it is not there.
fn member_span(text: &str, path: &[&str]) -> Option<Option<(usize, usize, usize)>> {
    let mut holder = object(text, skip(text, 0))?;
    let mut span = None;
    for (depth, key) in path.iter().enumerate() {
        let Some(i) = holder.position(key) else {
            return Some(None);
        };
        let member = &holder.members[i];
        // An object with this member alone goes with it, unless it is the root.
        if holder.members.len() > 1 || depth == 0 {
            // What is around the next member stays with it.
            span = Some(match (i.checked_sub(1), holder.members.get(i + 1)) {
                (Some(before), _) => (depth + 1, holder.members[before].end, member.end),
                (None, Some(next)) => (depth + 1, member.start, next.start),
                (None, None) => (depth + 1, holder.open + 1, holder.close),
            });
        }
        if depth + 1 < path.len() {
            if !text[member.value..].starts_with('{') {
                return Some(None);
            }
            holder = object(text, member.value)?;
        }
    }
    Some(span)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn order(path: &[&str]) -> &'static [&'static str] {
        match path {
            [] => &["a", "b", "c"],
            _ => &["x", "y"],
        }
    }

    fn put(text: &str, path: &[&str], value: Value) -> String {
        set(text, path, &value, order).unwrap()
    }

    #[test]
    fn a_new_key_follows_the_order_and_the_layout_around_it() {
        for (text, path, want) in [
            (r#"{"a":1,"c":3}"#, &["b"][..], r#"{"a":1,"b":[2],"c":3}"#),
            (r#"{"b": 1}"#, &["a"], r#"{"a": [2], "b": 1}"#),
            (
                "{\n\t\"a\": 1\n}\n",
                &["b"],
                "{\n\t\"a\": 1,\n\t\"b\": [\n\t\t2\n\t]\n}\n",
            ),
            (
                "{\r\n \"b\": 1\r\n}",
                &["a"],
                "{\r\n \"a\": [\r\n  2\r\n ],\r\n \"b\": 1\r\n}",
            ),
            (
                "{\n  \"a\": {}\n}",
                &["a", "x"],
                "{\n  \"a\": {\n    \"x\": [\n      2\n    ]\n  }\n}",
            ),
            (
                "{\n  \"a\": {\"x\": 1}\n}",
                &["a", "y"],
                "{\n  \"a\": {\"x\": 1, \"y\": [2]}\n}",
            ),
            (r#"{"a":null}"#, &["a", "x", "z"], r#"{"a":{"x":{"z":[2]}}}"#),
            (r#"{}"#, &["a"], "{\n  \"a\": [\n    2\n  ]\n}"),
        ] {
            assert_eq!(put(text, path, json!([2])), want, "{text}");
        }
    }

    #[test]
    fn a_key_that_is_there_changes_in_place_the_last_one_when_repeated() {
        assert_eq!(
            put(
                r#"{"a" : "}\",{" , "\u0062":{"x":1.0},"b":{"x":2.0 }}"#,
                &["b", "x"],
                json!(3)
            ),
            r#"{"a" : "}\",{" , "\u0062":{"x":1.0},"b":{"x":3 }}"#
        );
    }

    #[test]
    fn a_removed_key_takes_its_comma_and_the_objects_it_leaves_empty() {
        for (text, path, want) in [
            (r#"{"a": 1, "b": 2, "c": 3}"#, &["b"][..], r#"{"a": 1, "c": 3}"#),
            (r#"{"a": 1, "c": 3 }"#, &["c"], r#"{"a": 1 }"#),
            (r#"{"a": 1, "b": 2, "a": 3}"#, &["a"], r#"{"b": 2}"#),
            (
                "{\n  \"a\": {\"x\": {\"y\": 1}},\n  \"b\": 2\n}",
                &["a", "x", "y"],
                "{\n  \"b\": 2\n}",
            ),
            (
                r#"{"a": {"x": {"y": 1}, "z": 1}}"#,
                &["a", "x", "y"],
                r#"{"a": {"z": 1}}"#,
            ),
            // The first `a` was never read: it goes with the one that hid it.
            (
                r#"{"a": {"x": 1, "y": 2}, "b": 1, "a": {"x": 3}}"#,
                &["a", "x"],
                r#"{"b": 1}"#,
            ),
            (r#"{"a": 1}"#, &["b", "x"], r#"{"a": 1}"#),
            (r#"{"a": 1}"#, &["a", "x"], r#"{"a": 1}"#),
        ] {
            assert_eq!(remove(text, path).unwrap(), want, "{text}");
        }
    }

    #[test]
    fn a_text_that_is_no_object_is_not_edited() {
        for text in ["", "[1]", "{", r#"{"a"#, r#"{"a":"#, "7"] {
            assert_eq!(set(text, &["b"], &json!(1), order), None, "{text}");
            assert_eq!(remove(text, &["a"]), None, "{text}");
        }
    }
}
