//! Changing one key, or the items of one array, in a JSON text and nothing else
//! (issues #25 and #28): what the user wrote around it, from unknown fields to
//! spacing and number spellings, stays byte for byte.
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
        gap_before(text, self.members[i].start)
    }
}

/// The whitespace before `at`.
fn gap_before(text: &str, at: usize) -> &str {
    let before = &text[..at];
    &before[before.trim_end_matches(is_space).len()..]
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

/// An array in the text: its `[`, its `]` and where each item starts and ends.
struct Array {
    open: usize,
    close: usize,
    items: Vec<(usize, usize)>,
    /// The indentation of the line the array's key starts, if it starts one.
    outer: Option<String>,
}

/// The array `key` of the root object; `None` when it holds no array.
fn array(text: &str, key: &str) -> Option<Array> {
    let root = object(text, skip(text, 0))?;
    let i = root.position(key)?;
    let open = root.members[i].value;
    let bytes = text.as_bytes();
    if *bytes.get(open)? != b'[' {
        return None;
    }
    let mut items = Vec::new();
    let mut at = skip(text, open + 1);
    while *bytes.get(at)? != b']' {
        let end = value_end(text, at)?;
        items.push((at, end));
        at = skip(text, end);
        if *bytes.get(at)? == b',' {
            at = skip(text, at + 1);
        }
    }
    Some(Array {
        open,
        close: at,
        items,
        outer: pad(root.gap(text, i)).map(str::to_string),
    })
}

/// The items of the array `key` as they are written; none when it holds no array.
pub fn items<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    let items = array(text, key).map(|a| a.items).unwrap_or_default();
    items.into_iter().map(|(start, end)| &text[start..end]).collect()
}

/// An item to insert: a value, laid out as its place asks for, or a text that
/// stays as it is.
pub enum Item<'a> {
    Value(&'a Value),
    Text(&'a str),
}

/// `text` with `item` as item `at` of the array `key`, which is created where
/// `order` puts it when the key holds none. `None` when the text is not a JSON
/// object or the array has fewer items than `at`.
pub fn insert_item(text: &str, key: &str, at: usize, item: &Item, order: Order) -> Option<String> {
    let Some(array) = array(text, key) else {
        let empty = set(text, &[key], &Value::Array(Vec::new()), order)?;
        array(&empty, key)?;
        return insert_item(&empty, key, at, item, order);
    };
    let style = Style::of(text, &object(text, skip(text, 0))?);
    let written = |pad: Option<&str>| match item {
        Item::Value(value) => style.value(value, pad),
        Item::Text(text) => text.to_string(),
    };
    if array.items.is_empty() {
        let inside = match (&style.unit, &array.outer) {
            (Some(unit), Some(outer)) => {
                let own = format!("{outer}{unit}");
                format!("{nl}{own}{}{nl}{outer}", written(Some(&own)), nl = style.newline)
            }
            _ => written(None),
        };
        return (at == 0).then(|| replaced(text, array.open + 1, array.close, &inside));
    }
    // Laid out as the item before it, or as the one whose place it takes.
    let beside = at.saturating_sub(1);
    let &(start, end) = array.items.get(beside)?;
    let own = pad(gap_before(text, start));
    let gap = match own {
        Some(own) => format!("{}{own}", style.newline),
        // On one line: as between the items there are.
        None => match array.items.get(1) {
            Some(second) => gap_before(text, second.0).to_string(),
            None => style.colon[1..].to_string(),
        },
    };
    let written = written(own);
    Some(if at == 0 {
        replaced(text, start, start, &format!("{written},{gap}"))
    } else {
        replaced(text, end, end, &format!(",{gap}{written}"))
    })
}

/// `text` with item `at` of the array `key` written as `item`; `None` when it
/// is not there.
pub fn replace_item(text: &str, key: &str, at: usize, item: &str) -> Option<String> {
    let &(start, end) = array(text, key)?.items.get(at)?;
    Some(replaced(text, start, end, item))
}

/// `text` without item `at` of the array `key`; `None` when it is not there.
pub fn remove_item(text: &str, key: &str, at: usize) -> Option<String> {
    let array = array(text, key)?;
    let &(start, end) = array.items.get(at)?;
    // What is around the next item stays with it.
    let (from, to) = match (at.checked_sub(1), array.items.get(at + 1)) {
        (Some(before), _) => (array.items[before].1, end),
        (None, Some(next)) => (start, next.0),
        (None, None) => (array.open + 1, array.close),
    };
    Some(replaced(text, from, to, ""))
}

/// `text` with the items of the array `key` in the given `order`, each as it is
/// written; what is between them stays in place. `None` unless `order` names
/// every item once.
pub fn reorder_items(text: &str, key: &str, order: &[usize]) -> Option<String> {
    let array = array(text, key)?;
    let mut named = order.to_vec();
    named.sort_unstable();
    if !named.into_iter().eq(0..array.items.len()) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (&(start, end), from) in array.items.iter().zip(order) {
        let (item_start, item_end) = array.items[*from];
        out.push_str(&text[done..start]);
        out.push_str(&text[item_start..item_end]);
        done = end;
    }
    out.push_str(&text[done..]);
    Some(out)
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
            assert_eq!(insert_item(text, "b", 0, &Item::Text("1"), order), None, "{text}");
        }
    }

    fn put_item(text: &str, at: usize, item: Item) -> String {
        insert_item(text, "b", at, &item, order).unwrap()
    }

    #[test]
    fn a_new_item_follows_the_layout_around_it() {
        for (text, at, want) in [
            (r#"{"b":[]}"#, 0, r#"{"b":[{"x":1}]}"#),
            (r#"{"b": [ ]}"#, 0, r#"{"b": [{"x":1}]}"#),
            (r#"{"b":[7]}"#, 1, r#"{"b":[7,{"x":1}]}"#),
            (r#"{"b": [7]}"#, 0, r#"{"b": [{"x":1}, 7]}"#),
            (r#"{"b": [ 7,  8 ]}"#, 1, r#"{"b": [ 7,  {"x":1},  8 ]}"#),
            (
                "{\n\t\"b\": []\n}",
                0,
                "{\n\t\"b\": [\n\t\t{\n\t\t\t\"x\": 1\n\t\t}\n\t]\n}",
            ),
            (
                "{\r\n \"b\": [\r\n  7\r\n ]\r\n}",
                0,
                "{\r\n \"b\": [\r\n  {\r\n   \"x\": 1\r\n  },\r\n  7\r\n ]\r\n}",
            ),
            // Items on the line of their key, in a document of many lines.
            ("{\n  \"b\": [7, 8]\n}", 2, "{\n  \"b\": [7, 8, {\"x\":1}]\n}"),
            // No array there: it is created, in place of what cannot hold items.
            (r#"{"a":1,"c":3}"#, 0, r#"{"a":1,"b":[{"x":1}],"c":3}"#),
            (r#"{"a":1,"b":null}"#, 0, r#"{"a":1,"b":[{"x":1}]}"#),
        ] {
            assert_eq!(put_item(text, at, Item::Value(&json!({"x": 1}))), want, "{text}");
        }
        assert_eq!(put_item(r#"{"b":[7]}"#, 1, Item::Text("{ }")), r#"{"b":[7,{ }]}"#);
        assert_eq!(insert_item(r#"{"b":[7]}"#, "b", 2, &Item::Text("8"), order), None);
    }

    #[test]
    fn an_item_goes_with_its_comma() {
        let text = r#"{"b": [ "],", {"x": [2]} , 3 ]}"#;
        assert_eq!(items(text, "b"), [r#""],""#, r#"{"x": [2]}"#, "3"]);
        let without = |at| remove_item(text, "b", at).unwrap();
        assert_eq!(without(0), r#"{"b": [ {"x": [2]} , 3 ]}"#);
        assert_eq!(without(1), r#"{"b": [ "]," , 3 ]}"#);
        assert_eq!(without(2), r#"{"b": [ "],", {"x": [2]} ]}"#);
        assert_eq!(remove_item(text, "b", 3), None);
        assert_eq!(remove_item("{\"b\": [\n 1\n]}", "b", 0).unwrap(), r#"{"b": []}"#);
    }

    #[test]
    fn items_change_places_and_keep_their_text() {
        // The last `b` is the one a parser takes.
        let text = "{\"b\": [0], \"b\": [ 1.0,\n\n  \"two\" , [3] ]}";
        assert_eq!(
            reorder_items(text, "b", &[2, 0, 1]).unwrap(),
            "{\"b\": [0], \"b\": [ [3],\n\n  1.0 , \"two\" ]}"
        );
        assert_eq!(reorder_items(text, "b", &[0, 1, 2]).unwrap(), text);
        for wrong in [&[0, 1][..], &[0, 1, 1], &[1, 2, 3]] {
            assert_eq!(reorder_items(text, "b", wrong), None, "{wrong:?}");
        }
        assert_eq!(reorder_items(text, "a", &[]), None);
    }
}
