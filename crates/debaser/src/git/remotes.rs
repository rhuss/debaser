//! Remotes (port of `src/git/remotes.ts`).

use std::path::Path;

use crate::git::git::{failure, git};
use crate::git::query::RepoSnapshot;
use crate::proc::ProcOutput;

/// Which way a remote URL is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Fetch,
    Push,
}

/// The repository a remote fetches from or pushes to, as [`repository_of`]
/// gives it; empty without the remote. Read from the command's snapshot of
/// the remote configuration (R16), as `git remote get-url [--push]` prints it.
pub fn remote_target(snap: &RepoSnapshot, name: &str, direction: Direction) -> String {
    repository_of(snap.remote_url(name, direction == Direction::Push).unwrap_or(""))
}

/// The URLs `name` fetches from or pushes to, as git itself resolves them
/// (`git remote get-url [--push] --all`: for a push `pushurl`, else `url`,
/// with `insteadOf` and `pushInsteadOf` applied). A name that is no configured
/// remote is where git goes then: the name itself, read as a URL or path.
pub fn resolved_urls(cwd: &Path, name: &str, direction: Direction) -> Vec<String> {
    let mut args = vec!["remote", "get-url"];
    if direction == Direction::Push {
        args.push("--push");
    }
    args.extend(["--all", name]);
    let out = git(cwd, &args);
    let urls: Vec<String> = if out.success() {
        out.stdout_text()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect()
    } else {
        Vec::new()
    };
    if urls.is_empty() { vec![name.to_string()] } else { urls }
}

/// The URL `name` pushes to: the first push URL, else the fetch URL.
pub fn push_url(snap: &RepoSnapshot, name: &str) -> Option<String> {
    let first = snap.remote_url(name, true)?.trim();
    (!first.is_empty()).then(|| first.to_string())
}

/// Whether `origin/<branch>` tracks the fork debaser pushes to: origin
/// fetches from where it pushes (or pushes nowhere).
pub fn origin_tracks_fork(snap: &RepoSnapshot) -> bool {
    match push_url(snap, "origin") {
        None => true,
        Some(push) => snap.remote_url("origin", false).unwrap_or("").trim() == push,
    }
}

/// `host` then an optional `:port` and a `/`: the length of that prefix of `s`
/// and the host, as the pattern `([^/:]+)(?::\d+)?/` matches it.
fn host_then_slash(s: &str) -> Option<(&str, usize)> {
    let host_len = s.find(['/', ':']).unwrap_or(s.len());
    if host_len == 0 {
        return None;
    }
    let rest = &s[host_len..];
    if let Some(after) = rest.strip_prefix('/') {
        let _ = after;
        return Some((&s[..host_len], host_len + 1));
    }
    let digits = rest.strip_prefix(':')?;
    let n = digits.bytes().take_while(u8::is_ascii_digit).count();
    if n > 0 && digits[n..].starts_with('/') {
        return Some((&s[..host_len], host_len + 1 + n + 1));
    }
    None
}

/// `scheme://[user@]host[:port]/path` → `host/path`.
fn scheme_url(u: &str) -> Option<String> {
    let colon = u.find("://")?;
    let scheme = &u[..colon];
    let mut chars = scheme.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    {
        return None;
    }
    let r = &u[colon + 3..];
    let with = |s: &str| host_then_slash(s).map(|(host, len)| format!("{host}/{}", s[len..].trim_start_matches('/')));
    // `(?:[^@/]+@)?`: a user before the first `@`, when no `/` comes first.
    if let Some(at) = r.find('@')
        && at > 0
        && !r[..at].contains('/')
        && let Some(found) = with(&r[at + 1..])
    {
        return Some(found);
    }
    with(r)
}

/// `[user@]host:path` → `host/path` (not `host://…`).
fn scp_url(u: &str) -> Option<String> {
    let with = |s: &str| {
        let host_len = s.find(['/', ':']).unwrap_or(s.len());
        if host_len == 0 || !s[host_len..].starts_with(':') {
            return None;
        }
        let path = &s[host_len + 1..];
        if path.starts_with("//") || path.is_empty() {
            return None;
        }
        Some(format!("{}/{}", &s[..host_len], path.trim_start_matches('/')))
    };
    if let Some(at) = u.find('@')
        && at > 0
        && !u[..at].contains(['/', ':'])
        && let Some(found) = with(&u[at + 1..])
    {
        return Some(found);
    }
    with(u)
}

/// A remote URL as `host/path` (a path for a local one), lowercased, without
/// scheme, user, port, `.git` or trailing slashes. Only a URL with a scheme
/// has a port; in `user@host:1234/repo` the digits are the owner.
pub fn repository_of(url: &str) -> String {
    let u = url.trim().split('\n').next().unwrap_or("").trim();
    let place = if u.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("file://")) {
        u[7..].to_string()
    } else if let Some(s) = scheme_url(u) {
        s
    } else if let Some(s) = scp_url(u) {
        s
    } else {
        u.to_string()
    };
    let trimmed = place.trim_end_matches('/');
    trimmed.strip_suffix(".git").unwrap_or(trimmed).to_lowercase()
}

/// Whether `repo` (`owner/name`) is the repository at `target` (a
/// [`repository_of`] result, `host/owner/name` or a local path): their last
/// two parts match.
pub fn same_repository(repo: &str, target: &str) -> bool {
    let tail = |path: &str| {
        let lower = path.to_lowercase();
        let lower = lower.strip_suffix(".git").unwrap_or(&lower).to_string();
        let parts: Vec<&str> = lower.split('/').filter(|p| !p.is_empty()).collect();
        parts[parts.len().saturating_sub(2)..].join("/")
    };
    let mine = tail(repo);
    !mine.is_empty() && mine == tail(target)
}

/// The commit `ref` points at on `remote` (a name or URL): `Ok("")` when it
/// doesn't exist there, `Err` with the error text when the remote can't be read.
pub fn remote_tip(cwd: &Path, remote: &str, r#ref: &str) -> Result<String, String> {
    let out = git(cwd, &["ls-remote", "--refs", "--end-of-options", remote, r#ref]);
    if !out.success() {
        let text = if out.stderr.is_empty() {
            out.stdout_text()
        } else {
            out.stderr_text()
        };
        let text = text.trim();
        return Err(if text.is_empty() {
            "ls-remote failed".into()
        } else {
            text.to_string()
        });
    }
    // ls-remote matches by tail; only the exact ref counts.
    let text = out.stdout_text();
    let tip = text
        .split('\n')
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .find(|parts| parts.get(1).is_some_and(|n| n.trim() == r#ref))
        .map(|parts| parts[0].trim().to_string());
    Ok(tip.unwrap_or_default())
}

/// Pushes `commit` to `branch` on `remote`, only while the remote branch is
/// still at `lease` ("" = absent).
pub fn push_with_lease(cwd: &Path, remote: &str, branch: &str, commit: &str, lease: &str) -> ProcOutput {
    let lease_arg = format!("--force-with-lease=refs/heads/{branch}:{lease}");
    let refspec = format!("{commit}:refs/heads/{branch}");
    git(cwd, &["push", "--quiet", &lease_arg, remote, &refspec])
}

/// Pushes `commit` to `branch` on `remote` without force: no `--force`, no
/// `+`, no lease, so the remote takes it only as a fast-forward (or a new
/// branch). `Err` with git's reason when it is rejected or fails.
pub fn push_ff(cwd: &Path, remote: &str, commit: &str, branch: &str) -> Result<(), String> {
    let refspec = format!("{commit}:refs/heads/{branch}");
    let out = git(cwd, &["push", "--quiet", "--end-of-options", remote, &refspec]);
    if out.success() {
        return Ok(());
    }
    Err(failure(&out, "git push"))
}

/// A URL with any user name and password dropped, so a token in origin's push
/// URL never reaches a build stamp; scp-style `user@host:path` is kept (port of
/// `withoutCredentials` in `src/report/manifest.ts`). 0.1.2 re-serializes the
/// URL with WHATWG rules when it drops credentials; this keeps the rest of the
/// URL as it is (see parity-notes.md, run 2).
pub fn without_credentials(url: &str) -> String {
    let Some(colon) = url.find("://") else {
        return url.to_string();
    };
    let scheme = &url[..colon];
    let mut chars = scheme.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    {
        return url.to_string();
    }
    let rest = &url[colon + 3..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    match rest[..end].rfind('@') {
        Some(at) if at > 0 && rest[..at] != *":" => format!("{}{}", &url[..colon + 3], &rest[at + 1..]),
        _ => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_urls_compare_by_repository_however_they_are_spelled() {
        let same: std::collections::BTreeSet<String> = [
            "git@github.com:Me/Widget.git",
            "https://github.com/me/widget",
            "ssh://git@github.com:22/me/widget.git",
            "https://user@github.com/me/widget/",
        ]
        .iter()
        .map(|u| repository_of(u))
        .collect();
        assert_eq!(same.len(), 1, "{same:?}");
        assert_eq!(same.iter().next().unwrap(), "github.com/me/widget");
        assert_eq!(
            repository_of("file:///tmp/github/me/widget.git"),
            "/tmp/github/me/widget"
        );
        assert_eq!(repository_of("git@host:1234/repo"), "host/1234/repo");
        assert!(same_repository("me/widget", "github.com/me/widget"));
        assert!(same_repository("me/widget", "/tmp/github/me/widget"));
        assert!(!same_repository("acme/widget", "github.com/me/widget"));
    }

    #[test]
    fn odd_urls_fall_back_like_the_patterns_do() {
        assert_eq!(repository_of("https://github.com"), "https://github.com");
        assert_eq!(
            repository_of("https://a:pw@Host.example/x/y.git\nsecond"),
            "host.example/x/y"
        );
        assert_eq!(repository_of("/local/path/repo.git/"), "/local/path/repo");
        assert_eq!(repository_of("host:path"), "host/path");
        assert_eq!(repository_of("https://h:x/p"), "https://h:x/p");
        assert!(!same_repository("", "x"));
    }

    #[test]
    fn a_push_without_force_takes_only_a_fast_forward() {
        use crate::git::git::tests::Repo;
        let r = Repo::new("remotes-push");
        let remote = r.dir.join("bare.git").display().to_string();
        r.run(&["init", "-q", "--bare", "-b", "main", &remote]);
        r.write(".gitignore", "bare.git/\n");
        r.write("a.txt", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "one"]);
        let one = r.run(&["rev-parse", "HEAD"]);
        assert_eq!(push_ff(&r.dir, &remote, &one, "main"), Ok(()));
        r.write("a.txt", "b\n");
        r.run(&["commit", "-q", "-a", "-m", "two"]);
        let two = r.run(&["rev-parse", "HEAD"]);
        assert_eq!(push_ff(&r.dir, &remote, &two, "main"), Ok(()));
        assert_eq!(remote_tip(&r.dir, &remote, "refs/heads/main"), Ok(two.clone()));
        // Back to `one` is not a fast-forward: rejected, the branch stays.
        let err = push_ff(&r.dir, &remote, &one, "main").unwrap_err();
        assert!(err.contains("rejected") || err.contains("fast-forward"), "{err}");
        assert_eq!(remote_tip(&r.dir, &remote, "refs/heads/main"), Ok(two));
        assert!(push_ff(&r.dir, "/nowhere/missing.git", &one, "main").is_err());
    }

    #[test]
    fn credentials_are_removed_from_urls() {
        assert_eq!(
            without_credentials("https://user:token@github.com/me/widget"),
            "https://github.com/me/widget"
        );
        assert_eq!(
            without_credentials("https://github.com/me/widget"),
            "https://github.com/me/widget"
        );
        assert_eq!(
            without_credentials("git@github.com:me/widget.git"),
            "git@github.com:me/widget.git"
        );
    }
}
