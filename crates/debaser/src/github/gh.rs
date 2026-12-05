//! Pull request lookups through the GitHub CLI (port of `src/github/gh.ts`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde_json::Value;

use crate::core::paths::Env;
use crate::proc::{Canceller, Cmd, interrupt, run, run_in_group, which_in};

/// A pull request's state, spelled as gh spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum PrState {
    Open,
    Closed,
    Merged,
}

impl PrState {
    /// The state as gh spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            PrState::Open => "OPEN",
            PrState::Closed => "CLOSED",
            PrState::Merged => "MERGED",
        }
    }
}

/// The repository (`owner/name`) and branch a PR is opened from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrHead {
    pub repo: String,
    pub branch: String,
}

/// What gh tells about a pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrInfo {
    pub state: PrState,
    pub title: String,
    pub body: String,
    pub url: String,
    pub merge_commit: Option<String>,
    pub head: Option<PrHead>,
}

static ANSWERS: Mutex<Option<HashMap<String, Option<PrInfo>>>> = Mutex::new(None);

fn answers() -> MutexGuard<'static, Option<HashMap<String, Option<PrInfo>>>> {
    ANSWERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A PR's state, title, body, merge commit and head from the GitHub CLI; `None`
/// without `gh` or when it can't answer (not signed in, offline, no such PR).
/// Asked once per command: status and build ask about the same PR from several places.
pub fn pr_info(repo: &str, number: u64, env: &Env) -> Option<PrInfo> {
    pr_info_with(repo, number, env, None)
}

/// [`pr_info`], with the lookup ended by `cancel` (the fetch pool's, R15):
/// a cancelled lookup answers `None`.
pub fn pr_info_with(repo: &str, number: u64, env: &Env, cancel: Option<&Canceller>) -> Option<PrInfo> {
    let gh = which_in("gh", env.get("PATH").map(String::as_str).unwrap_or(""))?;
    let key = format!("{}\0{}#{number}", gh.display(), repo.to_lowercase());
    if let Some(found) = answers().get_or_insert_with(HashMap::new).get(&key) {
        return found.clone();
    }
    let info = ask_gh(&gh, repo, number, env, cancel);
    answers().get_or_insert_with(HashMap::new).insert(key, info.clone());
    info
}

/// Asks gh about every PR of `prs`, at most `jobs` at once, so the
/// [`pr_info`] calls that follow answer from memory in any order. Stops
/// starting lookups once `cancel` is cancelled.
pub fn ask_ahead(prs: &[(&str, u64)], env: &Env, jobs: usize, cancel: Option<&Canceller>) {
    if prs.len() < 2 {
        return;
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..jobs.clamp(1, prs.len()) {
            s.spawn(|| {
                while !cancel.is_some_and(Canceller::cancelled) {
                    let Some(&(repo, number)) = prs.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        return;
                    };
                    pr_info_with(repo, number, env, cancel);
                }
            });
        }
    });
}

/// Forgets the PR answers, at the start of each command.
pub fn forget_pr_info() {
    *answers() = None;
}

fn ask_gh(gh: &Path, repo: &str, number: u64, env: &Env, cancel: Option<&Canceller>) -> Option<PrInfo> {
    let fields = "state,title,body,mergeCommit,headRepositoryOwner,headRepository,headRefName,url";
    // Bounded and never prompting: an offline or stalled gh doesn't hang the run.
    let mut cmd = Cmd::new(gh)
        .args(["pr", "view", &number.to_string(), "--repo", repo, "--json", fields])
        .env_clear()
        .timeout(Duration::from_secs(60));
    if !env.contains_key("GH_PROMPT_DISABLED") {
        cmd = cmd.env("GH_PROMPT_DISABLED", "1");
    }
    cmd = cmd.envs(env.iter());
    let out = match cancel {
        Some(c) => run_in_group(&cmd, Some(c)).ok()?,
        None => run(&cmd).ok()?,
    };
    // A lookup someone else interrupted stops debaser; one the pool cancelled doesn't.
    if cancel.is_some_and(Canceller::cancelled) {
        return None;
    }
    let _ = interrupt::stop_if_interrupted(&out);
    if !out.success() {
        return None;
    }
    parse(&out.stdout_text(), repo, number)
}

/// The answer of `gh pr view --json …`.
fn parse(text: &str, repo: &str, number: u64) -> Option<PrInfo> {
    let raw: Value = serde_json::from_str(text).ok()?;
    let obj = raw.as_object()?;
    // `String(raw.state ?? "")`: only a string can name a valid state.
    let state = match obj
        .get("state")
        .and_then(Value::as_str)
        .map(str::to_uppercase)
        .as_deref()
    {
        Some("OPEN") => PrState::Open,
        Some("CLOSED") => PrState::Closed,
        Some("MERGED") => PrState::Merged,
        _ => return None,
    };
    let text_of = |key: &str| obj.get(key).and_then(Value::as_str).map(str::to_string);
    let owner = obj
        .get("headRepositoryOwner")
        .and_then(|o| o.get("login"))
        .and_then(Value::as_str);
    let name = obj
        .get("headRepository")
        .and_then(|o| o.get("name"))
        .and_then(Value::as_str);
    let branch = obj.get("headRefName").and_then(Value::as_str).filter(|b| !b.is_empty());
    Some(PrInfo {
        state,
        title: text_of("title").unwrap_or_default(),
        body: text_of("body").unwrap_or_default(),
        url: text_of("url").unwrap_or_else(|| format!("https://github.com/{repo}/pull/{number}")),
        merge_commit: obj
            .get("mergeCommit")
            .and_then(|m| m.get("oid"))
            .and_then(Value::as_str)
            .map(str::to_string),
        head: match (owner, name, branch) {
            (Some(o), Some(n), Some(b)) => Some(PrHead {
                repo: format!("{o}/{n}"),
                branch: b.to_string(),
            }),
            _ => None,
        },
    })
}

/// A PR title as a description, without a leading `area: `.
pub fn strip_area(title: &str) -> String {
    let word = title
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-'))
        .count();
    if word > 0 && title[word..].starts_with(':') {
        let after = &title[word + 1..];
        let rest = after.trim_start();
        if rest.len() < after.len() {
            return rest.trim().to_string();
        }
    }
    title.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_title_loses_its_leading_area() {
        assert_eq!(strip_area("cli: add a flag"), "add a flag");
        assert_eq!(strip_area("src/live.ts:  fix it "), "fix it");
        assert_eq!(strip_area("no area here"), "no area here");
        assert_eq!(strip_area("area:no space"), "area:no space");
        assert_eq!(strip_area(": empty area"), ": empty area");
    }

    #[test]
    fn gh_answers_are_parsed_with_their_defaults() {
        let full = r#"{"state":"merged","title":"t","body":"b","url":"u","mergeCommit":{"oid":"abc"},
            "headRepositoryOwner":{"login":"me"},"headRepository":{"name":"widget"},"headRefName":"fix"}"#;
        let info = parse(full, "acme/widget", 7).unwrap();
        assert_eq!(info.state, PrState::Merged);
        assert_eq!(info.merge_commit.as_deref(), Some("abc"));
        assert_eq!(
            info.head,
            Some(PrHead {
                repo: "me/widget".into(),
                branch: "fix".into()
            })
        );
        let bare = parse(
            r#"{"state":"OPEN","mergeCommit":null,"headRefName":""}"#,
            "acme/widget",
            7,
        )
        .unwrap();
        assert_eq!(bare.url, "https://github.com/acme/widget/pull/7");
        assert_eq!(
            (bare.title.as_str(), bare.body.as_str(), bare.head, bare.merge_commit),
            ("", "", None, None)
        );
        assert!(parse(r#"{"state":"DRAFT"}"#, "a/b", 1).is_none());
        assert!(parse("not json", "a/b", 1).is_none());
    }

    #[test]
    fn a_stub_gh_is_asked_once_per_command_and_failures_give_nothing() {
        let dir = std::env::temp_dir().join(format!("debaser-gh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let gh = dir.join("gh");
        let count = dir.join("count");
        std::fs::write(
            &gh,
            format!(
                "#!/bin/sh\necho x >> '{}'\n[ \"$GH_PROMPT_DISABLED\" = 1 ] || exit 9\n[ \"$3\" = 404 ] && exit 1\necho '{{\"state\":\"OPEN\",\"title\":\"area: t\"}}'\n",
                count.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env: Env = [("PATH".to_string(), dir.display().to_string())].into_iter().collect();
        forget_pr_info();
        let first = pr_info("acme/widget", 1, &env).unwrap();
        assert_eq!(first.title, "area: t");
        assert_eq!(pr_info("ACME/widget", 1, &env), Some(first));
        assert_eq!(pr_info("acme/widget", 404, &env), None);
        assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 2);
        assert_eq!(pr_info("acme/widget", 1, &Env::new()), None, "no gh on the PATH");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A gh in a fresh directory that sleeps `seconds`, logs each call to
    /// `<dir>/count` and answers OPEN.
    fn slow_gh(tag: &str, seconds: &str) -> (std::path::PathBuf, Env) {
        let dir = std::env::temp_dir().join(format!("debaser-gh-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let gh = dir.join("gh");
        std::fs::write(
            &gh,
            format!(
                "#!/bin/sh\n[ \"$1\" = warm ] && exit 0\necho \"$3\" >> '{}'\nsleep {seconds}\necho '{{\"state\":\"OPEN\",\"title\":\"t\"}}'\n",
                dir.join("count").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The first run of a new script can take a while (macOS checks it): not timed.
        std::process::Command::new(&gh).arg("warm").status().unwrap();
        let env: Env = [("PATH".to_string(), format!("{}:/bin:/usr/bin", dir.display()))]
            .into_iter()
            .collect();
        (dir, env)
    }

    fn calls(dir: &std::path::Path) -> usize {
        std::fs::read_to_string(dir.join("count")).map_or(0, |t| t.lines().count())
    }

    #[test]
    fn asking_ahead_runs_the_lookups_side_by_side_at_most_jobs_at_once() {
        let prs: Vec<(&str, u64)> = (1..=6).map(|n| ("acme/widget", n)).collect();
        let (dir, env) = slow_gh("ahead-six", "0.5");
        let started = std::time::Instant::now();
        ask_ahead(&prs, &env, 6, None);
        assert!(
            started.elapsed() < Duration::from_millis(1500),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(calls(&dir), 6);
        let (two, env) = slow_gh("ahead-two", "0.5");
        let started = std::time::Instant::now();
        ask_ahead(&prs, &env, 2, None);
        assert!(
            started.elapsed() >= Duration::from_millis(1400),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(calls(&two), 6);
        for d in [dir, two] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn a_cancelled_lookup_ends_at_once_answers_nothing_and_stops_the_rest() {
        let (dir, env) = slow_gh("cancel", "30");
        let cancel = Canceller::new();
        let prs: Vec<(&str, u64)> = (1..=4).map(|n| ("acme/widget", n)).collect();
        std::thread::scope(|s| {
            let one = s.spawn(|| pr_info_with("acme/widget", 9, &env, Some(&cancel)));
            let rest = s.spawn(|| ask_ahead(&prs, &env, 2, Some(&cancel)));
            // The first run of a new script can take a while (macOS checks it).
            let waiting = std::time::Instant::now();
            while calls(&dir) < 3 && waiting.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let cancelled = std::time::Instant::now();
            cancel.cancel();
            // A cancelled gh (SIGTERM) is not taken for an interruption of debaser.
            assert_eq!(one.join().unwrap(), None);
            rest.join().unwrap();
            assert!(
                cancelled.elapsed() < Duration::from_secs(3),
                "{:?}",
                cancelled.elapsed()
            );
        });
        assert_eq!(
            calls(&dir),
            3,
            "one lookup, and two of the four started before the cancel"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
