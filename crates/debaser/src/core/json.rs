//! JSON text that matches JavaScript's `JSON.stringify` (R9).
//!
//! `serde_json` prints `3.0` for a float and switches to exponent forms at other
//! points than JavaScript. Documents are therefore turned into a
//! `serde_json::Value` (keys keep their order, `preserve_order`) and written by
//! the small printers here, which format numbers like `Number.prototype.toString`.
//! Strings are escaped by `serde_json`, whose escapes equal JavaScript's.

use std::path::Path;

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::core::errors::{Error, Result};

/// A number printed as JavaScript prints it: `3` (not `3.0`), `0.1`, `1e+21`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct JsNumber(pub f64);

impl Serialize for JsNumber {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let x = self.0;
        if !x.is_finite() {
            // JSON.stringify writes NaN and the infinities as null.
            s.serialize_unit()
        } else if x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0 {
            s.serialize_i64(x as i64)
        } else {
            s.serialize_f64(x)
        }
    }
}

/// `Number.prototype.toString()` of a finite number (ECMA-262 Number::toString).
pub fn js_number_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let sign = if x < 0.0 { "-" } else { "" };
    // Rust's `{:e}` gives the shortest round-trip digits, as JavaScript needs.
    let sci = format!("{:e}", x.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i64;
    let n = exp.parse::<i64>().unwrap_or(0) + 1;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let e_sign = if e < 0 { '-' } else { '+' };
        if k == 1 {
            format!("{digits}e{e_sign}{}", e.abs())
        } else {
            format!("{}.{}e{e_sign}{}", &digits[..1], &digits[1..], e.abs())
        }
    };
    format!("{sign}{body}")
}

fn number(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        i.to_string()
    } else if let Some(u) = n.as_u64() {
        u.to_string()
    } else {
        n.as_f64().map(js_number_string).unwrap_or_else(|| "null".into())
    }
}

fn string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn write_value(v: &Value, indent: Option<usize>, depth: usize, out: &mut String) {
    let pad = |out: &mut String, depth: usize| {
        if let Some(width) = indent {
            out.push('\n');
            out.push_str(&" ".repeat(width * depth));
        }
    };
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&number(n)),
        Value::String(s) => out.push_str(&string(s)),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pad(out, depth + 1);
                write_value(item, indent, depth + 1, out);
            }
            pad(out, depth);
            out.push(']');
        }
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (key, item)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pad(out, depth + 1);
                out.push_str(&string(key));
                out.push(':');
                if indent.is_some() {
                    out.push(' ');
                }
                write_value(item, indent, depth + 1, out);
            }
            pad(out, depth);
            out.push('}');
        }
    }
}

/// `v` as a JSON value.
pub fn to_value<T: Serialize + ?Sized>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// A value as a JSON text: `JSON.stringify(value)`.
pub fn value_to_compact(v: &Value) -> String {
    let mut out = String::new();
    write_value(v, None, 0, &mut out);
    out
}

/// A value as `JSON.stringify(value, null, 2)` followed by a newline.
pub fn value_to_pretty(v: &Value) -> String {
    let mut out = String::new();
    write_value(v, Some(2), 0, &mut out);
    out.push('\n');
    out
}

/// `JSON.stringify(v)`, on one line, without a newline.
pub fn to_compact<T: Serialize + ?Sized>(v: &T) -> String {
    value_to_compact(&to_value(v))
}

/// `JSON.stringify(v, null, 2)` followed by a newline.
pub fn to_pretty<T: Serialize + ?Sized>(v: &T) -> String {
    value_to_pretty(&to_value(v))
}

/// Writes `v` pretty-printed to `<path>.tmp-<pid>` and renames it over `path`,
/// so readers never see a half-written file.
pub fn write_json_atomic<T: Serialize + ?Sized>(path: &Path, v: &T) -> Result<()> {
    write_atomic(path, to_pretty(v).as_bytes())
}

/// Writes `bytes` to `<path>.tmp-<pid>` and renames it over `path`.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .ok_or_else(|| Error::msg("no file name"))?;
    name.push(format!(".tmp-{}", std::process::id()));
    let temporary = path.with_file_name(name);
    std::fs::write(&temporary, bytes)?;
    if let Err(e) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(e.into());
    }
    Ok(())
}

/// Checks the `version` of a state file read as `raw` from `path` (shown in
/// errors): a newer one is refused with 0.1.2's wording, anything else but
/// `expected` (a 0.1.x file that slipped past the upgrade check, or none) as not
/// this format.
pub fn require_version(raw: &Value, path: &str, expected: u64) -> Result<()> {
    let version = raw.get("version");
    match version.and_then(Value::as_f64) {
        Some(v) if v == expected as f64 => Ok(()),
        Some(v) if v > expected as f64 => Err(Error::msg(format!(
            "{path}: version {} is newer than this debaser understands ({expected}); upgrade debaser",
            js_number_string(v)
        ))),
        _ => {
            let found = version.map(value_to_compact).unwrap_or_else(|| "none".into());
            Err(Error::msg(format!(
                "{path}: expected version {expected}, found {found}"
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_state_file_must_carry_the_version_this_debaser_reads() {
        assert!(require_version(&json!({ "version": 2 }), "f", 2).is_ok());
        assert!(require_version(&json!({ "version": 2.0 }), "f", 2).is_ok());
        let err = |v: Value| require_version(&v, "f", 2).unwrap_err().to_string();
        assert_eq!(
            err(json!({ "version": 3 })),
            "f: version 3 is newer than this debaser understands (2); upgrade debaser"
        );
        assert_eq!(err(json!({ "version": 1 })), "f: expected version 2, found 1");
        assert_eq!(err(json!({})), "f: expected version 2, found none");
        assert_eq!(err(json!({ "version": "2" })), "f: expected version 2, found \"2\"");
    }

    #[test]
    fn numbers_print_as_javascript_prints_them() {
        // Expected strings come from `String(x)` in Bun 1.4.
        let cases: [(f64, &str); 17] = [
            (3.0, "3"),
            (0.1, "0.1"),
            (1e21, "1e+21"),
            (1.5e21, "1.5e+21"),
            (1e-7, "1e-7"),
            (1.5e-7, "1.5e-7"),
            (0.000001, "0.000001"),
            (123456789012345680000.0, "123456789012345680000"),
            (1.5e20, "150000000000000000000"),
            (-0.0, "0"),
            (-2.5, "-2.5"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (0.1 + 0.2, "0.30000000000000004"),
            (100.0, "100"),
            (0.000003, "0.000003"),
            (12.5e-7, "0.00000125"),
        ];
        for (x, want) in cases {
            assert_eq!(js_number_string(x), want, "{x:e}");
            assert_eq!(to_compact(&JsNumber(x)), want, "{x:e} through serde");
        }
        assert_eq!(to_compact(&JsNumber(f64::NAN)), "null");
    }

    #[test]
    fn pretty_output_matches_json_stringify_with_two_spaces() {
        let v = json!({"a": [], "b": {}, "c": [1, {"d": "\u{1}\u{2028}é\"\\/"}], "e": null, "f": 1.5});
        // From `JSON.stringify(v, null, 2)` in Bun 1.4.
        let want = "{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1,\n    {\n      \"d\": \"\\u0001\u{2028}é\\\"\\\\/\"\n    }\n  ],\n  \"e\": null,\n  \"f\": 1.5\n}\n";
        assert_eq!(to_pretty(&v), want);
        assert_eq!(
            to_compact(&json!({"pid": 7, "command": "build"})),
            r#"{"pid":7,"command":"build"}"#
        );
    }

    #[test]
    fn struct_fields_keep_their_order_and_floats_lose_the_point() {
        #[derive(Serialize)]
        struct Doc {
            zeta: u32,
            alpha: JsNumber,
            mid: Option<String>,
        }
        let text = to_pretty(&Doc {
            zeta: 1,
            alpha: JsNumber(3.0),
            mid: None,
        });
        assert_eq!(text, "{\n  \"zeta\": 1,\n  \"alpha\": 3,\n  \"mid\": null\n}\n");
    }

    #[test]
    fn an_atomic_write_replaces_the_file_and_leaves_no_temporary() {
        let dir = std::env::temp_dir().join(format!("debaser-json-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        std::fs::write(&path, "old").unwrap();
        write_json_atomic(&path, &json!({"version": 2})).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\n  \"version\": 2\n}\n");
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("state.json")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
