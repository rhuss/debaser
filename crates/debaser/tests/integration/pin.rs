//! The upstream pin (spec 014, User Story 1): `debaser pin`, pinned builds,
//! and every surface that names the pinned base.

use std::fs;

use serde_json::{Value, json};

use crate::common::*;

/// The commit upstream's main starts with (the world's `base` commit).
fn base(w: &World) -> String {
    git(w, &w.seed, &["rev-parse", "main"])
}

/// The first seven characters of `sha`.
fn short(sha: &str) -> &str {
    &sha[..7]
}

/// A world whose upstream has `v1.0.0` on its first commit and one newer
/// commit on main, with an empty patch list: (world, tagged, newer).
fn tagged_world() -> (World, String, String) {
    let mut w = world();
    let tagged = base(&w);
    tag(&w, "v1.0.0", &tagged);
    let newer = upstream_moves(&mut w, &[("up.txt", "up\n")]);
    configure(&w, &[], Extra::default());
    (w, tagged, newer)
}

/// The integration branch's upstream base: the first commit on its
/// first-parent line that is no merge.
fn built_base(w: &World) -> String {
    git(
        w,
        &w.clone,
        &["rev-list", "--first-parent", "--no-merges", "-n1", "debaser"],
    )
}

fn ok(r: &Run) {
    assert_eq!(r.code, 0, "{}", r.all());
}

fn has(text: &str, part: &str) {
    assert!(text.contains(part), "{part:?} not in\n{text}");
}

/// A tag `name` on a commit of a release branch only (not on main): the commit.
fn release_tag(w: &World, name: &str, files: Files) -> String {
    // Off the first commit, behind main's newer commits.
    let tagged = git(w, &w.seed, &["rev-list", "--max-parents=0", "main"]);
    git(w, &w.seed, &["checkout", "-q", "-b", &format!("rel-{name}"), &tagged]);
    let commit = commit(w, &w.seed, files, &format!("release {name}"));
    git(w, &w.seed, &["checkout", "-q", "main"]);
    tag(w, name, &commit);
    commit
}

// T006: the pin verb.

#[test]
fn pin_shows_pins_a_tag_and_shows_the_pin() {
    let (mut w, tagged, _) = tagged_world();
    let shown = run(&mut w, &["pin"]);
    ok(&shown);
    assert_eq!(shown.out, "following upstream/main\n");
    let doc: Value = serde_json::from_str(&run(&mut w, &["pin", "--json"]).out).unwrap();
    assert_eq!(doc, json!({ "pin": null, "following": "upstream/main" }));
    let pinned = run(&mut w, &["pin", "v1.0.0"]);
    ok(&pinned);
    assert_eq!(pinned.out, format!("pinned at v1.0.0 ({tagged})\n"));
    assert_eq!(
        list_json(&w)["upstream"]["pin"],
        json!({ "commit": tagged, "tag": "v1.0.0" })
    );
    assert_eq!(tip(&w, "refs/debaser/upstream_pin").as_deref(), Some(tagged.as_str()));
    let shown = run(&mut w, &["pin"]);
    assert_eq!(
        shown.out,
        format!("pinned at v1.0.0 ({}) on upstream/main\n", short(&tagged))
    );
    let doc: Value = serde_json::from_str(&run(&mut w, &["pin", "--json"]).out).unwrap();
    assert_eq!(
        doc,
        json!({ "pin": { "commit": tagged, "tag": "v1.0.0" }, "following": "upstream/main" })
    );
}

#[test]
fn pin_takes_a_full_or_an_abbreviated_commit() {
    let (mut w, tagged, newer) = tagged_world();
    let full = run(&mut w, &["pin", &newer]);
    ok(&full);
    assert_eq!(full.out, format!("pinned at {newer}\n"));
    assert_eq!(list_json(&w)["upstream"]["pin"], json!({ "commit": newer }));
    let abbreviated = run(&mut w, &["pin", &tagged[..8]]);
    ok(&abbreviated);
    assert_eq!(abbreviated.out, format!("pinned at {tagged}\n"));
    assert_eq!(list_json(&w)["upstream"]["pin"], json!({ "commit": tagged }));
    let doc: Value = serde_json::from_str(&run(&mut w, &["pin", "--json"]).out).unwrap();
    assert_eq!(doc["pin"], json!({ "commit": tagged, "tag": null }));
}

/// A short commit resolves among the tracked branch and the tags only: a
/// local ref that happens to be named like the prefix is never used (FR-002).
#[test]
fn a_short_commit_never_resolves_through_a_local_ref_name() {
    let (mut w, tagged, newer) = tagged_world();
    // A local branch named like the abbreviation of `newer`, pointing at the
    // tagged commit: the commit object the prefix names wins.
    let prefix = &newer[..8];
    git(&w, &w.clone, &["branch", prefix, &tagged]);
    let r = run(&mut w, &["pin", prefix]);
    ok(&r);
    assert_eq!(r.out, format!("pinned at {newer}\n"));
    assert_eq!(list_json(&w)["upstream"]["pin"], json!({ "commit": newer }));
}

/// Many tiny commits on the seed's branch `name`, made in one `git
/// fast-import` run, each on top of the one before (marks start at `first`,
/// at least 1).
fn bulk_commits_on(w: &World, name: &str, from: &str, first: usize, n: usize) {
    use std::io::Write;
    let mut stream = String::new();
    for i in first..first + n {
        let message = format!("bulk {i}");
        stream.push_str(&format!(
            "commit refs/heads/{name}\nmark :{i}\nauthor Test <test@example.invalid> 1700000000 +0000\n\
             committer Test <test@example.invalid> 1700000000 +0000\ndata {}\n{message}\nfrom {}\n",
            message.len(),
            if i == first {
                from.to_string()
            } else {
                format!(":{}", i - 1)
            },
        ));
    }
    stream.push_str("done\n");
    let mut child = std::process::Command::new("git")
        .arg("fast-import")
        .current_dir(&w.seed)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(stream.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "git fast-import: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// [`bulk_commits_on`] on the seed's main.
fn bulk_commits(w: &World, from: &str, first: usize, n: usize) {
    bulk_commits_on(w, "main", from, first, n);
}

/// A four-character prefix that two commits on upstream main share, made by
/// adding commits in bulk until a pair collides (about 500 are enough);
/// upstream is pushed, so the clone can see them.
fn ambiguous_prefix(w: &World) -> String {
    let mut made = 0;
    let prefix = loop {
        let head = git(w, &w.seed, &["rev-parse", "main"]);
        bulk_commits(w, &head, made + 1, 500);
        made += 500;
        let ids = git(w, &w.seed, &["rev-list", "main"]);
        let mut seen: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
        let found = ids.lines().find_map(|id| {
            let (start, _) = (id.get(..4)?, seen.insert(id.get(..4)?, id)?);
            Some(start)
        });
        if let Some(prefix) = found {
            break prefix.to_string();
        }
        assert!(made < 5000, "no ambiguous prefix in {made} commits");
    };
    git(w, &w.seed, &["push", "-q", "origin", "main"]);
    prefix
}

/// An abbreviated commit that matches several commits on the tracked branch
/// is refused, asking for the full commit (FR-002).
#[test]
fn an_ambiguous_short_commit_is_refused() {
    let (mut w, _, _) = tagged_world();
    let prefix = ambiguous_prefix(&w);
    let r = run(&mut w, &["pin", &prefix]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!(
            "cannot find commit {prefix} on upstream/main or its tags: several commits match; give the full commit"
        ),
    );
    assert!(list_json(&w)["upstream"].get("pin").is_none());
    assert!(tip(&w, "refs/debaser/upstream_pin").is_none());
}

/// A short commit that matches a commit on the tracked branch and one the
/// clone holds off it, fetched from an upstream branch since deleted: only
/// the tracked candidate counts, so the pin resolves to it and the
/// off-branch copy never makes the prefix ambiguous (FR-002).
#[test]
fn a_short_commit_the_clone_also_holds_off_the_tracked_branch_resolves_to_it() {
    let (mut w, _, _) = tagged_world();
    // A branch the clone fetched and upstream then deleted: its commits stay
    // in the clone, but vouch for nothing. Only the commits main does not
    // hold count as gone matches, so a colliding prefix is always a genuine
    // off-branch duplicate (the root commit is on main too).
    let first = git(&w, &w.seed, &["rev-list", "--max-parents=0", "main"]);
    git(&w, &w.seed, &["checkout", "-q", "-b", "gone", &first]);
    bulk_commits_on(&w, "gone", &first, 1, 600);
    let gone: Vec<String> = git(&w, &w.seed, &["rev-list", "gone", "^main"])
        .lines()
        .map(str::to_string)
        .collect();
    git(&w, &w.seed, &["checkout", "-q", "main"]);
    git(&w, &w.seed, &["push", "-q", "origin", "gone"]);
    git(&w, &w.clone, &["fetch", "-q", "upstream", "gone"]);
    git(&w, &w.seed, &["push", "-q", "origin", "--delete", "gone"]);
    // Bulk commits on main until exactly one of them shares a four-character
    // prefix with a gone commit (about 500 are enough).
    let mut made = 0;
    let (prefix, on_main) = loop {
        let head = git(&w, &w.seed, &["rev-parse", "main"]);
        bulk_commits(&w, &head, made + 1, 500);
        made += 500;
        let on_main: Vec<String> = git(&w, &w.seed, &["rev-list", "main"])
            .lines()
            .map(str::to_string)
            .collect();
        let found = on_main.iter().find(|id| {
            let prefix = &id[..4];
            gone.iter().any(|g| g.starts_with(prefix)) && on_main.iter().filter(|i| i.starts_with(prefix)).count() == 1
        });
        if let Some(id) = found {
            break (id[..4].to_string(), (*id).clone());
        }
        assert!(made < 5000, "no colliding prefix in {made} commits");
    };
    git(&w, &w.seed, &["push", "-q", "origin", "main"]);
    let r = run(&mut w, &["pin", &prefix]);
    ok(&r);
    assert_eq!(r.out, format!("pinned at {on_main}\n"));
    assert_eq!(list_json(&w)["upstream"]["pin"], json!({ "commit": on_main }));
}

#[test]
fn pin_refuses_branches_prs_unknown_refs_and_commits_upstream_lacks() {
    let (mut w, _, _) = tagged_world();
    let before = read(dir_of(&w).join("patches.json"));
    for arg in ["main", "#12", "acme/widget#3", "nothing-like-this"] {
        let r = run(&mut w, &["pin", arg]);
        assert_eq!(r.code, 1, "{arg}: {}", r.all());
        has(
            &r.err,
            &format!("cannot pin \"{arg}\": pin takes a tag or a commit of acme/widget"),
        );
    }
    let r = run(&mut w, &["pin", "deadbeef"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        "cannot find commit deadbeef on upstream/main or its tags; give the full commit",
    );
    let missing = "0123456789abcdef0123456789abcdef01234567";
    let r = run(&mut w, &["pin", missing]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(&r.err, &format!("upstream cannot provide {missing}: "));
    // A commit only this clone has: upstream cannot provide it either.
    let local = branch(&mut w, "local", &[("local.txt", "local\n")]);
    let r = run(&mut w, &["pin", &local]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!("upstream cannot provide {local}: not on a branch or tag of upstream"),
    );
    assert_eq!(read(dir_of(&w).join("patches.json")), before);
    assert!(tip(&w, "refs/debaser/upstream_pin").is_none());
    // A refused replacement leaves the pin in force and its ref (FR-002).
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let pinned = read(dir_of(&w).join("patches.json"));
    let held = tip(&w, "refs/debaser/upstream_pin");
    for arg in [local.as_str(), missing, "deadbeef"] {
        assert_eq!(run(&mut w, &["pin", arg]).code, 1, "{arg}");
        assert_eq!(read(dir_of(&w).join("patches.json")), pinned, "{arg}");
        assert_eq!(tip(&w, "refs/debaser/upstream_pin"), held, "{arg}");
    }
}

#[test]
fn an_annotated_tag_id_or_a_commit_only_a_deleted_branch_held_is_refused() {
    let (mut w, _, _) = tagged_world();
    let before = read(dir_of(&w).join("patches.json"));
    git(
        &w,
        &w.clone,
        &["fetch", "-q", "upstream", "+refs/tags/v1.0.0:refs/tags/v1.0.0"],
    );
    let tag_object = git(&w, &w.clone, &["rev-parse", "v1.0.0"]);
    let r = run(&mut w, &["pin", &tag_object]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!("upstream cannot provide {tag_object}: it names no commit"),
    );
    // A release branch the clone fetched, deleted upstream: it vouches for nothing.
    let first = git(&w, &w.seed, &["rev-list", "--max-parents=0", "main"]);
    git(&w, &w.seed, &["checkout", "-q", "-b", "gone", &first]);
    let gone = commit(&w, &w.seed, &[("gone.txt", "gone\n")], "gone line");
    git(&w, &w.seed, &["checkout", "-q", "main"]);
    git(&w, &w.seed, &["push", "-q", "origin", "gone"]);
    git(&w, &w.clone, &["fetch", "-q", "upstream", "gone"]);
    git(&w, &w.seed, &["push", "-q", "origin", "--delete", "gone"]);
    let r = run(&mut w, &["pin", &gone]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(
        &r.err,
        &format!("upstream cannot provide {gone}: not on a branch or tag of upstream"),
    );
    assert_eq!(read(dir_of(&w).join("patches.json")), before);
    // No scratch ref survives: neither the heads mirror nor the fetch candidate.
    let scratch = git(&w, &w.clone, &["for-each-ref", "--format=%(refname)", "refs/debaser/"]);
    assert!(
        scratch
            .lines()
            .all(|r| !r.contains("upstream_heads") && !r.contains("upstream_pin_candidate")),
        "{scratch}"
    );
}

#[test]
fn a_full_commit_on_an_untagged_upstream_branch_the_clone_has_is_pinned() {
    let (mut w, _, _) = tagged_world();
    let first = git(&w, &w.seed, &["rev-list", "--max-parents=0", "main"]);
    git(&w, &w.seed, &["checkout", "-q", "-b", "release", &first]);
    let release = commit(&w, &w.seed, &[("rel.txt", "rel\n")], "release line");
    git(&w, &w.seed, &["checkout", "-q", "main"]);
    git(&w, &w.seed, &["push", "-q", "origin", "release"]);
    git(&w, &w.clone, &["fetch", "-q", "upstream", "release"]);
    let r = run(&mut w, &["pin", &release]);
    ok(&r);
    assert_eq!(r.out, format!("pinned at {release} (not on upstream/main)\n"));
}

/// While upstream cannot be asked, pinning a commit the clone holds refuses
/// with the fetch failure, never the content verdict a dead probe would
/// fake (FR-002): nothing upstream was heard to say.
#[test]
fn a_local_commit_pinned_while_upstream_is_unreachable_names_the_fetch_failure() {
    let (mut w, _, _) = tagged_world();
    let local = branch(&mut w, "local", &[("local.txt", "local\n")]);
    let gone = w.root.join("gone.git").display().to_string();
    git(&w, &w.clone, &["remote", "set-url", "upstream", &gone]);
    let r = run(&mut w, &["pin", &local]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(&r.err, &format!("upstream cannot provide {local}: "));
    assert!(!r.all().contains("not on a branch or tag of upstream"), "{}", r.all());
    assert!(list_json(&w)["upstream"].get("pin").is_none());
}

#[test]
fn pin_clear_clears_once_and_says_so_twice() {
    let (mut w, tagged, _) = tagged_world();
    let set = run(&mut w, &["pin", "v1.0.0", "--json"]);
    ok(&set);
    assert_eq!(
        serde_json::from_str::<Value>(&set.out).unwrap(),
        json!({ "pin": { "commit": tagged, "tag": "v1.0.0" }, "following": "upstream/main" })
    );
    let cleared = run(&mut w, &["pin", "--clear"]);
    ok(&cleared);
    assert_eq!(cleared.out, "cleared the pin; following upstream/main\n");
    assert!(list_json(&w)["upstream"].get("pin").is_none());
    assert!(tip(&w, "refs/debaser/upstream_pin").is_none());
    let cleared_json = run(&mut w, &["pin", "--clear", "--json"]);
    ok(&cleared_json);
    assert_eq!(
        serde_json::from_str::<Value>(&cleared_json.out).unwrap(),
        json!({ "pin": null, "following": "upstream/main" })
    );
    let again = run(&mut w, &["pin", "--clear"]);
    ok(&again);
    assert_eq!(again.out, "not pinned; following upstream/main\n");
    let both = run(&mut w, &["pin", "v1.0.0", "--clear"]);
    assert_eq!(both.code, 1, "{}", both.all());
    has(&both.err, "usage: debaser");
    assert!(list_json(&w)["upstream"].get("pin").is_none());
}

#[test]
fn pin_refuses_without_a_list_and_while_a_run_is_stopped() {
    use debaser::core::runstate::{Phase, RunState, Start, UpstreamTip, save_run};
    let mut w = world();
    let r = run(&mut w, &["pin", "--clear"]);
    assert_eq!(r.code, 1, "{}", r.all());
    has(&r.err, "there is no patch list yet; add a patch first");
    configure(&w, &[], Extra::default());
    let stopped = RunState::new(
        debaser::timings::Command::Build,
        "2026-11-04T10:00:00.000Z".into(),
        Start {
            head: head(&w),
            ..Default::default()
        },
        UpstreamTip::default(),
        Phase::Merge { cursor: 0 },
    );
    save_run(&dir_of(&w), &stopped).unwrap();
    for args in [&["pin", "--clear"][..], &["pin", "main"]] {
        let r = run(&mut w, args);
        assert_eq!(r.code, 1, "{}", r.all());
        has(&r.err, "a run is stopped or in progress");
    }
}

/// `pin` takes the checkout's run lock like every command that changes
/// something, so two `pin` commands in one clone never run at once: while
/// another live command holds the lock, `pin` refuses and changes nothing.
#[test]
fn pin_refuses_while_another_command_holds_the_lock() {
    let (mut w, _, _) = tagged_world();
    let pid = std::process::id();
    let lock = dir_of(&w).join("lock");
    fs::write(
        &lock,
        json!({ "pid": pid, "command": "build", "startedAt": "2026-11-04T10:00:00Z" }).to_string(),
    )
    .unwrap();
    let refused = run(&mut w, &["pin", "v1.0.0"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    has(
        &refused.err,
        &format!("another debaser command is running in this checkout: build (pid {pid}"),
    );
    assert!(list_json(&w)["upstream"].get("pin").is_none());
    assert!(tip(&w, "refs/debaser/upstream_pin").is_none());
    fs::remove_file(&lock).unwrap();
    ok(&run(&mut w, &["pin", "v1.0.0"]));
}

#[test]
fn a_tag_off_the_tracked_branch_is_pinned_and_named_so() {
    let (mut w, _, _) = tagged_world();
    let release = release_tag(&w, "v1.0.1", &[("rel.txt", "rel\n")]);
    let r = run(&mut w, &["pin", "v1.0.1"]);
    ok(&r);
    assert_eq!(r.out, format!("pinned at v1.0.1 ({release}) (not on upstream/main)\n"));
}

/// A tag upstream still serves is pinned while its tracked branch is gone:
/// the tag asks the remote directly and needs no branch history (FR-002).
#[test]
fn a_tag_is_pinned_while_upstreams_tracked_branch_is_deleted() {
    let (mut w, tagged, _) = tagged_world();
    git(&w, &w.upstream, &["branch", "-m", "main", "moved"]);
    let r = run(&mut w, &["pin", "v1.0.0"]);
    ok(&r);
    assert_eq!(r.out, format!("pinned at v1.0.0 ({tagged})\n"));
    assert_eq!(
        list_json(&w)["upstream"]["pin"],
        json!({ "commit": tagged, "tag": "v1.0.0" })
    );
}

/// FR-002: a full commit upstream serves only through a tag is accepted; the
/// tags the probe mirrors vouch for it, and nothing else does.
#[test]
fn a_full_commit_only_a_tag_upstream_serves_is_pinned() {
    let (mut w, _, _) = tagged_world();
    let release = release_tag(&w, "v1.0.2", &[("rel.txt", "rel\n")]);
    // The clone holds the commit, as a build would; upstream holds no branch
    // with it, only the tag.
    git(
        &w,
        &w.clone,
        &[
            "fetch",
            "-q",
            "upstream",
            &format!("+{release}:refs/debaser/upstream_pin_candidate"),
        ],
    );
    git(
        &w,
        &w.clone,
        &["update-ref", "-d", "refs/debaser/upstream_pin_candidate"],
    );
    let r = run(&mut w, &["pin", &release]);
    ok(&r);
    assert_eq!(r.out, format!("pinned at {release} (not on upstream/main)\n"));
    assert_eq!(list_json(&w)["upstream"]["pin"], json!({ "commit": release }));
}

/// FR-002: an abbreviated commit that only a tag upstream serves vouches for
/// resolves through the mirrored tags, never through a local ref name.
#[test]
fn an_abbreviated_commit_only_a_tag_upstream_serves_is_pinned() {
    let (mut w, _, _) = tagged_world();
    let release = release_tag(&w, "v1.0.3", &[("rel.txt", "rel\n")]);
    let r = run(&mut w, &["pin", &release[..8]]);
    ok(&r);
    assert_eq!(r.out, format!("pinned at {release} (not on upstream/main)\n"));
    assert_eq!(list_json(&w)["upstream"]["pin"], json!({ "commit": release }));
}

// T007: pinned builds.

#[test]
fn a_pinned_build_merges_onto_the_pin_and_clearing_returns_to_the_tip() {
    let (mut w, tagged, newer) = tagged_world();
    let pr = pull_request(&mut w, "acme/widget", 1, &[("pr.txt", "pr\n")]);
    stub_gh(&mut w, vec![("acme/widget#1", gh("OPEN", "one"))]);
    configure(&w, &["#1"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let built = run(&mut w, &["build"]);
    ok(&built);
    assert_eq!(built_base(&w), tagged);
    // The PR is based on the newer tip: it brings that commit, with a warning, and is merged.
    has(
        &built.all(),
        "acme/widget#1 brings 1 upstream commit newer than the pin",
    );
    has(
        &read(latest(&w).join("report.md")),
        "brings 1 upstream commit newer than the pin",
    );
    assert!(stamped(&w).iter().any(|s| s.commit == pr));
    ok(&run(&mut w, &["pin", "--clear"]));
    let tip_build = run(&mut w, &["build"]);
    ok(&tip_build);
    assert_eq!(built_base(&w), newer);
    assert!(!tip_build.all().contains("newer than the pin"), "{}", tip_build.all());
}

#[test]
fn upstream_commits_newer_than_the_pin_never_reach_the_build_through_an_own_branch() {
    let (mut w, tagged, newer) = tagged_world();
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    let mine = branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_own(&w, &["mine"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let built = run(&mut w, &["build"]);
    ok(&built);
    assert_eq!(built_base(&w), tagged);
    let moved = tip(&w, "mine").unwrap();
    assert_ne!(moved, mine);
    // Only its own commit, on the pin.
    assert_eq!(git(&w, &w.clone, &["rev-parse", "mine^"]), tagged);
    assert!(try_git(&w, &w.clone, &["merge-base", "--is-ancestor", &newer, "debaser"]).is_none());
    assert!(!built.all().contains("newer than the pin"), "{}", built.all());
    // Already on the pin: not rebased again.
    ok(&run(&mut w, &["build"]));
    assert_eq!(tip(&w, "mine").unwrap(), moved);
}

#[test]
fn an_own_branch_under_a_pin_off_the_tracked_branch_is_current_after_one_rebase() {
    let (mut w, _, newer) = tagged_world();
    let release = release_tag(&w, "v1.0.1", &[("rel.txt", "rel\n")]);
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_own(&w, &["mine"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.1"]));
    ok(&run(&mut w, &["build"]));
    assert_eq!(built_base(&w), release);
    assert_eq!(git(&w, &w.clone, &["rev-parse", "mine^"]), release);
    assert_eq!(
        git(&w, &w.clone, &["rev-list", "--count", &format!("{release}..mine")]),
        "1"
    );
    assert!(try_git(&w, &w.clone, &["merge-base", "--is-ancestor", &newer, "mine"]).is_none());
    let moved = tip(&w, "mine").unwrap();
    ok(&run(&mut w, &["build"]));
    assert_eq!(tip(&w, "mine").unwrap(), moved);
    assert_eq!(
        git(&w, &w.clone, &["rev-list", "--count", &format!("{release}..mine")]),
        "1"
    );
}

#[test]
fn an_own_branch_left_on_a_newer_base_warns_under_a_pin() {
    let (mut w, tagged, _) = tagged_world();
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    // `configure` turns rebasing off.
    configure(&w, &["mine"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let built = run(&mut w, &["build"]);
    ok(&built);
    assert_eq!(built_base(&w), tagged);
    has(&built.all(), "mine brings 1 upstream commit newer than the pin");
}

#[test]
fn a_moved_tag_warns_and_builds_the_recorded_commit() {
    let (mut w, tagged, newer) = tagged_world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    move_tag(&w, "v1.0.0", &newer);
    let built = run(&mut w, &["build"]);
    ok(&built);
    assert_eq!(built_base(&w), tagged);
    has(
        &built.all(),
        &format!(
            "the tag v1.0.0 moved: pinned {}, now {}; building the pinned commit",
            short(&tagged),
            short(&newer)
        ),
    );
}

#[test]
fn a_pin_upstream_cannot_provide_stops_before_merging_unless_it_is_local() {
    let (mut w, tagged, _) = tagged_world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    let missing = "0123456789abcdef0123456789abcdef01234567";
    edit_list(&w, |l| {
        l["upstream"]["pin"] = json!({ "commit": missing, "tag": "v0.0.1" });
    });
    let stopped = run(&mut w, &["build"]);
    assert_eq!(stopped.code, 1, "{}", stopped.all());
    has(
        &stopped.err,
        "cannot build: upstream cannot provide the pinned commit 0123456 (v0.0.1)",
    );
    has(&stopped.err, "debaser pin <newer tag>");
    has(&stopped.err, "debaser pin --clear");
    assert!(tip(&w, "debaser").is_none());
    assert!(state(&w).is_none());
    // A pin present locally builds with a warning while upstream is unreachable.
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let gone = w.root.join("gone.git").display().to_string();
    git(&w, &w.clone, &["remote", "set-url", "upstream", &gone]);
    let offline = run(&mut w, &["build"]);
    ok(&offline);
    assert_eq!(built_base(&w), tagged);
    has(
        &offline.all(),
        &format!(
            "upstream unreachable; building the pinned commit {} found locally",
            short(&tagged)
        ),
    );
}

/// A locale git's messages are really not English in, or `None` where no
/// installed one is: whenever setlocale fails or git ships no translation,
/// git falls back to English, which would turn the non-English-locale test
/// below into a silent duplicate of the English one. A failing fetch's
/// stderr under the locale must differ from the C locale's, checked rather
/// than assumed.
fn non_english_locale(w: &World) -> Option<String> {
    let fetch_err = |locale: &str| {
        let out = std::process::Command::new("git")
            .args(["fetch", "--quiet", "/nonexistent/repo.git"])
            .current_dir(&w.clone)
            .env("LC_ALL", locale)
            .output()
            .expect("git fetch");
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    let english = fetch_err("C");
    for locale in [
        "de_DE.UTF-8",
        "fr_FR.UTF-8",
        "es_MX.UTF-8",
        "es_ES.UTF-8",
        "it_IT.UTF-8",
        "pt_BR.UTF-8",
        "ru_RU.UTF-8",
    ] {
        let under = fetch_err(locale);
        if !under.is_empty() && under != english {
            return Some(locale.into());
        }
    }
    None
}

/// The gone/unreachable classification never reads git's localized stderr:
/// under a non-English locale too, a branch deleted upstream while the
/// remote stays reachable is named gone, not unreachable. The locale's
/// premise holds before the scenario runs: where git has no non-English
/// messages to give, the test skips, saying so, instead of silently running
/// the English scenario twice. A machine that must run the scenario (a CI
/// image) sets `DEBASER_REQUIRE_LOCALES`, which turns the skip into a
/// failure.
#[test]
fn a_branch_deleted_upstream_is_gone_under_a_non_english_locale_too() {
    let (mut w, tagged, _) = tagged_world();
    let Some(locale) = non_english_locale(&w) else {
        if std::env::var_os("DEBASER_REQUIRE_LOCALES").is_some() {
            panic!("no installed locale translates git's messages; DEBASER_REQUIRE_LOCALES is set");
        }
        eprintln!(
            "skipping a_branch_deleted_upstream_is_gone_under_a_non_english_locale_too: \
             no installed locale translates git's messages"
        );
        return;
    };
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    ok(&run(&mut w, &["build"]));
    git(&w, &w.upstream, &["branch", "-m", "main", "other"]);
    let localized = run_with(
        &mut w,
        With {
            env: vec![("LC_ALL".into(), locale)],
            ..With::default()
        },
        &["build"],
    );
    ok(&localized);
    has(
        &localized.all(),
        &format!(
            "upstream has no main branch anymore; building the pinned commit {} found locally",
            short(&tagged)
        ),
    );
    assert!(!localized.all().contains("upstream unreachable"), "{}", localized.all());
}

// Upstream unreachable and no remote-tracking ref: the fetch and the rebase
// read the same tracked tip (none), so the build goes onto the pin alone.
// Nothing can tell an own branch's own commits from upstream commits newer
// than the pin, so the branch is never current without a rebase onto the
// pin, and the run warns that newer upstream commits may have come along
// (FR-004, FR-004a).
#[test]
fn a_pinned_build_without_upstream_or_its_tracking_ref_builds_on_the_pin() {
    let (mut w, tagged, _) = tagged_world();
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_own(&w, &["mine"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let gone = w.root.join("gone.git").display().to_string();
    git(&w, &w.clone, &["remote", "set-url", "upstream", &gone]);
    git(&w, &w.clone, &["update-ref", "-d", "refs/remotes/upstream/main"]);
    let built = run(&mut w, &["build"]);
    ok(&built);
    assert_eq!(built_base(&w), tagged);
    has(
        &built.all(),
        &format!(
            "upstream unreachable; building the pinned commit {} found locally",
            short(&tagged)
        ),
    );
    // The branch is rebased (never left as current), and its warning says
    // what the rebase cannot tell without the tracked tip; the counted
    // warning of FR-004a needs a tracked tip, and there is none.
    has(
        &built.all(),
        "mine may bring upstream commits newer than the pin: the tracked branch tip is unknown",
    );
    assert!(!built.all().contains("mine brings"), "{}", built.all());
}

// T008: what names the pin.

#[test]
fn status_names_the_pin_and_counts_newer_upstream_commits() {
    let (mut w, tagged, newer) = tagged_world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    ok(&run(&mut w, &["build"]));
    let text = run(&mut w, &["status"]);
    ok(&text);
    has(
        &text.out,
        &format!(
            "upstream upstream/main pinned at v1.0.0 ({}), 1 newer upstream commit",
            short(&tagged)
        ),
    );
    assert!(!text.out.contains("off the tracked branch"), "{}", text.out);
    // The newer upstream commit is information, never drift since the build (US1-3).
    has(&text.out, "0 upstream commits since the last build");
    let doc: Value = serde_json::from_str(&run(&mut w, &["status", "--json"]).out).unwrap();
    assert_eq!(doc["upstream"]["newCommitsSinceBuild"], json!(0));
    assert_eq!(doc["upstream"]["tip"], json!(newer));
    assert_eq!(
        doc["upstream"]["pin"],
        json!({ "commit": tagged, "tag": "v1.0.0", "newerCommits": 1, "onBranch": true })
    );
    // Off the tracked branch.
    let release = release_tag(&w, "v1.0.1", &[("rel.txt", "rel\n")]);
    ok(&run(&mut w, &["pin", "v1.0.1"]));
    let off = run(&mut w, &["status"]);
    has(
        &off.out,
        &format!(
            "pinned at v1.0.1 ({}), 1 newer upstream commit, off the tracked branch",
            short(&release)
        ),
    );
    let doc: Value = serde_json::from_str(&run(&mut w, &["status", "--json"]).out).unwrap();
    assert_eq!(doc["upstream"]["pin"]["onBranch"], json!(false));
}

#[test]
fn status_of_a_pin_not_fetched_yet_says_so_and_fetch_fetches_it() {
    let (mut w, _, _) = tagged_world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    let release = release_tag(&w, "v1.0.1", &[("rel.txt", "rel\n")]);
    edit_list(&w, |l| {
        l["upstream"]["pin"] = json!({ "commit": release, "tag": "v1.0.1" });
    });
    let text = run(&mut w, &["status"]);
    ok(&text);
    has(
        &text.out,
        &format!("pinned at v1.0.1 ({}), not fetched yet", short(&release)),
    );
    // While the pinned commit is not local, both counts stay null (FR-007):
    // the whole object, so a count that went missing fails the test.
    let doc: Value = serde_json::from_str(&run(&mut w, &["status", "--json"]).out).unwrap();
    assert_eq!(
        doc["upstream"]["pin"],
        json!({ "commit": release, "tag": "v1.0.1", "newerCommits": null, "onBranch": null }),
        "{doc}"
    );
    let fetched = run(&mut w, &["status", "--fetch"]);
    ok(&fetched);
    assert!(!fetched.out.contains("not fetched yet"), "{}", fetched.out);
    has(&fetched.out, &format!("pinned at v1.0.1 ({})", short(&release)));
}

#[test]
fn a_build_on_a_newer_base_never_tells_propose_what_the_pin_contains() {
    let (mut w, _, _) = tagged_world();
    let pr = pull_request(&mut w, "acme/widget", 1, &[("pr.txt", "pr\n")]);
    git(&w, &w.seed, &["merge", "-q", "--no-edit", &pr]);
    git(&w, &w.seed, &["push", "-q", "origin", "main"]);
    stub_gh(&mut w, vec![("acme/widget#1", gh("MERGED", "one"))]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["#1", "mine"], Extra::default());
    // Unpinned, the build skips the PR as merged upstream.
    let built = run(&mut w, &["build"]);
    ok(&built);
    assert!(!stamped(&w).iter().any(|s| s.commit == pr), "{}", built.all());
    // Pinned before the merge and without gh, that report says nothing about the pin (FR-008).
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    no_gh(&mut w);
    let proposed = run(&mut w, &["move", "--propose"]);
    ok(&proposed);
    assert!(
        !proposed.all().contains("skipped (in upstream already"),
        "{}",
        proposed.all()
    );
    assert!(!proposed.all().contains("nothing to reorder"), "{}", proposed.all());
}

#[test]
fn a_pr_merged_upstream_after_the_pin_is_still_needed() {
    let (mut w, _, _) = tagged_world();
    let pr = pull_request(&mut w, "acme/widget", 1, &[("pr.txt", "pr\n")]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    // Upstream merges the PR after the pin's tag.
    git(&w, &w.seed, &["merge", "-q", "--no-edit", &pr]);
    let merge = git(&w, &w.seed, &["rev-parse", "HEAD"]);
    git(&w, &w.seed, &["push", "-q", "origin", "main"]);
    stub_gh(
        &mut w,
        vec![(
            "acme/widget#1",
            GhAnswer {
                merge_commit: Some(merge),
                ..gh("MERGED", "one")
            },
        )],
    );
    configure(&w, &["#1", "mine"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let built = run(&mut w, &["build"]);
    ok(&built);
    assert!(stamped(&w).iter().any(|s| s.commit == pr), "{}", built.all());
    let text = run(&mut w, &["status"]);
    has(&text.out, "merged upstream after the pin");
    let doc: Value = serde_json::from_str(&run(&mut w, &["status", "--json"]).out).unwrap();
    assert_eq!(doc["patches"][0]["mergedAfterPin"], json!(true));
    // `move --propose` checks against the pin: the PR is still needed (FR-008).
    let proposed = run(&mut w, &["move", "--propose"]);
    ok(&proposed);
    assert!(
        !proposed.all().contains("skipped (in upstream already"),
        "{}",
        proposed.all()
    );
    // Following the head again, the same PR is in upstream already.
    ok(&run(&mut w, &["pin", "--clear"]));
    let unpinned = run(&mut w, &["move", "--propose"]);
    ok(&unpinned);
    has(&unpinned.all(), "skipped (in upstream already");
}

/// A patch pinned to a commit the upstream pin already contains is not
/// marked after-pin, whatever the newer merge commit of its PR says: the
/// badge describes the commit the build merges, the patch's own pin
/// (FR-008), and that one the pin has.
#[test]
fn a_pinned_pr_whose_commit_the_pin_contains_is_not_marked_after_pin() {
    let (mut w, tagged, _) = tagged_world();
    let pr = pull_request(&mut w, "acme/widget", 1, &[("pr.txt", "pr\n")]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    // Upstream merges the PR after the pin's tag.
    git(&w, &w.seed, &["merge", "-q", "--no-edit", &pr]);
    let merge = git(&w, &w.seed, &["rev-parse", "HEAD"]);
    git(&w, &w.seed, &["push", "-q", "origin", "main"]);
    stub_gh(
        &mut w,
        vec![(
            "acme/widget#1",
            GhAnswer {
                merge_commit: Some(merge),
                ..gh("MERGED", "one")
            },
        )],
    );
    // The patch is held at the tagged commit, which the pin contains.
    configure(
        &w,
        &["#1", "mine"],
        Extra::default().patch("#1", json!({ "pin": tagged })),
    );
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let text = run(&mut w, &["status"]);
    ok(&text);
    assert!(!text.out.contains("merged upstream after the pin"), "{}", text.out);
    let doc: Value = serde_json::from_str(&run(&mut w, &["status", "--json"]).out).unwrap();
    assert!(doc["patches"][0].get("mergedAfterPin").is_none(), "{doc}");
}

/// The pin ref is what protects the pinned commit from garbage collection,
/// so a write or a deletion that fails (its `.lock` exists) refuses with the
/// list and the ref unchanged: a later run can simply try again.
#[test]
fn a_pin_ref_that_cannot_be_written_or_deleted_refuses_and_changes_nothing() {
    let (mut w, tagged, _) = tagged_world();
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let lock = w.clone.join(".git/refs/debaser/upstream_pin.lock");
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    fs::write(&lock, "stuck\n").unwrap();
    // A pin that cannot record its ref changes nothing.
    let set = run(&mut w, &["pin", &tagged]);
    assert_eq!(set.code, 1, "{}", set.all());
    has(&set.err, "debaser: cannot update refs/debaser/upstream_pin: ");
    assert_eq!(
        list_json(&w)["upstream"]["pin"],
        json!({ "commit": tagged, "tag": "v1.0.0" }),
        "{}",
        set.all()
    );
    assert_eq!(git(&w, &w.clone, &["rev-parse", "refs/debaser/upstream_pin"]), tagged);
    // A clear that cannot delete the ref keeps the pin in force, so a later
    // clear retries both instead of skipping the cleanup.
    let clear = run(&mut w, &["pin", "--clear"]);
    assert_eq!(clear.code, 1, "{}", clear.all());
    has(&clear.err, "debaser: cannot delete refs/debaser/upstream_pin: ");
    assert_eq!(
        list_json(&w)["upstream"]["pin"],
        json!({ "commit": tagged, "tag": "v1.0.0" }),
        "{}",
        clear.all()
    );
    assert_eq!(git(&w, &w.clone, &["rev-parse", "refs/debaser/upstream_pin"]), tagged);
    // Without the lock, the clear works.
    fs::remove_file(&lock).unwrap();
    let cleared = run(&mut w, &["pin", "--clear"]);
    ok(&cleared);
    has(&cleared.out, "cleared the pin; following upstream/main");
    assert!(list_json(&w)["upstream"].get("pin").is_none());
    assert!(
        try_git(&w, &w.clone, &["rev-parse", "--verify", "refs/debaser/upstream_pin"]).is_none(),
        "the ref is gone"
    );
}

#[test]
fn push_after_a_pinned_rebase_does_not_call_own_branches_behind() {
    let (mut w, tagged, _) = tagged_world();
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    git(&w, &w.clone, &["push", "-q", "origin", "mine"]);
    configure_own(&w, &["mine"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    ok(&run(&mut w, &["build"]));
    assert_eq!(git(&w, &w.clone, &["rev-parse", "mine^"]), tagged);
    let status = run(&mut w, &["status"]);
    assert!(!status.out.contains("behind upstream"), "{}", status.out);
    let pushed = run(&mut w, &["push"]);
    ok(&pushed);
    has(&pushed.out, "pushed 1 branch to origin");
    assert_eq!(on_fork(&w, "mine"), tip(&w, "mine").unwrap());
    let after = run(&mut w, &["status"]);
    assert!(!after.out.contains("behind upstream"), "{}", after.out);
    assert!(!after.out.contains("push pending"), "{}", after.out);
}

#[test]
fn trust_under_a_pin_trusts_the_recipe_at_the_pin() {
    let mut w = world();
    let pinned_recipe = recipe_text(&with_step("build", &["true"]), "");
    let newer_recipe = recipe_text(&with_step("build", &["false"]), "");
    let pinned = upstream_moves(&mut w, &[(".debaser/recipe.toml", &pinned_recipe)]);
    tag(&w, "v1.0.0", &pinned);
    upstream_moves(&mut w, &[(".debaser/recipe.toml", &newer_recipe)]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(
        &w,
        &["mine"],
        Extra {
            recipe: None,
            ..Default::default()
        },
    );
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let trusted = run_with(&mut w, With::answers(&["y"]), &["trust"]);
    assert_eq!(trusted.code, 0, "{}", trusted.out);
    has(&trusted.out, &format!("at {}", short(&pinned)));
    let built = run(&mut w, &["build"]);
    ok(&built);
    assert!(!built.all().contains("not trusted"), "{}", built.all());
}

// The base's warnings reach `trust` and `move --propose --fetch` too.
#[test]
fn trust_and_a_fetching_proposal_warn_when_the_pinned_upstream_is_unreachable() {
    let (mut w, tagged, _) = tagged_world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    branch(&mut w, "two", &[("two.txt", "two\n")]);
    configure(&w, &["mine", "two"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    ok(&run(&mut w, &["build"]));
    let gone = w.root.join("gone.git").display().to_string();
    git(&w, &w.clone, &["remote", "set-url", "upstream", &gone]);
    let warning = format!(
        "debaser: warning: upstream unreachable; building the pinned commit {} found locally\n",
        short(&tagged)
    );
    let trusted = run(&mut w, &["trust"]);
    ok(&trusted);
    has(&trusted.err, &warning);
    let proposed = run(&mut w, &["move", "--propose", "--fetch"]);
    ok(&proposed);
    has(&proposed.err, &warning);
}

#[test]
fn the_manifest_report_ending_and_publish_message_name_the_pin() {
    let (mut w, tagged, newer) = tagged_world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    downstream(&w);
    set_publish(&w, Some("downstream"), "main");
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let built = run(&mut w, &["build", "--publish"]);
    ok(&built);
    has(
        &built.out,
        &format!("on upstream v1.0.0 ({}) with 1 patch", short(&tagged)),
    );
    let manifest: Value = serde_json::from_str(&read(dir_of(&w).join("manifest.json"))).unwrap();
    assert_eq!(manifest["upstream"]["commit"], json!(tagged));
    assert_eq!(
        manifest["upstream"]["pin"],
        json!({ "commit": tagged, "tag": "v1.0.0" })
    );
    let report = read(latest(&w).join("report.md"));
    has(&report, &format!("v1.0.0 ({})", short(&tagged)));
    let result: Value = serde_json::from_str(&read(latest(&w).join("result.json"))).unwrap();
    assert_eq!(
        result["result"]["upstream"]["pin"],
        json!({ "commit": tagged, "tag": "v1.0.0" })
    );
    let message = git(
        &w,
        &w.github.join("team/widget.git"),
        &["log", "-1", "--format=%B", "main"],
    );
    has(&message, "debaser: acme/widget@v1.0.0 with 1 patch");
    has(&message, &format!("Pinned: v1.0.0 {tagged}"));
    // Unpinned again: the manifest and ending have no pin.
    ok(&run(&mut w, &["pin", "--clear"]));
    let tip_build = run(&mut w, &["build"]);
    ok(&tip_build);
    has(&tip_build.out, &format!("on upstream {} with 1 patch", short(&newer)));
    let manifest: Value = serde_json::from_str(&read(dir_of(&w).join("manifest.json"))).unwrap();
    assert!(manifest["upstream"].get("pin").is_none(), "{manifest}");
}

#[test]
fn a_rebase_run_under_a_pin_names_the_pin() {
    let (mut w, tagged, _) = tagged_world();
    git(&w, &w.clone, &["fetch", "-q", "upstream"]);
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure_own(&w, &["mine"], Extra::default());
    ok(&run(&mut w, &["pin", "v1.0.0"]));
    let r = run(&mut w, &["rebase"]);
    ok(&r);
    has(
        &r.out,
        &format!("rebased own branches onto upstream v1.0.0 ({})", short(&tagged)),
    );
    assert_eq!(git(&w, &w.clone, &["rev-parse", "mine^"]), tagged);
    has(
        &read(latest(&w).join("report.md")),
        &format!("rebased own branches onto upstream v1.0.0 ({})", short(&tagged)),
    );
}
