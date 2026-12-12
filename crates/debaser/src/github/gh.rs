//! Pull request lookups through the GitHub CLI (port of `src/github/gh.ts`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde_json::Value;

use crate::core::paths::Env;
use crate::core::text;
use crate::proc::{Canceller, Cmd, ProcOutput, interrupt, run, run_in_group, which_in};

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

/// One PR lookup with the failures told apart (spec 010, FR-001, FR-007,
/// research R1): `Answered` when gh returned a valid PR, `Missing` when this
/// PR cannot be read (gh stays usable), `Unavailable` when gh cannot be used
/// at all and its reason, for the rest of the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrLookup {
    Answered(PrInfo),
    Missing,
    Unavailable(String),
}

/// [`pr_info`] for one PR, classified, without the answer memo cache, bounded
/// by `timeout`: a stalled gh costs its caller one `timeout` at most.
pub fn lookup_pr(repo: &str, number: u64, env: &Env, timeout: Duration, cancel: Option<&Canceller>) -> PrLookup {
    match which_in("gh", env.get("PATH").map(String::as_str).unwrap_or("")) {
        None => PrLookup::Unavailable("gh: not installed".into()),
        Some(gh) => lookup_pr_with(&gh, repo, number, env, timeout, cancel),
    }
}

/// [`pr_info`], with the lookup ended by `cancel` (the fetch pool's, R15):
/// a cancelled lookup answers `None` and is not memorized.
pub fn pr_info_with(repo: &str, number: u64, env: &Env, cancel: Option<&Canceller>) -> Option<PrInfo> {
    let gh = which_in("gh", env.get("PATH").map(String::as_str).unwrap_or(""))?;
    let key = format!("{}\0{}#{number}", gh.display(), repo.to_lowercase());
    if let Some(found) = answers().get_or_insert_with(HashMap::new).get(&key) {
        return found.clone();
    }
    let lookup = lookup_pr_with(&gh, repo, number, env, Duration::from_secs(60), cancel);
    if cancel.is_some_and(Canceller::cancelled) {
        return None;
    }
    let info = match lookup {
        PrLookup::Answered(info) => Some(info),
        _ => None,
    };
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

fn lookup_pr_with(
    gh: &Path,
    repo: &str,
    number: u64,
    env: &Env,
    timeout: Duration,
    cancel: Option<&Canceller>,
) -> PrLookup {
    let fields = "state,title,body,mergeCommit,headRepositoryOwner,headRepository,headRefName,url";
    // Bounded and never prompting: an offline or stalled gh doesn't hang the run.
    let mut cmd = Cmd::new(gh)
        .args(["pr", "view", &number.to_string(), "--repo", repo, "--json", fields])
        .env_clear()
        .timeout(timeout);
    if !env.contains_key("GH_PROMPT_DISABLED") {
        cmd = cmd.env("GH_PROMPT_DISABLED", "1");
    }
    cmd = cmd.envs(env.iter());
    let out = match cancel {
        Some(c) => run_in_group(&cmd, Some(c)),
        None => run(&cmd),
    };
    let out = match out {
        Ok(out) => out,
        Err(_) => return PrLookup::Unavailable("gh failed".into()),
    };
    // A lookup someone else interrupted stops debaser; one the pool cancelled doesn't.
    if cancel.is_some_and(Canceller::cancelled) {
        return PrLookup::Unavailable("gh failed".into());
    }
    let _ = interrupt::stop_if_interrupted(&out);
    classify(&out, repo, number)
}

/// Tells this PR's failures apart from gh's (spec 010, research R1): a
/// not-found or inaccessible PR is answerable about (`Missing`); a rate limit,
/// a missing binary, a login problem, a timeout and every unknown failure make
/// gh unusable for the rest of the run, with the reason for the note.
fn classify(out: &ProcOutput, repo: &str, number: u64) -> PrLookup {
    if out.timed_out {
        return PrLookup::Unavailable("gh: timed out".into());
    }
    if out.success() {
        return match parse(&out.stdout_text(), repo, number) {
            Some(info) => PrLookup::Answered(info),
            None => PrLookup::Missing,
        };
    }
    let err = String::from_utf8_lossy(&out.stderr);
    if names_the_pr(&err, number) {
        return PrLookup::Missing;
    }
    let lower = err.to_lowercase();
    if lower.contains("gh auth login") || lower.contains("not logged") {
        return PrLookup::Unavailable("gh: not logged in".into());
    }
    PrLookup::Unavailable(reason_of(&err))
}

/// Whether `gh`'s error names this PR as not found or not accessible (FR-007,
/// as spec 004's review narrowed it): GraphQL's "Could not resolve to a
/// PullRequest", a "not found" or "not accessible" GraphQL error on the
/// `repository.pullRequest` field, or a REST 404 on the PR's own URL.
/// Repository, permission, SSO, rate limit and host errors that name no PR
/// fail every PR alike, so they make `gh` unavailable instead.
fn names_the_pr(err: &str, number: u64) -> bool {
    let lower = err.to_lowercase();
    for line in lower.lines() {
        if line.contains("could not resolve to a pullrequest") {
            return true;
        }
        if line.contains("(repository.pullrequest)") && (line.contains("not found") || line.contains("not accessible"))
        {
            return true;
        }
        if let Some(at) = line.find("http 404") {
            let before_ok = at == 0 || !line.as_bytes()[at - 1].is_ascii_alphanumeric();
            let after_404 = &line[at + 8..];
            // `\b` on both sides of the 404: another digit or letter continues
            // a different code.
            if before_ok && after_404.starts_with(|c: char| !c.is_ascii_alphanumeric()) {
                let needle = format!("/pulls/{number}");
                if let Some(found) = line.find(&needle) {
                    let end = found + needle.len();
                    if line[end..].chars().next().is_none_or(|c| !c.is_ascii_alphanumeric()) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// `gh`'s first error line as a note reason: no escape sequences, control or
/// bidi characters, or URL credentials, and short, as it is printed on
/// stdout (FR-006; the note's reason is text from outside debaser).
fn reason_of(err: &str) -> String {
    let first = err
        .lines()
        .map(|line| mask_credentials(&without_bidi(&text::clean(line))).trim().to_owned())
        .find(|l| !l.is_empty());
    match first {
        None => "gh failed".into(),
        Some(line) if line.chars().count() > 120 => {
            format!("gh: {}...", line.chars().take(117).collect::<String>())
        }
        Some(line) => format!("gh: {line}"),
    }
}

/// `clean` output without the `C1` controls and every bidi control that
/// disguises text (the embedding, direction, isolate and Arabic letter marks):
/// none is a `C0` control, so all survive `clean`'s spaces.
fn without_bidi(text: &str) -> String {
    text.chars()
        .filter(|c| {
            let n = *c as u32;
            !(0x80..=0x9f).contains(&n)
                && !(0x200e..=0x200f).contains(&n)
                && !(0x202a..=0x202e).contains(&n)
                && !(0x2066..=0x2069).contains(&n)
                && !matches!(c, '\u{61c}')
        })
        .collect()
}

/// URL credentials (`https://token@host/`) masked to `***@`, so an error
/// echoing a URL cannot leak what is in it.
fn mask_credentials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("//") {
        out.push_str(&rest[..at + 2]);
        let after = &rest[at + 2..];
        let user_end = after
            .find(|c: char| c == '/' || c == '@' || c.is_whitespace())
            .unwrap_or(after.len());
        if user_end > 0 && after[user_end..].starts_with('@') {
            out.push_str("***@");
            rest = &after[user_end + 1..];
        } else {
            out.push_str(&after[..user_end]);
            rest = &after[user_end..];
        }
    }
    out.push_str(rest);
    out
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

    /// A gh that answers OPEN by PR number and has one failure mode per
    /// number, on a fresh PATH.
    fn classified_gh(tag: &str, body: &str) -> Env {
        let dir = std::env::temp_dir().join(format!("debaser-gh-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let gh = dir.join("gh");
        std::fs::write(&gh, format!("#!/bin/sh\n[ \"$1\" = warm ] && exit 0\n{body}")).unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The first run of a new script can take a while (macOS checks it): not timed.
        std::process::Command::new(&gh).arg("warm").status().unwrap();
        [("PATH".to_string(), format!("{}:/bin:/usr/bin", dir.display()))]
            .into_iter()
            .collect()
    }

    #[test]
    fn a_lookup_tells_this_prs_failures_apart_from_ghs() {
        let env = classified_gh(
            "classify",
            "case \"$3\" in\n\
             2) echo \"GraphQL: Could not resolve to a PullRequest with the number of $3.\" >&2; exit 1;;\n\
             3) echo \"HTTP 404: Not Found (https://api.github.com/repos/acme/widget/pulls/3)\" >&2; exit 1;;\n\
             4) echo \"not accessible (repository.pullRequest)\" >&2; exit 1;;\n\
             5) echo \"HTTP 403: API rate limit exceeded\" >&2; exit 1;;\n\
             6) echo \"To get started with GitHub CLI, please run: gh auth login\" >&2; exit 4;;\n\
             7) echo \"weird network error\" >&2; exit 1;;\n\
             8) exit 1;;\n\
             9) echo '{\"state\":\"DRAFT\"}';;\n\
             12) echo \"HTTP 404: Not Found (https://api.github.com/repos/acme/widget/pulls/120)\" >&2; exit 1;;\n\
             13) echo \"HTTP 404: Not Found\" >&2; exit 1;;\n\
             14) echo \"HTTP 403: Resource not accessible\" >&2; exit 1;;\n\
             15) echo \"HTTP 403: proxy access denied\" >&2; exit 1;;\n\
             *) echo '{\"state\":\"OPEN\",\"title\":\"t\"}';;\n\
             esac\n",
        );
        let lookup = |n: u64| lookup_pr("acme/widget", n, &env, Duration::from_secs(60), None);
        assert!(matches!(lookup(1), PrLookup::Answered(_)));
        assert_eq!(
            lookup(1),
            PrLookup::Answered(PrInfo {
                state: PrState::Open,
                title: "t".into(),
                body: String::new(),
                url: "https://github.com/acme/widget/pull/1".into(),
                merge_commit: None,
                head: None,
            })
        );
        // Errors that name this PR: not readable, gh stays available.
        for n in [2, 3, 4, 9] {
            assert_eq!(lookup(n), PrLookup::Missing, "PR {n} not readable");
        }
        // Errors that name no PR: every PR would fail this way, so gh is unavailable.
        assert_eq!(
            lookup(5),
            PrLookup::Unavailable("gh: HTTP 403: API rate limit exceeded".into())
        );
        assert_eq!(lookup(6), PrLookup::Unavailable("gh: not logged in".into()));
        // The 404 with another PR's URL names that PR, not this one.
        assert_eq!(
            lookup(12),
            PrLookup::Unavailable(
                "gh: HTTP 404: Not Found (https://api.github.com/repos/acme/widget/pulls/120)".into()
            )
        );
        assert_eq!(lookup(13), PrLookup::Unavailable("gh: HTTP 404: Not Found".into()));
        assert_eq!(
            lookup(14),
            PrLookup::Unavailable("gh: HTTP 403: Resource not accessible".into())
        );
        assert_eq!(
            lookup(15),
            PrLookup::Unavailable("gh: HTTP 403: proxy access denied".into())
        );
        assert_eq!(lookup(7), PrLookup::Unavailable("gh: weird network error".into()));
        assert_eq!(lookup(8), PrLookup::Unavailable("gh failed".into()));
        assert_eq!(
            lookup_pr("acme/widget", 1, &Env::new(), Duration::from_secs(60), None),
            PrLookup::Unavailable("gh: not installed".into()),
            "no gh on the PATH"
        );
    }

    #[test]
    fn a_note_reason_is_inert_and_short() {
        assert_eq!(
            reason_of("colored \u{1b}[31merror\u{1b}[0m, control \u{1}\u{7f}\u{9b}, bidi \u{2066}and\u{202e}"),
            "gh: colored error, control   , bidi and"
        );
        // Credentials in a URL the error echoes are masked.
        assert_eq!(
            reason_of("failed to fetch https://secret-token@github.com/x: boom"),
            "gh: failed to fetch https://***@github.com/x: boom"
        );
        // Only the first non-empty line, and a long one is clamped.
        assert_eq!(reason_of("\nfirst line\nsecond"), "gh: first line");
        assert_eq!(
            reason_of(&format!("{}{}", "x".repeat(150), "/api")),
            format!("gh: {}...", "x".repeat(117))
        );
        assert_eq!(reason_of("   \n"), "gh failed");
    }

    #[test]
    fn a_stalled_gh_times_out_quickly_and_says_so() {
        let (_dir, env) = slow_gh("stall", "5");
        let started = std::time::Instant::now();
        assert_eq!(
            lookup_pr("acme/widget", 9, &env, Duration::from_millis(300), None),
            PrLookup::Unavailable("gh: timed out".into())
        );
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    }

    #[test]
    fn a_stub_gh_is_asked_once_per_command_and_failures_give_nothing() {
        let dir = std::env::temp_dir().join(format!("debaser-gh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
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
