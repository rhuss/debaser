//! Port of `tests/integration/patchlist.test.ts` (see main.rs).
//!
//! The parity scenarios `patches-*` and `cli-debaser-dir` compare the output
//! of most of these commands byte for byte; the tests here check what they
//! can't see: the patch list file itself and `git status`.

use std::fs;
use std::path::Path;

use debaser::core::patchlist::{self, PatchList, Upstream};
use debaser::plugins::sources::parse::display;
use regex_lite::Regex;

use crate::common::*;

fn load(w: &World) -> PatchList {
    patchlist::load(&dir_of(w)).unwrap().expect("a patch list")
}

/// Whether `pattern` (multi-line mode) matches somewhere in `text`.
fn matches(text: &str, pattern: &str) -> bool {
    Regex::new(&format!("(?m){pattern}")).unwrap().is_match(text)
}

#[test]
fn the_first_add_creates_the_patch_list_from_the_upstream_remote_and_upstream_overrides_it() {
    let mut w = world();
    let r = run(&mut w, &["add", "mine", "Mine"]);
    assert_eq!(r.code, 0, "{}", r.all());
    let list = load(&w);
    assert_eq!(
        list.upstream,
        Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        }
    );
    assert_eq!(list.branch, "debaser");
    // Outside the working tree: nothing shows in git status.
    assert_eq!(git(&w, &w.clone, &["status", "--porcelain"]), "");

    let mut v = world();
    let r = run(&mut v, &["add", "mine", "Mine", "--upstream", "someone/else"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert_eq!(load(&v).upstream.repo, "someone/else");

    let mut u = world();
    git(&u, &u.clone, &["remote", "rename", "upstream", "source"]);
    let refused = run(&mut u, &["add", "mine", "Mine"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(refused.err.contains("no upstream remote"), "{}", refused.err);
    assert!(refused.err.contains("git remote add upstream"), "{}", refused.err);
    assert!(
        refused.err.contains("upstream commits are then fetched from origin"),
        "{}",
        refused.err
    );
    assert!(!dir_of(&u).join("patches.json").exists());
}

#[test]
fn add_creates_an_ignored_config_dates_entries_refuses_duplicates_and_takes_pr_titles() {
    let mut w = world();
    stub_gh(
        &mut w,
        vec![("acme/widget#109", gh("OPEN", "viewer: jump to blocked agents"))],
    );
    assert_eq!(
        run(&mut w, &["add", "#109"]).out,
        "added acme/widget#109: jump to blocked agents\n"
    );
    assert_eq!(git(&w, &w.clone, &["status", "--porcelain"]), "");
    assert_eq!(run(&mut w, &["add", "my-branch", "--description", "My change"]).code, 0);
    assert_eq!(run(&mut w, &["add", "other/widget:topic", "Topic"]).code, 0);
    let duplicate = run(&mut w, &["add", "109"]);
    assert_eq!(duplicate.code, 1);
    assert!(
        duplicate.err.contains("acme/widget#109 is already in the list"),
        "{}",
        duplicate.err
    );
    // A branch without a description is named by its branch; a PR needs its title.
    assert_eq!(
        run(&mut w, &["add", "other/widget:named"]).out,
        "added other/widget:named: named\n"
    );
    assert!(
        run(&mut w, &["add", "https://github.com/acme/widget/pull/109"])
            .err
            .contains("acme/widget#109 is already in the list")
    );
    assert!(
        run(&mut w, &["add", "https://github.com/other/widget/tree/topic"])
            .err
            .contains("other/widget:topic is already in the list")
    );
    let untitled = run(&mut w, &["add", "other/widget#7"]);
    assert_eq!(untitled.code, 1);
    assert!(untitled.err.contains("needs a description"), "{}", untitled.err);
    let saved = load(&w);
    let rows: Vec<(String, String, String)> = saved
        .patches
        .iter()
        .map(|p| (display(&p.source), p.description.clone(), p.added.clone()))
        .collect();
    let row = |a: &str, b: &str| (a.to_string(), b.to_string(), "2026-11-04".to_string());
    assert_eq!(
        rows,
        [
            row("acme/widget#109", "jump to blocked agents"),
            row("my-branch", "My change"),
            row("other/widget:topic", "Topic"),
            row("other/widget:named", "named"),
        ]
    );
    assert_eq!(run(&mut w, &["remove", "other/widget:named", "--reason", "x"]).code, 0);
    // The configuration header first (spec 002, FR-017): no local recipe, no build yet.
    let dir = dir_of(&w).display().to_string();
    assert_eq!(
        run(&mut w, &["list"]).out,
        format!(
            "data    {dir}\n\
             config  {dir}/patches.json  (local recipe: none)\n\
             build   {}/clone-debaser  (not created yet)\n\
             \n\
             debaser · 3 patches, merged in this order onto upstream/main\n\
             \n\
             #  PATCH               ADDED       DESCRIPTION\n\
             1  acme/widget#109     2026-11-04  jump to blocked agents\n\
             2  my-branch           2026-11-04  My change\n\
             3  other/widget:topic  2026-11-04  Topic\n\
             \n\
             1 retired patch; list --verbose shows them\n",
            w.root.display()
        )
    );
    let verbose = run(&mut w, &["list", "--verbose"]).out;
    assert!(
        verbose.ends_with(
            "\n1 retired patch\n\nPATCH               RETIRED     REASON\nother/widget:named  2026-11-04  x\n"
        ),
        "{verbose}"
    );
}

#[test]
fn list_marks_a_patch_with_an_acceptance_check_after_its_pin() {
    let mut w = world();
    branch(&mut w, "a", &[("a.txt", "a\n")]);
    branch(&mut w, "b", &[("b.txt", "b\n")]);
    let pin = git(&w, &w.clone, &["rev-parse", "a"]);
    configure(
        &w,
        &["a", "b"],
        Extra::default().patch(
            "a",
            serde_json::json!({ "pin": pin, "acceptance": { "run": ["true"] } }),
        ),
    );
    let out = run(&mut w, &["list"]).out;
    assert!(
        matches(
            &out,
            &format!(r"^1 +a +\S+ +about a \(pinned {}\) \(with check\)$", &pin[..7])
        ),
        "{out}"
    );
    assert!(matches(&out, r"^2 +b +\S+ +about b$"), "{out}");
    let json: serde_json::Value = serde_json::from_str(&run(&mut w, &["list", "--json"]).out).unwrap();
    let rows: Vec<(String, bool, Option<bool>)> = json["patches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["display"].as_str().unwrap().to_string(),
                p["hasCheck"].as_bool().unwrap(),
                p.get("verified").and_then(serde_json::Value::as_bool),
            )
        })
        .collect();
    assert_eq!(rows, [("a".to_string(), true, None), ("b".to_string(), false, None)]);
}

/// `parity:patches-remove` compares the output; this checks the retired entry.
#[test]
fn remove_retires_a_patch_with_its_reason_which_it_needs_off_a_terminal() {
    let mut w = world();
    configure(&w, &["my-branch", "#5"], Extra::default());
    let unexplained = run(&mut w, &["remove", "my-branch"]);
    assert_eq!(unexplained.code, 1);
    assert!(unexplained.err.contains("needs --reason"), "{}", unexplained.err);
    let removed = run(&mut w, &["remove", "my-branch", "--reason", "merged upstream"]);
    assert_eq!(removed.code, 0, "{}", removed.all());
    let saved = load(&w);
    let live: Vec<String> = saved.patches.iter().map(|p| display(&p.source)).collect();
    assert_eq!(live, ["acme/widget#5"]);
    assert_eq!(saved.retired.len(), 1);
    assert_eq!(saved.retired[0].reason, "merged upstream");
    assert_eq!(saved.retired[0].patch.description, "about my-branch");
    assert!(
        matches(&saved.retired[0].retired, r"^\d{4}-\d{2}-\d{2}$"),
        "{}",
        saved.retired[0].retired
    );
    assert!(
        run(&mut w, &["list"])
            .out
            .contains("1 retired patch; list --verbose shows them")
    );
    let listed = run(&mut w, &["list", "--verbose"]).out;
    assert!(listed.contains("acme/widget#5"), "{listed}");
    assert!(listed.contains("1 retired patch\n"), "{listed}");
    assert!(
        matches(&listed, r"^my-branch  \d{4}-\d{2}-\d{2}  merged upstream$"),
        "{listed}"
    );
    assert_eq!(run(&mut w, &["remove", "nope", "--reason", "x"]).code, 1);
}

/// `parity:cli-debaser-dir` compares the output; the directories are checked here.
#[test]
fn dir_and_debaser_dir_move_every_read_and_write_the_option_winning() {
    let mut w = world();
    let (dots, opt) = (w.root.join("dots"), w.root.join("opt"));
    fs::create_dir(&dots).unwrap();
    fs::create_dir(&opt).unwrap();
    let (via_env, via_option) = (dots.join("widget-build"), opt.join("db"));
    let env = || With {
        env: vec![("DEBASER_DIR".into(), via_env.display().to_string())],
        ..Default::default()
    };
    let option = via_option.display().to_string();
    let added = run_with(&mut w, env(), &["add", "a-branch", "--description", "A"]);
    assert_eq!(added.code, 0, "{}", added.all());
    assert!(via_env.join("patches.json").exists());
    let added = run_with(
        &mut w,
        env(),
        &["--dir", &option, "add", "b-branch", "--description", "B"],
    );
    assert_eq!(added.code, 0, "{}", added.all());
    let descriptions = |dir: &Path| -> Vec<String> {
        patchlist::load(dir)
            .unwrap()
            .expect("a patch list")
            .patches
            .into_iter()
            .map(|p| p.description)
            .collect()
    };
    assert_eq!(descriptions(&via_option), ["B"]);
    assert_eq!(descriptions(&via_env), ["A"]);
    assert!(run_with(&mut w, env(), &["list"]).out.contains("a-branch"));
    let listed = run_with(&mut w, env(), &[&format!("--dir={option}"), "list"]).out;
    assert!(listed.contains("b-branch"), "{listed}");
    assert!(!dir_of(&w).exists());
}

/// `parity:patches-add-branch-forms` compares the refusals' output; the
/// patch list file is checked here. Reading a patch list with credentials
/// is `core::patchlist`'s unit test.
#[test]
fn a_fork_url_with_credentials_is_refused_on_add() {
    let mut w = world();
    let added = run(
        &mut w,
        &[
            "add",
            "https://me:secret@git.example.org/x/widget.git#branch=fix",
            "--description",
            "X",
        ],
    );
    assert_eq!(added.code, 1);
    assert!(added.err.contains("carries credentials"), "{}", added.err);
    assert!(!added.err.contains("secret"), "{}", added.err);
    assert!(!dir_of(&w).join("patches.json").exists());
    let ssh = run(
        &mut w,
        &[
            "add",
            "ssh://git@git.example.org/x/widget.git#branch=fix",
            "--description",
            "X",
        ],
    );
    assert_eq!(ssh.code, 0, "{}", ssh.all());
}

/// `parity:patches-add-pin` compares the output; the stored pin is checked here.
#[test]
fn add_pin_stores_the_commit_and_list_marks_the_patch_as_pinned() {
    let mut w = world();
    let sha = branch(&mut w, "mine", &[("mine.txt", "1\n")]);
    configure(&w, &[], Extra::default());
    assert_eq!(run(&mut w, &["add", "mine", "Mine", "--pin", &sha]).code, 0);
    assert_eq!(load(&w).patches[0].pin.as_deref(), Some(sha.as_str()));
    assert!(run(&mut w, &["list"]).out.contains(&format!("pinned {}", &sha[..7])));
    let bad = run(&mut w, &["add", "other", "Other", "--pin", "nope"]);
    assert_eq!(bad.code, 1);
    assert!(bad.err.contains("--pin needs a commit"), "{}", bad.err);
    assert!(!read(dir_of(&w).join("patches.json")).contains("other"));
}

/// A patch list as someone writes it by hand: a schema of their own, keys
/// debaser does not know, defaults left out, and a layout of its own.
fn handwritten(patches: &str) -> String {
    format!(
        r#"{{
    "$schema": "https://example.org/my-schema.json",
    "version": 2.0,
    "note" : "caf\u00e9, {{not}} [json], \"quoted\"",
    "upstream": {{"repo": "acme/widget", "why": "ours"}},
    "rebase": "off",
    "patches": {patches}
}}"#
    )
}

/// Runs `args`, which must change `from` to `to` in the patch list, once, and
/// nothing else.
fn changes(w: &mut World, args: &[&str], from: &str, to: &str) {
    let path = dir_of(w).join("patches.json");
    let before = read(&path);
    assert_eq!(before.matches(from).count(), 1, "{from:?} in {before}");
    let r = run(w, args);
    assert_eq!(r.code, 0, "{args:?}: {}", r.all());
    assert_eq!(read(&path), before.replacen(from, to, 1), "{args:?}");
}

/// `pin` and the first build, which records the default build directory, write
/// one key each (issue #28).
#[test]
fn pin_and_the_first_build_keep_the_rest_of_the_document_byte_for_byte() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    let base = git(&w, &w.seed, &["rev-parse", "main"]);
    tag(&w, "v1.0.0", &base);
    let mine = r#"[ {"source": {"kind": "branch", "name": "mine", "x": 1}, "description": "Mine", "added": "2026-11-04", "x": [1.0]} ]"#;
    fs::write(dir_of(&w).join("patches.json"), handwritten(mine)).unwrap();
    changes(
        &mut w,
        &["build"],
        "\"rebase\": \"off\",",
        "\"rebase\": \"off\",\n    \"tree\": \"../clone-debaser\",",
    );
    changes(
        &mut w,
        &["pin", "v1.0.0"],
        r#""acme/widget","#,
        &format!(r#""acme/widget", "pin": {{"commit":"{base}","tag":"v1.0.0"}},"#),
    );
    // Within the pin, too, only what changes is written.
    let path = dir_of(&w).join("patches.json");
    let text = read(&path).replace(r#""tag":"v1.0.0""#, r#""tag" : "v1.0.0", "since": "May""#);
    fs::write(&path, text).unwrap();
    changes(&mut w, &["pin", &base], r#","tag" : "v1.0.0""#, "");
    changes(&mut w, &["pin", "v1.0.0"], r#""since""#, r#""tag": "v1.0.0", "since""#);
    let text = read(&path);
    let at = text.find(r#", "pin""#).unwrap();
    let pin = text[at..].split_inclusive('}').next().unwrap().to_string();
    changes(&mut w, &["pin", "--clear"], &pin, "");
}

/// The entry of `name` as someone writes it by hand; no two are laid out alike.
fn entry(name: &str) -> String {
    match name {
        "one" => r#"{ "added": "2026-11-04", "source": {"kind": "branch", "name": "one"}, "description": "caf\u00e9", "ticket": 1.0 }"#.into(),
        "two" => "{\n            \"description\": \"Two\",\n            \"source\": { \"name\": \"two\", \"kind\": \"branch\", \"x\": [1,2] },\n            \"added\": \"2026-11-04\"\n        }".into(),
        _ => format!("{{\"source\":{{\"kind\":\"branch\",\"name\":\"{name}\"}},\"description\":\"D\",\"added\":\"2026-11-04\",\"by\":\"me\"}}"),
    }
}

/// `add`, `remove` and `move` write the entries they change and nothing else:
/// an entry that moves keeps its text (issue #28).
#[test]
fn add_remove_and_move_keep_everything_else_byte_for_byte() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    let (one, two, three) = (entry("one"), entry("two"), entry("three"));
    // Three entries with a different gap before each.
    let listed = |a: &str, b: &str, c: &str| format!("[\n        {a},\n\n        {b} ,\n        {c}\n    ]");
    let all = listed(&one, &two, &three);
    fs::write(dir_of(&w).join("patches.json"), handwritten(&all)).unwrap();
    changes(
        &mut w,
        &["move", "3", "--before", "1"],
        &all,
        &listed(&three, &one, &two),
    );
    changes(
        &mut w,
        &["move", "three", "--after", "two"],
        &listed(&three, &one, &two),
        &all,
    );

    // The entry goes with its unknown keys; `retired` was not there yet.
    let retired_two = two.replace(
        "\"added\": \"2026-11-04\"",
        "\"added\": \"2026-11-04\",\n            \"retired\": \"2026-11-04\",\n            \"reason\": \"merged\"",
    );
    changes(
        &mut w,
        &["remove", "two", "--reason", "merged"],
        &format!("{all}\n"),
        &format!("[\n        {one} ,\n        {three}\n    ],\n    \"retired\": [\n        {retired_two}\n    ]\n"),
    );
    let retired_one = one.replace(
        "\"description\": \"caf\\u00e9\"",
        "\"description\": \"caf\\u00e9\", \"retired\": \"2026-11-04\", \"reason\": \"no\"",
    );
    // A second one goes to the end of `retired`; both arrays change in one write.
    let path = dir_of(&w).join("patches.json");
    let want = read(&path)
        .replace(&format!("{one} ,\n        "), "")
        .replace(&retired_two, &format!("{retired_two},\n        {retired_one}"));
    let r = run(&mut w, &["remove", "--index", "1", "--reason", "no"]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert_eq!(read(&path), want);

    let new = |name: &str, d: &str| {
        format!(
            "{{\n            \"source\": {{\n                \"kind\": \"branch\",\n                \"name\": \"{name}\"\n            }},\n            \"description\": \"{d}\",\n            \"added\": \"2026-11-04\"\n        }}"
        )
    };
    changes(
        &mut w,
        &["add", "four", "Four"],
        &three,
        &format!("{three},\n        {}", new("four", "Four")),
    );
    changes(
        &mut w,
        &["add", "five", "Five", "--before", "three"],
        &three,
        &format!("{},\n        {three}", new("five", "Five")),
    );
}

/// A patch list that is on one line stays on one line, and one that is as
/// debaser writes it stays as debaser writes it.
#[test]
fn add_and_remove_follow_the_layout_there_is() {
    let mut w = world();
    configure_tree(&w, &[], Extra::default());
    let path = dir_of(&w).join("patches.json");
    let line = r#"{"version":2,"upstream":{"repo":"acme/widget"},"patches":[],"x":1}"#;
    fs::write(&path, line).unwrap();
    let four = r#"{"source":{"kind":"branch","name":"four"},"description":"Four","added":"2026-11-04"}"#;
    changes(&mut w, &["add", "four", "Four"], "[]", &format!("[{four}]"));
    let gone = r#","retired":"2026-11-04","reason":"no"}"#;
    changes(
        &mut w,
        &["remove", "four", "--reason", "no"],
        &format!("[{four}]"),
        &format!(r#"[],"retired":[{}{gone}]"#, four.strip_suffix('}').unwrap()),
    );

    configure_tree(&w, &["one", "two", "three"], Extra::default());
    for args in [
        &["add", "four", "Four"][..],
        &["add", "five", "Five", "--before", "1"],
        &["move", "one", "--after", "four"],
        &["remove", "two", "--reason", "a"],
        &["remove", "five", "--reason", "b"],
        &["remove", "three", "--reason", "c"],
        &["remove", "four", "--reason", "d"],
        &["remove", "one", "--reason", "e"],
        &["add", "one", "One again"],
    ] {
        let r = run(&mut w, args);
        assert_eq!(r.code, 0, "{args:?}: {}", r.all());
        assert_eq!(read(&path), debaser::core::json::to_pretty(&load(&w)), "{args:?}");
    }
}
