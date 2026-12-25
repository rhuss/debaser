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
    for (key, value) in [("  timeout", "15m"), ("  attempts", "3"), ("  tasks", "(none)")] {
        let line = r
            .out
            .lines()
            .find(|l| l.contains(&format!("{key:<14}{value}")))
            .unwrap_or_else(|| panic!("no {key} {value} in\n{}", r.out));
        assert!(line.trim_end().ends_with("default"), "{line}");
    }
    // The bootstrap's branch is the default, so it reads as one.
    assert!(
        r.out
            .lines()
            .any(|l| l.starts_with("branch        ") && l.ends_with("default"))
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
    // The default build directory is shown beside the main worktree, as written.
    assert!(r.out.contains("tree          ../clone-debaser"), "{}", r.out);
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
            .any(|l| l.starts_with("  kind        claude") && l.ends_with("set")),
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
    assert!(unknown.err.contains("known key paths: branch"), "{}", unknown.all());

    // Only one key path belongs to a read; anything else is a usage error.
    let extra = run(&mut w, &["config", "harness", "junk"]);
    assert_eq!(extra.code, 1, "{}", extra.all());
    assert!(extra.err.contains("unexpected junk"), "{}", extra.all());
    let extra_set = run(&mut w, &["config", "set", "harness.attempts", "2", "junk"]);
    assert_eq!(extra_set.code, 1, "{}", extra_set.all());
    assert!(extra_set.err.contains("unexpected junk"), "{}", extra_set.all());
    let extra_unset = run(&mut w, &["config", "unset", "harness.attempts", "junk"]);
    assert_eq!(extra_unset.code, 1, "{}", extra_unset.all());
    assert!(extra_unset.err.contains("unexpected junk"), "{}", extra_unset.all());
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
        plain.err.contains("harness.command is required when kind is plain"),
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
        ("pi", "pi -p --no-approve --tools read,edit,bash @{prompt_file}"),
        ("opencode", "opencode --standalone run --auto"),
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

/// Spec 015, US3: every editable setting sets and unsets, with old and new
/// shown and the default applying again.
#[test]
fn config_set_and_unset_change_one_setting_and_leave_the_rest_alone() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());

    let set = run(&mut w, &["config", "set", "base_recipe", "rust-cargo"]);
    assert_eq!(set.code, 0, "{}", set.all());
    assert!(set.out.contains("base_recipe") && set.out.contains("→"), "{}", set.out);
    assert_eq!(list_json(&w)["base_recipe"], json!("rust-cargo"));
    let unset = run(&mut w, &["config", "unset", "base_recipe"]);
    assert_eq!(unset.code, 0, "{}", unset.all());
    assert!(unset.out.contains("(default)"), "{}", unset.out);
    assert!(list_json(&w).get("base_recipe").is_none());
    // Clearing a value that was never set succeeds and says so.
    let again = run(&mut w, &["config", "unset", "base_recipe"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert!(again.out.contains("already the default"), "{}", again.out);

    for (key, value, expected) in [
        ("rebase", "conflicting", json!("conflicting")),
        ("tree", "../elsewhere", json!("../elsewhere")),
        ("branch", "integration", json!("integration")),
        ("harness.attempts", "5", json!(5)),
        ("harness.timeout", "10m", json!("10m")),
    ] {
        let r = run(&mut w, &["config", "set", key, value]);
        assert_eq!(r.code, 0, "{key}: {}", r.all());
        let stored = if key.starts_with("harness.") {
            list_json(&w)["harness"][key.trim_start_matches("harness.")].clone()
        } else {
            list_json(&w)[key].clone()
        };
        assert_eq!(stored, expected, "{key}");
        let u = run(&mut w, &["config", "unset", key]);
        assert_eq!(u.code, 0, "{key}: {}", u.all());
        assert!(u.out.contains("(default)"), "{key}: {}", u.out);
    }
    assert!(
        list_json(&w).get("harness").is_none(),
        "the emptied harness group is removed"
    );
    // The branch unset returns to the built-in default.
    assert_eq!(list_json(&w)["branch"], json!("debaser"));
    // Setting and clearing the branch both warn that it changes, and that
    // existing worktrees are not switched.
    let changed = run(&mut w, &["config", "set", "branch", "integration"]);
    let cleared = run(&mut w, &["config", "unset", "branch"]);
    for out in [&changed.out, &cleared.out] {
        assert!(
            out.contains("the integration branch changes; existing worktrees are not switched"),
            "{out}"
        );
        assert!(out.contains("switch the build worktree to the new branch"), "{out}");
    }
    // The command leaf alone answers even without an agent.
    let leaf = run(&mut w, &["config", "harness.command"]);
    assert!(leaf.out.starts_with("  command     none"), "{}", leaf.out);
    // Only the requested setting changed: the patch list still loads and the
    // bootstrap keys stay.
    assert_eq!(run(&mut w, &["config"]).code, 0);

    // A publish target starts with its branch; remote needs one.
    let refused = run(&mut w, &["config", "set", "publish.remote", "downstream"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(refused.err.contains("publish.branch"), "{}", refused.all());
    let created = run(&mut w, &["config", "set", "publish.branch", "release"]);
    assert_eq!(created.code, 0, "{}", created.all());
    let shown = run(&mut w, &["config"]);
    assert!(shown.out.contains("publish       origin/release"), "{}", shown.out);
    // A leaf prefix shows that leaf with its own source.
    let remote_leaf = run(&mut w, &["config", "publish.remote"]);
    assert!(remote_leaf.out.contains("origin"), "{}", remote_leaf.out);
    assert!(remote_leaf.out.trim_end().ends_with("default"), "{}", remote_leaf.out);
    let branch_leaf = run(&mut w, &["config", "publish.branch"]);
    assert!(branch_leaf.out.contains("release"), "{}", branch_leaf.out);
    assert!(branch_leaf.out.trim_end().ends_with("set"), "{}", branch_leaf.out);
    let remote = run(&mut w, &["config", "set", "publish.remote", "downstream"]);
    assert_eq!(remote.code, 0, "{}", remote.all());
    assert!(run(&mut w, &["config"]).out.contains("downstream/release"));
    // The branch is the target's anchor: it cannot go while an explicit
    // remote would silently go with it (FR-024, FR-025).
    let path = dir_of(&w).join("patches.json");
    let before = read(&path);
    let kept = run(&mut w, &["config", "unset", "publish.branch"]);
    assert_eq!(kept.code, 1, "{}", kept.all());
    assert!(kept.err.contains("unset publish.remote first"), "{}", kept.all());
    assert_eq!(read(&path), before);
    // With the remote cleared first, the last value removes the whole group.
    assert_eq!(run(&mut w, &["config", "unset", "publish.remote"]).code, 0);
    let removed = run(&mut w, &["config", "unset", "publish.branch"]);
    assert_eq!(removed.code, 0, "{}", removed.all());
    assert!(list_json(&w).get("publish").is_none());

    // Write safety: a command without a kind means plain; dropping it leaves
    // no agent and the file still loads.
    let command = run(&mut w, &["config", "set", "harness.command", "./fix"]);
    assert_eq!(command.code, 0, "{}", command.all());
    let profile = run(&mut w, &["config", "set", "harness.kind", "claude"]);
    assert_eq!(profile.code, 0, "{}", profile.all());
    let kind = run(&mut w, &["config", "unset", "harness.kind"]);
    assert_eq!(kind.code, 0, "{}", kind.all());
    assert!(kind.out.contains("command without a kind means plain"), "{}", kind.out);
    let shown = run(&mut w, &["config", "harness"]);
    assert!(shown.out.contains("  kind        plain"), "{}", shown.out);
    let no_agent = run(&mut w, &["config", "unset", "harness.command"]);
    assert_eq!(no_agent.code, 0, "{}", no_agent.all());
    assert!(run(&mut w, &["config"]).out.contains("harness  no agent"));
}

/// Spec 015, FR-005 to FR-008, FR-025: bad keys and values are refused with a
/// teaching message, the file is untouched, and a held lock refuses a write.
#[test]
fn config_refuses_bad_keys_values_and_a_held_lock_without_touching_the_file() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    let path = dir_of(&w).join("patches.json");
    let before = read(&path);
    for (args, expected) in [
        (
            vec!["config", "set", "upstream.repo", "acme/widget"],
            "belongs to debaser add",
        ),
        (vec!["config", "set", "version", "3"], "belongs to"),
        (vec!["config", "set", "harness.timout", "10m"], "unknown setting"),
        (
            vec!["config", "set", "harness.tasks.check.timeout", "10m"],
            "unknown setting",
        ),
        (
            vec!["config", "set", "harness.attempts", "0"],
            "harness.attempts must be a whole number, at least 1",
        ),
        (
            vec!["config", "set", "harness.attempts", "+3"],
            "harness.attempts must be a whole number, at least 1",
        ),
        (
            vec!["config", "set", "harness.timeout", "+5"],
            "harness.timeout must be a duration",
        ),
        (
            vec!["config", "set", "rebase", "sometimes"],
            "rebase must be one of all, conflicting, off",
        ),
        (
            vec!["config", "set", "harness.kind", "nonsense"],
            "claude, codex, pi, opencode, plain",
        ),
        (
            vec!["config", "set", "harness.command", "echo 'unterminated"],
            "single quote",
        ),
        (vec!["config", "set", "harness.command", "   "], "the command is empty"),
        // `--json` is a read flag: both writes refuse it before anything
        // runs, the profile listing included.
        (
            vec!["config", "set", "harness.timeout", "10m", "--json"],
            "config set and config unset take no --json",
        ),
        (vec!["config", "unset", "harness.timeout", "--json"], "take no --json"),
        (vec!["config", "set", "harness.kind", "--json"], "take no --json"),
    ] {
        let r = run(&mut w, &args);
        assert_eq!(r.code, 1, "{args:?}: {}", r.all());
        assert!(r.err.contains(expected), "{args:?}: {}", r.all());
        assert_eq!(read(&path), before, "{args:?} changed the file");
    }
    // A task's kind of plain with no command would not load: refused.
    let plain = run(&mut w, &["config", "set", "harness.tasks.check.kind", "plain"]);
    assert_eq!(plain.code, 1, "{}", plain.all());
    assert!(
        plain.err.contains("harness.tasks.check.command is required"),
        "{}",
        plain.all()
    );
    assert_eq!(read(&path), before);

    // The run lock refuses a write while another command holds it.
    let lock = dir_of(&w).join("lock");
    fs::write(
        &lock,
        format!(
            "{{\"pid\":{},\"command\":\"build\",\"startedAt\":\"2026-12-01T10:00:00.000Z\"}}\n",
            std::process::id()
        ),
    )
    .unwrap();
    let held = run(&mut w, &["config", "set", "harness.attempts", "5"]);
    assert_eq!(held.code, 1, "{}", held.all());
    assert!(
        held.err.contains("another debaser command is running"),
        "{}",
        held.all()
    );
    assert_eq!(read(&path), before);
    fs::remove_file(&lock).unwrap();
    // Reading still answers while a write would be refused.
    fs::write(
        &lock,
        format!(
            "{{\"pid\":{},\"command\":\"build\",\"startedAt\":\"2026-12-01T10:00:00.000Z\"}}\n",
            std::process::id()
        ),
    )
    .unwrap();
    assert_eq!(run(&mut w, &["config"]).code, 0);
    fs::remove_file(&lock).unwrap();
}

/// Spec 015, US4: the timeout takes durations, stores a bare number as
/// seconds, and refuses the old key by name.
#[test]
fn config_stores_and_shows_timeout_durations_and_refuses_the_old_key() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    let set = run(&mut w, &["config", "set", "harness.timeout", "10m"]);
    assert_eq!(set.code, 0, "{}", set.all());
    assert!(set.out.contains("15m → 10m"), "{}", set.out);
    assert_eq!(list_json(&w)["harness"]["timeout"], json!("10m"));
    let combined = run(&mut w, &["config", "set", "harness.timeout", "1h30m"]);
    assert_eq!(combined.code, 0, "{}", combined.all());
    assert!(combined.out.contains("→ 1h30m"), "{}", combined.out);
    assert_eq!(list_json(&w)["harness"]["timeout"], json!("1h30m"));
    let shown = run(&mut w, &["config"]);
    assert!(
        shown
            .out
            .lines()
            .any(|l| l.contains("  timeout     1h30m") && l.ends_with("set")),
        "{}",
        shown.out
    );
    // A bare number means whole seconds and is stored as a number.
    let bare = run(&mut w, &["config", "set", "harness.timeout", "90"]);
    assert_eq!(bare.code, 0, "{}", bare.all());
    assert_eq!(list_json(&w)["harness"]["timeout"], json!(90));
    let shown = run(&mut w, &["config"]);
    assert!(shown.out.contains("  timeout     90s"), "{}", shown.out);
    // Unsetting returns to the 15m default.
    let unset = run(&mut w, &["config", "unset", "harness.timeout"]);
    assert_eq!(unset.code, 0, "{}", unset.all());
    assert!(unset.out.contains("90s → 15m (default)"), "{}", unset.out);
    // Text that is not a duration is refused.
    let bad = run(&mut w, &["config", "set", "harness.timeout", "ten"]);
    assert_eq!(bad.code, 1, "{}", bad.all());
    assert!(bad.err.contains("must be a duration"), "{}", bad.all());

    // A list that still has the old key fails to load, naming the new one.
    edit_list(&w, |list| {
        list.insert("harness".into(), json!({ "command": ["h"], "timeout_seconds": 900 }));
    });
    let old = run(&mut w, &["config"]);
    assert_eq!(old.code, 1, "{}", old.all());
    assert!(
        old.err.contains("harness.timeout_seconds is now harness.timeout"),
        "{}",
        old.all()
    );
}

/// Spec 015, US5: `--json` is one document, whether or not the output is a
/// terminal, with every setting's value and source in display order.
#[test]
fn config_json_prints_every_setting_with_its_value_and_source() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    let r = run(&mut w, &["config", "--json"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let doc = json_of(&r.out);
    // The key order is the emitted document's: serde_json keeps a Map's
    // insertion order because the crate enables `preserve_order`
    // (crates/debaser/Cargo.toml), which these ordering checks rely on.
    let keys: Vec<&str> = doc.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys.first(), Some(&"branch"));
    assert_eq!(keys.last(), Some(&"harness.tasks"));
    assert_eq!(doc["branch"], json!({ "value": "debaser", "source": "default" }));
    assert_eq!(doc["base_recipe"], json!({ "value": "auto", "source": "default" }));
    assert!(
        doc["tree"]["value"].as_str().is_some_and(|t| t.ends_with("-debaser")),
        "{doc}"
    );
    assert_eq!(doc["harness.kind"], json!({ "value": null, "source": "default" }));
    assert_eq!(doc["harness.command"], json!({ "value": null, "source": "default" }));
    assert_eq!(doc["harness.timeout"], json!({ "value": "15m", "source": "default" }));
    assert_eq!(doc["harness.attempts"], json!({ "value": 3, "source": "default" }));
    assert_eq!(doc["harness.tasks"], json!({ "value": {}, "source": "default" }));

    // With a profile, the command is the expanded argv with source default.
    edit_list(&w, |list| {
        list.insert(
            "harness".into(),
            json!({ "kind": "claude", "timeout": "1h30m", "tasks": { "check": { "kind": "pi" } } }),
        );
    });
    let doc = json_of(&run(&mut w, &["config", "--json"]).out);
    assert_eq!(doc["harness.kind"], json!({ "value": "claude", "source": "set" }));
    assert_eq!(doc["harness.command"]["source"], json!("default"));
    assert_eq!(
        doc["harness.command"]["value"],
        json!([
            "claude",
            "-p",
            "Follow the instructions in {prompt_file}",
            "--allowedTools",
            "Read,Edit,Write,Grep,Glob",
            "--setting-sources",
            "user",
            "--strict-mcp-config"
        ])
    );
    assert_eq!(doc["harness.timeout"], json!({ "value": "1h30m", "source": "set" }));
    assert_eq!(
        doc["harness.tasks"]["value"]["check"]["command"],
        json!({
            "value": ["pi", "-p", "--no-approve", "--tools", "read,edit,bash", "@{prompt_file}"],
            "source": "default"
        })
    );

    // A prefix prints the same shape for the matching keys only, in either order.
    for args in [&["config", "--json", "harness"][..], &["config", "harness", "--json"]] {
        let r = run(&mut w, args);
        assert_eq!(r.code, 0, "{args:?}: {}", r.all());
        let doc = json_of(&r.out);
        assert!(doc.get("branch").is_none(), "{args:?}: {}", r.out);
        assert!(doc.get("harness.kind").is_some(), "{args:?}: {}", r.out);
        assert!(doc.get("harness.timeout").is_some(), "{args:?}: {}", r.out);
    }
    // The JSON is the same on a terminal as piped.
    let tty = run_with(&mut w, With::live(), &["config", "--json"]);
    assert_eq!(tty.code, 0, "{}", tty.all());
    assert_eq!(json_of(&unpainted(&tty.out))["harness.kind"]["value"], json!("claude"));
}

/// Spec 015, FR-002, FR-006, FR-013, FR-015, FR-020: task-level kind rules
/// match the top level, a plain agent gets no availability warning, and a
/// leaf prefix shows only its row.
#[test]
fn config_warns_at_task_level_and_shows_the_effective_defaults() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());

    // A leaf prefix shows only that leaf, not the section header.
    let timeout = run(&mut w, &["config", "harness.timeout"]);
    assert_eq!(timeout.code, 0, "{}", timeout.all());
    assert!(timeout.out.contains("  timeout     15m"), "{}", timeout.out);
    assert!(!timeout.out.contains("no agent"), "{}", timeout.out);
    assert!(!timeout.out.contains("harness"), "{}", timeout.out);

    // A task kind change keeps its command and says so; unsetting the kind
    // leaves a command that means plain, also at task level.
    assert_eq!(
        run(&mut w, &["config", "set", "harness.tasks.check.command", "./fix"]).code,
        0
    );
    let kind = run(&mut w, &["config", "set", "harness.tasks.check.kind", "pi"]);
    assert_eq!(kind.code, 0, "{}", kind.all());
    assert!(kind.out.contains("custom command is still set"), "{}", kind.out);
    let unset = run(&mut w, &["config", "unset", "harness.tasks.check.kind"]);
    assert_eq!(unset.code, 0, "{}", unset.all());
    assert!(
        unset.out.contains("command without a kind means plain"),
        "{}",
        unset.out
    );
    assert_eq!(
        list_json(&w)["harness"]["tasks"]["check"],
        json!({ "command": ["./fix"] })
    );

    // `plain` with a command is legal and has no executable to find.
    assert_eq!(run(&mut w, &["config", "set", "harness.command", "./fix"]).code, 0);
    let plain = run(&mut w, &["config", "set", "harness.kind", "plain"]);
    assert_eq!(plain.code, 0, "{}", plain.all());
    assert!(!plain.out.contains("plain is not on PATH"), "{}", plain.out);

    // Unsetting tree names the effective default, not `(none)`.
    assert_eq!(run(&mut w, &["config", "set", "tree", "../elsewhere"]).code, 0);
    let tree = run(&mut w, &["config", "unset", "tree"]);
    assert_eq!(tree.code, 0, "{}", tree.all());
    assert!(tree.out.contains("../clone-debaser"), "{}", tree.out);
    assert!(tree.out.contains("(default)"), "{}", tree.out);

    // The branch unset returns to the default once; a second one says so.
    assert_eq!(run(&mut w, &["config", "set", "branch", "integration"]).code, 0);
    assert_eq!(run(&mut w, &["config", "unset", "branch"]).code, 0);
    let again = run(&mut w, &["config", "unset", "branch"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert!(again.out.contains("already the default"), "{}", again.out);
}

/// Spec 015, settings table: a task without an entry inherits the top-level
/// harness, so a task override's change line names the inherited value, not
/// `(none)`, both when the first override arrives and when the last one goes.
#[test]
fn config_names_the_inherited_top_level_agent_when_a_task_override_changes() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    assert_eq!(run(&mut w, &["config", "set", "harness.kind", "claude"]).code, 0);
    // Setting the first override: the old value is the inherited claude.
    let set = run(&mut w, &["config", "set", "harness.tasks.check.kind", "pi"]);
    assert_eq!(set.code, 0, "{}", set.all());
    assert!(set.out.contains("harness.tasks.check.kind  claude → pi"), "{}", set.out);
    assert!(
        set.out.contains("pi -p --no-approve --tools read,edit,bash"),
        "{}",
        set.out
    );
    // Clearing the last leaf: the new value is the inherited claude again,
    // and the task entry itself is gone.
    let unset = run(&mut w, &["config", "unset", "harness.tasks.check.kind"]);
    assert_eq!(unset.code, 0, "{}", unset.all());
    assert!(
        unset.out.contains("harness.tasks.check.kind  pi → claude (default)"),
        "{}",
        unset.out
    );
    assert!(
        list_json(&w)["harness"].get("tasks").is_none(),
        "{}",
        list_json(&w)["harness"].to_string()
    );
    // Without a top-level agent there is nothing to inherit, so the change
    // line still names `(none)`.
    assert_eq!(
        run(&mut w, &["config", "set", "harness.tasks.check.kind", "pi"]).code,
        0
    );
    assert_eq!(run(&mut w, &["config", "unset", "harness.kind"]).code, 0);
    let no_top = run(&mut w, &["config", "unset", "harness.tasks.check.kind"]);
    assert_eq!(no_top.code, 0, "{}", no_top.all());
    assert!(
        no_top.out.contains("harness.tasks.check.kind  pi → (none) (default)"),
        "{}",
        no_top.out
    );
}

/// Spec 015, quickstart: the documented sequence holds end to end, including
/// a plain agent that runs the custom command it still has.
#[test]
fn the_quickstart_sequence_holds_end_to_end() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    assert!(run(&mut w, &["config"]).out.contains("harness  no agent"));
    assert_eq!(run(&mut w, &["config", "set", "harness.kind", "claude"]).code, 0);
    assert!(
        run(&mut w, &["config"])
            .out
            .contains("--allowedTools Read,Edit,Write,Grep,Glob")
    );
    assert_eq!(
        run(
            &mut w,
            &[
                "config",
                "set",
                "harness.command",
                "claude-private -p {prompt_file} --allowedTools Read,Edit",
            ],
        )
        .code,
        0
    );
    let codex = run(&mut w, &["config", "set", "harness.kind", "codex"]);
    assert_eq!(codex.code, 0, "{}", codex.all());
    assert!(codex.out.contains("custom command is still set"));
    let plain = run(&mut w, &["config", "set", "harness.kind", "plain"]);
    assert_eq!(plain.code, 0, "{}", plain.all());
    let path = dir_of(&w).join("patches.json");
    let before = read(&path);
    let refused = run(&mut w, &["config", "unset", "harness.command"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused.err.contains("harness.command is required when kind is plain"),
        "{}",
        refused.all()
    );
    assert_eq!(read(&path), before);
    assert_eq!(run(&mut w, &["config", "set", "harness.timeout", "10m"]).code, 0);
    assert_eq!(run(&mut w, &["config", "set", "harness.timeout", "1h30m"]).code, 0);
    let json = json_of(&run(&mut w, &["config", "--json"]).out);
    assert_eq!(json["harness.timeout"]["value"], json!("1h30m"));
    assert_eq!(run(&mut w, &["config", "set", "harness.timeout", "ten"]).code, 1);
    // The plain agent still runs the custom command; clearing the kind leaves
    // the command, and clearing the command is then legal.
    assert_eq!(run(&mut w, &["config", "unset", "harness.kind"]).code, 0);
    assert!(run(&mut w, &["config", "harness"]).out.contains("  kind        plain"));
    let no_agent = run(&mut w, &["config", "unset", "harness.command"]);
    assert_eq!(no_agent.code, 0, "{}", no_agent.all());
    assert!(run(&mut w, &["config"]).out.contains("harness  no agent"));
    assert_eq!(run(&mut w, &["config"]).code, 0, "the file still loads");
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

/// Spec 015, US3.7, FR-019, FR-020: a missing agent is saved with a warning,
/// a found one without, and the profile list says which is which. PATH is
/// narrowed so the host's own agents do not decide the outcome.
#[test]
fn config_warns_about_an_agent_that_is_not_on_path_and_lists_availability() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    let bin = w.root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    // Only git besides the fixtures: no host directory that might hold an agent.
    let tools = w.root.join("tools");
    fs::create_dir_all(&tools).unwrap();
    let git = String::from_utf8(
        std::process::Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    std::os::unix::fs::symlink(git.trim(), tools.join("git")).unwrap();
    let narrow = |bin: &std::path::Path| With {
        env: vec![("PATH".into(), format!("{}:{}", bin.display(), tools.display()))],
        ..With::default()
    };
    let missing = run_with(&mut w, narrow(&bin), &["config", "set", "harness.kind", "codex"]);
    assert_eq!(missing.code, 0, "{}", missing.all());
    assert!(
        missing
            .out
            .contains("warning: codex is not on PATH; the value is saved"),
        "{}",
        missing.out
    );
    assert_eq!(list_json(&w)["harness"]["kind"], json!("codex"));

    let claude = bin.join("claude");
    fs::write(&claude, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(
        &claude,
        <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755),
    )
    .unwrap();
    let found = run_with(&mut w, narrow(&bin), &["config", "set", "harness.kind", "claude"]);
    assert_eq!(found.code, 0, "{}", found.all());
    assert!(!found.out.contains("not on PATH"), "{}", found.out);

    let listed = run_with(&mut w, narrow(&bin), &["config", "set", "harness.kind"]);
    let line = |name: &str| {
        listed
            .out
            .lines()
            .find(|l| l.starts_with(name))
            .unwrap_or_else(|| panic!("{name}: {}", listed.out))
            .trim_end()
            .to_string()
    };
    assert!(line("claude").ends_with("available"), "{}", listed.out);
    assert!(line("codex").ends_with("not on PATH"), "{}", listed.out);
    assert!(line("plain").ends_with("no built-in call"), "{}", listed.out);

    // A custom command replaces the executable: no warning for the kind.
    assert_eq!(
        run(&mut w, &["config", "set", "harness.command", "my-agent -p"]).code,
        0
    );
    let custom = run_with(&mut w, narrow(&bin), &["config", "set", "harness.kind", "codex"]);
    assert_eq!(custom.code, 0, "{}", custom.all());
    assert!(!custom.out.contains("not on PATH"), "{}", custom.out);
    assert!(custom.out.contains("a custom command is still set"), "{}", custom.out);
}

/// Spec 015, US1.2, FR-002, FR-024: a custom command reads as set and the
/// expanded call as a default; a task leaf answers with its own value and
/// source; a write leaves every other key of the file alone.
#[test]
fn config_marks_sources_shows_task_leaves_and_changes_nothing_else() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    let command_row = |out: &str| {
        out.lines()
            .skip_while(|l| !l.starts_with("  command"))
            .take_while(|l| l.starts_with("  command") || l.starts_with("      "))
            .last()
            .unwrap_or_else(|| panic!("{out}"))
            .trim_end()
            .to_string()
    };
    run(&mut w, &["config", "set", "harness.kind", "claude"]);
    let builtin = run(&mut w, &["config", "harness"]);
    assert!(builtin.out.contains("--allowedTools"), "{}", builtin.out);
    assert!(command_row(&builtin.out).ends_with("default"), "{}", builtin.out);
    run(&mut w, &["config", "set", "harness.command", "my-agent -p"]);
    let custom = run(&mut w, &["config", "harness"]);
    assert!(custom.out.contains("  command     my-agent -p"), "{}", custom.out);
    assert!(command_row(&custom.out).ends_with("set"), "{}", custom.out);
    assert_eq!(
        json_of(&run(&mut w, &["config", "--json"]).out)["harness.command"]["source"],
        json!("set")
    );

    // A task leaf shows that leaf, with the profile's call as a default.
    run(&mut w, &["config", "set", "harness.tasks.check.kind", "pi"]);
    let kind = run(&mut w, &["config", "harness.tasks.check.kind"]);
    assert!(kind.out.starts_with("  check.kind"), "{}", kind.out);
    assert!(kind.out.contains(" pi "), "{}", kind.out);
    assert!(kind.out.trim_end().ends_with("set"), "{}", kind.out);
    let call = run(&mut w, &["config", "harness.tasks.check.command"]);
    assert!(
        call.out
            .contains("pi -p --no-approve --tools read,edit,bash @{prompt_file}"),
        "{}",
        call.out
    );
    assert!(call.out.trim_end().ends_with("default"), "{}", call.out);
    // A task without an entry answers, rather than printing nothing.
    let none = run(&mut w, &["config", "harness.tasks.conflict"]);
    assert_eq!(none.code, 0, "{}", none.all());
    assert!(none.out.contains("(none)"), "{}", none.out);

    // FR-024: a write changes its own key and nothing else in the file.
    run(&mut w, &["config", "set", "publish.branch", "release"]);
    let before = list_json(&w);
    assert_eq!(run(&mut w, &["config", "set", "harness.attempts", "5"]).code, 0);
    let mut after = list_json(&w);
    assert_eq!(after["harness"]["attempts"], json!(5));
    after["harness"].as_object_mut().unwrap().remove("attempts");
    assert_eq!(after, before);

    // Values from the file reach the terminal as text, never as escape codes.
    edit_list(&w, |doc| {
        doc.insert("tree".into(), json!("../a\u{1b}[31mb"));
    });
    let shown = run(&mut w, &["config", "tree"]);
    assert!(!shown.out.contains('\u{1b}'), "{:?}", shown.out);
    assert!(shown.out.contains("../a[31mb"), "{:?}", shown.out);
    let changed = run(&mut w, &["config", "set", "tree", "../plain"]);
    assert!(!changed.out.contains('\u{1b}'), "{:?}", changed.out);
    assert!(changed.out.contains("../a[31mb → ../plain"), "{:?}", changed.out);

    // The old timeout key is refused by its new name on the command line too.
    let old = run(&mut w, &["config", "set", "harness.timeout_seconds", "900"]);
    assert_eq!(old.code, 1, "{}", old.all());
    assert!(old.err.contains("is now harness.timeout"), "{}", old.all());
    // An unknown key is refused as unknown even without a value.
    let unknown = run(&mut w, &["config", "set", "harness.timout"]);
    assert!(unknown.err.contains("unknown setting"), "{}", unknown.all());
}

/// Spec 015, FR-007, FR-025, and spec 009 FR-006: a publish target is checked
/// by where it goes, as the publish preflight checks it, the integration
/// branch does not change under a stopped run, and a target a stopped run
/// asked to publish stays bound to its saved consent.
#[test]
fn config_refuses_publish_collisions_and_a_branch_change_while_a_run_is_stopped() {
    let mut w = world();
    conflicting(&mut w);
    configure_tree(&w, &["left", "right"], Extra::default());
    let path = dir_of(&w).join("patches.json");

    // origin/debaser is the integration branch `--push` force-pushes.
    let before = read(&path);
    let refused = run(&mut w, &["config", "set", "publish.branch", "debaser"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(refused.err.contains("is the integration branch"), "{}", refused.all());
    assert!(refused.err.contains("then publish.remote"), "{}", refused.all());
    assert_eq!(read(&path), before);
    // Moving the integration branch onto an existing publish branch is refused too.
    assert_eq!(run(&mut w, &["config", "set", "publish.branch", "release"]).code, 0);
    let before = read(&path);
    let onto = run(&mut w, &["config", "set", "branch", "release"]);
    assert_eq!(onto.code, 1, "{}", onto.all());
    assert!(onto.err.contains("is the integration branch"), "{}", onto.all());
    assert_eq!(read(&path), before);
    assert_eq!(run(&mut w, &["config", "unset", "publish.branch"]).code, 0);

    // A build that stops keeps its integration branch until it is finished.
    let stopped = run(&mut w, &["build"]);
    assert_ne!(stopped.code, 0, "{}", stopped.all());
    let before = read(&path);
    for args in [
        vec!["config", "set", "branch", "integration"],
        vec!["config", "unset", "branch"],
    ] {
        let r = run(&mut w, &args);
        assert_eq!(r.code, 1, "{args:?}: {}", r.all());
        assert!(
            r.err.contains("a run is stopped or in progress"),
            "{args:?}: {}",
            r.all()
        );
        assert_eq!(read(&path), before, "{args:?}");
    }
    // Other settings still change while the run is stopped.
    assert_eq!(run(&mut w, &["config", "set", "harness.attempts", "2"]).code, 0);
    // A publish target the stopped run did not ask to publish still changes:
    // the publish question at `continue` names the target it would publish to.
    assert_eq!(run(&mut w, &["config", "set", "publish.branch", "release"]).code, 0);
    assert_eq!(run(&mut w, &["rollback"]).code, 0);

    // A run stopped with --publish keeps the target its consent named: the
    // saved consent must not publish to a changed one (spec 009, FR-006).
    let stopped = run(&mut w, &["build", "--publish"]);
    assert_eq!(stopped.code, 2, "{}", stopped.all());
    assert!(
        state(&w).unwrap().publish.expect("the choice is kept").requested,
        "{}",
        stopped.all()
    );
    let before = read(&path);
    for args in [
        vec!["config", "set", "publish.branch", "preview"],
        vec!["config", "set", "publish.remote", "origin"],
        vec!["config", "unset", "publish.branch"],
        vec!["config", "unset", "publish.remote"],
    ] {
        let r = run(&mut w, &args);
        assert_eq!(r.code, 1, "{args:?}: {}", r.all());
        assert!(
            r.err.contains("a run is stopped or in progress"),
            "{args:?}: {}",
            r.all()
        );
        assert_eq!(read(&path), before, "{args:?}");
    }
}

/// A branch change must not take over refs the repository already has: `build`
/// resets `<branch>` and `finish` replaces `<branch>-prev`, so a name whose
/// refs hold commits the upstream does not have is refused without touching
/// the patch list. The current branch's own refs, and a ref the upstream
/// already contains, are fine to keep using.
#[test]
fn config_refuses_a_branch_change_onto_existing_refs_with_local_commits() {
    let mut w = world();
    conflicting(&mut w);
    configure_tree(&w, &["left", "right"], Extra::default());
    let path = dir_of(&w).join("patches.json");

    // A local-only commit in the backup slot of the new name is refused.
    branch(&mut w, "release-prev", &[("own.txt", "mine\n")]);
    let before = read(&path);
    let refused = run(&mut w, &["config", "set", "branch", "release"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused
            .err
            .contains("release-prev already holds commits the upstream does not have"),
        "{}",
        refused.all()
    );
    assert_eq!(read(&path), before);

    // The branch itself counts too.
    branch(&mut w, "preview", &[("own.txt", "mine\n")]);
    let refused = run(&mut w, &["config", "set", "branch", "preview"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused.err.contains("preview already holds commits"),
        "{}",
        refused.all()
    );
    assert_eq!(read(&path), before);

    // A ref at a commit the upstream already contains loses nothing: fine.
    git(&w, &w.clone, &["branch", "fork-main", "upstream/main"]);
    assert_eq!(run(&mut w, &["config", "set", "branch", "fork-main"]).code, 0);

    // The name debaser runs under now is its own, even with local commits:
    // setting it again keeps working.
    branch(&mut w, "fork-main-prev", &[("own.txt", "mine\n")]);
    assert_eq!(run(&mut w, &["config", "set", "branch", "fork-main"]).code, 0);

    // Unsetting restores the default name, which gets the same check.
    branch(&mut w, "debaser-prev", &[("own.txt", "mine\n")]);
    let before = read(&path);
    let refused = run(&mut w, &["config", "unset", "branch"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused
            .err
            .contains("debaser-prev already holds commits the upstream does not have"),
        "{}",
        refused.all()
    );
    assert_eq!(read(&path), before);
    // With the ref out of the way, the unset works.
    git(&w, &w.clone, &["branch", "-q", "-D", "debaser-prev"]);
    assert_eq!(run(&mut w, &["config", "unset", "branch"]).code, 0);
}

/// Without the upstream's remote-tracking ref the takeover guard cannot tell
/// what an existing ref holds: the change is refused as unknowable rather
/// than risked, and fetching the upstream lets it be re-evaluated.
#[test]
fn config_refuses_a_branch_change_onto_existing_refs_without_an_upstream_tracking_ref() {
    let mut w = world();
    conflicting(&mut w);
    configure_tree(&w, &["left", "right"], Extra::default());
    let path = dir_of(&w).join("patches.json");
    // Both refs of the new name exist and hold local-only commits, and the
    // upstream's tracking ref never resolved (a clone that has not fetched).
    branch(&mut w, "release", &[("own.txt", "mine\n")]);
    branch(&mut w, "release-prev", &[("own.txt", "mine\n")]);
    git(&w, &w.clone, &["update-ref", "-d", "refs/remotes/upstream/main"]);
    let before = read(&path);
    let set = run(&mut w, &["config", "set", "branch", "release"]);
    assert_eq!(set.code, 1, "{}", set.all());
    assert!(
        set.err
            .contains("release exists and the upstream's tracking ref refs/remotes/upstream/main does not"),
        "{}",
        set.all()
    );
    assert!(
        set.err.contains("no comparison against the upstream was possible"),
        "{}",
        set.all()
    );
    assert!(
        set.err
            .contains("fetching the upstream lets the change be re-evaluated"),
        "{}",
        set.all()
    );
    assert_eq!(read(&path), before);
    // A ref that does not exist takes the name without a comparison.
    assert_eq!(run(&mut w, &["config", "set", "branch", "fresh"]).code, 0);
}

/// Upstream's main with a commit on top that a later force push drops, and
/// the clone still tracking it: the dropped commit, which only the stale
/// remote-tracking ref holds.
fn upstream_drops_a_commit(w: &mut World) -> String {
    let dropped = upstream_moves(w, &[("dropped.txt", "once upstream\n")]);
    git(w, &w.clone, &["fetch", "-q", "upstream"]);
    assert_eq!(git(w, &w.clone, &["rev-parse", "upstream/main"]), dropped);
    let upstream = w.github.join("acme/widget.git");
    git(
        w,
        &upstream,
        &["update-ref", "refs/heads/main", &format!("{dropped}~1")],
    );
    dropped
}

/// The takeover guard compares with the remote-tracking ref, which can be
/// stale: the build compares again with the upstream it fetched, before it
/// resets the branch or replaces its backup (issue #26).
#[test]
fn a_build_keeps_the_refs_of_a_new_branch_name_the_fetched_upstream_no_longer_contains() {
    for name in ["release-prev", "release"] {
        let mut w = world();
        branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
        configure_tree(&w, &["mine"], Extra::default());
        let dropped = upstream_drops_a_commit(&mut w);
        git(&w, &w.clone, &["branch", name, &dropped]);
        // The stale tracking ref still contains the commit, so the change is accepted.
        let set = run(&mut w, &["config", "set", "branch", "release"]);
        assert_eq!(set.code, 0, "{}", set.all());

        // Every build refuses, not only the first one.
        for _ in 0..2 {
            let built = run(&mut w, &["build"]);
            assert_eq!(built.code, 1, "{name}: {}", built.all());
            assert!(
                built
                    .err
                    .contains(&format!("{name} holds commits the fetched upstream does not have")),
                "{name}: {}",
                built.all()
            );
            assert_eq!(git(&w, &w.clone, &["rev-parse", name]), dropped);
            assert!(state(&w).is_none(), "{name}: the refused build left a run behind");
        }

        // With the commits under another name, the build goes ahead, and the
        // next one replaces the backup debaser made itself.
        git(&w, &w.clone, &["branch", "-m", name, "kept"]);
        for _ in 0..2 {
            let built = run(&mut w, &["build"]);
            assert_eq!(built.code, 0, "{name}: {}", built.all());
        }
        assert_eq!(git(&w, &w.clone, &["rev-parse", "kept"]), dropped);
        assert!(try_git(&w, &w.clone, &["rev-parse", "--verify", "release-prev"]).is_some());
    }
}

/// Under a pin the build goes ahead without the tracked branch, but a ref
/// taken over cannot be compared with an upstream that does not answer.
#[test]
fn a_pinned_build_keeps_the_refs_of_a_new_branch_name_while_upstream_is_unreachable() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    let base = git(&w, &w.clone, &["rev-parse", "upstream/main"]);
    let pinned = run(&mut w, &["pin", &base]);
    assert_eq!(pinned.code, 0, "{}", pinned.all());
    let dropped = upstream_drops_a_commit(&mut w);
    git(&w, &w.clone, &["branch", "release-prev", &dropped]);
    assert_eq!(run(&mut w, &["config", "set", "branch", "release"]).code, 0);
    let upstream = w.github.join("acme/widget.git");
    let away = w.github.join("acme/away.git");
    fs::rename(&upstream, &away).unwrap();
    let built = run(&mut w, &["build"]);
    assert_eq!(built.code, 1, "{}", built.all());
    assert!(
        built.err.contains("cannot compare release-prev with the upstream"),
        "{}",
        built.all()
    );
    assert_eq!(git(&w, &w.clone, &["rev-parse", "release-prev"]), dropped);
    // Upstream is back and no longer has the commit: refused under the pin too.
    fs::rename(&away, &upstream).unwrap();
    let built = run(&mut w, &["build"]);
    assert_eq!(built.code, 1, "{}", built.all());
    assert!(
        built
            .err
            .contains("release-prev holds commits the fetched upstream does not have"),
        "{}",
        built.all()
    );
    assert_eq!(git(&w, &w.clone, &["rev-parse", "release-prev"]), dropped);
}

/// The first build moves the branch it took over into the backup, so the next
/// one compares that backup too: upstream can drop its commits in between.
#[test]
fn the_backup_a_first_build_makes_of_a_taken_over_branch_is_compared_by_the_next_build() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    let theirs = upstream_moves(&mut w, &[("theirs.txt", "once upstream\n")]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    git(&w, &w.clone, &["branch", "release", &theirs]);
    assert_eq!(run(&mut w, &["config", "set", "branch", "release"]).code, 0);
    let first = run(&mut w, &["build"]);
    assert_eq!(first.code, 0, "{}", first.all());
    assert_eq!(git(&w, &w.clone, &["rev-parse", "release-prev"]), theirs);

    let upstream = w.github.join("acme/widget.git");
    git(
        &w,
        &upstream,
        &["update-ref", "refs/heads/main", &format!("{theirs}~1")],
    );
    let second = run(&mut w, &["build"]);
    assert_eq!(second.code, 1, "{}", second.all());
    assert!(second.err.contains("release-prev holds commits"), "{}", second.all());
    assert_eq!(git(&w, &w.clone, &["rev-parse", "release-prev"]), theirs);
    // Renamed as the message says, builds go on, over debaser's own backups.
    git(&w, &w.clone, &["branch", "-m", "release-prev", "kept"]);
    for _ in 0..3 {
        let built = run(&mut w, &["build"]);
        assert_eq!(built.code, 0, "{}", built.all());
    }
}

/// Without a finished build, `<branch>-prev` is not debaser's backup but the
/// user's own ref: a rollback to it would drop the commits of the branch (issue #27).
#[test]
fn rollback_keeps_a_taken_over_branch_no_build_has_finished_on() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    let before = git(&w, &w.clone, &["rev-parse", "upstream/main"]);
    let theirs = upstream_moves(&mut w, &[("theirs.txt", "theirs\n")]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    git(&w, &w.clone, &["branch", "release", &theirs]);
    git(&w, &w.clone, &["branch", "release-prev", &before]);
    assert_eq!(run(&mut w, &["config", "set", "branch", "release"]).code, 0);
    let refs = git(&w, &w.clone, &["for-each-ref"]);
    let worktrees = git(&w, &w.clone, &["worktree", "list"]);
    for _ in 0..2 {
        let back = run(&mut w, &["rollback"]);
        assert_eq!(back.code, 1, "{}", back.all());
        assert!(
            back.err.contains("no build has finished on release yet"),
            "{}",
            back.all()
        );
        assert_eq!(git(&w, &w.clone, &["for-each-ref"]), refs);
        assert_eq!(git(&w, &w.clone, &["worktree", "list"]), worktrees);
        assert!(state(&w).is_none());
    }
}

/// The first finished build makes the branch it took over the backup, whose
/// mark stays: a rollback brings the user's own branch back (issue #27).
#[test]
fn rollback_after_the_first_build_on_a_taken_over_branch_brings_it_back() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    let theirs = git(&w, &w.clone, &["rev-parse", "upstream/main"]);
    git(&w, &w.clone, &["branch", "release", &theirs]);
    git(&w, &w.clone, &["branch", "release-prev", &theirs]);
    assert_eq!(run(&mut w, &["config", "set", "branch", "release"]).code, 0);
    let built = run(&mut w, &["build"]);
    assert_eq!(built.code, 0, "{}", built.all());
    assert_ne!(git(&w, &w.clone, &["rev-parse", "release"]), theirs);
    let marks = git(
        &w,
        &w.clone,
        &["for-each-ref", "--format=%(refname)", "refs/debaser/taken_over/"],
    );
    assert_eq!(marks, "refs/debaser/taken_over/release-prev");
    let back = run(&mut w, &["rollback"]);
    assert_eq!(back.code, 0, "{}", back.all());
    assert_eq!(git(&w, &w.clone, &["rev-parse", "release"]), theirs);
}

/// A mark a finished build left behind (an older version knows none) must not
/// make the builds after it refuse debaser's own branch.
#[test]
fn a_mark_left_behind_does_not_refuse_debasers_own_builds() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    git(&w, &w.clone, &["branch", "release", "upstream/main"]);
    assert_eq!(run(&mut w, &["config", "set", "branch", "release"]).code, 0);
    let marked = "refs/debaser/taken_over/release";
    let commit = git(&w, &w.clone, &["rev-parse", marked]);
    for _ in 0..3 {
        let built = run(&mut w, &["build"]);
        assert_eq!(built.code, 0, "{}", built.all());
        git(&w, &w.clone, &["update-ref", marked, &commit]);
        git(&w, &w.clone, &["update-ref", &format!("{marked}-prev"), &commit]);
    }
}

/// Upstream can move between the comparison before the build directory is
/// prepared and the run's own fetch: the run compares with what it fetched.
#[test]
fn a_build_compares_taken_over_refs_with_the_upstream_the_run_fetched() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_tree(&w, &["mine"], Extra::default());
    let theirs = upstream_moves(&mut w, &[("theirs.txt", "once upstream\n")]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    git(&w, &w.clone, &["branch", "release-prev", &theirs]);
    assert_eq!(run(&mut w, &["config", "set", "branch", "release"]).code, 0);
    upstream_moves(&mut w, &[("newer.txt", "newer\n")]);
    // Upstream drops the commit as soon as the first fetch updated the tracking ref.
    let hook = w.clone.join(".git/hooks/reference-transaction");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\n[ \"$1\" = committed ] && grep -q refs/remotes/upstream/main || exit 0\nrm -f \"$0\"\n\
             unset GIT_DIR GIT_WORK_TREE\ngit -C '{}' update-ref refs/heads/main {theirs}~1\n",
            w.github.join("acme/widget.git").display()
        ),
    )
    .unwrap();
    fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let built = run(&mut w, &["build"]);
    assert!(!hook.exists(), "the hook ran: {}", built.all());
    assert_eq!(built.code, 1, "{}", built.all());
    assert!(built.err.contains("release-prev holds commits"), "{}", built.all());
    assert_eq!(git(&w, &w.clone, &["rev-parse", "release-prev"]), theirs);
}

/// Several writers that find a lock left by a dead process: each one either
/// has its edit in the file or was refused, none loses it (issue #24).
#[test]
fn concurrent_config_writers_after_a_stale_lock_lose_no_accepted_edit() {
    let w = world();
    let edits = [
        ("harness.attempts", "4"),
        ("harness.timeout", "20m"),
        ("tree", "../elsewhere"),
        ("rebase", "conflicting"),
    ];
    let mut ended = std::process::Command::new("true").spawn().unwrap();
    ended.wait().unwrap();
    let stale = format!(
        "{{\"pid\":{},\"command\":\"build\",\"startedAt\":\"2026-12-01T10:00:00.000Z\"}}\n",
        ended.id()
    );
    let program = std::path::PathBuf::from(env!("CARGO_BIN_EXE_debaser"));
    for _ in 0..25 {
        configure_tree(&w, &[], Extra::default());
        fs::write(dir_of(&w).join("lock"), &stale).unwrap();
        let outcomes: Vec<_> = std::thread::scope(|s| {
            let runs: Vec<_> = edits
                .iter()
                .map(|(key, value)| {
                    let (w, program) = (&w, &program);
                    s.spawn(move || {
                        let inv = crate::support::world::Invocation::new(&["config", "set", key, value]);
                        w.run(program, &inv).unwrap()
                    })
                })
                .collect();
            runs.into_iter().map(|r| r.join().unwrap()).collect()
        });
        let list = json_of(&read(dir_of(&w).join("patches.json")));
        let mut accepted = 0;
        for ((key, value), outcome) in edits.iter().zip(&outcomes) {
            let err = String::from_utf8_lossy(&outcome.stderr);
            if outcome.status != crate::support::world::Status::Code(0) {
                assert!(err.contains("another debaser command is"), "{key}: {err}");
                continue;
            }
            accepted += 1;
            let saved = &list[key.split('.').next().unwrap()];
            let saved = key.split('.').nth(1).map_or(saved, |leaf| &saved[leaf]);
            let shown = saved.as_str().map_or_else(|| saved.to_string(), str::to_string);
            assert_eq!(&shown, value, "{key} was accepted and lost: {list}");
        }
        assert!(accepted > 0);
        assert!(!dir_of(&w).join("lock").exists());
    }
}

/// A write changes the selected key and nothing else: a schema of one's own,
/// left out defaults, unknown fields, number spellings and the layout stay as
/// they were written (issue #25, FR-024).
#[test]
fn config_set_and_unset_keep_the_rest_of_the_document_byte_for_byte() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    let path = dir_of(&w).join("patches.json");
    let document = r#"{
    "$schema": "https://example.org/my-schema.json",
    "version": 2.0,
    "note" : "caf\u00e9, {not} [json], \"quoted\"",
    "upstream": {"repo": "acme/widget"},
    "harness": { "kind": "claude", "attempts": 2.7 },

    "patches": [ ]
}"#;
    let mut check = |args: &[&str], from: &str, to: &str| {
        let before = read(&path);
        assert!(before.contains(from), "{before}");
        let r = run(&mut w, args);
        assert_eq!(r.code, 0, "{args:?}: {}", r.all());
        assert_eq!(read(&path), before.replacen(from, to, 1), "{args:?}");
    };
    fs::write(&path, document).unwrap();
    let set = |key, value| ["config", "set", key, value];
    check(
        &set("harness.kind", "codex"),
        r#""kind": "claude""#,
        r#""kind": "codex""#,
    );
    check(
        &set("harness.timeout", "20m"),
        r#""kind": "codex","#,
        r#""kind": "codex", "timeout": "20m","#,
    );
    check(
        &set("branch", "mine"),
        "\"acme/widget\"},",
        "\"acme/widget\"},\n    \"branch\": \"mine\",",
    );
    check(
        &set("publish.branch", "release"),
        "2.7 },",
        "2.7 },\n    \"publish\": {\n        \"branch\": \"release\"\n    },",
    );
    check(
        &["config", "unset", "harness.timeout"],
        r#""kind": "codex", "timeout": "20m","#,
        r#""kind": "codex","#,
    );
    check(
        &["config", "unset", "publish.branch"],
        ",\n    \"publish\": {\n        \"branch\": \"release\"\n    },",
        ",",
    );
    check(&["config", "unset", "harness.kind"], r#""kind": "codex", "#, "");
    check(
        &["config", "unset", "harness.attempts"],
        ",\n    \"harness\": { \"attempts\": 2.7 },",
        ",",
    );
}
