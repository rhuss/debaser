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
        serde_json::to_value(schemars::schema_for!(PatchList)).expect("a schema is JSON"),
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
}
