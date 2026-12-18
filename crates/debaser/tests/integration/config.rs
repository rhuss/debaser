//! Port of `tests/integration/config.test.ts`: the configuration display
//! (spec 002, US3), where the patch list, the local recipe and the build
//! directory live, and the layer sources `debaser recipe` names.

use std::fs;

use serde_json::{Value, json};

use crate::common::*;

/// The first three lines of `out`.
fn header(out: &str) -> Vec<String> {
    out.lines().take(3).map(str::to_string).collect()
}

fn json_of(out: &str) -> Value {
    serde_json::from_str(out).unwrap_or_else(|e| panic!("{e}: {out}"))
}

#[test]
fn list_and_status_start_with_the_configuration_header_before_and_after_the_first_build() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(
        &w,
        &["mine"],
        Extra {
            recipe: None,
            ..Default::default()
        },
    );
    let dir = dir_of(&w).display().to_string();
    // The default build directory, not created yet; no local recipe.
    let tree = tree_of(&w).display().to_string();
    for verb in ["list", "status"] {
        let r = run(&mut w, &[verb]);
        assert_eq!(r.code, 0, "{}", r.all());
        assert_eq!(
            header(&r.out),
            [
                format!("data    {dir}"),
                format!("config  {dir}/patches.json  (local recipe: none)"),
                format!("build   {tree}  (not created yet)"),
            ]
        );
    }
    configure_tree(&w, &["mine"], Extra::default());
    let built = run(&mut w, &["build"]);
    assert_eq!(built.code, 0, "{}", built.all());
    for verb in ["list", "status"] {
        let r = run(&mut w, &[verb]);
        assert_eq!(
            header(&r.out),
            [
                format!("data    {dir}"),
                format!("config  {dir}/patches.json  (local recipe: {dir}/recipe.toml)"),
                format!("build   {tree}"),
            ]
        );
    }
}

#[test]
fn list_json_and_status_json_carry_the_configuration_paths() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    let dir = dir_of(&w);
    for verb in ["list", "status"] {
        let r = run(&mut w, &[verb, "--json"]);
        assert_eq!(r.code, 0, "{}", r.all());
        let config = &json_of(&r.out)["config"];
        assert_eq!(config["dir"], json!(dir.display().to_string()));
        assert_eq!(
            config["patchList"],
            json!(dir.join("patches.json").display().to_string())
        );
        assert_eq!(
            config["localRecipe"],
            json!(dir.join("recipe.toml").display().to_string())
        );
        assert_eq!(config["tree"]["path"], json!(tree_of(&w).display().to_string()));
        assert_eq!(config["tree"]["exists"], json!(false));
        assert_eq!(config["tree"]["recorded"], json!(false));
    }
}

/// 0.1.x drew the live view inline at 300 columns; here it is pinned on a
/// terminal of 100x40, and the end replays the whole log above the card.
#[test]
fn a_build_names_the_build_directory_and_the_patch_list_once_in_the_plain_log_and_the_live_view_s_log() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    let line = format!(
        "build directory {}; patch list {}/patches.json",
        tree_of(&w).display(),
        dir_of(&w).display()
    );
    let plain = run(&mut w, &["build"]);
    assert_eq!(plain.code, 0, "{}", plain.all());
    assert_eq!(plain.err.matches(&line).count(), 1, "{}", plain.err);
    assert!(plain.err.contains(&format!("debaser: {line}\n")), "{}", plain.err);
    let live = run_with(&mut w, With::live(), &["build", "--verbose"]);
    assert_eq!(live.code, 0, "{}", live.all());
    // The pinned screen writes its log again when it ends: the line is there, as one log entry.
    let shown = unpainted(&live.out);
    assert!(shown.contains(&format!("debaser: {line}\n")), "{shown}");
}

#[test]
fn status_shows_the_build_directorys_state_modified_files_missing_or_on_another_branch() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    let built = run(&mut w, &["build"]);
    assert_eq!(built.code, 0, "{}", built.all());
    let tree = tree_of(&w);
    write(&tree, &[("mine.txt", "tinkering\n")]);
    let modified = run(&mut w, &["status"]);
    assert!(
        header(&modified.out)[2].ends_with("  (1 modified file)"),
        "{}",
        modified.out
    );
    assert!(modified.out.contains("  modified: mine.txt"), "{}", modified.out);
    let json = json_of(&run(&mut w, &["status", "--json"]).out);
    assert_eq!(json["config"]["tree"]["modified"], json!(["mine.txt"]));
    git(&w, &tree, &["checkout", "-q", "--", "mine.txt"]);
    git(&w, &tree, &["switch", "-q", "-c", "other"]);
    let other = run(&mut w, &["status"]);
    assert!(
        header(&other.out)[2].ends_with("  (on other, not debaser)"),
        "{}",
        other.out
    );
    let json = json_of(&run(&mut w, &["status", "--json"]).out);
    assert_eq!(json["config"]["tree"]["exists"], json!(true));
    assert_eq!(json["config"]["tree"]["branch"], json!("other"));
    fs::remove_dir_all(&tree).unwrap();
    let missing = run(&mut w, &["status"]);
    assert!(header(&missing.out)[2].ends_with("  (missing)"), "{}", missing.out);
    let json = json_of(&run(&mut w, &["status", "--json"]).out);
    assert_eq!(json["config"]["tree"]["exists"], json!(false));
}

#[test]
fn status_in_place_says_so() {
    let mut w = world();
    configure_tree(&w, &[], Extra::list(json!({ "tree": "." })));
    let r = run(&mut w, &["status"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert_eq!(header(&r.out)[2], format!("build   {}  (in place)", w.clone.display()));
}

/// Spec 015, US1: one command shows every setting, its value and its source.
#[test]
fn config_shows_every_setting_with_its_value_and_whether_it_is_a_default() {
    let mut w = world();
    // No patch list yet: the command names the one that creates it.
    let missing = run(&mut w, &["config"]);
    assert_eq!(missing.code, 1, "{}", missing.all());
    assert!(
        missing
            .err
            .contains("no patch list yet; create one with debaser add <source>"),
        "{}",
        missing.all()
    );
    assert!(missing.out.is_empty(), "{}", missing.all());

    configure_tree(&w, &[], Extra::default());
    let r = run(&mut w, &["config"]);
    assert_eq!(r.code, 0, "{}", r.all());
    // No harness: the display says so and names the timeout and attempts defaults.
    assert!(r.out.contains("harness  no agent"), "{}", r.out);
    for (key, value) in [
        ("harness.timeout", "15m"),
        ("harness.attempts", "3"),
        ("harness.tasks", "(none)"),
    ] {
        let line = r
            .out
            .lines()
            .find(|l| l.contains(&format!("{key} {value}")))
            .unwrap_or_else(|| panic!("no {key} {value} in\n{}", r.out));
        assert!(line.trim_end().ends_with("default"), "{line}");
    }
    // The branch and rebase the bootstrap writes read as set.
    assert!(
        r.out
            .lines()
            .any(|l| l.starts_with("branch        ") && l.ends_with("set"))
    );
    assert!(
        r.out
            .lines()
            .any(|l| l.starts_with("publish       none") && l.ends_with("default"))
    );
    assert!(
        r.out
            .contains(&format!("patch list    {}/patches.json", dir_of(&w).display())),
        "{}",
        r.out
    );
    // Off a terminal the output carries no escape code.
    assert!(!r.out.contains('\u{1b}'), "{}", r.out);

    // A harness the file holds is marked set and shows the expanded call.
    edit_list(&w, |list| {
        list.insert("harness".into(), json!({ "kind": "claude" }));
    });
    let set = run(&mut w, &["config"]);
    assert_eq!(set.code, 0, "{}", set.all());
    assert!(
        set.out
            .lines()
            .any(|l| l.starts_with("harness.kind  claude") && l.ends_with("set")),
        "{}",
        set.out
    );
    assert!(
        set.out.contains("Follow the instructions in {prompt_file}"),
        "{}",
        set.out
    );
    assert!(
        set.out.contains("--allowedTools Read,Edit,Write,Grep,Glob"),
        "{}",
        set.out
    );
}

/// Spec 015, FR-002: a key-path prefix shows one subtree, an unknown one is refused.
#[test]
fn config_shows_one_subtree_and_refuses_a_prefix_that_names_no_setting() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    let harness = run(&mut w, &["config", "harness"]);
    assert_eq!(harness.code, 0, "{}", harness.all());
    assert!(harness.out.starts_with("harness  no agent"), "{}", harness.out);
    assert!(!harness.out.contains("branch"), "{}", harness.out);
    assert!(!harness.out.contains("patch list"), "{}", harness.out);

    let branch = run(&mut w, &["config", "branch"]);
    assert_eq!(branch.out.lines().count(), 1, "{}", branch.out);
    assert!(branch.out.starts_with("branch        debaser"), "{}", branch.out);

    let unknown = run(&mut w, &["config", "harness.timout"]);
    assert_eq!(unknown.code, 1, "{}", unknown.all());
    assert!(
        unknown
            .err
            .contains("no setting starts with \"harness.timout\"; known prefixes: harness, harness.tasks, publish"),
        "{}",
        unknown.all()
    );
}

/// Spec 015, US2: naming a known agent gives its built-in call; a custom
/// command wins and keeps the adapter; bad names and a bare plain are refused.
#[test]
fn config_set_chooses_an_agent_and_keeps_a_custom_command() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    let path = dir_of(&w).join("patches.json");
    let before = read(&path);

    // A plain agent has no built-in call: refused, the file unchanged.
    let plain = run(&mut w, &["config", "set", "harness.kind", "plain"]);
    assert_eq!(plain.code, 1, "{}", plain.all());
    assert!(
        plain
            .err
            .contains("harness.command is required when kind is plain"),
        "{}",
        plain.all()
    );
    assert_eq!(read(&path), before);
    // An unknown name is refused with the known ones.
    let unknown = run(&mut w, &["config", "set", "harness.kind", "nonsense"]);
    assert_eq!(unknown.code, 1, "{}", unknown.all());
    assert!(
        unknown.err.contains("claude, codex, pi, opencode, plain"),
        "{}",
        unknown.all()
    );
    assert_eq!(read(&path), before);

    // Every known agent shows its complete built-in call.
    for (kind, call) in [
        ("claude", "claude -p \"Follow the instructions in {prompt_file}\""),
        ("codex", "codex exec --sandbox workspace-write --skip-git-repo-check"),
        ("pi", "pi -p --tools read,edit,bash @{prompt_file}"),
        ("opencode", "opencode run --auto"),
    ] {
        let r = run(&mut w, &["config", "set", "harness.kind", kind]);
        assert_eq!(r.code, 0, "{}", r.all());
        assert!(r.out.contains(call), "{kind}: {}", r.out);
        assert_eq!(list_json(&w)["harness"]["kind"], json!(kind));
    }

    // A custom command is stored as the argv the shell line splits to.
    let custom = run(
        &mut w,
        &[
            "config",
            "set",
            "harness.command",
            "claude-private -p {prompt_file} --allowedTools Read,Edit",
        ],
    );
    assert_eq!(custom.code, 0, "{}", custom.all());
    assert_eq!(
        list_json(&w)["harness"]["command"],
        json!(["claude-private", "-p", "{prompt_file}", "--allowedTools", "Read,Edit"])
    );

    // Changing the kind keeps the command (it wins) and says so.
    let changed = run(&mut w, &["config", "set", "harness.kind", "codex"]);
    assert_eq!(changed.code, 0, "{}", changed.all());
    assert!(changed.out.contains("custom command is still set"), "{}", changed.out);
    assert_eq!(list_json(&w)["harness"]["kind"], json!("codex"));
    assert_eq!(
        list_json(&w)["harness"]["command"],
        json!(["claude-private", "-p", "{prompt_file}", "--allowedTools", "Read,Edit"])
    );
    // The display shows the custom call, not the profile's.
    let shown = run(&mut w, &["config"]);
    assert!(shown.out.contains("claude-private"), "{}", shown.out);

    // With no value, the kind rows list the profiles.
    let listed = run(&mut w, &["config", "set", "harness.kind"]);
    assert_eq!(listed.code, 0, "{}", listed.all());
    for line in ["claude", "codex", "pi", "opencode", "plain"] {
        assert!(listed.out.lines().any(|l| l.starts_with(line)), "{}", listed.out);
    }
    assert!(listed.out.contains("no built-in call"), "{}", listed.out);
}

#[test]
fn recipe_names_each_layer_s_source_built_in_the_committed_file_at_its_upstream_commit_and_the_local_override() {
    let mut w = world();
    let mut recipe = stub_recipe();
    recipe.steps.push(step("shared", &["true"]));
    upstream_moves(&mut w, &[(".debaser/recipe.toml", &recipe_text(&recipe, ""))]);
    configure_tree(&w, &[], Extra::default());
    // A project with a built-in recipe, so every kind of layer is present.
    edit_list(&w, |list| list["upstream"]["repo"] = json!("rtk-ai/rtk"));
    // Before the trust, the fetched repository recipe is shown as not used.
    let clone = w.clone.clone();
    git(&w, &clone, &["fetch", "-q", "upstream"]);
    let tip = git(&w, &clone, &["rev-parse", "--short=7", "upstream/main"]);
    let before = run(&mut w, &["recipe"]);
    assert_eq!(before.code, 0, "{}", before.all());
    assert_eq!(
        before.out.lines().last().unwrap(),
        format!(".debaser/recipe.toml at {tip} is not trusted and not used; `debaser trust` reviews it")
    );
    assert!(!before.out.lines().next().unwrap().contains("repo "), "{}", before.out);
    let untrusted = json_of(&run(&mut w, &["recipe", "--json"]).out);
    assert_eq!(untrusted["untrustedRepoRecipe"], ".debaser/recipe.toml");
    let trusted = run_with(&mut w, With::answers(&["y"]), &["trust"]);
    assert_eq!(trusted.code, 0, "{}", trusted.all());
    let sha = git(&w, &clone, &["rev-parse", "--short=7", "upstream/main"]);
    let dir = dir_of(&w).display().to_string();
    let shown = run(&mut w, &["recipe"]);
    assert_eq!(shown.code, 0, "{}", shown.all());
    assert_eq!(
        shown.out.lines().next().unwrap(),
        format!(
            "debaser recipe · base:rust-cargo (built-in) < project:rtk-ai/rtk (built-in) < repo .debaser/recipe.toml at upstream {sha} < local {dir}/recipe.toml"
        )
    );
    let doc = json_of(&run(&mut w, &["recipe", "--json"]).out);
    assert_eq!(
        doc["layerSources"],
        json!({
            "base:rust-cargo": { "kind": "built-in" },
            "project:rtk-ai/rtk": { "kind": "built-in" },
            format!("repo:.debaser/recipe.toml@{sha}"): { "kind": "repo", "path": ".debaser/recipe.toml", "commit": sha },
            "local": { "kind": "local", "path": format!("{dir}/recipe.toml") },
        })
    );
    assert_eq!(doc["untrustedRepoRecipe"], Value::Null);
    assert_eq!(doc["config"], json_of(&run(&mut w, &["list", "--json"]).out)["config"]);
}
