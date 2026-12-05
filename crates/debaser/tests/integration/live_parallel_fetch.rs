//! The live view of parallel fetches (FR-014, User Story 3 scenario 2,
//! T097): on a terminal with `DEBASER_TEST_FETCH_JOBS=8`, the fetch stage
//! shows an item per patch, several of them running at once, each with its
//! own spinner, and the items stay in patch-list order while they finish in
//! another. With one fetch at a time (the parity runs) the fetch stage has no
//! items, as in 0.1.2.

use crate::common::*;
use crate::support::world::{Action, RemoteDelay};

const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
const TURNING: [char; 4] = ['◐', '◓', '◑', '◒'];

/// Four fork branches whose fetches end in another order than the list's:
/// the first is the slowest.
const PATCHES: [(&str, u64); 4] = [
    ("one/widget:topic", 2_400),
    ("two/widget:topic", 300),
    ("three/widget:topic", 900),
    ("four/widget:topic", 1_500),
];

/// How a fetch item shows in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Running,
    Fetched,
}

/// The fetch items of each frame in which the fetch stage runs: the patch
/// and how it shows, top to bottom.
fn fetch_frames(out: &str) -> Vec<Vec<(String, Shown)>> {
    out.split("\x1b[?2026h")
        .map(unpainted)
        .filter(|f| {
            f.lines().any(|l| {
                let mut c = l.chars();
                c.next() == Some(' ')
                    && c.next().is_some_and(|t| TURNING.contains(&t))
                    && c.as_str().starts_with(" fetch ")
            })
        })
        .map(|f| {
            f.lines()
                .filter_map(|l| {
                    let rest = l.strip_prefix("     ")?;
                    let mut c = rest.chars();
                    let shown = match c.next()? {
                        m if SPINNER.contains(&m) => Shown::Running,
                        '✓' => Shown::Fetched,
                        _ => return None,
                    };
                    let id = c.as_str().split_whitespace().next()?;
                    PATCHES.iter().any(|(p, _)| *p == id).then(|| (id.to_string(), shown))
                })
                .collect()
        })
        .collect()
}

fn world_of_four() -> World {
    let mut w = world();
    for (patch, ms) in PATCHES {
        let (repo, branch) = patch.split_once(':').unwrap();
        let file = format!("{}.txt", &repo[..repo.find('/').unwrap()]);
        fork_branch(&mut w, repo, branch, &[(file.as_str(), "x\n")]);
        w.apply(&Action::RemoteDelay(RemoteDelay {
            remote: repo.into(),
            ms,
        }))
        .unwrap();
    }
    let args: Vec<&str> = PATCHES.iter().map(|(p, _)| *p).collect();
    configure(&w, &args, Extra::default());
    w
}

#[test]
fn several_fetches_run_at_once_and_their_items_stay_in_patch_list_order() {
    let mut w = world_of_four();
    let out = run_with(
        &mut w,
        With {
            live: true,
            env: vec![("DEBASER_TEST_FETCH_JOBS".into(), "8".into())],
            ..Default::default()
        },
        &["build"],
    );
    assert_eq!(out.code, 0, "{}", out.out);
    if std::env::var("DEBASER_TEST_DEBUG").is_ok() {
        for f in out
            .out
            .split("\x1b[?2026h")
            .map(unpainted)
            .filter(|f| f.contains("fetched") || f.contains(" fetch "))
            .take(12)
        {
            eprintln!("=====\n{f}");
        }
    }
    let frames = fetch_frames(&out.out);
    let order: Vec<&str> = PATCHES.iter().map(|(p, _)| *p).collect();
    for f in &frames {
        let ids: Vec<&str> = f.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, order[..ids.len()].to_vec(), "items out of order in a frame: {f:?}");
    }
    let running = |f: &Vec<(String, Shown)>| f.iter().filter(|(_, s)| *s == Shown::Running).count();
    assert!(
        frames.iter().any(|f| running(f) >= 2),
        "no frame showed two fetches running at once: {frames:#?}"
    );
    // A later patch finished while an earlier one still ran, and is listed after it.
    assert!(
        frames.iter().any(|f| {
            f.first().is_some_and(|(_, s)| *s == Shown::Running) && f.iter().skip(1).any(|(_, s)| *s == Shown::Fetched)
        }),
        "no frame showed a later fetch done below a running one: {frames:#?}"
    );
    let last = frames.last().expect("frames with the fetch stage running");
    assert_eq!(
        last.iter().map(|(id, s)| (id.as_str(), *s)).collect::<Vec<_>>(),
        order.iter().map(|id| (*id, Shown::Fetched)).collect::<Vec<_>>(),
        "the last fetch frame"
    );
}

#[test]
fn with_one_fetch_at_a_time_the_fetch_stage_has_no_items() {
    let mut w = world_of_four();
    let out = run_with(&mut w, With::live(), &["build"]);
    assert_eq!(out.code, 0, "{}", out.out);
    let frames = fetch_frames(&out.out);
    assert!(!frames.is_empty(), "no frame showed the fetch stage running");
    assert!(frames.iter().all(Vec::is_empty), "{frames:#?}");
}
