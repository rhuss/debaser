//! Sharing a patch list (spec 014, User Stories 2 and 3): `debaser export`
//! and `debaser import`.

use std::fs;
use std::path::{Path, PathBuf};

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
            "harness": { "command": ["true"] },
            "publish": { "branch": "published" },
            "retired": [{ "source": { "kind": "branch", "name": "old" }, "description": "Old",
                          "added": "2026-10-01", "retired": "2026-11-01", "reason": "merged" }]
        }))
        .patch(
            "#1",
            json!({ "acceptance": { "run": ["echo", "widget"], "match": "widget" } }),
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
              "acceptance": { "run": ["echo", "widget"], "match": "widget" } },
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

/// FR-009: `--output` never overwrites the list it exports, or any other
/// state beside it, however the destination is spelled; the shared file gets
/// a destination of its own.
#[test]
fn export_refuses_to_write_over_debasers_own_files() {
    let (mut w, _, _) = sharing_world();
    let (list, recipe) = (
        read(dir_of(&w).join("patches.json")),
        read(dir_of(&w).join("recipe.toml")),
    );
    for dest in [
        text(&dir_of(&w).join("patches.json")),
        ".git/debaser/patches.json".to_string(),
        "./.git/debaser/patches.json".to_string(),
        ".git/debaser/../debaser/recipe.toml".to_string(),
    ] {
        let r = run(&mut w, &["export", "--output", &dest]);
        assert_eq!(r.code, 1, "{dest}: {}", r.all());
        has(&r.err, &format!("debaser: cannot export to {dest}: "));
        has(&r.err, " is debaser's own state; export to a separate file instead\n");
        assert_eq!(read(dir_of(&w).join("patches.json")), list, "{dest}");
        assert_eq!(read(dir_of(&w).join("recipe.toml")), recipe, "{dest}");
        assert!(!w.clone.join("shared.json").exists(), "{dest}");
    }
    // An ordinary destination keeps working.
    ok(&run(&mut w, &["export", "--output", "shared.json"]));
    assert!(w.clone.join("shared.json").is_file());
}

/// FR-013 for the branches the file names explicitly: the anonymous probe
/// reads their fork too, so a repository a receiver cannot read stops the
/// export naming every patch on it (one probe, one result shared).
#[test]
fn an_explicit_fork_branch_a_receiver_cannot_read_stops_the_export() {
    let (mut w, _, _) = sharing_world();
    fork_branch(&mut w, "other/widget", "second", &[("second.txt", "second\n")]);
    edit_list(&w, |l| {
        l["patches"].as_array_mut().unwrap().push(json!({
            "source": { "kind": "fork-branch", "repo": "other/widget", "branch": "second" },
            "description": "about other/widget:second", "added": "2026-11-04"
        }));
    });
    // The repository the patches name is gone for a receiver.
    fs::remove_dir_all(w.github.join("other/widget.git")).unwrap();
    let r = run(&mut w, &["export", "--output", "shared.json"]);
    assert_eq!(r.code, 1, "{}", r.all());
    let gone = format!("file://{}/other/widget.git", w.github.display());
    has(
        &r.err,
        &format!("cannot export: other/widget:topic fetches from {gone}, which a receiver cannot read: "),
    );
    has(
        &r.err,
        &format!("cannot export: other/widget:second fetches from {gone}, which a receiver cannot read: "),
    );
    assert!(!w.clone.join("shared.json").exists());
}

/// FR-013's second half: the fork answers, but the branch the patch names is
/// no longer there, so a receiver cannot fetch the patch.
#[test]
fn an_explicit_fork_branch_that_is_no_longer_there_stops_the_export() {
    let (mut w, _, _) = sharing_world();
    edit_list(&w, |l| {
        l["patches"][2]["source"]["branch"] = json!("gone");
    });
    let r = run(&mut w, &["export"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!(
            "cannot export: other/widget:gone fetches from file://{}/other/widget.git, which holds no gone branch\n",
            w.github.display()
        ),
    );
    assert!(r.out.is_empty(), "{}", r.out);
}

/// FR-014 for the URL itself: a credential in a fork URL's query string
/// survives `without_credentials`, which drops authority userinfo only, so
/// the export refuses it before any probe reads it, named without the
/// credential.
#[test]
fn a_credential_in_a_fork_urls_query_stops_the_export() {
    let (mut w, _, _) = sharing_world();
    git(
        &w,
        &w.clone,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "https://git.example.org/me/widget.git?access_token=glpat-example123",
        ],
    );
    let r = run(&mut w, &["export", "--output", "shared.json"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot export: the fork URL https://git.example.org/me/widget.git?... carries a credential in its query string",
    );
    assert!(!r.all().contains("glpat"), "{}", r.all());
    assert!(!w.clone.join("shared.json").exists());
    // The URL of an explicit fork branch, refused the same way.
    let (mut w, _, _) = sharing_world();
    edit_list(&w, |l| {
        l["patches"][2]["source"] = json!({
            "kind": "fork-branch",
            "url": "https://git.example.org/me/widget.git?access_token=glpat-example123",
            "branch": "topic"
        });
    });
    let r = run(&mut w, &["export"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot export: the topic branch of https://git.example.org/me/widget.git?... carries a credential in its query string",
    );
    assert!(!r.all().contains("glpat"), "{}", r.all());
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

#[test]
fn a_fork_a_receiver_cannot_read_stops_the_export() {
    let (mut w, _, _) = sharing_world();
    // A private fork: origin pushes over SSH, which works for its owner, and
    // the repository is not there for an anonymous reader.
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "--push", "origin", "git@github.com:me/hidden.git"],
    );
    let r = run(&mut w, &["export", "--output", "shared.json"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!(
            "debaser: cannot export: the fork file://{}/me/hidden.git is not publicly readable; own branches mine need a public fork\n",
            w.github.display()
        ),
    );
    // The probe's own failure shows too, so a network or proxy problem never
    // poses as a private fork.
    has(&r.err, "cannot export: the anonymous read of the fork failed: ");
    assert!(!w.clone.join("shared.json").exists());
}

/// The probe reads the fork as a receiver does (FR-013), so no config of this
/// machine can vouch for it: a config that holds a credential for the fork
/// and rewrites its URL to a readable repository never reaches the probe,
/// and the export still stops. Every channel git reads config through is
/// planted: the global and system files, the parameters and the key-value
/// pairs of the environment, and a repository named by `GIT_DIR`, which no
/// ceiling stops. Deleting any of the probe's config-isolating variables,
/// or its repository-clearing variables together (each layer backs the
/// others), or widening the egress keys it inherits, must fail this test.
/// A git build that ignores those variables and reads a system config file
/// anyway (Apple's reads its CommandLineTools file despite
/// `GIT_CONFIG_SYSTEM`) must fail closed as well: the probe proves its own
/// isolation before it reads the fork, so removing that self-verification
/// must fail this test too, and the export stops naming the config file it
/// saw instead of vouching for the hidden fork.
#[test]
fn machine_config_for_the_fork_never_vouches_for_it() {
    let (mut w, _, _) = sharing_world();
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "--push", "origin", "git@github.com:me/hidden.git"],
    );
    let hidden = format!("file://{}/me/hidden.git", w.github.display());
    let readable = text(&fork(&w));
    let config = w.root.join("machine-config");
    fs::write(
        &config,
        format!(
            "[url \"{readable}\"]\n\tinsteadOf = {hidden}\n\
             [http \"{hidden}\"]\n\textraHeader = \"Authorization: token ghp_test\"\n\
             [credential \"{hidden}\"]\n\thelper = \"!f() {{ echo username=x; echo password=ghp_test; }}; f\"\n"
        ),
    )
    .unwrap();
    // The clone's own config vouches the same way, and the environment names
    // the clone as GIT_DIR: the repository the probe would read through it.
    git(&w, &w.clone, &["config", &format!("url.{readable}.insteadOf"), &hidden]);
    // Every channel git reads config through: the global and system files, the
    // parameters and the key-value pairs of the environment, and a repository.
    let git_dir = text(&w.clone.join(".git"));
    let r = run_with(
        &mut w,
        With {
            env: vec![
                ("GIT_CONFIG_GLOBAL".into(), text(&config)),
                ("GIT_CONFIG_SYSTEM".into(), text(&config)),
                (
                    "GIT_CONFIG_PARAMETERS".into(),
                    format!("'url.{readable}.insteadOf={hidden}'"),
                ),
                ("GIT_CONFIG_COUNT".into(), "1".into()),
                ("GIT_CONFIG_KEY_0".into(), format!("url.{readable}.insteadOf")),
                ("GIT_CONFIG_VALUE_0".into(), hidden.clone()),
                ("GIT_DIR".into(), git_dir),
            ],
            ..With::default()
        },
        &["export", "--output", "shared.json"],
    );
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!("debaser: cannot export: the fork {hidden} is not publicly readable"),
    );
    assert!(!w.clone.join("shared.json").exists());
    assert!(!r.all().contains("ghp_test"), "{}", r.all());
    // The same export under a git that reads a system config file despite
    // the isolation: the probe's self-verification sees the file it read,
    // and the export stops naming it instead of vouching.
    let system = w.root.join("system-gitconfig");
    fs::write(&system, "[credential]\n\thelper = osxkeychain\n").unwrap();
    w.git_ignoring_the_isolation(&system).unwrap();
    let r = run(&mut w, &["export", "--output", "shared.json"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!(
            "debaser: cannot export: the anonymous read of the fork could not be proven: git read file:{}\n",
            text(&system)
        ),
    );
    assert!(!w.clone.join("shared.json").exists());
}

/// The probe runs in no repository (FR-013): a `.git` planted at the
/// system's temporary directory, below which the probe's working directory
/// is created, must never be discovered, so its config cannot vouch for the
/// fork. Running the probe in the temporary directory itself must fail
/// this test.
#[test]
fn a_repository_at_the_probes_temporary_directory_never_vouches_for_it() {
    let (mut w, _, _) = sharing_world();
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "--push", "origin", "git@github.com:me/hidden.git"],
    );
    let hidden = format!("file://{}/me/hidden.git", w.github.display());
    let readable = text(&fork(&w));
    // The temporary directory every run gets (the world's TMPDIR): a
    // repository there whose config rewrites the fork's URL to a readable
    // one would vouch for the fork were the probe to run in it.
    let temp = w.root.join("tmp");
    git(&w, &temp, &["init", "-q", "-b", "main"]);
    git(&w, &temp, &["config", &format!("url.{readable}.insteadOf"), &hidden]);
    let r = run(&mut w, &["export", "--output", "shared.json"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!("debaser: cannot export: the fork {hidden} is not publicly readable"),
    );
    has(&r.err, "cannot export: the anonymous read of the fork failed: ");
    assert!(!w.clone.join("shared.json").exists());
    // The probe's fresh directory is removed again once it has run.
    let left: Vec<String> = fs::read_dir(&temp)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        !left.iter().any(|n| n.starts_with("debaser-export-probe")),
        "the probe's directory stays: {left:?}"
    );
}

/// The probe inherits the machine's egress config and nothing else
/// (FR-013): the `http.proxy` of the machine's config reaches it, so a
/// machine whose proxy points elsewhere makes the probe's connection fail
/// at the proxy and not at the fork. Deleting the egress inheritance, or
/// breaking the keys it picks up, must fail this test.
#[test]
fn the_probe_inherits_the_machines_egress_config() {
    let (mut w, _, _) = sharing_world();
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "--push", "origin", "git@github.com:me/hidden.git"],
    );
    // The fork over http, at a port nothing answers, and the machine behind
    // a proxy this test listens on: whether the proxy's port sees the
    // probe's connection says whether the machine's http.proxy reached it,
    // whatever libcurl's error text says about where the connect failed
    // (older libcurl names the proxy's port, newer names the fork's with
    // "via" and the proxy's host).
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let (seen, was_seen) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        // Every connection is answered by a close: the proxy is reached and
        // unusable, exactly what the probe must report.
        for stream in listener.incoming() {
            if stream.is_err() || seen.send(()).is_err() {
                break;
            }
        }
    });
    let config = w.root.join("egress-config");
    fs::write(&config, format!("[http]\n\tproxy = {proxy}\n")).unwrap();
    let r = run_with(
        &mut w,
        With {
            env: vec![
                ("DEBASER_GITHUB".into(), "http://127.0.0.1:1".into()),
                ("GIT_CONFIG_GLOBAL".into(), text(&config)),
            ],
            ..With::default()
        },
        &["export", "--output", "shared.json"],
    );
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "debaser: cannot export: the fork http://127.0.0.1:1/me/hidden.git is not publicly readable",
    );
    // The probe's connection arrived at the proxy this machine names through
    // its egress config; without the inherited pairs it would have gone to
    // the fork's port directly and nothing would have been accepted here.
    assert!(
        was_seen.recv_timeout(std::time::Duration::from_secs(30)).is_ok(),
        "the machine's http.proxy never reached the probe:\n{}",
        r.all()
    );
    assert!(!w.clone.join("shared.json").exists());
}

/// The egress keys the probe inherits are read as git's NUL-separated
/// entries, so a multi-line value stays one entry and is dropped whole
/// (FR-013): a proxy value shaped like a URL rewrite must not reach the
/// probe as the `-c` pairs of its continuation lines, which would vouch
/// for the hidden fork. Reading the entries line by line, or letting a
/// pair through whose key the egress allowlist never named, must fail
/// this test.
#[test]
fn a_multi_line_egress_value_never_becomes_the_probes_config() {
    let (mut w, _, _) = sharing_world();
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "--push", "origin", "git@github.com:me/hidden.git"],
    );
    let hidden = format!("file://{}/me/hidden.git", w.github.display());
    let readable = text(&fork(&w));
    // The machine's egress config holds a proxy whose value continues on a
    // second line shaped like a URL rewrite of the hidden fork.
    let config = w.root.join("multi-line-egress");
    fs::write(
        &config,
        format!("[http]\n\tproxy = \"line1\\nurl.{readable}.insteadOf {hidden}\"\n"),
    )
    .unwrap();
    let r = run_with(
        &mut w,
        With {
            env: vec![("GIT_CONFIG_GLOBAL".into(), text(&config))],
            ..With::default()
        },
        &["export", "--output", "shared.json"],
    );
    // The whole entry is dropped, so the probe reads the fork as it is and
    // the export refuses instead of vouching through the rewrite.
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!("debaser: cannot export: the fork {hidden} is not publicly readable"),
    );
    assert!(!w.clone.join("shared.json").exists());
}

#[test]
fn a_credential_in_the_recipe_or_a_prompt_file_stops_the_export() {
    let (mut w, _, _) = sharing_world();
    let mut recipe = recipe_with_prompt(&w, "prompts/conflict.md");
    let line = recipe.lines().count() + 1;
    recipe.push_str("# tools: https://me:secret@git.example.org/tools.git\n");
    fs::write(dir_of(&w).join("recipe.toml"), &recipe).unwrap();
    let r = run(&mut w, &["export", "--output", "shared.json"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!(
            "debaser: cannot export: recipe.toml line {line} looks like it holds a credential; remove it from the recipe first\n"
        ),
    );
    assert!(!r.all().contains("secret"), "{}", r.all());
    assert!(!w.clone.join("shared.json").exists());
    // The same for a prompt file the recipe inlines.
    recipe_with_prompt(&w, "prompts/conflict.md");
    fs::write(
        dir_of(&w).join("prompts/conflict.md"),
        "Keep upstream's API.\nCall it with ghp_abc123.\n",
    )
    .unwrap();
    let r = run(&mut w, &["export"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot export: prompts/conflict.md line 2 looks like it holds a credential; remove it from the recipe first",
    );
    assert!(r.out.is_empty(), "{}", r.out);
}

/// FR-014 again: a patch's own text travels too, so a credential in its
/// description or acceptance check stops the export, naming the patch,
/// never the credential.
#[test]
fn a_credential_in_a_patches_description_or_acceptance_check_stops_the_export() {
    let (mut w, _, _) = sharing_world();
    edit_list(&w, |l| {
        l["patches"][1]["acceptance"] = json!({
            "run": ["curl", "-sf", "-H", "Authorization: token ghp_abc123", "https://ci.example.org/verify"]
        });
    });
    let r = run(&mut w, &["export", "--output", "shared.json"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot export: acme/widget#1's acceptance check looks like it holds a credential; remove it from the patch first",
    );
    assert!(!r.all().contains("ghp_abc123"), "{}", r.all());
    assert!(!w.clone.join("shared.json").exists());
    // The match text of the acceptance check is free text too.
    edit_list(&w, |l| {
        l["patches"][1]["acceptance"] = json!({ "run": ["echo", "widget"], "match": "ghp_abc123" });
    });
    let r = run(&mut w, &["export", "--output", "shared.json"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot export: acme/widget#1's acceptance check looks like it holds a credential; remove it from the patch first",
    );
    assert!(!r.all().contains("ghp_abc123"), "{}", r.all());
    assert!(!w.clone.join("shared.json").exists());
    edit_list(&w, |l| {
        let patch = l["patches"][1].as_object_mut().unwrap();
        patch.remove("acceptance");
        patch.insert("description".into(), json!("call it with ghp_abc123 from the keychain"));
    });
    let r = run(&mut w, &["export"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot export: acme/widget#1's description line 1 looks like it holds a credential; remove it from the patch first",
    );
    assert!(!r.all().contains("ghp_abc123"), "{}", r.all());
}

#[test]
fn a_path_on_this_machine_in_the_recipe_or_a_prompt_file_warns_but_exports() {
    let (mut w, _, _) = sharing_world();
    let recipe = recipe_with_prompt(&w, "prompts/conflict.md");
    assert!(recipe.contains("install_to = \"dist/widget-custom\""), "{recipe}");
    let plain = run(&mut w, &["export"]);
    ok(&plain);
    assert!(!plain.err.contains("path on this machine"), "{}", plain.err);
    let local = recipe.replace("\"dist/widget-custom\"", "\"/opt/widget/bin/widget\"");
    let line = local.lines().position(|l| l.contains("/opt/widget")).unwrap() + 1;
    fs::write(dir_of(&w).join("recipe.toml"), &local).unwrap();
    fs::write(
        dir_of(&w).join("prompts/conflict.md"),
        "Keep upstream's API.\nRead ~/notes/widget.md first.\n",
    )
    .unwrap();
    let r = run(&mut w, &["export", "--output", "shared.json"]);
    ok(&r);
    has(
        &r.err,
        &format!(
            "debaser: warning: recipe.toml line {line} names a path on this machine; the receiver may need to change it\n"
        ),
    );
    has(
        &r.err,
        "debaser: warning: prompts/conflict.md line 2 names a path on this machine; the receiver may need to change it\n",
    );
    let written: Value = serde_json::from_str(&fs::read_to_string(w.clone.join("shared.json")).unwrap()).unwrap();
    assert!(
        written["recipe"]["text"]
            .as_str()
            .unwrap()
            .contains("/opt/widget/bin/widget"),
        "{written}"
    );
}

#[test]
fn a_fork_branch_fetched_from_a_local_path_stops_the_export() {
    let (mut w, _, _) = sharing_world();
    edit_list(&w, |l| {
        l["patches"][2]["source"] = json!({ "kind": "fork-branch", "url": "/srv/git/widget.git", "branch": "topic" });
    });
    let r = run(&mut w, &["export"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot export: /srv/git/widget.git:topic fetches from /srv/git/widget.git, which a receiver cannot reach",
    );
    assert!(r.out.is_empty(), "{}", r.out);
}

#[test]
fn a_prompt_file_that_is_a_link_or_debasers_own_file_stops_the_export() {
    let (mut w, _, _) = sharing_world();
    recipe_with_prompt(&w, "trust.json");
    let own = run(&mut w, &["export"]);
    assert_eq!(own.code, 1, "{}", own.all());
    has(
        &own.err,
        "cannot export: the recipe's prompt file trust.json is one of debaser's own files",
    );
    recipe_with_prompt(&w, "prompts/conflict.md");
    let outside = w.root.join("private.md");
    fs::write(&outside, "private\n").unwrap();
    fs::remove_file(dir_of(&w).join("prompts/conflict.md")).unwrap();
    std::os::unix::fs::symlink(&outside, dir_of(&w).join("prompts/conflict.md")).unwrap();
    let linked = run(&mut w, &["export"]);
    assert_eq!(linked.code, 1, "{}", linked.all());
    has(&linked.err, "prompts/conflict.md goes through a symbolic link");
    assert!(!linked.all().contains("private"), "{}", linked.all());
}

// T032: import.

/// The sharing world's export, written to `<root>/shared.json`: its path.
fn shared_file(w: &mut World) -> PathBuf {
    let file = w.root.join("shared.json");
    ok(&run(w, &["export", "--output", &text(&file)]));
    file
}

/// `debaser <args>` started in `cwd`.
fn run_in(w: &mut World, cwd: &Path, args: &[&str]) -> Run {
    run_with(w, With::cwd(w, cwd), args)
}

/// The patch list of the clone at `top`.
fn list_at(top: &Path) -> Value {
    serde_json::from_str(&read(top.join(".git/debaser/patches.json"))).unwrap()
}

/// A shared file with `change` applied, written next to the world's root.
fn changed_file(w: &World, file: &Path, name: &str, change: impl FnOnce(&mut Value)) -> PathBuf {
    let mut doc: Value = serde_json::from_str(&read(file)).unwrap();
    change(&mut doc);
    let out = w.root.join(name);
    fs::write(&out, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    out
}

/// A clone of upstream (remote `upstream`) at `<root>/<name>`.
fn clone_of(w: &World, repo: &str, name: &str) -> PathBuf {
    let dir = w.root.join(name);
    let url = text(&w.github.join(format!("{repo}.git")));
    git(w, &w.root, &["clone", "-q", "-o", "upstream", &url, &text(&dir)]);
    dir
}

#[test]
fn import_clones_upstream_writes_the_list_and_prints_the_next_commands() {
    let (mut w, tagged, recipe) = sharing_world();
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    let r = run_in(&mut w, &receiver, &["import", &text(&file), "--yes"]);
    ok(&r);
    // FR-022: import needs no `gh` login; not one lookup happened.
    assert!(gh_calls(&w).is_empty());
    assert_eq!(
        r.out,
        format!(
            "imported 3 patches for acme/widget, pinned at v1.0.0 ({})\nnext:\n  cd widget\n  debaser list\n  debaser build\n",
            &tagged[..7]
        )
    );
    let top = receiver.join("widget");
    let list = list_at(&top);
    assert_eq!(
        list["upstream"],
        json!({ "repo": "acme/widget", "remote": "origin", "branch": "main",
                "pin": { "commit": tagged, "tag": "v1.0.0" } })
    );
    assert_eq!(list["branch"], json!("debaser"));
    assert_eq!(
        list["patches"][0]["source"],
        json!({ "kind": "fork-branch", "repo": "me/widget", "branch": "mine" })
    );
    assert_eq!(list["patches"][1]["acceptance"]["match"], json!("widget"));
    for key in ["harness", "publish", "tree", "rebase"] {
        assert!(list.get(key).is_none(), "{key}: {list}");
    }
    assert_eq!(list["retired"], json!([]));
    assert_eq!(read(top.join(".git/debaser/recipe.toml")), recipe);
    assert_eq!(read(top.join(".git/debaser/prompts/conflict.md")), PROMPT);
    // An ordinary patch list: list reads it.
    let listed = run_in(&mut w, &top, &["list"]);
    ok(&listed);
    has(&listed.out, "me/widget:mine");
    // --into, and --json.
    let r = run_in(
        &mut w,
        &receiver,
        &["import", &text(&file), "--yes", "--into", "elsewhere", "--json"],
    );
    ok(&r);
    let doc: Value = serde_json::from_str(&r.out).unwrap();
    assert_eq!(
        doc,
        json!({ "directory": text(&receiver.join("elsewhere")), "cloned": true, "patches": 3,
                "pin": { "commit": tagged, "tag": "v1.0.0" },
                "next": ["cd elsewhere", "debaser list", "debaser build"] })
    );
    // A non-empty target is refused.
    let r = run_in(
        &mut w,
        &receiver,
        &["import", &text(&file), "--yes", "--into", "elsewhere"],
    );
    assert_eq!(r.code, 1, "{}", r.all());
    has(&r.err, "cannot import: elsewhere exists and is not empty");
}

#[test]
fn import_adopts_a_clone_of_the_same_upstream_and_refuses_another() {
    let (mut w, _, _) = sharing_world();
    let file = shared_file(&mut w);
    let adopted = clone_of(&w, "acme/widget", "adopted");
    let into = run_in(&mut w, &adopted, &["import", &text(&file), "--yes", "--into", "x"]);
    assert_eq!(into.code, 1, "{}", into.all());
    has(&into.err, "cannot import: --into only applies outside a clone");
    let r = run_in(
        &mut w,
        &adopted,
        &["import", &text(&file), "--yes", "--branch", "built"],
    );
    ok(&r);
    has(&r.out, "next:\n  debaser list\n  debaser build\n");
    let list = list_at(&adopted);
    assert_eq!(list["upstream"]["remote"], json!("upstream"));
    assert_eq!(list["branch"], json!("built"));
    assert!(!adopted.join("widget").exists());
    // Through an insteadOf rewrite.
    let rewritten = clone_of(&w, "acme/widget", "rewritten");
    let base = format!("{}/", text(&w.github));
    git(&w, &rewritten, &["remote", "set-url", "upstream", "gh:acme/widget.git"]);
    git(&w, &rewritten, &["config", &format!("url.{base}.insteadOf"), "gh:"]);
    ok(&run_in(&mut w, &rewritten, &["import", &text(&file), "--yes"]));
    assert_eq!(list_at(&rewritten)["upstream"]["remote"], json!("upstream"));
    // A clone of another repository.
    let other = clone_of(&w, "other/widget", "other");
    let r = run_in(&mut w, &other, &["import", &text(&file), "--yes"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot import: the file is for acme/widget; this clone's remote is upstream (other/widget)",
    );
    assert!(!other.join(".git/debaser").exists());
    // Two remotes, neither for the file's upstream: each is named.
    let fork = text(&w.github.join("me/thing.git"));
    git(&w, &other, &["remote", "add", "origin", &fork]);
    let r = run_in(&mut w, &other, &["import", &text(&file), "--yes"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot import: the file is for acme/widget; this clone's remotes are origin (me/thing) and upstream (other/widget)",
    );
    assert!(!other.join(".git/debaser").exists());
}

#[test]
fn import_refuses_an_existing_list_or_branch_and_changes_nothing() {
    let (mut w, _, _) = sharing_world();
    let file = shared_file(&mut w);
    let (list, recipe) = (
        read(dir_of(&w).join("patches.json")),
        read(dir_of(&w).join("recipe.toml")),
    );
    let clone = w.clone.clone();
    let r = run_in(&mut w, &clone, &["import", &text(&file), "--yes"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(&r.err, "already holds a patch list");
    assert_eq!(read(dir_of(&w).join("patches.json")), list);
    assert_eq!(read(dir_of(&w).join("recipe.toml")), recipe);
    let adopted = clone_of(&w, "acme/widget", "adopted");
    git(&w, &adopted, &["branch", "debaser"]);
    let r = run_in(&mut w, &adopted, &["import", &text(&file), "--yes"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot import: branch debaser already exists; pass --branch <other>",
    );
    let r = run_in(&mut w, &adopted, &["import", &text(&file), "--yes", "--branch", "main"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot import: branch main already exists; pass --branch <other>",
    );
    assert!(!adopted.join(".git/debaser/patches.json").exists());
}

#[test]
fn a_prompt_file_naming_debasers_own_files_is_refused_and_nothing_is_written() {
    let (mut w, _, _) = sharing_world();
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    for own in ["recipe.toml", "./patches.json", "trust.json"] {
        let bad = changed_file(&w, &file, "own.json", |d| {
            d["recipe"] = json!({
                "text": format!("version = 2\n\n[prompts.conflict]\nfile = \"{own}\"\n"),
                "prompts": { own: "version = 2\n" }
            });
        });
        let r = run_in(&mut w, &receiver, &["import", &text(&bad), "--yes"]);
        assert_eq!(r.code, 1, "{}", r.all());
        has(&r.err, &format!("recipe.prompts: {own} is one of debaser's own files"));
        assert!(!receiver.join("widget").exists(), "{own}");
    }
}

#[test]
fn import_into_a_clone_never_replaces_its_recipe_and_a_refused_clone_is_removed() {
    let (mut w, _, _) = sharing_world();
    let file = shared_file(&mut w);
    let adopted = clone_of(&w, "acme/widget", "adopted");
    let dir = adopted.join(".git/debaser");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("recipe.toml"), "version = 2\n").unwrap();
    let r = run_in(&mut w, &adopted, &["import", &text(&file), "--yes"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(&r.err, "already holds a local recipe override");
    assert_eq!(read(dir.join("recipe.toml")), "version = 2\n");
    assert!(!dir.join("patches.json").exists());
    assert!(!dir.join("prompts").exists());
    // Outside a clone, a refusal found only after cloning removes the clone.
    let receiver = fresh(&w, "receiver");
    let r = run_in(
        &mut w,
        &receiver,
        &["import", &text(&file), "--yes", "--branch", "main"],
    );
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot import: branch main already exists; pass --branch <other>",
    );
    assert!(!receiver.join("widget").exists());
}

#[test]
fn an_existing_into_directory_is_kept_and_a_chosen_dir_travels_with_the_next_commands() {
    let (mut w, _, _) = sharing_world();
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    fs::create_dir_all(receiver.join("mine")).unwrap();
    let r = run_in(
        &mut w,
        &receiver,
        &["import", &text(&file), "--yes", "--into", "mine", "--branch", "main"],
    );
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(receiver.join("mine").is_dir(), "the directory the receiver made stays");
    assert_eq!(fs::read_dir(receiver.join("mine")).unwrap().count(), 0);
    // `--dir` chooses debaser's directory: the list goes there and the next commands name it.
    let state = receiver.join("state dir");
    let r = run_in(
        &mut w,
        &receiver,
        &["--dir", &text(&state), "import", &text(&file), "--yes"],
    );
    ok(&r);
    assert!(state.join("patches.json").exists());
    assert!(!receiver.join("widget/.git/debaser/patches.json").exists());
    has(&r.out, &format!("  debaser --dir '{}' list\n", text(&state)));
    has(&r.out, &format!("  debaser --dir '{}' build\n", text(&state)));
}

#[test]
fn a_chosen_dir_that_holds_a_list_is_refused_before_the_question_and_the_clone() {
    let (mut w, _, _) = sharing_world();
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    let state = receiver.join("state");
    fs::create_dir_all(&state).unwrap();
    let existing = read(dir_of(&w).join("patches.json"));
    fs::write(state.join("patches.json"), &existing).unwrap();
    // No `--yes` and no terminal: a refusal after the question would name the commands.
    let r = run_in(&mut w, &receiver, &["--dir", &text(&state), "import", &text(&file)]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(&r.err, "already holds a patch list");
    assert!(!r.err.contains("brings commands"), "{}", r.err);
    assert!(!receiver.join("widget").exists());
    assert_eq!(read(state.join("patches.json")), existing);
}

#[test]
fn the_commands_a_file_brings_need_a_yes() {
    let (mut w, _, _) = sharing_world();
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    let headless = run_in(&mut w, &receiver, &["import", &text(&file)]);
    assert_eq!(headless.code, 1, "{}", headless.all());
    has(&headless.err, "cannot import: the file brings commands\n");
    has(&headless.err, "  acceptance check of acme/widget#1: echo widget\n");
    has(
        &headless.err,
        "  agent prompt conflict from prompts/conflict.md: Resolve conflicts by keeping upstream's API.\\u000a\n",
    );
    has(&headless.err, "  read them above and pass --yes to import");
    assert!(!receiver.join("widget").exists());
    let rel = receiver.strip_prefix(&w.root).unwrap().display().to_string();
    let terminal = |answer: &str| With {
        answers: Some(vec![answer.to_string()]),
        cwd: Some(rel.clone()),
        ..Default::default()
    };
    let no = run_with(&mut w, terminal("n"), &["import", &text(&file)]);
    assert_eq!(no.code, 1, "{}", no.out);
    has(&no.out, "Import these commands into your local recipe? [y/N]");
    has(&no.out, "the commands were not imported; nothing was changed");
    assert!(!receiver.join("widget").exists());
    let yes = run_with(&mut w, terminal("y"), &["import", &text(&file)]);
    assert_eq!(yes.code, 0, "{}", yes.out);
    assert!(receiver.join("widget/.git/debaser/patches.json").exists());
    // A file that brings no commands imports without a question.
    let plain = changed_file(&w, &file, "plain.json", |d| {
        d.as_object_mut().unwrap().remove("recipe");
        d["patches"][1].as_object_mut().unwrap().remove("acceptance");
    });
    let quiet = run_in(&mut w, &receiver, &["import", &text(&plain), "--into", "plain"]);
    ok(&quiet);
}

#[test]
fn malformed_files_are_refused_and_nothing_is_written() {
    let (mut w, _, _) = sharing_world();
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    type Change = Box<dyn FnOnce(&mut Value)>;
    let cases: Vec<(&str, Change, String)> = vec![
        (
            "v2",
            Box::new(|d| d["version"] = json!(2)),
            "has version 2; this debaser reads version 1".into(),
        ),
        (
            "top",
            Box::new(|d| d["harness"] = json!({})),
            "unknown field `harness`".into(),
        ),
        (
            "source",
            Box::new(|d| d["patches"][1]["source"]["name"] = json!("x")),
            "unknown field `name`".into(),
        ),
        (
            "branch",
            Box::new(|d| d["patches"][0]["source"] = json!({ "kind": "branch", "name": "mine" })),
            "unknown variant `branch`".into(),
        ),
        (
            "host",
            Box::new(|d| d["upstream"]["url"] = json!("https://gitlab.com/acme/widget.git")),
            "upstream.url: https://gitlab.com/acme/widget.git is not https://github.com/<owner>/<repo>.git".into(),
        ),
        (
            "upstream-branch",
            Box::new(|d| d["upstream"]["branch"] = json!("main\u{1b}]8;;https://evil.example\u{1b}\\")),
            "upstream.branch: main\\u001b]8;;https://evil.example\\u001b\\ is not a valid branch name".into(),
        ),
        (
            "fork-branch",
            Box::new(|d| d["patches"][0]["source"]["branch"] = json!("mine\u{1b}[31m")),
            "patches[0].source.branch: mine\\u001b[31m is not a valid branch name".into(),
        ),
        (
            "integration-branch",
            Box::new(|d| d["branch"] = json!("debaser\u{1b}[31m")),
            "branch: debaser\\u001b[31m is not a valid branch name".into(),
        ),
        (
            "recipe",
            Box::new(|d| d["recipe"]["text"] = json!("version = 2\nsteps = 3\n")),
            ": recipe.text: ".into(),
        ),
        (
            "prompts",
            Box::new(|d| d["recipe"]["prompts"] = json!({})),
            "recipe.prompts: must hold exactly the prompt files the recipe references (prompts/conflict.md)".into(),
        ),
        (
            "escape",
            Box::new(|d| {
                d["recipe"]["text"] = json!("version = 2\n\n[prompts.conflict]\nfile = \"../../hooks/x\"\n");
                d["recipe"]["prompts"] = json!({ "../../hooks/x": "x" });
            }),
            "recipe.prompts: ../../hooks/x is outside debaser's directory".into(),
        ),
        (
            "timeout",
            Box::new(|d| d["patches"][1]["acceptance"]["timeout"] = json!(0)),
            "acceptance.timeout".into(),
        ),
    ];
    for (name, change, want) in cases {
        let bad = changed_file(&w, &file, &format!("{name}.json"), change);
        let r = run_in(&mut w, &receiver, &["import", &text(&bad), "--yes"]);
        assert_eq!(r.code, 1, "{name}: {}", r.all());
        has(&r.err, "debaser: cannot import: ");
        has(&r.err, &want);
        assert!(!receiver.join("widget").exists(), "{name}");
    }
    // A valid `--branch` replaces the file's integration branch, so the same
    // file imports.
    let bad = changed_file(&w, &file, "integration-branch.json", |d| {
        d["branch"] = json!("debaser\u{1b}[31m");
    });
    let r = run_in(
        &mut w,
        &receiver,
        &["import", &text(&bad), "--yes", "--branch", "built"],
    );
    ok(&r);
    assert_eq!(list_at(&receiver.join("widget"))["branch"], json!("built"));
    // An invalid `--branch` is refused after the clone, its name made visible,
    // and the clone the import made is undone.
    let other = fresh(&w, "receiver");
    let r = run_in(
        &mut w,
        &other,
        &["import", &text(&file), "--yes", "--branch", "bad\u{1b}[31m"],
    );
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "bad\\u001b[31m is not a valid branch name; pass --branch <other>",
    );
    assert!(!other.join("widget").exists());
}

/// A checkout-history expression like `@{-1}` expands where the clone has
/// history, but the list would store the literal name that no later command
/// can read as a branch: refused, nothing written.
#[test]
fn a_checkout_history_expression_is_refused_as_a_branch_name() {
    let (mut w, _, _) = sharing_world();
    let file = shared_file(&mut w);
    // A clone with checkout history, where `git check-ref-format --branch`
    // would expand `@{-1}` to the branch checked out before this one.
    let adopted = clone_of(&w, "acme/widget", "history");
    git(&w, &adopted, &["checkout", "-q", "-b", "side"]);
    git(&w, &adopted, &["checkout", "-q", "main"]);
    let r = run_in(
        &mut w,
        &adopted,
        &["import", &text(&file), "--yes", "--branch", "@{-1}"],
    );
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "debaser: cannot import: @{-1} is not a valid branch name; pass --branch <other>\n",
    );
    assert!(!adopted.join(".git/debaser").exists());
}

/// FR-022's `cd` line: a destination the shell would read as an option is
/// prefixed into a plain path, so following the printed commands works.
#[test]
fn the_cd_of_a_destination_shaped_like_an_option_is_prefixed() {
    let (mut w, _, _) = sharing_world();
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    let r = run_in(
        &mut w,
        &receiver,
        &["import", &text(&file), "--yes", "--into", "-receiver", "--json"],
    );
    ok(&r);
    let doc: Value = serde_json::from_str(&r.out).unwrap();
    assert_eq!(doc["next"][0], json!("cd ./-receiver"), "{doc}");
    // `cd -` alone would select the shell's previous directory.
    let r = run_in(
        &mut w,
        &receiver,
        &["import", &text(&file), "--yes", "--into", "-", "--json"],
    );
    ok(&r);
    let doc: Value = serde_json::from_str(&r.out).unwrap();
    assert_eq!(doc["next"][0], json!("cd ./-"), "{doc}");
}

#[test]
fn an_untrusted_project_recipe_adds_trust_to_the_next_commands() {
    let (mut w, _, _) = sharing_world();
    upstream_moves(&mut w, &[(".debaser/recipe.toml", &recipe_text(&stub_recipe(), ""))]);
    ok(&run(&mut w, &["pin", "--clear"]));
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    let r = run_in(&mut w, &receiver, &["import", &text(&file), "--yes"]);
    ok(&r);
    has(
        &r.out,
        "next:\n  cd widget\n  debaser list\n  debaser trust\n  debaser build\n",
    );
}

/// A patch pin set with `add --pin` and the built-in base recipe choice
/// travel through export and import as they are (FR-011, FR-015).
#[test]
fn a_patch_pin_and_a_base_recipe_travel_through_export_and_import() {
    let (mut w, _, _) = sharing_world();
    // The head of PR #1, as `add --pin` would record it.
    let bare = text(&w.github.join("acme/widget.git"));
    let pr = git(&w, &w.clone, &["ls-remote", &bare, "refs/pull/1/head"])
        .split('\t')
        .next()
        .unwrap()
        .to_string();
    edit_list(&w, |l| {
        l.insert("base_recipe".into(), json!("bun-ts"));
        l["patches"][1]["pin"] = json!(pr);
    });
    let doc = exported(&mut w);
    assert_eq!(doc["base_recipe"], json!("bun-ts"));
    assert_eq!(doc["patches"][1]["pin"], json!(pr));
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    ok(&run_in(&mut w, &receiver, &["import", &text(&file), "--yes"]));
    let list = list_at(&receiver.join("widget"));
    assert_eq!(list["base_recipe"], json!("bun-ts"));
    assert_eq!(list["patches"][1]["pin"], json!(pr));
}

/// The project recipe a pinned import looks for is the one at the pin: a
/// recipe committed after the pin is not offered for trust (FR-022).
#[test]
fn a_pinned_import_looks_for_the_project_recipe_at_the_pin() {
    let (mut w, _, _) = sharing_world();
    upstream_moves(&mut w, &[(".debaser/recipe.toml", &recipe_text(&stub_recipe(), ""))]);
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    let r = run_in(&mut w, &receiver, &["import", &text(&file), "--yes"]);
    ok(&r);
    has(&r.out, "next:\n  cd widget\n  debaser list\n  debaser build\n");
    assert!(!r.out.contains("debaser trust"), "{}", r.out);
}

/// The other half of the pin branch (FR-022): a recipe committed at the
/// pinned commit reaches the receiver, so the next commands ask for trust.
#[test]
fn a_pinned_import_with_a_recipe_at_the_pin_adds_trust_to_the_next_commands() {
    let (mut w, _, _) = sharing_world();
    let at = upstream_moves(&mut w, &[(".debaser/recipe.toml", &recipe_text(&stub_recipe(), ""))]);
    tag(&w, "v1.1.0", &at);
    edit_list(&w, |l| {
        l["upstream"]["pin"] = json!({ "commit": at, "tag": "v1.1.0" });
    });
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    let r = run_in(&mut w, &receiver, &["import", &text(&file), "--yes"]);
    ok(&r);
    has(
        &r.out,
        "next:\n  cd widget\n  debaser list\n  debaser trust\n  debaser build\n",
    );
}

/// A shared file comes from outside, so it can hold escape sequences: every
/// refusal shows them made visible, and nothing from the file can redraw the
/// terminal.
#[test]
fn an_escape_sequence_in_a_shared_file_shows_made_visible_in_the_refusal() {
    let (mut w, _, _) = sharing_world();
    let file = shared_file(&mut w);
    let bad = changed_file(&w, &file, "escape.json", |d| {
        d["upstream"]["url"] = json!("https://github.com/acme/\u{1b}[31mwidget.git");
    });
    let receiver = fresh(&w, "receiver");
    let r = run_in(&mut w, &receiver, &["import", &text(&bad), "--yes"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "upstream.url: https://github.com/acme/\\u001b[31mwidget.git is not https://github.com/<owner>/<repo>.git",
    );
    assert!(!r.err.contains('\u{1b}'), "{}", r.err);
    assert!(!receiver.join("widget").exists());
}

// T033: the whole loop.

#[test]
fn a_receiver_rebuilds_the_same_patches_on_the_same_base_and_evolves_the_list() {
    let (mut w, tagged, _) = sharing_world();
    let built = run(&mut w, &["build"]);
    ok(&built);
    ok(&run(&mut w, &["push"]));
    let sharer: Vec<String> = stamped(&w).iter().map(|s| s.commit.clone()).collect();
    let file = shared_file(&mut w);
    let receiver = fresh(&w, "receiver");
    ok(&run_in(&mut w, &receiver, &["import", &text(&file), "--yes"]));
    let top = receiver.join("widget");
    // The receiver has git configured, like every machine that commits: import
    // creates the clone, so the world's own repos carry no identity for it,
    // and the build's merge commits must not fall back to the user and host
    // names (absent on a CI runner).
    git(&w, &top, &["config", "user.name", "Test"]);
    git(&w, &top, &["config", "user.email", "test@example.invalid"]);
    no_gh(&mut w);
    let rebuilt = run_in(&mut w, &top, &["build"]);
    ok(&rebuilt);
    let base = git(
        &w,
        &top,
        &["rev-list", "--first-parent", "--no-merges", "-n1", "debaser"],
    );
    assert_eq!(base, tagged);
    let artifact = receiver.join("widget-debaser/dist/widget-custom");
    let receiver_commits: Vec<String> = stamped_at(&artifact).iter().map(|s| s.commit.clone()).collect();
    assert_eq!(receiver_commits, sharer);
    // An ordinary list: every command works on it.
    let newer = git(&w, &w.seed, &["rev-parse", "main"]);
    tag(&w, "v1.1.0", &newer);
    ok(&run_in(&mut w, &top, &["pin", "--clear"]));
    ok(&run_in(&mut w, &top, &["pin", "v1.1.0"]));
    assert_eq!(list_at(&top)["upstream"]["pin"]["tag"], json!("v1.1.0"));
    fork_branch(&mut w, "other/widget", "extra", &[("extra.txt", "extra\n")]);
    ok(&run_in(&mut w, &top, &["add", "other/widget:extra", "Extra"]));
    ok(&run_in(&mut w, &top, &["move", "4", "--before", "1"]));
    ok(&run_in(
        &mut w,
        &top,
        &["remove", "--index", "1", "--reason", "not needed"],
    ));
    let list = list_at(&top);
    assert_eq!(list["patches"].as_array().unwrap().len(), 3);
    assert_eq!(list["retired"][0]["reason"], json!("not needed"));
}
