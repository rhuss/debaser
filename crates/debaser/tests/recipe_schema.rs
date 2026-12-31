//! The recipe schema and the loader agree (User Story 6, T108; FR-028 to
//! FR-033, SC-010, SC-011).
//!
//! - `debaser recipe schema` prints `schemas/recipe-2.json` and needs nothing else.
//! - Every property of both published schemas has a description and an example.
//! - The valid corpus, the built-in recipes and the guide's recipe examples pass
//!   both the schema and the debaser loader; the invalid corpus fails both.
//!
//! Corpus files are named `<layer>-<name>.toml` (valid) or carry a header
//! (invalid): `# layer: <base|project|repository|local>`, an optional
//! `# schema: passes` for a refusal the schema cannot express (a key only some
//! layers allow, a step name twice), `# error: <first line>` with the
//! loader's message for the file `recipe.toml`, and optionally one
//! `# line: <text>` per explanation line.

use std::path::{Path, PathBuf};
use std::process::Command;

use debaser::recipes::builtin;
use debaser::recipes::validate::{LayerKind, parse_recipe};
use serde_json::{Value, json};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus(kind: &str) -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/recipes")
        .join(kind);
    let mut files: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(&p).unwrap())
        })
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no corpus files in {}", dir.display());
    files
}

fn schema(name: &str) -> Value {
    let path = root().join("schemas").join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).unwrap()
}

/// Whether `text` is TOML whose JSON form the recipe schema accepts.
fn schema_accepts(validator: &jsonschema::Validator, text: &str) -> bool {
    toml::from_str::<Value>(text).is_ok_and(|v| validator.is_valid(&v))
}

fn validator() -> jsonschema::Validator {
    jsonschema::validator_for(&schema("recipe-2.json")).expect("the recipe schema compiles")
}

fn layer(name: &str) -> LayerKind {
    match name {
        "base" => LayerKind::Base,
        "project" => LayerKind::Project,
        "repository" => LayerKind::Repository,
        "local" => LayerKind::Local,
        other => panic!("unknown layer {other}"),
    }
}

/// The layer a guide example is written for, from its top-level keys.
fn kind_of(text: &str) -> LayerKind {
    let keys = toml::from_str::<toml::Table>(text).unwrap_or_default();
    if keys.contains_key("name") || keys.contains_key("detect_files") {
        LayerKind::Base
    } else if keys.contains_key("repository") {
        LayerKind::Project
    } else {
        LayerKind::Local
    }
}

/// The properties of `schema` (and of its `$defs`) without a description or an
/// example, as `<object>.<property>`; a `const` tag needs neither.
fn undocumented(schema: &Value) -> Vec<String> {
    let mut missing = Vec::new();
    let mut objects: Vec<(String, &Value)> = vec![("root".into(), schema)];
    if let Some(defs) = schema.get("$defs").and_then(Value::as_object) {
        objects.extend(defs.iter().map(|(name, def)| (name.clone(), def)));
    }
    while let Some((name, object)) = objects.pop() {
        for variants in ["oneOf", "anyOf"].iter().filter_map(|k| object.get(*k)?.as_array()) {
            objects.extend(variants.iter().map(|v| (name.clone(), v)));
        }
        let Some(props) = object.get("properties").and_then(Value::as_object) else {
            continue;
        };
        for (key, prop) in props {
            if prop.get("const").is_some() {
                continue;
            }
            let description = prop
                .get("description")
                .and_then(Value::as_str)
                .is_some_and(|d| !d.trim().is_empty());
            let examples = prop
                .get("examples")
                .and_then(Value::as_array)
                .is_some_and(|e| !e.is_empty());
            if !description || !examples {
                missing.push(format!("{name}.{key}"));
            }
        }
    }
    missing.sort();
    missing
}

/// `debaser <args>` in `cwd`: exit code, stdout, stderr.
fn debaser(cwd: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_debaser"))
        .args(args)
        .current_dir(cwd)
        .env("GIT_CEILING_DIRECTORIES", cwd.parent().unwrap_or(cwd))
        .env_remove("DEBASER_DIR")
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// An empty directory that is not inside a git repository.
struct Empty(PathBuf);
impl Empty {
    fn new(tag: &str) -> Empty {
        let d = std::env::temp_dir().join(format!("debaser-schema-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Empty(d.canonicalize().unwrap())
    }
}
impl Drop for Empty {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn recipe_schema_prints_the_published_schema_anywhere() {
    let empty = Empty::new("print");
    let published = std::fs::read_to_string(root().join("schemas/recipe-2.json")).unwrap();
    assert_eq!(
        debaser(&empty.0, &["recipe", "schema"]),
        (Some(0), published, String::new())
    );
    assert_eq!(
        std::fs::read_dir(&empty.0).unwrap().count(),
        0,
        "recipe schema wrote something"
    );
}

#[test]
fn extra_arguments_to_recipe_schema_are_a_usage_error() {
    let empty = Empty::new("usage");
    for (args, extra) in [
        (&["recipe", "schema", "x"][..], "x"),
        (&["recipe", "schema", "--json"], "--json"),
    ] {
        let (code, out, err) = debaser(&empty.0, args);
        assert_eq!((code, out.as_str()), (Some(1), ""), "{args:?}");
        assert!(
            err.starts_with(&format!("debaser: unexpected {extra}\nusage: debaser")),
            "{err}"
        );
    }
}

#[test]
fn every_schema_property_has_a_description_and_an_example() {
    for name in ["recipe-2.json", "patches-2.json", "shared-1.json"] {
        assert_eq!(undocumented(&schema(name)), Vec::<String>::new(), "{name}");
    }
}

#[test]
fn the_published_ids_and_draft() {
    for (name, id) in [
        ("recipe-2.json", "https://ro14nd.de/debaser/schemas/recipe-2.json"),
        ("patches-2.json", "https://ro14nd.de/debaser/schemas/patches-2.json"),
        ("shared-1.json", "https://ro14nd.de/debaser/schemas/shared-1.json"),
    ] {
        let s = schema(name);
        assert_eq!(s["$schema"], "https://json-schema.org/draft/2020-12/schema", "{name}");
        assert_eq!(s["$id"], id, "{name}");
    }
}

/// The shared schema enforces what `import` enforces (spec 014, FR-016): a
/// fork-branch source carries exactly one locator, `repo` or `url`.
#[test]
fn the_shared_schema_requires_exactly_one_fork_branch_locator() {
    let v = jsonschema::validator_for(&schema("shared-1.json")).expect("the shared schema compiles");
    let doc = |source: Value| {
        json!({
            "version": 1,
            "upstream": { "url": "https://github.com/acme/widget.git", "branch": "main" },
            "branch": "debaser",
            "patches": [ { "source": source, "description": "d", "added": "2026-11-02" } ]
        })
    };
    let fork = |repo: Option<&str>, url: Option<&str>| {
        let mut s = json!({ "kind": "fork-branch", "branch": "topic" });
        if let Some(r) = repo {
            s["repo"] = json!(r);
        }
        if let Some(u) = url {
            s["url"] = json!(u);
        }
        s
    };
    assert!(v.is_valid(&doc(fork(Some("me/widget"), None))), "repo alone");
    assert!(
        v.is_valid(&doc(fork(None, Some("https://git.example.org/x/widget.git")))),
        "url alone"
    );
    assert!(!v.is_valid(&doc(fork(None, None))), "no locator");
    assert!(
        !v.is_valid(&doc(fork(
            Some("me/widget"),
            Some("https://git.example.org/x/widget.git")
        ))),
        "both locators"
    );
    // A null locator counts as no locator, as `import` reads it.
    let mut null_url = fork(Some("me/widget"), None);
    null_url["url"] = Value::Null;
    assert!(v.is_valid(&doc(null_url)), "repo with a null url");
    let mut null_repo = fork(None, Some("https://git.example.org/x/widget.git"));
    null_repo["repo"] = Value::Null;
    assert!(v.is_valid(&doc(null_repo)), "url with a null repo");
    let mut both_null = fork(None, None);
    both_null["repo"] = Value::Null;
    both_null["url"] = Value::Null;
    assert!(!v.is_valid(&doc(both_null)), "both locators null");
}

#[test]
fn the_valid_corpus_passes_the_schema_and_the_loader_and_covers_every_key() {
    let v = validator();
    let mut seen = std::collections::BTreeSet::new();
    for (name, text) in corpus("valid") {
        let kind = layer(name.split('-').next().unwrap());
        assert!(schema_accepts(&v, &text), "{name}: the schema refuses it");
        if let Err(e) = parse_recipe(&text, "recipe.toml", kind) {
            panic!("{name}: the loader refuses it: {e} {:?}", e.lines());
        }
        collect_paths(&toml::from_str::<Value>(&text).unwrap(), "", &mut seen);
    }
    let mut missing = Vec::new();
    every_path(
        &schema("recipe-2.json"),
        "",
        &schema("recipe-2.json"),
        &mut missing,
        &seen,
    );
    assert_eq!(missing, Vec::<String>::new(), "keys no valid corpus file sets");
}

/// The key paths a document sets, with array items as `[]`.
fn collect_paths(v: &Value, at: &str, seen: &mut std::collections::BTreeSet<String>) {
    match v {
        Value::Object(map) => {
            for (k, x) in map {
                let path = if at.is_empty() { k.clone() } else { format!("{at}.{k}") };
                seen.insert(any_prompt(&path));
                collect_paths(x, &path, seen);
            }
        }
        Value::Array(items) => {
            for x in items {
                collect_paths(x, &format!("{at}[]"), seen);
            }
        }
        _ => {}
    }
}

/// The key paths the schema defines that `seen` lacks.
fn every_path(
    node: &Value,
    at: &str,
    root: &Value,
    missing: &mut Vec<String>,
    seen: &std::collections::BTreeSet<String>,
) {
    let node = resolve(node, root);
    if let Some(variants) = node.get("anyOf").or(node.get("oneOf")).and_then(Value::as_array) {
        for v in variants {
            every_path(v, at, root, missing, seen);
        }
    }
    if let Some(props) = node.get("properties").and_then(Value::as_object) {
        for (k, p) in props {
            let path = if at.is_empty() { k.clone() } else { format!("{at}.{k}") };
            let key = any_prompt(&path);
            if !seen.contains(&key) && !missing.contains(&key) {
                missing.push(key);
            }
            every_path(p, &path, root, missing, seen);
        }
    }
    if let Some(items) = node.get("items") {
        every_path(items, &format!("{at}[]"), root, missing, seen);
    }
}

/// `prompts.<name>.<key>` as `prompts.*.<key>`: each prompt key needs to
/// appear under one prompt, not under all six.
fn any_prompt(path: &str) -> String {
    match path.split('.').collect::<Vec<_>>().as_slice() {
        ["prompts", _, key] => format!("prompts.*.{key}"),
        _ => path.to_string(),
    }
}

fn resolve<'v>(node: &'v Value, root: &'v Value) -> &'v Value {
    match node
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|r| r.strip_prefix("#/$defs/"))
    {
        Some(name) => &root["$defs"][name],
        None => node,
    }
}

#[test]
fn the_invalid_corpus_fails_the_loader_with_its_message_and_the_schema() {
    let v = validator();
    let mut wrong = Vec::new();
    for (name, text) in corpus("invalid") {
        let header = |key: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(&format!("# {key}: ")))
                .map(str::to_string)
        };
        let kind = layer(&header("layer").unwrap_or_else(|| panic!("{name}: no # layer: line")));
        let want = header("error").unwrap_or_else(|| panic!("{name}: no # error: line"));
        match parse_recipe(&text, "recipe.toml", kind) {
            Ok(_) => wrong.push(format!("{name}: the loader accepts it")),
            Err(e) if e.to_string() != want => wrong.push(format!("{name}: # error: {e}")),
            Err(e) => {
                let lines: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("# line: ")).collect();
                if !lines.is_empty() && e.lines() != lines.as_slice() {
                    wrong.push(format!("{name}: explanation lines {:?}", e.lines()));
                }
            }
        }
        let schema_passes = header("schema").as_deref() == Some("passes");
        if schema_accepts(&v, &text) != schema_passes {
            wrong.push(format!(
                "{name}: the schema {}",
                if schema_passes { "refuses it" } else { "accepts it" }
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn the_built_in_recipes_pass_the_schema() {
    let v = validator();
    for (file, text) in builtin::FILES {
        assert!(schema_accepts(&v, text), "{file}");
        assert!(
            text.starts_with("#:schema https://ro14nd.de/debaser/schemas/recipe-2.json\n"),
            "{file}"
        );
    }
}

/// The guide's recipe examples: `[source,toml]` blocks whose first line that is
/// neither blank nor a comment is `version = 2` (the rule of `cargo xtask schema check-guide`).
fn guide_examples() -> Vec<(String, String)> {
    let mut pages = Vec::new();
    let mut todo = vec![root().join("docs/guide/content")];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else if path.extension().is_some_and(|e| e == "adoc") {
                pages.push(path);
            }
        }
    }
    pages.sort();
    let mut out = Vec::new();
    for page in pages {
        let adoc = std::fs::read_to_string(&page).unwrap();
        let lines: Vec<&str> = adoc.lines().collect();
        let mut i = 0;
        while i < lines.len() {
            if !(lines[i].trim_end().starts_with("[source,toml")
                && lines.get(i + 1).is_some_and(|l| l.trim_end() == "----"))
            {
                i += 1;
                continue;
            }
            let end = (i + 2..lines.len())
                .find(|&j| lines[j].trim_end() == "----")
                .unwrap_or(lines.len());
            let body = &lines[i + 2..end];
            if body
                .iter()
                .map(|l| l.trim())
                .find(|l| !l.is_empty() && !l.starts_with('#'))
                == Some("version = 2")
            {
                out.push((
                    format!("{}:{}", page.display(), i + 3),
                    body.iter().map(|l| format!("{l}\n")).collect(),
                ));
            }
            i = end + 1;
        }
    }
    out
}

#[test]
fn the_guide_s_recipe_examples_pass_the_schema_and_the_loader() {
    let v = validator();
    let examples = guide_examples();
    assert!(!examples.is_empty(), "the guide has no recipe examples");
    for (at, text) in examples {
        assert!(schema_accepts(&v, &text), "{at}: the schema refuses it");
        if let Err(e) = parse_recipe(&text, "recipe.toml", kind_of(&text)) {
            panic!("{at}: the loader refuses it: {e} {:?}", e.lines());
        }
    }
}
