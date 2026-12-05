//! Many fetches at once into one repository (R15, T096): sixteen patches on
//! four forks, eight fetches at a time, grouped by fork. Every private ref
//! ends at its branch's commit, `FETCH_HEAD` is left alone, and no fetch
//! starts gc or maintenance afterwards (git's trace2 events name every
//! process a fetch starts; a plain `git fetch` starts `git maintenance run
//! --auto`).

use std::collections::BTreeSet;
use std::fs;

use serde_json::Value;

use crate::common::*;

const FORKS: [&str; 4] = ["a/widget", "b/widget", "c/widget", "d/widget"];

/// A process of a trace2 event file: the session id and the arguments.
type Process = (String, Vec<String>);

/// The `start` and `child_start` events of a trace2 event file.
fn trace(path: &std::path::Path) -> (Vec<Process>, Vec<Process>) {
    let (mut starts, mut children) = (Vec::new(), Vec::new());
    for line in read(path).lines() {
        let e: Value = serde_json::from_str(line).unwrap_or_else(|err| panic!("{err}: {line}"));
        let argv = || -> Vec<String> {
            e["argv"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default()
        };
        let sid = e["sid"].as_str().unwrap_or_default().to_string();
        match e["event"].as_str() {
            Some("start") => starts.push((sid, argv())),
            Some("child_start") => children.push((sid, argv())),
            _ => {}
        }
    }
    (starts, children)
}

#[test]
fn sixteen_patches_on_four_forks_eight_at_a_time_fetch_every_ref_and_touch_nothing_else() {
    let mut w = world();
    let mut patches: Vec<(String, String, String)> = Vec::new();
    for fork in FORKS {
        for n in 1..=4 {
            let branch = format!("topic-{n}");
            let file = format!("{}-{n}.txt", &fork[..1]);
            let sha = fork_branch(&mut w, fork, &branch, &[(file.as_str(), "x\n")]);
            patches.push((
                format!("{fork}:{branch}"),
                format!("refs/debaser/{fork}/heads/{branch}"),
                sha,
            ));
        }
    }
    let args: Vec<&str> = patches.iter().map(|(a, _, _)| a.as_str()).collect();
    configure(&w, &args, Extra::default());
    let fetch_head = w.clone.join(".git/FETCH_HEAD");
    let before = fs::read(&fetch_head).ok();
    let events = w.root.join("trace2.json");
    let out = run_with(
        &mut w,
        With {
            env: vec![
                ("DEBASER_TEST_FETCH_JOBS".into(), "8".into()),
                ("GIT_TRACE2_EVENT".into(), events.display().to_string()),
            ],
            ..Default::default()
        },
        &["build"],
    );
    assert_eq!(out.code, 0, "{}", out.all());
    for (arg, private, sha) in &patches {
        assert_eq!(tip(&w, private).as_deref(), Some(sha.as_str()), "{arg}");
    }
    assert_eq!(fs::read(&fetch_head).ok(), before, "FETCH_HEAD changed");
    let (starts, children) = trace(&events);
    let fetches: BTreeSet<&str> = starts
        .iter()
        .filter(|(_, argv)| argv.iter().any(|a| a == "fetch"))
        .map(|(sid, _)| sid.as_str())
        .collect();
    // Upstream, then one fetch per fork for its four branches.
    let from_forks = starts
        .iter()
        .filter(|(_, argv)| argv.iter().any(|a| a == "fetch") && argv.iter().any(|a| a.ends_with("/widget.git")))
        .count();
    assert_eq!(from_forks, FORKS.len(), "{starts:#?}");
    assert_eq!(fetches.len(), FORKS.len() + 1, "{starts:#?}");
    let upkeep: Vec<&Vec<String>> = children
        .iter()
        .filter(|(sid, argv)| fetches.contains(sid.as_str()) && argv.iter().any(|a| a == "gc" || a == "maintenance"))
        .map(|(_, argv)| argv)
        .collect();
    assert!(upkeep.is_empty(), "fetches started {upkeep:?}");
    // The check can see it: a plain fetch starts maintenance.
    let control = w.root.join("control.json");
    let plain = std::process::Command::new("git")
        .args(["fetch", "-q", &w.upstream.display().to_string(), "main"])
        .current_dir(&w.clone)
        .env_clear()
        .envs(w.run_env(&Invocation::new(&[])))
        .env("GIT_TRACE2_EVENT", &control)
        .status()
        .unwrap();
    assert!(plain.success());
    let (_, children) = trace(&control);
    assert!(
        children.iter().any(|(_, argv)| argv.iter().any(|a| a == "maintenance")),
        "{children:#?}"
    );
}
