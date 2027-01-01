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
        ("#74", "@", "branch"),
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

#[test]
fn build_reuses_the_substitute_and_checks_the_original_slot() {
    let mut w = world();
    let original = external_pr(&mut w, &[("base.txt", &conflicting_line("PR"))]);
    let upstream = upstream_moves(&mut w, &[("base.txt", &conflicting_line("UPSTREAM"))]);
    branch(&mut w, "second", &[("later.txt", "later\n")]);
    let h = stub_harness(&w, take_theirs());
    let extra = Extra::list(json!({ "harness": h.config(json!({})) }))
        .patch("#74", json!({ "acceptance": { "run": ["test", "-f", "later.txt"] } }));
    configure_own(&w, &["#74", "second"], extra);
    run_ok(&mut w, &["substitute", PR, COPY]);
    run_ok(&mut w, &["build"]);
    let candidate = git(&w, &w.clone, &["rev-parse", COPY]);
    assert_ne!(candidate, original);
    git(&w, &w.clone, &["merge-base", "--is-ancestor", &upstream, &candidate]);
    let original_ref = "refs/debaser/acme/widget/pull/74";
    assert_eq!(git(&w, &w.clone, &["rev-parse", original_ref]), original);
    let calls = h.calls();
    assert!(calls > 0);
    run_ok(&mut w, &["build"]);
    assert_eq!(git(&w, &w.clone, &["rev-parse", COPY]), candidate);
    assert_eq!(h.calls(), calls);
    assert_eq!(read(w.clone.join("base.txt")), conflicting_line("PR"));
}

#[test]
fn stale_or_unfetchable_original_stops_build_and_rebase_before_branch_updates() {
    let mut w = world();
    let original = external_pr(&mut w, &[("tricks.txt", "first\n")]);
    let own = branch(&mut w, "own", &[("own.txt", "own\n")]);
    configure_own(&w, &["own", "#74"], Extra::default());
    run_ok(&mut w, &["substitute", PR, COPY]);
    upstream_moves(&mut w, &[("new.txt", "new\n")]);
    pull_request(&mut w, "acme/widget", 74, &[("tricks.txt", "v2\n")]);
    for cmd in ["build", "rebase"] {
        let result = run(&mut w, &[cmd]);
        assert_ne!(result.code, 0, "{}", result.all());
        assert!(result.all().contains("original PR head moved"), "{}", result.all());
        assert_eq!(git(&w, &w.clone, &["rev-parse", "own"]), own);
        assert_eq!(git(&w, &w.clone, &["rev-parse", COPY]), original);
        assert!(try_git(&w, &w.clone, &["rev-parse", "--verify", "refs/heads/debaser"]).is_none());
    }
    let fresh = pull_request(&mut w, "acme/widget", 74, &[("tricks.txt", "v3\n")]);
    run_ok(&mut w, &["substitute", PR, "rebase/v3"]);
    assert_eq!(git(&w, &w.clone, &["rev-parse", "rebase/v3"]), fresh);
    git(&w, &w.upstream, &["update-ref", "-d", "refs/pull/74/head"]);
    let result = run(&mut w, &["build"]);
    assert_ne!(result.code, 0);
    assert!(
        result.all().contains("cannot verify the original PR head"),
        "{}",
        result.all()
    );
}

#[test]
fn upstream_merge_skips_a_missing_substitute() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "tricks\n")]);
    configure_own(&w, &["#74"], Extra::default());
    run_ok(&mut w, &["substitute", PR, COPY]);
    git(&w, &w.clone, &["branch", "-D", COPY]);
    let merged = upstream_moves(&mut w, &[("tricks.txt", "squashed\n")]);
    stub_gh(
        &mut w,
        vec![(
            PR,
            GhAnswer {
                merge_commit: Some(merged),
                ..gh("MERGED", "Tricks")
            },
        )],
    );
    let result = run_ok(&mut w, &["build", "--json"]);
    let result: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(result["patches"][0]["state"], "skipped-merged");
}

#[test]
fn resume_uses_the_planned_substitute_after_the_pr_moves() {
    let mut w = world();
    external_pr(
        &mut w,
        &[("base.txt", &conflicting_line("FIRST")), ("pr.txt", "original\n")],
    );
    branch(&mut w, "second", &[("base.txt", &conflicting_line("SECOND"))]);
    configure(&w, &["#74", "second"], Extra::default());
    run_ok(&mut w, &["substitute", PR, COPY]);
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 2, "{}", stopped.all());
    let refused = run(&mut w, &["substitute", PR, "--clear"]);
    assert_ne!(refused.code, 0);
    assert!(refused.all().contains("stopped"), "{}", refused.all());
    pull_request(&mut w, "acme/widget", 74, &[("pr.txt", "new\n")]);
    git(&w, &w.clone, &["checkout", "--theirs", "--", "base.txt"]);
    git(&w, &w.clone, &["add", "base.txt"]);
    run_ok(&mut w, &["continue"]);
    assert_eq!(read(w.clone.join("pr.txt")), "original\n");
    let result = run(&mut w, &["build"]);
    assert_ne!(result.code, 0);
    assert!(result.all().contains("original PR head moved"), "{}", result.all());
}

#[test]
fn status_distinguishes_cached_and_fetched_pr_heads() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "original\n")]);
    configure_own(&w, &["#74"], Extra::default());
    run_ok(&mut w, &["substitute", PR, COPY]);
    pull_request(&mut w, "acme/widget", 74, &[("tricks.txt", "new\n")]);
    let status = |w: &mut World, args| {
        let out = run_ok(w, args).out;
        serde_json::from_str::<Value>(&out).unwrap()["patches"][0]["substitution"].clone()
    };
    let cached = status(&mut w, &["status", "--json"][..]);
    assert_eq!(cached["freshness"], "current");
    assert_eq!(cached["fetched"], false);
    let changed = status(&mut w, &["status", "--fetch", "--json"]);
    assert_eq!(changed["freshness"], "stale");
    assert_eq!(changed["fetched"], true);
    assert!(
        changed["action"]
            .as_str()
            .is_some_and(|action| action.contains("--clear"))
    );
    assert!(run_ok(&mut w, &["status"]).out.contains("prepare a fresh copy"));
    git(&w, &w.upstream, &["update-ref", "-d", "refs/pull/74/head"]);
    let unknown = status(&mut w, &["status", "--fetch", "--json"]);
    assert_eq!(unknown["freshness"], "unknown");
    assert_eq!(unknown["fetched"], false);
}

#[test]
fn reports_keep_the_pr_and_effective_commit_in_one_slot() {
    let mut w = world();
    let original = external_pr(&mut w, &[("tricks.txt", "tricks\n")]);
    upstream_moves(&mut w, &[("new.txt", "new\n")]);
    configure_own(&w, &["#74"], Extra::default());
    run_ok(&mut w, &["substitute", PR, COPY]);
    assert!(run_ok(&mut w, &["list"]).out.contains(COPY));
    let result: Value = serde_json::from_str(&run_ok(&mut w, &["build", "--json"]).out).unwrap();
    let effective = git(&w, &w.clone, &["rev-parse", COPY]);
    assert_ne!(original, effective);
    let row = &result["patches"][0];
    assert_eq!(row["display"], PR);
    assert_eq!(row["pr"]["url"], "https://github.com/acme/widget/pull/74");
    assert_eq!(row["substitution"]["originalHead"], original);
    assert_eq!(row["substitution"]["effectiveCommit"], effective);
    let manifest: Value = serde_json::from_str(&read(dir_of(&w).join("manifest.json"))).unwrap();
    assert_eq!(manifest["patches"][0]["substitution"], row["substitution"]);
    assert_eq!(manifest["patches"][0]["commit"], effective);
}

#[test]
fn pending_push_cannot_follow_a_changed_origin() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "original\n")]);
    upstream_moves(&mut w, &[("new.txt", "new\n")]);
    configure_own(&w, &["#74"], Extra::default());
    run_ok(&mut w, &["substitute", PR, COPY]);
    run_ok(&mut w, &["rebase"]);
    let candidate = git(&w, &w.clone, &["rev-parse", COPY]);
    let elsewhere = w.root.join("elsewhere.git");
    git(&w, &w.clone, &["init", "--bare", elsewhere.to_str().unwrap()]);
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "--push", "origin", elsewhere.to_str().unwrap()],
    );
    let refused = run(&mut w, &["push", COPY]);
    assert_ne!(refused.code, 0);
    assert!(refused.all().contains("recorded fork"), "{}", refused.all());
    let reference = format!("refs/heads/{COPY}");
    assert!(try_git(&w, &elsewhere, &["rev-parse", "--verify", &reference]).is_none());
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "--push", "origin", fork(&w).to_str().unwrap()],
    );
    pull_request(&mut w, "acme/widget", 74, &[("tricks.txt", "new\n")]);
    run_ok(&mut w, &["push", COPY]);
    assert_eq!(git(&w, &fork(&w), &["rev-parse", &reference]), candidate);
}

#[test]
fn handoff_uses_the_current_published_sha_and_matching_checks() {
    let mut w = world();
    let original = external_pr(&mut w, &[("tricks.txt", "original\n")]);
    let upstream = upstream_moves(&mut w, &[("new.txt", "new\n")]);
    configure_own(&w, &["#74"], Extra::default());
    run_ok(&mut w, &["substitute", PR, COPY]);
    run_ok(&mut w, &["build"]);
    let candidate = git(&w, &w.clone, &["rev-parse", COPY]);
    let handoff = &["substitute", PR, "--handoff"];
    let unpublished = run(&mut w, handoff);
    assert_ne!(unpublished.code, 0);
    assert!(unpublished.all().contains("publish"), "{}", unpublished.all());
    run_ok(&mut w, &["push", COPY]);
    let report = run_ok(&mut w, handoff).out;
    for text in [
        PR,
        COPY,
        &original,
        &upstream,
        &candidate,
        "range-diff",
        "Standalone checks passed",
        "Integration checks passed",
        "force-with-lease",
    ] {
        assert!(report.contains(text), "{text}: {report}");
    }
    git(&w, &w.clone, &["checkout", COPY]);
    let updated = commit(
        &w,
        &w.clone,
        &[("tricks.txt", "manual update\n")],
        "manually update the rebase",
    );
    let older = run(&mut w, handoff);
    assert_ne!(older.code, 0);
    assert!(older.all().contains("publish"), "{}", older.all());
    git(&w, &w.clone, &["push", "origin", COPY]);
    let manual = run_ok(&mut w, handoff).out;
    assert!(manual.contains(&updated));
    assert!(manual.contains("comparison base"));
    assert!(manual.contains("Standalone checks unverified"));
    assert!(manual.contains("Integration checks unverified"));
    pull_request(&mut w, "acme/widget", 74, &[("tricks.txt", "v2\n")]);
    let stale = run(&mut w, handoff);
    assert_ne!(stale.code, 0);
    assert!(stale.all().contains("original PR head moved"), "{}", stale.all());
}

#[test]
fn stacked_patch_builds_after_restacking_on_the_substitute() {
    let mut w = world();
    let original = external_pr(
        &mut w,
        &[("base.txt", &conflicting_line("PR")), ("tricks.txt", "tricks\n")],
    );
    configure_own(&w, &["#74"], Extra::default());
    run_ok(&mut w, &["substitute", PR, COPY]);
    branch_from(&mut w, "title", &[("title.txt", "title from tricks\n")], &original);
    upstream_moves(&mut w, &[("base.txt", &conflicting_line("UPSTREAM"))]);
    let h = stub_harness(&w, take_theirs());
    let mut list = patch_list(&w);
    list["harness"] = h.config(json!({}));
    std::fs::write(dir_of(&w).join("patches.json"), list.to_string()).unwrap();
    run_ok(&mut w, &["rebase"]);
    let candidate = git(&w, &w.clone, &["rev-parse", COPY]);
    git(&w, &w.clone, &["rebase", "--onto", &candidate, &original, "title"]);
    git(&w, &w.clone, &["checkout", "main"]);
    run_ok(&mut w, &["add", "title", "title"]);
    let result: Value = serde_json::from_str(&run_ok(&mut w, &["build", "--rebase", "off", "--json"]).out).unwrap();
    assert_eq!(result["patches"][0]["display"], PR);
    assert_eq!(result["patches"][1]["display"], "title");
    assert_eq!(read(w.clone.join("tricks.txt")), "tricks\n");
    assert_eq!(read(w.clone.join("title.txt")), "title from tricks\n");
    git(
        &w,
        &w.clone,
        &["push", "upstream", &format!("{candidate}:refs/heads/main")],
    );
    git(
        &w,
        &w.clone,
        &["push", "--force", "upstream", &format!("{candidate}:refs/pull/74/head")],
    );
    run_ok(&mut w, &["substitute", PR, "--clear"]);
    let after: Value = serde_json::from_str(&run_ok(&mut w, &["build", "--rebase", "off", "--json"]).out).unwrap();
    assert_eq!(after["patches"][0]["state"], "skipped-merged");
    assert_eq!(read(w.clone.join("title.txt")), "title from tricks\n");
}

#[test]
fn build_does_not_reset_a_substitute_after_the_integration_branch_is_renamed() {
    for (copy, integration) in [(COPY, COPY), ("build-preview-prev", "build-preview")] {
        let mut w = world();
        let original = external_pr(&mut w, &[("tricks.txt", "original\n")]);
        upstream_moves(&mut w, &[("new.txt", "new\n")]);
        configure_own(&w, &["#74"], Extra::default());
        run_ok(&mut w, &["substitute", PR, copy]);
        let mut list = patch_list(&w);
        list["branch"] = json!(integration);
        std::fs::write(dir_of(&w).join("patches.json"), list.to_string()).unwrap();
        branch(
            &mut w,
            if copy == integration { "other" } else { integration },
            &[("existing.txt", "existing\n")],
        );
        let result = run(&mut w, &["build", "--rebase", "off"]);
        assert_ne!(result.code, 0, "{}", result.all());
        assert!(result.all().contains("branch debaser resets"), "{}", result.all());
        assert_eq!(git(&w, &w.clone, &["rev-parse", copy]), original);
    }
}

#[test]
fn pending_push_ignores_a_same_named_branch_on_origins_fetch_side() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "original\n")]);
    upstream_moves(&mut w, &[("new.txt", "new\n")]);
    configure_own(&w, &["#74"], Extra::default());
    let fetch_side = w.root.join("fetch-side.git");
    git(&w, &w.clone, &["init", "--bare", fetch_side.to_str().unwrap()]);
    git(
        &w,
        &w.clone,
        &["push", fetch_side.to_str().unwrap(), &format!("HEAD:refs/heads/{COPY}")],
    );
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "origin", fetch_side.to_str().unwrap()],
    );
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "--push", "origin", fork(&w).to_str().unwrap()],
    );
    git(&w, &w.clone, &["fetch", "origin"]);
    run_ok(&mut w, &["substitute", PR, COPY]);
    run_ok(&mut w, &["rebase"]);
    let candidate = git(&w, &w.clone, &["rev-parse", COPY]);
    run_ok(&mut w, &["push", COPY]);
    let pushed = try_git(&w, &fork(&w), &["rev-parse", "--verify", &format!("refs/heads/{COPY}")]);
    assert_eq!(pushed.as_deref(), Some(candidate.as_str()));
}

#[test]
fn handoff_reports_the_latest_flaky_acceptance_for_the_same_candidate() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "original\n")]);
    upstream_moves(&mut w, &[("new.txt", "new\n")]);
    let flag = w.root.join("acceptance-seen");
    std::fs::write(&flag, "").unwrap();
    let command = [
        "sh",
        "-c",
        "test -e \"$1\" && exit 0; touch \"$1\"; exit 1",
        "check",
        flag.to_str().unwrap(),
    ];
    configure_own(
        &w,
        &["#74"],
        Extra::default().patch(
            "#74",
            json!({
                "acceptance": { "run": command }
            }),
        ),
    );
    run_ok(&mut w, &["substitute", PR, COPY]);
    run_ok(&mut w, &["build"]);
    run_ok(&mut w, &["push", COPY]);
    std::fs::remove_file(flag).unwrap();
    run_ok(&mut w, &["build"]);
    let report = run_ok(&mut w, &["substitute", PR, "--handoff"]).out;
    assert!(report.contains("Patch acceptance flaky"), "{report}");
}

#[test]
fn rejects_pinned_and_own_pull_requests() {
    let mut w = world();
    let original = external_pr(&mut w, &[("tricks.txt", "original\n")]);
    own_pull_request(&mut w, 75, "feature", &[("own.txt", "owned\n")]);
    stub_gh(
        &mut w,
        vec![(
            "acme/widget#75",
            GhAnswer {
                head: Some("me/widget:feature".into()),
                ..gh("OPEN", "Own PR")
            },
        )],
    );
    configure_own(
        &w,
        &["#74", "#75"],
        Extra::default().patch("#74", json!({ "pin": original })),
    );
    for (pr, diagnostic) in [("#74", "is pinned"), ("#75", "already comes from your fork")] {
        let rejected = run(&mut w, &["substitute", pr, COPY]);
        assert_ne!(rejected.code, 0);
        assert!(rejected.all().contains(diagnostic), "{}", rejected.all());
    }
    assert!(try_git(&w, &w.clone, &["rev-parse", "--verify", &format!("refs/heads/{COPY}")]).is_none());
}

#[test]
fn publish_cannot_take_over_a_registered_substitute_branch() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "original\n")]);
    configure_own(&w, &["#74"], Extra::default());
    run_ok(&mut w, &["substitute", PR, COPY]);
    let mut list = patch_list(&w);
    list["publish"] = json!({ "remote": "origin", "branch": COPY });
    std::fs::write(dir_of(&w).join("patches.json"), list.to_string()).unwrap();
    let result = run(&mut w, &["build", "--publish"]);
    assert_ne!(result.code, 0, "{}", result.all());
    assert!(result.all().contains("is a substitute branch"), "{}", result.all());
    assert!(try_git(&w, &fork(&w), &["rev-parse", "--verify", &format!("refs/heads/{COPY}")]).is_none());
}

#[test]
fn substituting_and_clearing_change_only_the_substitution_in_patches_json() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "tricks\n")]);
    configure_own(&w, &["own", "#74"], Extra::default());
    let path = dir_of(&w).join("patches.json");
    // Laid out by hand, with keys debaser does not know.
    let entry = r#"{ "added": "2026-11-04", "source": {"kind": "pr", "repo": "acme/widget", "number": 74}, "description": "caf\u00e9", "ticket": 1.0 }"#;
    let mut list = patch_list(&w);
    list["patches"][1] = json!("ENTRY");
    list["note"] = json!("mine");
    let before = serde_json::to_string_pretty(&list).unwrap().replace("\"ENTRY\"", entry);
    std::fs::write(&path, &before).unwrap();
    run_ok(&mut w, &["substitute", PR, COPY]);
    let after = read(&path);
    let at = after
        .find(r#", "substitution""#)
        .unwrap_or_else(|| panic!("no substitution beside the entry's keys:\n{after}"));
    let end = at + after[at..].find('}').unwrap() + 1;
    assert_eq!(format!("{}{}", &after[..at], &after[end..]), before);
    // Replacing a substitute writes no second one.
    run_ok(&mut w, &["substitute", PR, "rebase/new"]);
    assert_eq!(read(&path), after.replace(COPY, "rebase/new"));
    run_ok(&mut w, &["substitute", PR, "--clear"]);
    assert_eq!(read(&path), before);
}

#[test]
fn a_null_substitution_counts_as_none() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "tricks\n")]);
    configure_own(
        &w,
        &["#74", "own"],
        Extra::default()
            .patch("#74", json!({ "substitution": null }))
            .patch("own", json!({ "substitution": null })),
    );
    run_ok(&mut w, &["list"]);
}

#[test]
fn a_push_without_a_name_reports_a_substitute_whose_fork_changed() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "original\n")]);
    upstream_moves(&mut w, &[("new.txt", "new\n")]);
    configure_own(&w, &["#74"], Extra::default());
    run_ok(&mut w, &["substitute", PR, COPY]);
    run_ok(&mut w, &["rebase"]);
    let elsewhere = w.root.join("elsewhere.git");
    git(&w, &w.clone, &["init", "--bare", elsewhere.to_str().unwrap()]);
    git(
        &w,
        &w.clone,
        &["remote", "set-url", "--push", "origin", elsewhere.to_str().unwrap()],
    );
    let pushed = run_ok(&mut w, &["push"]);
    let line = format!("  not pushed {COPY}: origin no longer pushes to the recorded fork\n");
    assert!(pushed.out.contains(&line), "{}", pushed.out);
    let reference = format!("refs/heads/{COPY}");
    assert!(try_git(&w, &elsewhere, &["rev-parse", "--verify", &reference]).is_none());
}

#[test]
fn export_shares_the_pushed_substitute_and_warns_that_the_pr_link_is_lost() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "original\n")]);
    upstream_moves(&mut w, &[("new.txt", "new\n")]);
    configure_own(
        &w,
        &["#74"],
        Extra::default().patch("#74", json!({ "acceptance": { "run": ["true"] } })),
    );
    run_ok(&mut w, &["substitute", PR, COPY]);
    run_ok(&mut w, &["rebase"]);
    let unpushed = run(&mut w, &["export"]);
    assert_eq!(unpushed.code, 1, "{}", unpushed.all());
    let push_first = format!("{COPY} has no pushed copy on the fork; push it first: debaser push {COPY}");
    assert!(unpushed.err.contains(&push_first), "{}", unpushed.err);
    run_ok(&mut w, &["push", COPY]);
    let exported = run_ok(&mut w, &["export"]);
    let doc: Value = serde_json::from_str(&exported.out).unwrap();
    let patch = &doc["patches"][0];
    assert_eq!(
        patch["source"],
        json!({ "kind": "fork-branch", "repo": "me/widget", "branch": COPY })
    );
    assert_eq!(patch["description"], "about #74");
    assert_eq!(patch["acceptance"]["run"], json!(["true"]));
    let warning = format!("warning: the receiver gets {COPY} in place of {PR}, without the link to the PR");
    assert!(exported.err.contains(&warning), "{}", exported.err);
}

#[test]
fn export_stops_when_origin_no_longer_pushes_to_the_substitutes_fork() {
    let mut w = world();
    external_pr(&mut w, &[("tricks.txt", "original\n")]);
    configure_own(&w, &["#74"], Extra::default());
    run_ok(&mut w, &["substitute", PR, COPY]);
    git(&w, &w.clone, &["push", "origin", COPY]);
    let path = dir_of(&w).join("patches.json");
    let mut list = patch_list(&w);
    list["patches"][0]["substitution"]["fork"] = json!("https://github.com/me/elsewhere.git");
    std::fs::write(&path, list.to_string()).unwrap();
    let stopped = run(&mut w, &["export"]);
    assert_eq!(stopped.code, 1, "{}", stopped.all());
    let reason = format!("cannot export: {COPY}: origin no longer pushes to the recorded fork");
    assert!(stopped.err.contains(&reason), "{}", stopped.err);
}

/// A substitute under a pin is an own branch: what counts is the tip that is
/// merged, after the rebase, not the one that was fetched.
#[test]
fn a_substitute_under_a_pin_warns_only_when_newer_commits_reach_the_build() {
    let mut w = world();
    let tagged = git(&w, &w.seed, &["rev-parse", "main"]);
    tag(&w, "v1.0.0", &tagged);
    let newer = upstream_moves(&mut w, &[("up.txt", "up\n")]);
    external_pr(&mut w, &[("tricks.txt", "tricks\n")]);
    configure_own(&w, &["#74"], Extra::default());
    run_ok(&mut w, &["pin", "v1.0.0"]);
    run_ok(&mut w, &["substitute", PR, COPY]);
    let warning = format!("{PR} brings 1 upstream commit newer than the pin");
    let kept = run_ok(&mut w, &["build", "--rebase", "off"]);
    assert_eq!(kept.out.matches(&warning).count(), 1, "{}", kept.all());
    let rebased = run_ok(&mut w, &["build"]);
    assert_eq!(git(&w, &w.clone, &["rev-parse", &format!("{COPY}^")]), tagged);
    assert!(try_git(&w, &w.clone, &["merge-base", "--is-ancestor", &newer, "debaser"]).is_none());
    assert!(!rebased.all().contains("newer than the pin"), "{}", rebased.all());
}
