//! A branch of another repository, by `owner/repo` on GitHub or by any git URL
//! (port of `src/plugins/sources/fork-branch.ts`).

use std::sync::LazyLock;

use regex_lite::Regex;

use super::github::{REPO_NAME, branch_path, github_base, slug};
use super::{FetchContext, FetchSpec, FetchedPatch, Source};
use crate::core::errors::{Error, Result};
use crate::git::{git, refs, remotes};

/// The source kind's name.
pub const KIND: &str = "fork-branch";

/// JavaScript's `.`: anything but a line terminator.
const ANY: &str = r"[^\n\r\x{2028}\x{2029}]";

static TREE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^https://github\.com/({REPO_NAME})/tree/({ANY}+?)/?$")).unwrap());
static URL_BRANCH: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^({ANY}+)#branch=({ANY}+)$")).unwrap());
static NAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^({REPO_NAME}):({ANY}+)$")).unwrap());

/// Why a fork URL can't be used: credentials in it would end up in the patch
/// list, reports, handoffs, commit messages and prompts. `None` when it is fine.
///
/// 0.1.2 parses with the WHATWG `URL` class and prints `protocol//host pathname`.
/// This reads it by hand with the rules Bun 1.4 applies (checked against it):
/// tabs and newlines dropped, the host lowercased and a default port dropped for
/// the special schemes, dot segments resolved and the path percent-encoded. A
/// non-ASCII host is not turned into punycode (see parity-notes.md, run 3).
pub fn url_problem(url: &str) -> Option<String> {
    let u = UrlParts::parse(url)?;
    if !u.password.is_empty() || ((u.scheme == "http" || u.scheme == "https") && !u.username.is_empty()) {
        return Some(format!(
            "{}://{}{} carries credentials; drop them from the URL and use a git credential helper",
            u.scheme, u.host, u.path
        ));
    }
    None
}

/// The parts of a `scheme://user:password@host/path` URL that [`url_problem`] needs.
struct UrlParts {
    scheme: String,
    username: String,
    password: String,
    host: String,
    path: String,
}

impl UrlParts {
    fn parse(url: &str) -> Option<UrlParts> {
        let url: String = url
            .trim_matches(|c: char| c <= ' ')
            .chars()
            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect();
        let url = url.as_str();
        let colon = url.find(':')?;
        let scheme = &url[..colon];
        let mut chars = scheme.chars();
        if !chars.next()?.is_ascii_alphabetic() || !chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
            return None;
        }
        let scheme = scheme.to_ascii_lowercase();
        let special = matches!(scheme.as_str(), "http" | "https" | "ws" | "wss" | "ftp" | "file");
        let rest = &url[colon + 1..];
        let slashes = |c: char| c == '/' || (special && c == '\\');
        let after = rest.strip_prefix(slashes).and_then(|r| r.strip_prefix(slashes));
        let Some(after) = after else {
            // No authority: no user or password (special schemes other than file
            // would still parse one, but such URLs never carry credentials here).
            return Some(UrlParts {
                scheme,
                username: String::new(),
                password: String::new(),
                host: String::new(),
                path: rest.to_string(),
            });
        };
        let end = after
            .find(|c: char| c == '/' || c == '?' || c == '#' || (special && c == '\\'))
            .unwrap_or(after.len());
        let (authority, tail) = after.split_at(end);
        let (userinfo, hostport) = match authority.rfind('@') {
            Some(at) => (&authority[..at], &authority[at + 1..]),
            None => ("", authority),
        };
        let (username, password) = userinfo.split_once(':').unwrap_or((userinfo, ""));
        if special && scheme != "file" && hostport.is_empty() {
            return None;
        }
        let mut host = if special {
            hostport.to_lowercase()
        } else {
            hostport.to_string()
        };
        let default_port = match scheme.as_str() {
            "http" | "ws" => Some(":80"),
            "https" | "wss" => Some(":443"),
            "ftp" => Some(":21"),
            _ => None,
        };
        if let Some(p) = default_port.filter(|p| host.ends_with(*p)) {
            host.truncate(host.len() - p.len());
        }
        let path_end = tail.find(['?', '#']).unwrap_or(tail.len());
        let path = &tail[..path_end];
        let path = if special {
            path.replace('\\', "/")
        } else {
            path.to_string()
        };
        let path = normalize_path(&path, special);
        Some(UrlParts {
            scheme,
            username: username.to_string(),
            password: password.to_string(),
            host,
            path,
        })
    }
}

/// A URL path as WHATWG `URL` (in Bun) prints it: `.` and `..` segments (also
/// spelled `%2e`) resolved, and space, `"`, `<`, `>`, `^`, a backtick, `{`, `}`,
/// control characters and non-ASCII percent-encoded. A special scheme's empty
/// path is `/`.
fn normalize_path(path: &str, special: bool) -> String {
    if path.is_empty() {
        return if special { "/".into() } else { String::new() };
    }
    let dot = |s: &str| s == "." || s.eq_ignore_ascii_case("%2e");
    let dots = |s: &str| {
        let l = s.to_ascii_lowercase();
        matches!(l.as_str(), ".." | ".%2e" | "%2e." | "%2e%2e")
    };
    let segments: Vec<&str> = path.strip_prefix('/').unwrap_or(path).split('/').collect();
    let mut out: Vec<String> = Vec::new();
    for (i, seg) in segments.iter().enumerate() {
        let last = i + 1 == segments.len();
        if dots(seg) {
            out.pop();
            if last {
                out.push(String::new());
            }
        } else if dot(seg) {
            if last {
                out.push(String::new());
            }
        } else {
            out.push(encode_path_segment(seg));
        }
    }
    format!("/{}", out.join("/"))
}

fn encode_path_segment(seg: &str) -> String {
    let mut out = String::new();
    for c in seg.chars() {
        if c.is_ascii() && !c.is_ascii_control() && !" \"<>^`{}".contains(c) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// Where the fork's private ref lives: its repository, or its URL as a slug.
fn place(repo: Option<&str>, url: Option<&str>) -> String {
    match repo {
        Some(repo) => repo.to_string(),
        None => slug(url.unwrap_or("")),
    }
}

/// `https://github.com/owner/repo/tree/<branch>`, `<git url>#branch=<name>` or `owner/repo:branch`.
pub fn parse(text: &str) -> Option<Source> {
    let fork = |repo: Option<&str>, url: Option<&str>, branch: &str| Source::ForkBranch {
        repo: repo.map(String::from),
        url: url.map(String::from),
        branch: branch.to_string(),
    };
    if let Some(m) = TREE.captures(text) {
        return Some(fork(Some(&m[1]), None, &m[2]));
    }
    if let Some(m) = URL_BRANCH.captures(text) {
        return Some(fork(None, Some(&m[1]), &m[2]));
    }
    if let Some(m) = NAMED.captures(text) {
        return Some(fork(Some(&m[1]), None, &m[2]));
    }
    None
}

pub fn display(repo: Option<&str>, url: Option<&str>, branch: &str) -> String {
    format!("{}:{branch}", repo.or(url).unwrap_or("undefined"))
}

pub fn private_ref(repo: Option<&str>, url: Option<&str>, branch: &str) -> String {
    refs::fork_head(&place(repo, url), branch)
}

pub fn link(repo: Option<&str>, branch: &str) -> Option<String> {
    repo.map(|repo| format!("https://github.com/{repo}/tree/{}", branch_path(branch)))
}

pub fn head_repository(repo: Option<&str>, url: Option<&str>) -> Option<String> {
    repo.map(String::from).or_else(|| url.map(remotes::repository_of))
}

/// The fetch of the fork's branch into its private ref.
pub fn fetch_spec(repo: Option<&str>, url: Option<&str>, branch: &str, ctx: &FetchContext) -> FetchSpec {
    let from = match url {
        Some(url) => url.to_string(),
        None => format!("{}/{}.git", github_base(ctx.env), repo.unwrap_or("undefined")),
    };
    FetchSpec {
        from,
        refspec: format!("+refs/heads/{branch}:{}", refs::fork_head(&place(repo, url), branch)),
    }
}

/// The fork's branch once its fetch ran (`failed`: its error text).
pub fn fetched(
    repo: Option<&str>,
    url: Option<&str>,
    branch: &str,
    ctx: &FetchContext,
    failed: Option<String>,
) -> Result<FetchedPatch> {
    let r#ref = refs::fork_head(&place(repo, url), branch);
    if let Some(failed) = failed {
        return Err(Error::msg(format!(
            "cannot fetch {}: {failed}",
            display(repo, url, branch)
        )));
    }
    Ok(FetchedPatch {
        commit: git::rev_parse(ctx.repo, &r#ref).unwrap_or_default(),
        r#ref,
        pr: None,
        notes: Vec::new(),
        older: None,
        divergence: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fork_url_with_credentials_is_named_without_them() {
        assert_eq!(
            url_problem("https://user:secret@X.org:443/y.git?q#f").as_deref(),
            Some("https://x.org/y.git carries credentials; drop them from the URL and use a git credential helper")
        );
        assert!(url_problem("https://token@x.org/y.git").is_some());
        assert!(url_problem("ssh://user:pw@host/y.git").is_some());
        assert_eq!(url_problem("ssh://git@host/y.git"), None);
        assert_eq!(url_problem("https://x.org/y.git"), None);
        assert_eq!(url_problem("git@github.com:x/y.git"), None);
        assert_eq!(url_problem("not a url"), None);
    }

    #[test]
    fn a_url_with_credentials_is_shown_as_buns_url_class_prints_it() {
        // Expected values from 0.1.2's `urlProblem` under Bun 1.4.5.
        let shown = |u: &str| {
            url_problem(u).map(|m| {
                m.replace(
                    " carries credentials; drop them from the URL and use a git credential helper",
                    "",
                )
            })
        };
        let all: String = (32u8..127).map(char::from).filter(|c| !"/?#\\".contains(*c)).collect();
        let cases = [
            (
                "https://u:p@X.org:443/a b/ü/./c/../d.git?q#f".to_string(),
                "https://x.org/a%20b/%C3%BC/d.git",
            ),
            (
                r#"https://u:p@x.org/a%20b/{x}`"<>|^\e"#.to_string(),
                "https://x.org/a%20b/%7Bx%7D%60%22%3C%3E|%5E/e",
            ),
            ("http://u@x.org".to_string(), "http://x.org/"),
            ("ssh://u:p@Host:22/a b/../c".to_string(), "ssh://Host:22/c"),
            ("https://u:p@x.org/%2e%2E/y/.%2e/z".to_string(), "https://x.org/z"),
            ("git+ssh://u:p@h/p".to_string(), "git+ssh://h/p"),
            (
                format!("ssh://u:p@h/{all}"),
                "ssh://h/%20!%22$%&'()*+,-.0123456789:;%3C=%3E@ABCDEFGHIJKLMNOPQRSTUVWXYZ[]%5E_%60abcdefghijklmnopqrstuvwxyz%7B|%7D~",
            ),
            ("ssh://u:p@h/a\x7fb\tc".to_string(), "ssh://h/a%7Fbc"),
            ("https://u:p@x.org/a/..".to_string(), "https://x.org/"),
            ("https://u:p@x.org/a/.".to_string(), "https://x.org/a/"),
            ("https://u:p@x.org/..".to_string(), "https://x.org/"),
            ("https://u:p@x.org/a//b".to_string(), "https://x.org/a//b"),
            ("https://u:p@x.org:80/".to_string(), "https://x.org:80/"),
            ("http://u:p@x.org:80/".to_string(), "http://x.org/"),
            ("https://u:p@[::1]:8080/x".to_string(), "https://[::1]:8080/x"),
        ];
        for (url, want) in cases {
            assert_eq!(shown(&url).as_deref(), Some(want), "{url}");
        }
    }
}
