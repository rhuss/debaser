//! The published JSON Schemas (R12, contracts/recipe-v2.md "Published
//! schemas"), generated from the same types the loaders read, so the two cannot
//! drift. `cargo xtask schema` writes them to `schemas/`; the binary embeds the
//! committed recipe schema for `debaser recipe schema`.

use serde_json::{Map, Value};

use crate::core::patchlist::{PatchList, SCHEMA_URL as PATCHES_ID};
use crate::recipes::format::{RECIPE_SCHEMA_URL as RECIPE_ID, RecipeFile};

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

/// Aligns the generated harness definitions with the loader, which refuses
/// shapes `Option` fields make schemars allow: an explicit `null` for a
/// `command` or a `timeout` never loads (the key stays optional, but its
/// value may not be null), and a task entry rejects every key but `kind` and
/// `command` (`core/patchlist.rs`). schemars cannot express "optional but
/// not nullable" for a field, and `deny_unknown_fields` on `HarnessCommand`
/// would close the top-level `harness` object too, through the flatten on
/// `HarnessConfig`, whose unknown keys the loader ignores. Everything but
/// these leaves stays as generated.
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
        for (schema, id) in [(recipe(), RECIPE_ID), (patches(), PATCHES_ID)] {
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
    }
}
