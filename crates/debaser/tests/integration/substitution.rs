use serde_json::{Value, json};

use crate::common::*;

const PR: &str = "acme/widget#74";
const COPY: &str = "rebase/widget-74";

fn external_pr(w: &mut World, files: &[(&str, &str)]) -> String {
    let head = pull_request(w, "acme/widget", 74, files);
    stub_gh(
        w,
        vec![(
            PR,
            GhAnswer {
                head: Some("acme/widget:tricks".into()),
                ..gh("OPEN", "Tricks")
            },
        )],
    );
    head
}

fn patch_list(w: &World) -> Value {
    serde_json::from_str(&read(dir_of(w).join("patches.json"))).unwrap()
}

fn run_ok(w: &mut World, args: &[&str]) -> Run {
    let result = run(w, args);
    assert_eq!(result.code, 0, "{}", result.all());
    result
}

#[test]
fn creates_and_clears_a_substitute_in_place() {
    let mut w = world();
    let original = external_pr(&mut w, &[("tricks.txt", "tricks\n")]);
    let upstream = git(&w, &w.clone, &["rev-parse", "upstream/main"]);
    configure_own(
        &w,
        &["own", "#74"],
        Extra::default().patch("#74", json!({ "acceptance": { "run": ["true"] } })),
    );
    let before = patch_list(&w);
    run_ok(&mut w, &["substitute", "#74", COPY]);
    let after = patch_list(&w);
    assert_eq!(after["patches"][1]["substitution"]["originalHead"], original);
    assert_eq!(after["patches"][1]["substitution"]["originalUpstream"], upstream);
    assert_eq!(git(&w, &w.clone, &["rev-parse", COPY]), original);
    run_ok(&mut w, &["substitute", PR, "--clear"]);
    assert_eq!(patch_list(&w)["patches"], before["patches"]);
    assert_eq!(git(&w, &w.clone, &["rev-parse", COPY]), original);
    run_ok(&mut w, &["substitute", PR, "rebase/new"]);
    assert_eq!(git(&w, &w.clone, &["rev-parse", COPY]), original);
    run_ok(&mut w, &["remove", PR, "--reason", "retired"]);
    run_ok(&mut w, &["add", PR, "Tricks"]);
    let after = patch_list(&w);
    assert!(after["patches"][1].get("substitution").is_none());
    assert_eq!(after["retired"][0]["substitution"]["branch"], "rebase/new");
}

#[test]
fn refuses_collisions_and_invalid_sources() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "tricks\n")]);
    let existing = branch(&mut w, COPY, &[("owned.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "origin", COPY]);
    git(&w, &w.clone, &["branch", "-D", COPY]);
    configure_own(&w, &["plain", "#74"], Extra::default());
    let before = patch_list(&w);
    for (source, branch, diagnostic) in [
        ("#74", COPY, "already exists"),
        ("#74", "bad..name", "branch"),
        ("plain", "rebase/new", "pull request"),
        ("#74", "main", "reserved"),
    ] {
        let rejected = run(&mut w, &["substitute", source, branch]);
        assert_ne!(rejected.code, 0);
        assert!(rejected.all().contains(diagnostic), "{}", rejected.all());
    }
    assert_eq!(patch_list(&w), before);
    assert_eq!(git(&w, &w.clone, &["rev-parse", &format!("origin/{COPY}")]), existing);
}
