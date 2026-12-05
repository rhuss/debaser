//! What a command reads about the repository, batched (R16, T098): instead of
//! one git process per question, as 0.1.2 ran, a [`RepoSnapshot`] answers from
//! four calls, each made once and only when first needed:
//!
//! - `git rev-parse --show-toplevel --git-common-dir --absolute-git-dir --symbolic-full-name HEAD`
//!   (when the snapshot is loaded; it is also the "inside a repository" check)
//! - `git for-each-ref` over `refs/heads`, `refs/remotes` and `refs/debaser`
//!   (every ref lookup and branch-exists check)
//! - `git config -z --get-regexp '^(remote|url)\.'` (every `remote get-url
//!   [--push]`, `url.<base>.insteadOf` and `pushInsteadOf` applied as git does)
//! - `git worktree list --porcelain -z` (the worktrees, read once instead of twice)
//!
//! It also keeps the merge checks of `status` and the rebase selection, so an
//! own branch's merge-tree runs once, and with git 2.40 or newer (one more
//! call, `git --version`) the checks of all patches run in one
//! `git merge-tree --stdin`. Rare cases ask git more: a path with a newline
//! (each `rev-parse` field on its own), a remote with an empty URL entry
//! (`git remote get-url`), a commit no ref points at, a batch git would quote.
//! Every call after the first runs in the top level, wherever the command
//! started.
//!
//! The refs and worktrees are read once: code that changes them, or reads
//! them after a change, takes a [`RepoSnapshot::fresh`] copy. The top-level
//! paths and the remote configuration don't change while debaser runs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::core::errors::{Error, Result};
use crate::core::paths::resolve;
use crate::git::git::{GitOpts, git, git_with, require_version_of, rev_parse};
use crate::git::merge::{MergeResult, merge_tree_check};
use crate::git::worktree::same_path;

/// One `git worktree list --porcelain` entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// The commit checked out; `None` for a bare entry.
    pub head: Option<String>,
    /// The branch checked out (without `refs/heads/`); `None` when detached.
    pub branch: Option<String>,
    pub locked: bool,
}

/// What `rev-parse` told when the snapshot was loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Top {
    top_level: PathBuf,
    common_dir: PathBuf,
    git_dir: PathBuf,
    /// `HEAD`'s full name (`refs/heads/<b>`), `HEAD` when detached, `None` on an unborn branch.
    head: Option<String>,
}

/// The refs under `refs/heads`, `refs/remotes` and `refs/debaser`.
#[derive(Debug, Default)]
struct Refs {
    /// Refs that point at a commit.
    commits: BTreeMap<String, String>,
    /// Refs that point at something else (a tag object, say): asked of git.
    other: HashSet<String>,
    /// Every commit some ref points at.
    known: HashSet<String>,
}

/// A remote's configured URLs, before any rewriting.
#[derive(Debug, Clone, Default)]
struct RemoteConfig {
    urls: Vec<String>,
    push_urls: Vec<String>,
}

/// `url.<base>.insteadOf` or `pushInsteadOf`: the bases in the order git
/// first read them, each with its prefixes.
type Rewrites = Vec<(String, Vec<String>)>;

/// The remotes as git resolves them for `remote get-url`.
#[derive(Debug, Default)]
struct Remotes {
    fetch: BTreeMap<String, Vec<String>>,
    push: BTreeMap<String, Vec<String>>,
    /// Remotes with an empty `url` or `pushurl` entry, which git versions
    /// read differently (newer ones reset the list): git answers for them.
    ask_git: Vec<String>,
}

/// The repository as one command sees it.
#[derive(Debug)]
pub struct RepoSnapshot {
    cwd: PathBuf,
    top: Top,
    refs: OnceLock<Refs>,
    remotes: OnceLock<Remotes>,
    worktrees: OnceLock<Vec<Worktree>>,
    /// git 2.40 or newer, which has `merge-tree --stdin`.
    batch_merges: OnceLock<bool>,
    merges: Mutex<HashMap<(String, String), MergeResult>>,
}

/// Whether `s` is a full object id (SHA-1 or SHA-256).
fn is_object_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// The four answers of `rev-parse --show-toplevel --git-common-dir
/// --absolute-git-dir --symbolic-full-name HEAD`, one per line. On an unborn
/// branch git prints the three paths and `HEAD`, then fails: no `HEAD` then.
/// `None` unless the output has exactly that shape.
fn top_fields(text: &str, success: bool) -> Option<[Option<String>; 4]> {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.len() != 5 || !lines[4].is_empty() || lines[..3].iter().any(|l| l.is_empty()) {
        return None;
    }
    let field = |l: &str| Some(l.to_string());
    Some([
        field(lines[0]),
        field(lines[1]),
        field(lines[2]),
        (success && !lines[3].is_empty()).then(|| lines[3].to_string()),
    ])
}

/// The answers of [`top_fields`], one `rev-parse` each, for paths with a
/// newline in them.
fn top_fields_one_by_one(cwd: &Path) -> Result<[Option<String>; 4]> {
    let ask = |args: &[&str]| {
        let out = git(cwd, args);
        let text = out.stdout_text();
        let text = text.strip_suffix('\n').unwrap_or(&text);
        (out.success() && !text.is_empty()).then(|| text.to_string())
    };
    let paths = [
        ask(&["rev-parse", "--show-toplevel"]),
        ask(&["rev-parse", "--git-common-dir"]),
        ask(&["rev-parse", "--absolute-git-dir"]),
    ];
    if paths.iter().any(Option::is_none) {
        return Err(Error::explained("not inside a git repository", Vec::new()));
    }
    let [a, b, c] = paths;
    Ok([a, b, c, ask(&["rev-parse", "--symbolic-full-name", "HEAD"])])
}

/// The namespaces the snapshot reads.
const NAMESPACES: [&str; 3] = ["refs/heads/", "refs/remotes/", "refs/debaser/"];

impl RepoSnapshot {
    /// Reads the top-level paths of the repository at `cwd`; fails outside a
    /// repository (and in a bare one), as `rev-parse --show-toplevel` does.
    /// Later git calls run in the top level, so the paths git prints (the
    /// files of a merge check) are the repository's, from any subdirectory.
    pub fn load(cwd: &Path) -> Result<RepoSnapshot> {
        let out = git(
            cwd,
            &[
                "rev-parse",
                "--show-toplevel",
                "--git-common-dir",
                "--absolute-git-dir",
                "--symbolic-full-name",
                "HEAD",
            ],
        );
        let text = out.stdout_text();
        let [top_level, common_dir, git_dir, head] = match top_fields(&text, out.success()) {
            Some(fields) => fields,
            // A path with a newline in it doesn't split into the four fields:
            // each is asked on its own.
            None if !text.is_empty() => top_fields_one_by_one(cwd)?,
            None => return Err(Error::explained("not inside a git repository", Vec::new())),
        };
        let path = |p: String| {
            let p = PathBuf::from(p);
            if p.is_absolute() { p } else { resolve(cwd, &p) }
        };
        let top_level = PathBuf::from(top_level.unwrap_or_default());
        Ok(RepoSnapshot {
            cwd: top_level.clone(),
            top: Top {
                top_level,
                common_dir: path(common_dir.unwrap_or_default()),
                git_dir: path(git_dir.unwrap_or_default()),
                head,
            },
            refs: OnceLock::new(),
            remotes: OnceLock::new(),
            worktrees: OnceLock::new(),
            batch_merges: OnceLock::new(),
            merges: Mutex::new(HashMap::new()),
        })
    }

    /// A copy that reads refs, worktrees and merges again when asked; the
    /// top-level paths and the remotes, which debaser never changes, are kept
    /// (the remotes only once read).
    pub fn fresh(&self) -> RepoSnapshot {
        let remotes = OnceLock::new();
        if let Some(r) = self.remotes.get() {
            let _ = remotes.set(Remotes {
                fetch: r.fetch.clone(),
                push: r.push.clone(),
                ask_git: Vec::new(),
            });
        }
        let batch_merges = OnceLock::new();
        if let Some(b) = self.batch_merges.get() {
            let _ = batch_merges.set(*b);
        }
        RepoSnapshot {
            cwd: self.cwd.clone(),
            top: self.top.clone(),
            refs: OnceLock::new(),
            remotes,
            worktrees: OnceLock::new(),
            batch_merges,
            merges: Mutex::new(HashMap::new()),
        }
    }

    /// The top level of the worktree debaser runs in.
    pub fn top_level(&self) -> &Path {
        &self.top.top_level
    }

    /// The repository's shared git directory, absolute.
    pub fn common_dir(&self) -> &Path {
        &self.top.common_dir
    }

    /// This worktree's own git directory, absolute.
    pub fn git_dir(&self) -> &Path {
        &self.top.git_dir
    }

    /// `HEAD`'s full name in this worktree, `HEAD` when detached, `None` on an unborn branch.
    pub fn head_ref(&self) -> Option<&str> {
        self.top.head.as_deref()
    }

    fn refs(&self) -> &Refs {
        self.refs.get_or_init(|| {
            let mut refs = Refs::default();
            let out = git(
                &self.cwd,
                &[
                    "for-each-ref",
                    "--format=%(objectname) %(objecttype) %(refname)",
                    "refs/heads",
                    "refs/remotes",
                    "refs/debaser",
                ],
            );
            for line in out.stdout_text().split('\n') {
                let mut parts = line.splitn(3, ' ');
                let (Some(sha), Some(kind), Some(name)) = (parts.next(), parts.next(), parts.next()) else {
                    continue;
                };
                if kind == "commit" {
                    refs.known.insert(sha.to_string());
                    refs.commits.insert(name.to_string(), sha.to_string());
                } else {
                    refs.other.insert(name.to_string());
                }
            }
            refs
        })
    }

    /// The commit a full ref name under `refs/heads`, `refs/remotes` or
    /// `refs/debaser` points at; `None` for a missing ref and any other name.
    pub fn ref_sha(&self, name: &str) -> Option<&str> {
        self.refs().commits.get(name).map(String::as_str)
    }

    /// The commit any revision names, as `git rev-parse --verify <rev>^{commit}`:
    /// a ref the snapshot read, or a commit one of them points at, without a
    /// process; anything else (a pinned commit no ref points at, a tag) asks git.
    pub fn commit(&self, rev: &str) -> Option<String> {
        let refs = self.refs();
        if let Some(sha) = refs.commits.get(rev) {
            return Some(sha.clone());
        }
        if NAMESPACES.iter().any(|ns| rev.starts_with(ns)) && !refs.other.contains(rev) {
            return None;
        }
        if is_object_id(rev) && refs.known.contains(rev) {
            return Some(rev.to_string());
        }
        rev_parse(&self.cwd, rev)
    }

    pub fn branch_exists(&self, name: &str) -> bool {
        self.commit(&format!("refs/heads/{name}")).is_some()
    }

    fn remotes(&self) -> &Remotes {
        self.remotes.get_or_init(|| {
            let out = git(
                &self.cwd,
                &["config", "-z", "--show-scope", "--get-regexp", r"^(remote|url)\."],
            );
            let mut remotes = remotes_of(&out.stdout_text());
            for name in std::mem::take(&mut remotes.ask_git) {
                let urls = |push: bool| {
                    let mut args = vec!["remote", "get-url", "--all"];
                    if push {
                        args.push("--push");
                    }
                    args.extend(["--end-of-options", name.as_str()]);
                    let out = git(&self.cwd, &args);
                    out.success()
                        .then(|| out.stdout_text().lines().map(String::from).collect::<Vec<_>>())
                };
                match (urls(false), urls(true)) {
                    (Some(fetch), Some(push)) => {
                        remotes.fetch.insert(name.clone(), fetch);
                        remotes.push.insert(name, push);
                    }
                    _ => {
                        remotes.fetch.remove(&name);
                        remotes.push.remove(&name);
                    }
                }
            }
            remotes
        })
    }

    /// Whether `remote` is configured (`git remote get-url <remote>` succeeds).
    pub fn has_remote(&self, remote: &str) -> bool {
        self.remotes().fetch.contains_key(remote)
    }

    /// The URL `remote` fetches from, or with `push` the first one it pushes
    /// to, as `git remote get-url [--push]` prints it; `None` without the remote.
    pub fn remote_url(&self, remote: &str, push: bool) -> Option<&str> {
        let r = self.remotes();
        let urls = if push {
            r.push.get(remote).filter(|u| !u.is_empty()).or(r.fetch.get(remote))
        } else {
            r.fetch.get(remote)
        };
        urls.and_then(|u| u.first()).map(String::as_str)
    }

    /// Every URL `remote` fetches from, or with `push` pushes to, as
    /// `git remote get-url --all [--push]` prints them; empty without the remote.
    pub fn remote_urls(&self, remote: &str, push: bool) -> &[String] {
        let r = self.remotes();
        let urls = if push {
            r.push.get(remote).filter(|u| !u.is_empty()).or(r.fetch.get(remote))
        } else {
            r.fetch.get(remote)
        };
        urls.map_or(&[], Vec::as_slice)
    }

    /// Every worktree of the repository, the main one first.
    pub fn worktrees(&self) -> &[Worktree] {
        self.worktrees.get_or_init(|| {
            let out = git(&self.cwd, &["worktree", "list", "--porcelain", "-z"]);
            worktrees_of(&out.stdout_text())
        })
    }

    /// The registered worktree at `path` (live or stale).
    pub fn worktree_at(&self, path: &Path) -> Option<&Worktree> {
        self.worktrees().iter().find(|w| same_path(&w.path, path))
    }

    /// The worktree that has `branch` checked out, the current one included.
    pub fn checked_out_in(&self, branch: &str) -> Option<&Worktree> {
        self.worktrees().iter().find(|w| w.branch.as_deref() == Some(branch))
    }

    /// Whether `git merge-tree --stdin` is there (git 2.40 or newer).
    fn batch_merges(&self) -> bool {
        *self.batch_merges.get_or_init(|| {
            let out = git(&self.cwd, &["--version"]);
            let text = out.stdout_text();
            let v = text.trim();
            out.success() && require_version_of("2.40", v.strip_prefix("git version ").unwrap_or(v)).is_ok()
        })
    }

    fn merges(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), MergeResult>> {
        self.merges.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether `commit` merges cleanly onto `base` (`git merge-tree`), asked once.
    pub fn merge_check(&self, base: &str, commit: &str) -> Result<MergeResult> {
        let key = (base.to_string(), commit.to_string());
        if let Some(found) = self.merges().get(&key) {
            return Ok(found.clone());
        }
        let result = merge_tree_check(&self.cwd, base, commit)?;
        self.merges().insert(key, result.clone());
        Ok(result)
    }

    /// Checks every commit of `commits` not checked yet against `base` in one
    /// `git merge-tree --stdin`, with git 2.40 or newer; [`merge_check`] then
    /// answers from memory. Without it, or when the batch fails, nothing is
    /// kept and each check runs on its own, with its own error.
    ///
    /// [`merge_check`]: RepoSnapshot::merge_check
    pub fn merge_checks(&self, base: &str, commits: &[&str]) {
        let mut todo: Vec<&str> = Vec::new();
        {
            let known = self.merges();
            for c in commits {
                if !todo.contains(c) && !known.contains_key(&(base.to_string(), c.to_string())) {
                    todo.push(c);
                }
            }
        }
        if todo.len() < 2 || !self.batch_merges() {
            return;
        }
        let input: String = todo.iter().map(|c| format!("{base} {c}\n")).collect();
        let out = git_with(
            &self.cwd,
            &["merge-tree", "--stdin", "--name-only", "--no-messages"],
            &GitOpts {
                stdin: Some(input.into_bytes()),
                ..GitOpts::default()
            },
        );
        if out.code != Some(0) && out.code != Some(1) {
            return;
        }
        let Some(results) = batch_results(&out.stdout_text(), todo.len()) else {
            return;
        };
        let mut known = self.merges();
        for (c, r) in todo.iter().zip(results) {
            known.insert((base.to_string(), c.to_string()), r);
        }
    }
}

/// The results of `git merge-tree --stdin --name-only --no-messages` (which
/// implies `-z`): per merge `<1 clean | 0 conflicted> NUL <tree> NUL`, the
/// conflicted files each followed by NUL, then an empty field. `None` unless
/// there are exactly `n`, and for a conflicted file whose name git quotes
/// without `-z` (control characters, `"`, `\\`, non-ASCII under
/// `core.quotePath`): the single checks then print it as 0.1.2 did.
fn batch_results(text: &str, n: usize) -> Option<Vec<MergeResult>> {
    let mut fields = text.split('\0');
    let mut results = Vec::with_capacity(n);
    for _ in 0..n {
        let clean = match fields.next()? {
            "1" => true,
            "0" => false,
            _ => return None,
        };
        let tree = fields.next()?;
        if tree.is_empty() {
            return None;
        }
        let mut files: Vec<String> = Vec::new();
        loop {
            match fields.next()? {
                "" => break,
                f => {
                    if f.bytes().any(|b| !(0x20..0x7f).contains(&b) || b == b'"' || b == b'\\') {
                        return None;
                    }
                    if !clean && !files.iter().any(|x| x == f) {
                        files.push(f.to_string());
                    }
                }
            }
        }
        results.push(MergeResult {
            clean,
            files,
            commit: None,
        });
    }
    fields.all(str::is_empty).then_some(results)
}

/// `url` rewritten by the longest matching prefix of `rewrites`, as git's
/// `alias_url` (the first of equally long ones); `None` when none matches.
fn alias(url: &str, rewrites: &Rewrites) -> Option<String> {
    let mut best: Option<(&str, &str)> = None;
    for (base, prefixes) in rewrites {
        for p in prefixes {
            if url.starts_with(p.as_str()) && best.is_none_or(|(_, b)| b.len() < p.len()) {
                best = Some((base, p));
            }
        }
    }
    best.map(|(base, p)| format!("{base}{}", &url[p.len()..]))
}

/// The remotes from `git config -z --show-scope --get-regexp '^(remote|url)\.'`
/// (entries `<scope>\0<key>\n<value>\0`), resolved as git's `remote.c` does
/// for `get-url`: a remote exists once any of its keys is set in the
/// repository's own config (`local` or `worktree` scope; keys of the global
/// config alone don't make one); its URLs get `insteadOf`, push
/// URLs too; without push URLs, URLs a `pushInsteadOf` matches become push
/// URLs; a remote without a URL uses its name.
fn remotes_of(text: &str) -> Remotes {
    let mut order: Vec<String> = Vec::new();
    let mut config: BTreeMap<String, RemoteConfig> = BTreeMap::new();
    let mut instead: Rewrites = Vec::new();
    let mut push_instead: Rewrites = Vec::new();
    let mut asks: Vec<String> = Vec::new();
    let mut in_repo: Vec<String> = Vec::new();
    let add = |rewrites: &mut Rewrites, base: &str, prefix: &str| match rewrites.iter_mut().find(|(b, _)| b == base) {
        Some((_, prefixes)) => prefixes.push(prefix.to_string()),
        None => rewrites.push((base.to_string(), vec![prefix.to_string()])),
    };
    let mut fields = text.split('\0');
    while let (Some(scope), Some(entry)) = (fields.next(), fields.next()) {
        let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
        let Some(dot) = key.rfind('.') else { continue };
        let (head, var) = (&key[..dot], &key[dot + 1..]);
        if let Some(name) = head.strip_prefix("remote.") {
            if !config.contains_key(name) {
                order.push(name.to_string());
            }
            if matches!(scope, "local" | "worktree") && !in_repo.iter().any(|n| n == name) {
                in_repo.push(name.to_string());
            }
            let r = config.entry(name.to_string()).or_default();
            match var {
                "url" => r.urls.push(value.to_string()),
                "pushurl" => r.push_urls.push(value.to_string()),
                _ => {}
            }
            if matches!(var, "url" | "pushurl") && value.is_empty() && !asks.iter().any(|a| a == name) {
                asks.push(name.to_string());
            }
        } else if let Some(base) = head.strip_prefix("url.") {
            match var {
                "insteadof" => add(&mut instead, base, value),
                "pushinsteadof" => add(&mut push_instead, base, value),
                _ => {}
            }
        }
    }
    let mut remotes = Remotes::default();
    for name in order.into_iter().filter(|n| in_repo.contains(n)) {
        let r = &config[&name];
        let urls = if r.urls.is_empty() {
            vec![name.clone()]
        } else {
            r.urls.clone()
        };
        let push: Vec<String> = if r.push_urls.is_empty() {
            urls.iter().filter_map(|u| alias(u, &push_instead)).collect()
        } else {
            r.push_urls
                .iter()
                .map(|u| alias(u, &instead).unwrap_or_else(|| u.clone()))
                .collect()
        };
        let fetch = urls
            .iter()
            .map(|u| alias(u, &instead).unwrap_or_else(|| u.clone()))
            .collect();
        remotes.fetch.insert(name.clone(), fetch);
        remotes.push.insert(name, push);
    }
    remotes.ask_git = asks.into_iter().filter(|n| in_repo.contains(n)).collect();
    remotes
}

/// The entries of `git worktree list --porcelain -z`: fields ending in NUL,
/// an empty field after each worktree.
fn worktrees_of(text: &str) -> Vec<Worktree> {
    let mut all: Vec<Worktree> = Vec::new();
    let mut open = false;
    for field in text.split('\0') {
        if field.is_empty() {
            open = false;
            continue;
        }
        if let Some(path) = field.strip_prefix("worktree ") {
            all.push(Worktree {
                path: PathBuf::from(path),
                ..Worktree::default()
            });
            open = true;
            continue;
        }
        let Some(w) = all.last_mut().filter(|_| open) else {
            continue;
        };
        if let Some(head) = field.strip_prefix("HEAD ") {
            w.head = Some(head.to_string());
        } else if let Some(branch) = field.strip_prefix("branch refs/heads/") {
            w.branch = Some(branch.to_string());
        } else if field == "locked" || field.starts_with("locked ") {
            w.locked = true;
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;

    #[test]
    fn remote_urls_are_resolved_as_git_remote_get_url_does() {
        let r = Repo::new("query-remotes");
        for args in [
            &["remote", "add", "origin", "https://github.com/me/widget.git"][..],
            &["remote", "add", "upstream", "gh:acme/widget"],
            &["config", "url.https://github.com/.insteadOf", "gh:"],
            &["config", "url.git@github.com:.pushInsteadOf", "https://github.com/"],
            &["remote", "add", "both", "https://example.org/a.git"],
            &["config", "remote.both.pushurl", "gh:me/a"],
            &["config", "remote.my.fork.url", "/srv/fork.git"],
            &["config", "remote.bare.fetch", "+refs/heads/*:refs/remotes/bare/*"],
        ] {
            r.run(args);
        }
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        for name in ["origin", "upstream", "both", "my.fork", "bare", "missing"] {
            for push in [false, true] {
                let mut args = vec!["remote", "get-url"];
                if push {
                    args.push("--push");
                }
                args.push(name);
                let out = git(&r.dir, &args);
                let want = out
                    .success()
                    .then(|| out.stdout_text().split('\n').next().unwrap_or("").to_string());
                assert_eq!(
                    snap.remote_url(name, push).map(String::from),
                    want,
                    "{name} push={push}"
                );
                if !push {
                    assert_eq!(snap.has_remote(name), out.success(), "{name}");
                }
            }
        }
        assert_eq!(
            snap.remote_url("upstream", false),
            Some("https://github.com/acme/widget")
        );
        assert_eq!(snap.remote_url("origin", true), Some("git@github.com:me/widget.git"));
    }

    #[test]
    fn refs_branches_and_commits_are_answered_from_one_listing() {
        let r = Repo::new("query-refs");
        r.write("a.txt", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        let tip = r.run(&["rev-parse", "HEAD"]);
        r.run(&["update-ref", "refs/debaser/rebased/x", &tip]);
        r.run(&["tag", "-a", "-m", "t", "v1"]);
        r.run(&["update-ref", "refs/debaser/tagged", &r.run(&["rev-parse", "v1"])]);
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        assert_eq!(snap.ref_sha("refs/heads/main"), Some(tip.as_str()));
        assert_eq!(snap.ref_sha("refs/debaser/rebased/x"), Some(tip.as_str()));
        assert_eq!(snap.ref_sha("refs/heads/nope"), None);
        assert!(snap.branch_exists("main"));
        assert!(!snap.branch_exists("nope"));
        // A ref to a tag object is peeled by git, as rev-parse's `^{commit}` does.
        assert_eq!(snap.ref_sha("refs/debaser/tagged"), None);
        assert_eq!(snap.commit("refs/debaser/tagged"), Some(tip.clone()));
        assert_eq!(snap.commit(&tip), Some(tip.clone()));
        assert_eq!(snap.commit("v1"), Some(tip.clone()));
        assert_eq!(snap.commit(&"0".repeat(40)), None);
        assert_eq!(snap.head_ref(), Some("refs/heads/main"));
        assert_eq!(snap.top_level().canonicalize().unwrap(), r.dir.canonicalize().unwrap());
        assert_eq!(
            snap.common_dir().canonicalize().unwrap(),
            snap.git_dir().canonicalize().unwrap()
        );
        // A fresh copy sees later changes; the snapshot keeps what it read.
        r.run(&["branch", "later"]);
        assert!(!snap.branch_exists("later"));
        assert!(snap.fresh().branch_exists("later"));
    }

    #[test]
    fn outside_a_repository_and_on_an_unborn_branch() {
        let r = Repo::new("query-unborn");
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        assert_eq!(snap.head_ref(), None);
        assert!(!snap.branch_exists("main"));
        let outside = std::env::temp_dir().join(format!("debaser-query-outside-{}", std::process::id()));
        std::fs::create_dir_all(&outside).unwrap();
        let err = RepoSnapshot::load(&outside).unwrap_err();
        let _ = std::fs::remove_dir_all(&outside);
        assert_eq!(err.to_string(), "not inside a git repository");
    }

    #[test]
    fn worktrees_are_listed_with_their_branch_head_and_lock() {
        let r = Repo::new("query-worktrees");
        r.write("a.txt", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        let place = r
            .dir
            .with_file_name(format!("{}-wt", r.dir.file_name().unwrap().to_string_lossy()));
        let shown = place.display().to_string();
        r.run(&["worktree", "add", "-q", "-b", "side", &shown]);
        r.run(&["worktree", "lock", &shown]);
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        let all = snap.worktrees();
        assert_eq!(all.len(), 2);
        assert!(same_path(&all[0].path, &r.dir));
        assert_eq!(all[0].branch.as_deref(), Some("main"));
        assert_eq!(all[1].branch.as_deref(), Some("side"));
        assert!(all[1].locked && !all[0].locked);
        assert_eq!(all[1].head.as_deref(), Some(r.run(&["rev-parse", "HEAD"]).as_str()));
        assert!(snap.worktree_at(&place).is_some());
        assert!(same_path(&snap.checked_out_in("side").unwrap().path, &place));
        r.run(&["worktree", "unlock", &shown]);
        r.run(&["worktree", "remove", "--force", &shown]);
    }

    #[test]
    fn merge_checks_in_one_batch_equal_the_single_ones() {
        let r = Repo::new("query-merges");
        r.write("f", "a\nb\nc\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        let branch = |name: &str, text: &str, extra: Option<&str>| {
            r.run(&["checkout", "-q", "-b", name, "main"]);
            r.write("f", text);
            if let Some(file) = extra {
                r.write(file, "new\n");
            }
            r.run(&["add", "."]);
            r.run(&["commit", "-q", "-m", name]);
            r.run(&["rev-parse", "HEAD"])
        };
        let x = branch("x", "X\nb\nc\n", None);
        let y = branch("y", "a\nb\nY\n", Some("g"));
        let z = branch("z", "Z\nb\nc\n", Some("h"));
        r.run(&["checkout", "-q", "main"]);
        r.write("f", "main\nb\nc\n");
        r.run(&["commit", "-q", "-a", "-m", "main"]);
        let main = r.run(&["rev-parse", "HEAD"]);
        let single: Vec<MergeResult> = [&x, &y, &z]
            .iter()
            .map(|c| merge_tree_check(&r.dir, &main, c).unwrap())
            .collect();
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        snap.merge_checks(&main, &[&x, &y, &z, &x]);
        assert_eq!(snap.merges().len(), if snap.batch_merges() { 3 } else { 0 });
        let batched: Vec<MergeResult> = [&x, &y, &z]
            .iter()
            .map(|c| snap.merge_check(&main, c).unwrap())
            .collect();
        assert_eq!(batched, single);
        assert_eq!(single.iter().map(|m| m.clean).collect::<Vec<_>>(), [false, true, false]);
    }

    #[test]
    fn a_snapshot_loaded_in_a_subdirectory_answers_for_the_repository() {
        let r = Repo::new("query-subdir");
        std::fs::create_dir_all(r.dir.join("d/e")).unwrap();
        r.write("d/x.txt", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        r.run(&["checkout", "-q", "-b", "topic"]);
        r.write("d/x.txt", "topic\n");
        r.run(&["commit", "-q", "-a", "-m", "topic"]);
        let topic = r.run(&["rev-parse", "HEAD"]);
        r.run(&["checkout", "-q", "main"]);
        r.write("d/x.txt", "main\n");
        r.run(&["commit", "-q", "-a", "-m", "main"]);
        let main = r.run(&["rev-parse", "HEAD"]);
        let canonical = |p: &Path| std::fs::canonicalize(p).unwrap();
        let snap = RepoSnapshot::load(&r.dir.join("d/e")).unwrap();
        assert_eq!(canonical(snap.top_level()), canonical(&r.dir));
        assert_eq!(canonical(snap.common_dir()), canonical(&r.dir.join(".git")));
        assert_eq!(snap.head_ref(), Some("refs/heads/main"));
        // Conflicted files are named from the top level, as 0.1.2 named them.
        let single = merge_tree_check(&r.dir, &main, &topic).unwrap();
        assert_eq!(single.files, ["d/x.txt"]);
        assert_eq!(snap.merge_check(&main, &topic).unwrap(), single);
    }

    #[test]
    fn a_batch_with_a_file_name_git_quotes_gives_way_to_single_checks() {
        let r = Repo::new("query-quoted");
        let names = ["\u{fc}.txt", "tab\tname", "q\"uote"];
        for n in names {
            r.write(n, "a\n");
        }
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        let branch = |name: &str, file: &str| {
            r.run(&["checkout", "-q", "-b", name, "main"]);
            r.write(file, &format!("{name}\n"));
            r.run(&["commit", "-q", "-a", "-m", name]);
            r.run(&["rev-parse", "HEAD"])
        };
        let commits: Vec<String> = names
            .iter()
            .enumerate()
            .map(|(i, f)| branch(&format!("b{i}"), f))
            .collect();
        r.run(&["checkout", "-q", "main"]);
        for n in names {
            r.write(n, "main\n");
        }
        r.run(&["commit", "-q", "-a", "-m", "main"]);
        let main = r.run(&["rev-parse", "HEAD"]);
        let single: Vec<MergeResult> = commits
            .iter()
            .map(|c| merge_tree_check(&r.dir, &main, c).unwrap())
            .collect();
        assert_eq!(single[0].files, ["\"\\303\\274.txt\""], "git quotes it without -z");
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        let all: Vec<&str> = commits.iter().map(String::as_str).collect();
        snap.merge_checks(&main, &all);
        assert!(snap.merges().is_empty(), "nothing kept from the batch");
        let batched: Vec<MergeResult> = commits.iter().map(|c| snap.merge_check(&main, c).unwrap()).collect();
        assert_eq!(batched, single);
        // Each name alone drops the batch.
        for (i, n) in names.iter().enumerate() {
            let text = format!("1\0t\0\0000\0t\0{n}\0\0");
            assert_eq!(batch_results(&text, 2), None, "{i}");
        }
        assert!(batch_results("0\0t\0plain/name.txt\0\0", 1).is_some());
    }

    #[test]
    fn a_remote_with_an_empty_url_entry_is_answered_by_git() {
        let r = Repo::new("query-empty-url");
        for args in [
            &["config", "remote.o.url", "one"][..],
            &["config", "--add", "remote.o.url", ""],
            &["config", "--add", "remote.o.url", "two"],
            &["config", "remote.o.pushurl", "p1"],
            &["config", "--add", "remote.o.pushurl", ""],
            &["config", "remote.e.url", ""],
            &["config", "remote.plain.url", "https://example.org/x.git"],
        ] {
            r.run(args);
        }
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        for name in ["o", "e", "plain"] {
            for push in [false, true] {
                let mut args = vec!["remote", "get-url", "--all"];
                if push {
                    args.push("--push");
                }
                args.push(name);
                let out = git(&r.dir, &args);
                let want: Vec<String> = if out.success() {
                    out.stdout_text().lines().map(String::from).collect()
                } else {
                    Vec::new()
                };
                assert_eq!(snap.remote_urls(name, push), want.as_slice(), "{name} push={push}");
                assert_eq!(
                    snap.remote_url(name, push),
                    want.first().map(String::as_str),
                    "{name} push={push}"
                );
            }
        }
    }

    #[test]
    fn only_the_repository_s_own_config_makes_a_remote() {
        let text = "global\0remote.origin.fetch\n+refs/pull/*/head:refs/remotes/origin/pr/*\0\
                    global\0remote.upstream.prune\ntrue\0\
                    global\0url.https://github.com/.insteadof\ngh:\0\
                    local\0remote.upstream.url\ngh:acme/widget\0\
                    worktree\0remote.wt.url\n/srv/wt.git\0";
        let r = remotes_of(text);
        assert_eq!(r.fetch.keys().collect::<Vec<_>>(), ["upstream", "wt"]);
        assert_eq!(r.fetch["upstream"], ["https://github.com/acme/widget"]);
    }

    #[test]
    fn rev_parse_output_must_have_its_four_fields() {
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            top_fields("/r\n/r/.git\n/r/.git\nrefs/heads/main\n", true),
            Some([some("/r"), some("/r/.git"), some("/r/.git"), some("refs/heads/main")])
        );
        // An unborn branch: git prints `HEAD` and fails.
        assert_eq!(
            top_fields("/r\n.git\n/r/.git\nHEAD\n", false),
            Some([some("/r"), some(".git"), some("/r/.git"), None])
        );
        assert_eq!(top_fields("", false), None);
        assert_eq!(top_fields("/r\n.git\n", false), None);
        // A path with a newline in it shifts the fields: not used.
        assert_eq!(
            top_fields("/a\n/b\n/a\n/b/.git\n/a\n/b/.git\nrefs/heads/main\n", true),
            None
        );
    }

    #[test]
    fn a_repository_whose_path_has_a_newline_is_read_one_field_at_a_time() {
        let r = Repo::new("query-new\nline");
        r.run(&["commit", "-q", "--allow-empty", "-m", "base"]);
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        let canonical = |p: &Path| std::fs::canonicalize(p).unwrap();
        assert_eq!(canonical(snap.top_level()), canonical(&r.dir));
        assert_eq!(canonical(snap.common_dir()), canonical(&r.dir.join(".git")));
        assert_eq!(snap.head_ref(), Some("refs/heads/main"));
    }

    #[test]
    fn batch_output_that_does_not_add_up_is_not_used() {
        assert_eq!(batch_results("1\0t\0\0", 2), None);
        assert_eq!(batch_results("2\0t\0\0", 1), None);
        assert_eq!(batch_results("1\0t\0\0extra\0", 1), None);
        let got = batch_results("0\0t\0f\0f\0g\0\0", 1).unwrap();
        assert_eq!(got[0].files, ["f", "g"]);
    }
}
