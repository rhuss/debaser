//! Sharing a patch list (spec 014, User Stories 2 and 3): `debaser export`
//! and `debaser import`.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::common::*;

fn ok(r: &Run) {
    assert_eq!(r.code, 0, "{}", r.all());
}

fn has(text: &str, part: &str) {
    assert!(text.contains(part), "{part:?} not in\n{text}");
}

/// The prompt file the shared world's local recipe references.
const PROMPT: &str = "Resolve conflicts by keeping upstream's API.\n";

/// The local recipe with a prompt override read from `prompts/conflict.md`.
fn recipe_with_prompt(w: &World, file: &str) -> String {
    let text = recipe_text(&stub_recipe(), "") + &format!("\n[prompts.conflict]\nfile = \"{file}\"\n");
    fs::write(dir_of(w).join("recipe.toml"), &text).unwrap();
    if !file.starts_with('/') {
        write(&dir_of(w), &[(file, PROMPT)]);
    }
    text
}

/// A world with every patch kind: own branch `mine` pushed to the fork, the
/// upstream PR #1 and the fork branch `other/widget:topic`; `v1.0.0` on the
/// first upstream commit and one newer; a harness, a publish target and a
/// retired patch, which never travel. (world, tagged, recipe text)
fn sharing_world() -> (World, String, String) {
    let mut w = world();
    let tagged = git(&w, &w.seed, &["rev-parse", "main"]);
    tag(&w, "v1.0.0", &tagged);
    upstream_moves(&mut w, &[("up.txt", "up\n")]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    pull_request(&mut w, "acme/widget", 1, &[("pr.txt", "pr\n")]);
    fork_branch(&mut w, "other/widget", "topic", &[("topic.txt", "topic\n")]);
    stub_gh(&mut w, vec![("acme/widget#1", gh("OPEN", "one"))]);
    configure(
        &w,
        &["mine", "#1", "other/widget:topic"],
        Extra::list(json!({
            "harness": { "command": ["claude", "-p"] },
            "publish": { "branch": "published" },
            "retired": [{ "source": { "kind": "branch", "name": "old" }, "description": "Old",
                          "added": "2026-10-01", "retired": "2026-11-01", "reason": "merged" }]
        }))
        .patch(
            "#1",
            json!({ "acceptance": { "run": ["{output}", "--version"], "match": "widget" } }),
        ),
    );
    let text = recipe_with_prompt(&w, "prompts/conflict.md");
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    (w, tagged, text)
}

fn exported(w: &mut World) -> Value {
    let r = run(w, &["export"]);
    ok(&r);
    serde_json::from_str(&r.out).unwrap_or_else(|e| panic!("{e}: {}", r.out))
}

fn schema() -> jsonschema::Validator {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/shared-1.json");
    let schema: Value = serde_json::from_str(&read(path)).unwrap();
    jsonschema::validator_for(&schema).expect("the shared schema compiles")
}

/// SC-006: nothing of the sharer's machine or private setup.
fn nothing_private(w: &World, text: &str) {
    for key in [
        "\"harness\"",
        "\"tree\"",
        "\"publish\"",
        "\"rebase\"",
        "\"retired\"",
        "\"remote\"",
    ] {
        assert!(!text.contains(key), "{key} in\n{text}");
    }
    assert!(!text.contains("file://"), "{text}");
    for root in w.root_forms() {
        assert!(!text.contains(&root), "{root} in\n{text}");
    }
    assert!(!text.contains("secret"), "{text}");
}

// T024: export.

#[test]
fn export_describes_every_patch_kind_the_pin_and_the_recipe() {
    let (mut w, tagged, recipe) = sharing_world();
    let r = run(&mut w, &["export"]);
    ok(&r);
    assert!(r.out.ends_with("}\n"), "{}", r.out);
    let doc: Value = serde_json::from_str(&r.out).unwrap();
    assert!(schema().is_valid(&doc), "{doc}");
    assert_eq!(
        doc["upstream"],
        json!({ "url": "https://github.com/acme/widget.git", "branch": "main",
                "pin": { "commit": tagged, "tag": "v1.0.0" } })
    );
    assert_eq!(doc["version"], json!(1));
    assert_eq!(doc["branch"], json!("debaser"));
    assert_eq!(
        doc["patches"],
        json!([
            { "source": { "kind": "fork-branch", "repo": "me/widget", "branch": "mine" },
              "description": "about mine", "added": "2026-11-04" },
            { "source": { "kind": "pr", "repo": "acme/widget", "number": 1 },
              "description": "about #1", "added": "2026-11-04",
              "acceptance": { "run": ["{output}", "--version"], "match": "widget" } },
            { "source": { "kind": "fork-branch", "repo": "other/widget", "branch": "topic" },
              "description": "about other/widget:topic", "added": "2026-11-04" }
        ])
    );
    assert_eq!(
        doc["recipe"],
        json!({ "text": recipe, "prompts": { "prompts/conflict.md": PROMPT } })
    );
    nothing_private(&w, &r.out);
    assert_eq!(r.err, "", "{}", r.err);
}

#[test]
fn export_writes_to_output_and_an_unpinned_list_without_recipe_has_neither() {
    let (mut w, _, _) = sharing_world();
    let stdout = run(&mut w, &["export"]).out;
    let r = run(&mut w, &["export", "--output", "shared.json"]);
    ok(&r);
    assert_eq!(r.out, "exported 3 patches to shared.json\n");
    assert_eq!(read(w.clone.join("shared.json")), stdout);
    ok(&run(&mut w, &["pin", "--clear"]));
    fs::remove_file(dir_of(&w).join("recipe.toml")).unwrap();
    let doc = exported(&mut w);
    assert!(doc["upstream"].get("pin").is_none(), "{doc}");
    assert!(doc.get("recipe").is_none(), "{doc}");
}

#[test]
fn an_own_branch_never_pushed_stops_the_export_and_nothing_is_written() {
    let (mut w, _, _) = sharing_world();
    branch(&mut w, "local-only", &[("l.txt", "l\n")]);
    branch(&mut w, "also-local", &[("a.txt", "a\n")]);
    configure(&w, &["mine", "local-only", "also-local"], Extra::default());
    let r = run(&mut w, &["export", "--output", "shared.json"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "debaser: cannot export: local-only has no pushed copy on the fork; push it first: debaser push local-only\n",
    );
    has(
        &r.err,
        "cannot export: also-local has no pushed copy on the fork; push it first: debaser push also-local",
    );
    assert!(!w.clone.join("shared.json").exists());
}

#[test]
fn a_branch_pushed_by_hand_without_a_local_fork_ref_is_exported() {
    let (mut w, _, _) = sharing_world();
    git(&w, &w.clone, &["update-ref", "-d", "refs/remotes/origin/mine"]);
    let doc = exported(&mut w);
    assert_eq!(
        doc["patches"][0]["source"],
        json!({ "kind": "fork-branch", "repo": "me/widget", "branch": "mine" })
    );
}

#[test]
fn a_local_branch_ahead_of_or_diverged_from_its_pushed_copy_warns() {
    let (mut w, _, _) = sharing_world();
    git(&w, &w.clone, &["checkout", "-q", "mine"]);
    commit(&w, &w.clone, &[("more.txt", "more\n")], "more");
    let ahead = run(&mut w, &["export"]);
    ok(&ahead);
    has(
        &ahead.err,
        "warning: the receiver gets the pushed state of mine (local is ahead of its pushed copy)",
    );
    git(&w, &w.clone, &["reset", "-q", "--hard", "HEAD~2"]);
    commit(&w, &w.clone, &[("other.txt", "other\n")], "other");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    let diverged = run(&mut w, &["export"]);
    ok(&diverged);
    has(
        &diverged.err,
        "warning: the receiver gets the pushed state of mine (local has diverged from its pushed copy)",
    );
}

#[test]
fn an_own_branch_pin_not_on_its_pushed_copy_stops_the_export() {
    let (mut w, _, _) = sharing_world();
    git(&w, &w.clone, &["checkout", "-q", "mine"]);
    let unpushed = commit(&w, &w.clone, &[("more.txt", "more\n")], "more");
    git(&w, &w.clone, &["checkout", "-q", "main"]);
    edit_list(&w, |l| {
        l["patches"][0]["pin"] = json!(unpushed);
    });
    let r = run(&mut w, &["export"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!("cannot export: mine's pin {} is not on its pushed copy", &unpushed[..7]),
    );
}

#[test]
fn a_prompt_file_outside_debasers_directory_stops_the_export() {
    let (mut w, _, _) = sharing_world();
    recipe_with_prompt(&w, "/etc/hosts");
    let r = run(&mut w, &["export"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot export: the recipe's prompt file /etc/hosts is outside debaser's directory",
    );
}

#[test]
fn a_fork_that_is_not_public_stops_the_export() {
    let (mut w, _, _) = sharing_world();
    git(
        &w,
        &w.clone,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "git@git.example.org:me/widget.git",
        ],
    );
    let r = run(&mut w, &["export"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot export: the fork URL git@git.example.org:me/widget.git is not public; own branches mine need an https or GitHub fork",
    );
}
