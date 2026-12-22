//! The published JSON Schemas (R12, contracts/recipe-v2.md "Published
//! schemas"), generated from the same types the loaders read, so the two cannot
//! drift. `cargo xtask schema` writes them to `schemas/`; the binary embeds the
//! committed recipe schema for `debaser recipe schema`.

use serde_json::{Map, Value, json};

use crate::core::patchlist::{PatchList, SCHEMA_URL as PATCHES_ID};
use crate::recipes::format::{RECIPE_SCHEMA_URL as RECIPE_ID, RecipeFile};

/// The timeout grammar as a pattern: bare whole seconds in the loader's
/// accepted range (each digit-count branch keeps the value inside
/// 1..=4294967295), or `s`/`m`/`h` components in `h`-`m`-`s` order, each
/// unit at most once, whose first is nonzero and whose later ones (a `1h0m`
/// zero component) may be zero, each of at most six digits so the
/// worst-case total (999999h999999m999999s) also stays inside the range.
/// The end is a lookahead, not `$`, so a trailing newline cannot slip past
/// validators whose `$` matches before one (Python `re`). What a pattern
/// cannot decide it rejects: a leading zero component (`0s30m`), components
/// above six digits (`1000000s`) and other orders or repeats (`1m1h`,
/// `1h1h`) are loader-valid but schema-rejected; a pattern cannot sum
/// mixed units, so the loader stays authoritative for the exact range.
const TIMEOUT_PATTERN: &str = concat!(
    "^((4294967(29[0-5]|2[0-8][0-9]|[01][0-9]{2})|429496[0-6][0-9]{3}|42949[0-5][0-9]{4}",
    "|4294[0-8][0-9]{5}|429[0-3][0-9]{6}|42[0-8][0-9]{7}|4[01][0-9]{8}|[1-3][0-9]{9}",
    "|[1-9][0-9]{0,8})|([1-9][0-9]{0,5}h(?:[0-9]{1,6}m)?(?:[0-9]{1,6}s)?",
    "|[1-9][0-9]{0,5}m(?:[0-9]{1,6}s)?|[1-9][0-9]{0,5}s))(?![\\s\\S])"
);

/// The JSON Schema (draft 2020-12) of one recipe file.
pub fn recipe() -> Value {
    with_id(
        serde_json::to_value(schemars::schema_for!(RecipeFile)).expect("a schema is JSON"),
        RECIPE_ID,
    )
}

/// The JSON Schema (draft 2020-12) of `patches.json` v2.
pub fn patches() -> Value {
    with_id(
        harness_leaves_like_the_loader(
            serde_json::to_value(schemars::schema_for!(PatchList)).expect("a schema is JSON"),
        ),
        PATCHES_ID,
    )
}

/// The JSON Schema (draft 2020-12) of a shared patch list file, version 1 (spec 014).
pub fn shared() -> Value {
    with_id(
        serde_json::to_value(schemars::schema_for!(crate::share::format::SharedList)).expect("a schema is JSON"),
        crate::share::format::SCHEMA_URL,
    )
}

/// Aligns the generated harness definitions with the loader, which refuses
/// shapes `Option` fields make schemars allow: an explicit `null` for a
/// `command` or a `timeout` never loads (the key stays optional, but its
/// value may not be null), a task entry rejects every key but `kind` and
/// `command`, the top level refuses the old `timeout_seconds` key by name,
/// `plain` never runs without a `command`, and a timeout text must be the
/// duration grammar within the runner's bounds (`core/patchlist.rs`,
/// `core/duration.rs`). schemars cannot express "optional but not nullable"
/// for a field, a conditional requirement, or a grammar pattern, and
/// `deny_unknown_fields` on `HarnessCommand` would close the top-level
/// `harness` object too, through the flatten on `HarnessConfig`, whose
/// unknown keys the loader ignores. Everything but these leaves stays as
/// generated.
fn harness_leaves_like_the_loader(schema: Value) -> Value {
    let Value::Object(mut fields) = schema else {
        unreachable!("a generated schema is an object")
    };
    let Some(defs) = fields.get_mut("$defs").and_then(Value::as_object_mut) else {
        unreachable!("the patch list schema has $defs")
    };
    for name in ["HarnessConfig", "HarnessCommand"] {
        let properties = defs
            .get_mut(name)
            .and_then(|def| def.get_mut("properties"))
            .and_then(Value::as_object_mut);
        let Some(properties) = properties else {
            unreachable!("the {name} definition has properties")
        };
        for leaf in ["command", "timeout"] {
            if let Some(leaf_schema) = properties.get_mut(leaf) {
                *leaf_schema = not_nullable(leaf_schema.clone());
            }
        }
    }
    // The top level refuses the old timeout key by name, without closing the
    // object to the other unknown keys the loader ignores.
    let Some(config) = defs.get_mut("HarnessConfig").and_then(Value::as_object_mut) else {
        unreachable!("the HarnessConfig definition exists")
    };
    config.insert("not".into(), json!({ "required": ["timeout_seconds"] }));
    // `plain` has no built-in call, so it must name a command: at the top
    // level and in a task. An entry that names nothing stays allowed (it
    // counts as no entry), and a limits-only top level too.
    for name in ["HarnessConfig", "HarnessCommand"] {
        let Some(def) = defs.get_mut(name).and_then(Value::as_object_mut) else {
            unreachable!("the {name} definition exists")
        };
        def.insert(
            "if".into(),
            json!({ "properties": { "kind": { "const": "plain" } }, "required": ["kind"] }),
        );
        def.insert("then".into(), json!({ "required": ["command"] }));
    }
    // A timeout text must be the duration grammar the loader parses (bare
    // seconds, or integer `s`/`m`/`h` units, also combined), and whole
    // seconds stay within what the runner accepts (core/duration.rs).
    let Some(timeout) = defs.get_mut("Timeout").and_then(Value::as_object_mut) else {
        unreachable!("the Timeout definition exists")
    };
    let Some(Value::Array(arms)) = timeout.get_mut("anyOf") else {
        unreachable!("the Timeout definition is an anyOf")
    };
    for arm in arms.iter_mut() {
        let Some(arm) = arm.as_object_mut() else {
            continue;
        };
        match arm.get("type").and_then(Value::as_str) {
            Some("string") => {
                arm.insert("pattern".into(), json!(TIMEOUT_PATTERN));
            }
            Some("integer") => {
                arm.insert("maximum".into(), json!(u32::MAX));
            }
            _ => {}
        }
    }
    // A task entry takes only `kind` and `command`.
    let Some(def) = defs.get_mut("HarnessCommand").and_then(Value::as_object_mut) else {
        unreachable!("the HarnessCommand definition exists")
    };
    def.insert("additionalProperties".into(), Value::Bool(false));
    Value::Object(fields)
}

/// `schema` without the `null` type: a list of types keeps its real types,
/// and an `anyOf` with a null arm keeps its real arms, merged into the schema
/// when only one is left.
fn not_nullable(schema: Value) -> Value {
    let Value::Object(mut fields) = schema else {
        return schema;
    };
    if let Some(Value::Array(types)) = fields.get_mut("type") {
        types.retain(|t| t.as_str() != Some("null"));
        if types.len() == 1 {
            let only = types.pop().expect("one type left");
            fields.insert("type".into(), only);
        }
    }
    if let Some(Value::Array(arms)) = fields.get_mut("anyOf") {
        arms.retain(|arm| arm.get("type").and_then(Value::as_str) != Some("null"));
        if arms.len() == 1
            && let Value::Object(pairs) = arms.pop().expect("one arm left")
        {
            for (key, value) in pairs {
                fields.insert(key, value);
            }
            fields.remove("anyOf");
        }
    }
    Value::Object(fields)
}

/// The file content for `schema`: pretty JSON with a trailing newline.
pub fn text(schema: &Value) -> String {
    let mut s = serde_json::to_string_pretty(schema).expect("a schema is JSON");
    s.push('\n');
    s
}

/// `schema` with `$id` right after `$schema`.
fn with_id(schema: Value, id: &str) -> Value {
    let Value::Object(fields) = schema else {
        unreachable!("a generated schema is an object")
    };
    let mut out = Map::new();
    if let Some(s) = fields.get("$schema") {
        out.insert("$schema".into(), s.clone());
    }
    out.insert("$id".into(), Value::String(id.into()));
    for (k, v) in fields {
        if k != "$schema" && k != "$id" {
            out.insert(k, v);
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_schemas_are_draft_2020_12_with_their_published_id_second() {
        for (schema, id) in [
            (recipe(), RECIPE_ID),
            (patches(), PATCHES_ID),
            (shared(), crate::share::format::SCHEMA_URL),
        ] {
            let keys: Vec<&String> = schema.as_object().unwrap().keys().take(2).collect();
            assert_eq!(keys, ["$schema", "$id"]);
            assert_eq!(schema["$schema"], "https://json-schema.org/draft/2020-12/schema");
            assert_eq!(schema["$id"], id);
            assert!(text(&schema).ends_with("}\n"));
        }
    }

    #[test]
    fn the_harness_leaves_match_the_loader_not_the_option_type() {
        let schema = patches();
        let def = |name: &str| {
            schema["$defs"][name]
                .as_object()
                .unwrap_or_else(|| panic!("the {name} definition exists"))
        };
        // `command` and `timeout` stay optional (no `required`) but never null.
        for name in ["HarnessConfig", "HarnessCommand"] {
            let d = def(name);
            assert!(d.get("required").is_none(), "{name}");
            assert_eq!(d["properties"]["command"]["type"], serde_json::json!("array"), "{name}");
        }
        assert_eq!(
            def("HarnessConfig")["properties"]["timeout"]["$ref"],
            serde_json::json!("#/$defs/Timeout")
        );
        assert!(def("HarnessConfig")["properties"]["timeout"].get("anyOf").is_none());
        // A task entry takes only `kind` and `command`; the top level stays
        // open, as the loader ignores its unknown keys.
        assert_eq!(def("HarnessCommand")["additionalProperties"], serde_json::json!(false));
        assert!(def("HarnessConfig").get("additionalProperties").is_none());
        // The old timeout key is refused by name, without closing the object.
        assert_eq!(
            def("HarnessConfig")["not"],
            serde_json::json!({ "required": ["timeout_seconds"] })
        );
        // `plain` has no built-in call, so it must name a command, at the top
        // level and in a task; an entry that names nothing stays allowed.
        for name in ["HarnessConfig", "HarnessCommand"] {
            assert_eq!(
                def(name)["if"],
                serde_json::json!({ "properties": { "kind": { "const": "plain" } }, "required": ["kind"] }),
                "{name}"
            );
            assert_eq!(
                def(name)["then"],
                serde_json::json!({ "required": ["command"] }),
                "{name}"
            );
        }
        // A timeout text follows the duration grammar, and whole seconds stay
        // within what the runner accepts.
        let timeout = &def("Timeout")["anyOf"];
        assert_eq!(timeout[0]["pattern"], serde_json::json!(TIMEOUT_PATTERN));
        assert_eq!(timeout[1]["minimum"], serde_json::json!(1));
        assert_eq!(timeout[1]["maximum"], serde_json::json!(4294967295u64));
    }

    /// A whole patch list document, for validation against the schema.
    fn doc(harness: Value) -> Value {
        json!({
            "version": 2,
            "upstream": { "repo": "acme/widget", "remote": "upstream", "branch": "main" },
            "branch": "debaser",
            "patches": [],
            "retired": [],
            "harness": harness,
        })
    }

    #[test]
    fn the_harness_rules_match_the_loader_on_whole_documents() {
        let schema = jsonschema::validator_for(&patches()).expect("the patch list schema compiles");
        let accepts = |harness: Value| schema.is_valid(&doc(harness));
        // The old timeout key is refused by name; other unknown keys stay fine.
        assert!(!accepts(json!({ "kind": "claude", "timeout_seconds": 900 })));
        assert!(accepts(json!({ "kind": "claude", "whatever": true })));
        // `plain` needs a command, at the top level and in a task; a
        // kind-only named profile and a limits-only top level stay valid.
        assert!(!accepts(json!({ "kind": "plain" })));
        assert!(!accepts(json!({ "tasks": { "check": { "kind": "plain" } } })));
        assert!(accepts(json!({ "kind": "plain", "command": ["./fix"] })));
        assert!(accepts(json!({ "kind": "claude" })));
        assert!(accepts(json!({ "timeout": "10m", "attempts": 2 })));
        // A task entry names a kind or a command, or nothing at all (it then
        // counts as no entry).
        assert!(accepts(json!({ "tasks": { "check": { "kind": "pi" } } })));
        assert!(accepts(json!({ "tasks": { "check": {} } })));
        assert!(!accepts(json!({ "tasks": { "check": { "timeout": "10m" } } })));
        // A timeout text follows the duration grammar; the pattern keeps
        // whole seconds and unit totals inside the loader's range, so no
        // schema-valid text is one the loader refuses.
        for good in [
            "900",
            "1",
            "90s",
            "10m",
            "1h30m",
            "1h30m10s",
            "4294967295",
            "1000000000",
            "999999h999999m999999s",
            "1h0m",
            "1h0m0s",
            "10m0s",
        ] {
            assert!(accepts(json!({ "timeout": good })), "{good}");
        }
        // `0s30m` (a leading zero component) and `1000000s` (a component
        // above six digits) are loader-valid but beyond a pattern: see
        // TIMEOUT_PATTERN.
        for bad in [
            "ten",
            "",
            "1d",
            "1.5h",
            "1h30",
            " 10m",
            "1H",
            "m",
            "0",
            "0s",
            "0s30m",
            "1000000s",
            "4294967296",
            "9999999999",
            "999999h999999h",
            "1h\n",
            "900\n",
            "1m1h",
        ] {
            assert!(!accepts(json!({ "timeout": bad })), "{bad}");
        }
        assert!(accepts(json!({ "timeout": 900 })));
        assert!(accepts(json!({ "timeout": 4294967295u64 })));
        assert!(!accepts(json!({ "timeout": 4294967296u64 })));
        assert!(!accepts(json!({ "timeout": 0 })));
    }
}
