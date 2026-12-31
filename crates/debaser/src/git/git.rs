//! The git runner (port of `src/git/git.ts`): git always runs as a child
//! process (FR-009).

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use crate::core::errors::{Error, Result};
use crate::proc::{self, Canceller, Cmd, ProcOutput, interrupt};

/// Merges, and the commits that conclude them, record and replay resolutions.
pub const RERERE_FLAGS: [&str; 4] = ["-c", "rerere.enabled=true", "-c", "rerere.autoUpdate=true"];

/// Commands that talk to a remote: bounded in time and never prompting, so an
/// unattended run can't hang on a stalled connection or a credential prompt.
const NETWORK: [&str; 3] = ["fetch", "push", "ls-remote"];
pub const NETWORK_TIMEOUT_SECONDS: u64 = 900;

/// git's own stall detection (below 1 KB/s for a minute) and no terminal
/// prompts, unless the environment already sets them: what every network
/// command runs with, and `clone` too (which alone has no time limit).
pub const NETWORK_ENV: [(&str, &str); 3] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_HTTP_LOW_SPEED_LIMIT", "1000"),
    ("GIT_HTTP_LOW_SPEED_TIME", "60"),
];

/// Options of one git call.
#[derive(Debug, Clone, Default)]
pub struct GitOpts {
    /// Adds [`RERERE_FLAGS`].
    pub rerere: bool,
    /// Variables set on top of the inherited environment.
    pub env: Vec<(String, String)>,
    /// Bytes for git's stdin.
    pub stdin: Option<Vec<u8>>,
}

/// Runs `git <args>` in `cwd`.
pub fn git(cwd: &Path, args: &[&str]) -> ProcOutput {
    git_with(cwd, args, &GitOpts::default())
}

/// The git command `args` run, after any leading `-c <name>=<value>`.
fn subcommand<'a>(args: &[&'a str]) -> Option<&'a str> {
    let mut rest = args;
    while let ["-c", _, tail @ ..] = rest {
        rest = tail;
    }
    rest.first().copied()
}

/// Runs `git <args>` in `cwd` with options. Stops the process when git was
/// interrupted. A network command that runs past its timeout gives code 1 and
/// a message on stderr; a git that can't be started gives code 1 and the reason.
pub fn git_with(cwd: &Path, args: &[&str], o: &GitOpts) -> ProcOutput {
    let remote = subcommand(args).is_some_and(|a| NETWORK.contains(&a));
    let mut cmd = Cmd::new("git").cwd(cwd);
    if o.rerere {
        cmd = cmd.args(RERERE_FLAGS);
    }
    cmd = cmd.args(args);
    if remote {
        for (key, value) in NETWORK_ENV {
            let set_by_caller = o.env.iter().any(|(k, _)| k == key);
            if !set_by_caller && std::env::var_os(key).is_none() {
                cmd = cmd.env(key, value);
            }
        }
        cmd = cmd.timeout(Duration::from_secs(NETWORK_TIMEOUT_SECONDS));
    }
    cmd = cmd.envs(o.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    if let Some(bytes) = &o.stdin {
        cmd = cmd.stdin(bytes.clone());
    }
    let out = match proc::run(&cmd) {
        Ok(out) => out,
        Err(e) => {
            return ProcOutput {
                code: Some(1),
                stderr: e.to_string().into_bytes(),
                ..ProcOutput::default()
            };
        }
    };
    let _ = interrupt::stop_if_interrupted(&out);
    if out.timed_out {
        let message = format!(
            "git {} gave no result in {NETWORK_TIMEOUT_SECONDS}s and was stopped",
            subcommand(args).unwrap_or("")
        );
        return ProcOutput {
            code: Some(1),
            stderr: message.into_bytes(),
            ..out
        };
    }
    ProcOutput {
        code: Some(out.status()),
        ..out
    }
}

/// The stdout of a git command that must succeed, trimmed.
pub fn must(cwd: &Path, args: &[&str]) -> Result<String> {
    must_with(cwd, args, &GitOpts::default())
}

/// [`must`] with options.
pub fn must_with(cwd: &Path, args: &[&str], o: &GitOpts) -> Result<String> {
    let out = git_with(cwd, args, o);
    if !out.success() {
        let text = if out.stderr.is_empty() {
            out.stdout_text()
        } else {
            out.stderr_text()
        };
        return Err(Error::msg(format!(
            "git {} failed: {}",
            args.first().unwrap_or(&""),
            text.trim()
        )));
    }
    Ok(out.stdout_text().trim().to_string())
}

/// The non-empty lines of `text`.
pub fn lines(text: &str) -> Vec<String> {
    text.split('\n').filter(|l| !l.is_empty()).map(str::to_string).collect()
}

pub fn repo_root(cwd: &Path) -> Result<String> {
    let out = git(cwd, &["rev-parse", "--show-toplevel"]);
    if !out.success() {
        return Err(Error::explained("not inside a git repository", Vec::new()));
    }
    Ok(out.stdout_text().trim().to_string())
}

/// git's version, as `git --version` prints it after `git version `.
pub fn version(cwd: &Path) -> Result<String> {
    let v = must(cwd, &["--version"])?;
    Ok(v.strip_prefix("git version ").unwrap_or(&v).to_string())
}

/// Refuses a git older than 2.38 (`merge-tree --write-tree` needs it).
pub fn require_version(cwd: &Path) -> Result<()> {
    require_version_of("2.38", &version(cwd)?)
}

/// JavaScript's `Number(part)`: "" is 0, anything that is not a number is NaN.
fn js_part(part: &str) -> f64 {
    if part.is_empty() {
        0.0
    } else {
        part.parse::<f64>()
            .ok()
            .filter(|_| part.bytes().all(|b| b.is_ascii_digit()))
            .unwrap_or(f64::NAN)
    }
}

/// Refuses `have` when it is older than `minimum`, comparing the dotted
/// numbers in order as 0.1.2 does (a part that is not a number decides nothing).
pub fn require_version_of(minimum: &str, have: &str) -> Result<()> {
    let got: Vec<f64> = have
        .split(|c: char| c == '.' || c.is_whitespace())
        .map(js_part)
        .collect();
    for (i, want) in minimum.split('.').map(js_part).enumerate() {
        let g = got.get(i).copied().unwrap_or(0.0);
        if g > want {
            return Ok(());
        }
        if g < want {
            return Err(Error::explained(
                format!("git {minimum} or newer is required (found {have})"),
                Vec::new(),
            ));
        }
    }
    Ok(())
}

/// No changes to tracked files; untracked files don't count.
pub fn is_clean(cwd: &Path) -> Result<bool> {
    Ok(must(cwd, &["status", "--porcelain", "--untracked-files=no"])?.is_empty())
}

/// Tracked files with staged or unstaged changes; untracked files don't count.
/// Takes no optional locks, so `status` and `list` never race a running build
/// for the index lock; fails when git can't tell, rather than answering "clean".
pub fn modified_files(cwd: &Path) -> Result<Vec<String>> {
    let out = git(
        cwd,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=no",
        ],
    );
    if !out.success() {
        return Err(Error::msg(format!(
            "git status in {} failed: {}",
            cwd.display(),
            out.stderr_text().trim()
        )));
    }
    // NUL-separated and unquoted; a rename or copy is followed by its source path.
    let text = out.stdout_text();
    let fields: Vec<&str> = text.split('\0').collect();
    let mut files = Vec::new();
    let mut i = 0;
    while i < fields.len() {
        let entry = fields[i];
        if entry.encode_utf16().count() >= 4 {
            files.push(entry.get(3..).unwrap_or("").to_string());
            let xy: Vec<char> = entry.chars().take(2).collect();
            if xy.iter().any(|c| matches!(c, 'R' | 'C')) {
                i += 1;
            }
        }
        i += 1;
    }
    Ok(files)
}

pub fn current_branch(cwd: &Path) -> Option<String> {
    let out = git(cwd, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
    out.success().then(|| out.stdout_text().trim().to_string())
}

/// The commit `rev` names, or `None`.
pub fn rev_parse(cwd: &Path, rev: &str) -> Option<String> {
    let spec = format!("{rev}^{{commit}}");
    let out = git(cwd, &["rev-parse", "--verify", "--quiet", &spec]);
    out.success().then(|| out.stdout_text().trim().to_string())
}

pub fn head(cwd: &Path) -> Result<String> {
    must(cwd, &["rev-parse", "HEAD"])
}

pub fn is_ancestor(cwd: &Path, a: &str, b: &str) -> bool {
    git(cwd, &["merge-base", "--is-ancestor", a, b]).success()
}

/// Whether `commit` is a commit object in `cwd`.
pub fn has_commit(cwd: &Path, commit: &str) -> bool {
    git(cwd, &["cat-file", "-e", &format!("{commit}^{{commit}}")]).success()
}

/// Whether `id` names a commit object itself (an annotated tag pointing at
/// one does not): what a pin records.
pub fn is_commit_object(cwd: &Path, id: &str) -> bool {
    let out = git(cwd, &["cat-file", "-t", id]);
    out.success() && out.stdout_text().trim() == "commit"
}

pub fn branch_exists(cwd: &Path, name: &str) -> bool {
    rev_parse(cwd, &format!("refs/heads/{name}")).is_some()
}

/// Whether `name` is a valid branch name as every later command reads it, the
/// literal ref `refs/heads/<name>`. `check-ref-format --branch` would also
/// accept checkout-history expressions like `@{-1}`, which the patch list
/// stores unexpanded while `branch_exists` and the fetches read the literal
/// ref, so they are refused here instead.
pub fn valid_branch_name(cwd: &Path, name: &str) -> bool {
    git(cwd, &["check-ref-format", &format!("refs/heads/{name}")]).success()
}

/// Fetches `refspec` from a URL or remote; the error text on failure. See [`fetch_refs`].
pub fn fetch(cwd: &Path, from: &str, refspec: &str) -> Option<String> {
    fetch_refs(cwd, from, &[refspec], None)
}

/// [`fetch`] without git's opportunistic remote-tracking updates
/// (`--refmap=`): a mirror fetch of upstream's heads or tags writes only the
/// refs its refspec names, never the user's `refs/remotes/<remote>/*` or
/// `refs/tags/*`, which would vouch for a pin nothing upstream serves
/// anymore.
pub fn fetch_unmapped(cwd: &Path, from: &str, refspec: &str) -> Option<String> {
    fetch_run(fetch_cmd(cwd, from, &[refspec], true), None)
}

/// Fetches `refspecs` from a URL or remote in one `git fetch`; the error
/// text on failure.
///
/// The fetch runs in a session (and so a process group) of its own, which an
/// interruption kills (a signal sent to debaser alone does not leave it
/// running) and so does `cancel` (R15). Without a controlling terminal, ssh
/// fails at once where it would ask for a passphrase or a host key, instead
/// of being stopped as a background job until the timeout. The fetch writes
/// only the refspecs' refs: no `FETCH_HEAD`, so fetches running at once don't
/// race for it, and no gc or maintenance afterwards. Bounded in time and never
/// prompting, as every network command; `from` is never read as an option.
pub fn fetch_refs(cwd: &Path, from: &str, refspecs: &[&str], cancel: Option<&Canceller>) -> Option<String> {
    fetch_run(fetch_cmd(cwd, from, refspecs, false), cancel)
}

/// The `git fetch` [`fetch_refs`] and [`fetch_unmapped`] build, so the two can
/// differ only in the `--refmap=` flag and never drift on the safeguards: no
/// tags, no `FETCH_HEAD`, no gc or maintenance afterwards, in its own session,
/// bounded in time, and `from` never read as an option.
fn fetch_cmd(cwd: &Path, from: &str, refspecs: &[&str], unmapped: bool) -> Cmd {
    let mut cmd = Cmd::new("git")
        .cwd(cwd)
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
        .args(["fetch", "--quiet", "--no-tags", "--no-write-fetch-head"]);
    if unmapped {
        cmd = cmd.arg("--refmap=");
    }
    cmd.args(["--end-of-options", from])
        .args(refspecs)
        .session(true)
        .timeout(Duration::from_secs(NETWORK_TIMEOUT_SECONDS))
}

/// Runs a built fetch `cmd` with the network safeguards, and its error text.
fn fetch_run(mut cmd: Cmd, cancel: Option<&Canceller>) -> Option<String> {
    for (key, value) in NETWORK_ENV {
        if std::env::var_os(key).is_none() {
            cmd = cmd.env(key, value);
        }
    }
    let out = match proc::run_in_group(&cmd, cancel) {
        Ok(out) if out.timed_out => {
            return Some(format!(
                "git fetch gave no result in {NETWORK_TIMEOUT_SECONDS}s and was stopped"
            ));
        }
        Ok(out) => out,
        Err(e) => return Some(e.to_string()),
    };
    // A fetch someone else interrupted stops debaser, as any git call; one the pool cancelled doesn't.
    if !cancel.is_some_and(Canceller::cancelled) {
        let _ = interrupt::stop_if_interrupted(&out);
    }
    if out.success() {
        return None;
    }
    let text = if out.stderr.is_empty() {
        out.stdout_text()
    } else {
        out.stderr_text()
    };
    let text = text.trim();
    Some(if text.is_empty() {
        "fetch failed".into()
    } else {
        text.to_string()
    })
}

/// Updates `refs/remotes/<remote>/<branch>` and returns its commit.
pub fn fetch_remote(cwd: &Path, remote: &str, branch: &str) -> Result<String> {
    if let Some(failed) = fetch(
        cwd,
        remote,
        &format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}"),
    ) {
        return Err(Error::explained(
            format!("cannot fetch {remote} {branch}: {failed}"),
            Vec::new(),
        ));
    }
    rev_parse(cwd, &format!("refs/remotes/{remote}/{branch}")).ok_or_else(|| {
        Error::msg(format!(
            "cannot fetch {remote} {branch}: no such branch after the fetch"
        ))
    })
}

/// The one-line `<short sha> <subject>` of a commit.
pub fn one_line(cwd: &Path, commit: &str) -> Result<String> {
    must(cwd, &["log", "-1", "--format=%h %s", commit])
}

/// Deletes the ref `name` as `git update-ref -d` does; the output, whose
/// `success` says whether the ref was really deleted (its `.lock` existing
/// makes it fail with the ref unchanged).
pub fn delete_ref(cwd: &Path, name: &str) -> ProcOutput {
    git(cwd, &["update-ref", "-d", name])
}

/// Whether the index and the files match HEAD.
pub fn matches_head(cwd: &Path) -> bool {
    git(cwd, &["diff", "--quiet", "--cached", "HEAD"]).success() && git(cwd, &["diff", "--quiet"]).success()
}

/// git's error text of a failed call: stderr, else stdout, trimmed.
pub(crate) fn failure(out: &ProcOutput, what: &str) -> String {
    let text = if out.stderr.is_empty() {
        out.stdout_text()
    } else {
        out.stderr_text()
    };
    let text = text.trim();
    if text.is_empty() {
        format!("{what} failed")
    } else {
        text.to_string()
    }
}

/// The first line of `text` that is not blank, trimmed: the gist of git's
/// error text for a one-line message, which may start with an empty line.
pub fn first_line(text: &str) -> &str {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
}

/// A commit's identity is never guessed from the user and host names (spec
/// 009, edge case "no committer identity"): only the configuration, the
/// `GIT_AUTHOR_*` and `GIT_COMMITTER_*` variables, or `EMAIL` give one.
/// `user.useConfigOnly` would also ignore `EMAIL`, so it is set only without it.
fn identity_args() -> Vec<&'static str> {
    if std::env::var_os("EMAIL").is_some_and(|e| !e.is_empty()) {
        Vec::new()
    } else {
        vec!["-c", "user.useConfigOnly=true"]
    }
}

/// A new commit with `tree` and `parents` (in order) and `message`, made with
/// the user's own git identity; the commit, or git's error text.
pub fn commit_tree(cwd: &Path, tree: &str, parents: &[&str], message: &str) -> std::result::Result<String, String> {
    let mut args = identity_args();
    args.extend(["commit-tree", tree]);
    for p in parents {
        args.extend(["-p", p]);
    }
    args.extend(["-F", "-"]);
    let o = GitOpts {
        stdin: Some(message.as_bytes().to_vec()),
        ..GitOpts::default()
    };
    let out = git_with(cwd, &args, &o);
    if !out.success() {
        return Err(failure(&out, "git commit-tree"));
    }
    Ok(out.stdout_text().trim().to_string())
}

/// Whether git knows who commits here: the author and committer identity a
/// commit needs, as [`identity_args`] allows them, never guessed from the user
/// and host names; git's error text when it doesn't.
pub fn committer_ident(cwd: &Path) -> std::result::Result<(), String> {
    for var in ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"] {
        let mut args = identity_args();
        args.extend(["var", var]);
        let out = git(cwd, &args);
        if !out.success() {
            return Err(failure(&out, "git var"));
        }
    }
    Ok(())
}

/// The tree of the commit `rev` names, or `None`.
pub fn tree_of(cwd: &Path, rev: &str) -> Option<String> {
    let spec = format!("{rev}^{{tree}}");
    let out = git(cwd, &["rev-parse", "--verify", "--quiet", &spec]);
    out.success().then(|| out.stdout_text().trim().to_string())
}

/// How many commits `range` holds (`rev-list --count`); 0 when git can't tell.
pub fn count(cwd: &Path, range: &str) -> usize {
    git(cwd, &["rev-list", "--count", "--end-of-options", range])
        .stdout_text()
        .trim()
        .parse()
        .unwrap_or(0)
}

/// The newest `n` commits of `range` as `(short commit, subject)`, newest
/// first. Signatures are not checked or shown (`log.showSignature`).
pub fn newest(cwd: &Path, range: &str, n: usize) -> Vec<(String, String)> {
    let limit = format!("-n{n}");
    let out = git(
        cwd,
        &[
            "log",
            "--no-show-signature",
            "--format=%h%x1f%s",
            &limit,
            "--end-of-options",
            range,
        ],
    );
    if !out.success() {
        return Vec::new();
    }
    lines(&out.stdout_text())
        .into_iter()
        .map(|l| match l.split_once('\x1f') {
            Some((sha, subject)) => (sha.to_string(), subject.to_string()),
            None => (l, String::new()),
        })
        .collect()
}

/// `sha` by its abbreviation in `short` (from [`short_ids`]), else its
/// first seven digits.
pub fn short_of(short: &HashMap<String, String>, sha: &str) -> String {
    short.get(sha).cloned().unwrap_or_else(|| sha.chars().take(7).collect())
}

/// Git's unique abbreviation of each commit in `shas` (`%h`, at least
/// `core.abbrev` characters), by its full id, from one `git log` call for
/// all of them (spec 011, FR-015; `rev-parse --short` takes a single
/// revision only). `%h` is unique among objects only, while a branch or tag
/// of that very name wins when git reads it back: one more `git rev-parse`
/// checks each, and one that names something else stays whole. An empty list
/// runs no git. When git fails, or does not name a commit, every commit maps
/// to itself, so commands use full ids.
pub fn short_ids(cwd: &Path, shas: &[&str]) -> HashMap<String, String> {
    let mut short: HashMap<String, String> = HashMap::new();
    if shas.is_empty() {
        return short;
    }
    let mut args = vec![
        "log",
        "--no-walk=unsorted",
        "--no-show-signature",
        "--format=%H%x20%h",
        "--end-of-options",
    ];
    args.extend(shas.iter().copied());
    let out = git(cwd, &args);
    if out.success() {
        for line in lines(&out.stdout_text()) {
            if let Some((full, abbrev)) = line.split_once(' ') {
                short.insert(full.to_string(), abbrev.to_string());
            }
        }
    }
    for sha in shas {
        short.entry((*sha).to_string()).or_insert_with(|| (*sha).to_string());
    }
    let shortened: Vec<(String, String)> = short
        .iter()
        .filter(|(full, abbrev)| full != abbrev)
        .map(|(full, abbrev)| (full.clone(), abbrev.clone()))
        .collect();
    if !shortened.is_empty() {
        let mut args = vec!["rev-parse"];
        args.extend(shortened.iter().map(|(_, abbrev)| abbrev.as_str()));
        let out = git(cwd, &args);
        let read = if out.success() {
            lines(&out.stdout_text())
        } else {
            Vec::new()
        };
        for (i, (full, _)) in shortened.iter().enumerate() {
            if read.get(i) != Some(full) {
                short.insert(full.clone(), full.clone());
            }
        }
    }
    short
}

/// The paths that differ from `a` to `b`, with their status letter (`A`, `D`,
/// `M`, `T`, ...); renames show as a removal and an addition.
pub fn name_status(cwd: &Path, a: &str, b: &str) -> Vec<(char, String)> {
    let out = git(cwd, &["diff", "--name-status", "--no-renames", "-z", a, b]);
    if !out.success() {
        return Vec::new();
    }
    let text = out.stdout_text();
    let fields: Vec<&str> = text.split('\0').filter(|f| !f.is_empty()).collect();
    fields
        .chunks(2)
        .filter(|pair| pair.len() == 2)
        .map(|pair| (pair[0].chars().next().unwrap_or('M'), pair[1].to_string()))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_command_is_found_after_leading_config_options() {
        assert_eq!(subcommand(&["ls-remote", "x"]), Some("ls-remote"));
        assert_eq!(
            subcommand(&["-c", "credential.helper=", "-c", "a.b=c", "ls-remote", "x"]),
            Some("ls-remote")
        );
        assert_eq!(subcommand(&["-c", "a.b=c"]), None);
    }
    use std::path::PathBuf;

    /// A fresh repository on `main` with an identity, removed on drop.
    pub(crate) struct Repo {
        pub dir: PathBuf,
    }

    impl Repo {
        pub fn new(tag: &str) -> Repo {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!("debaser-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let repo = Repo { dir };
            repo.run(&["init", "-q", "-b", "main"]);
            repo.run(&["config", "user.name", "Test"]);
            repo.run(&["config", "user.email", "test@example.invalid"]);
            repo
        }

        /// Runs git and panics when it fails; trimmed stdout.
        pub fn run(&self, args: &[&str]) -> String {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&self.dir)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }

        pub fn write(&self, file: &str, text: &str) {
            std::fs::write(self.dir.join(file), text).unwrap();
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_git_older_than_2_38_is_refused_with_the_minimum_version() {
        let err = require_version_of("2.38", "2.37.1").unwrap_err();
        assert_eq!(err.to_string(), "git 2.38 or newer is required (found 2.37.1)");
        assert!(require_version_of("2.38", "2.38.0").is_ok());
        assert!(require_version_of("2.38", "2.56.0 (Apple Git-1)").is_ok());
        assert!(require_version_of("2.38", "3.0").is_ok());
        assert!(require_version_of("2.38", "1.99").is_err());
    }

    #[test]
    fn modified_files_lists_tracked_changes_staged_or_not_unquoted_and_renamed_never_untracked_files() {
        let r = Repo::new("git");
        r.write("a.txt", "a\n");
        r.write("b.txt", "b\n");
        r.write("old name.txt", "renamed\n");
        r.write("tab\there.txt", "quoted\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        assert_eq!(modified_files(&r.dir).unwrap(), Vec::<String>::new());
        r.write("a.txt", "changed\n");
        r.write("b.txt", "staged\n");
        r.write("tab\there.txt", "changed\n");
        r.run(&["add", "b.txt"]);
        r.run(&["mv", "old name.txt", "new name.txt"]);
        r.write("new.txt", "untracked\n");
        let mut files = modified_files(&r.dir).unwrap();
        files.sort();
        assert_eq!(files, vec!["a.txt", "b.txt", "new name.txt", "tab\there.txt"]);
        // A rename seen only in the work tree (intent-to-add) also carries its source path.
        r.run(&["commit", "-q", "-a", "-m", "more"]);
        r.write("c.txt", "content long enough to be found as a rename\n");
        r.run(&["add", "c.txt"]);
        r.run(&["commit", "-q", "-m", "c"]);
        std::fs::rename(r.dir.join("c.txt"), r.dir.join("d.txt")).unwrap();
        r.run(&["add", "-N", "d.txt"]);
        assert_eq!(modified_files(&r.dir).unwrap(), vec!["d.txt"]);
        // A git status that fails is never read as "clean".
        std::fs::write(r.dir.join(".git").join("index"), "not an index").unwrap();
        let err = modified_files(&r.dir).unwrap_err().to_string();
        assert!(err.starts_with("git status in ") && err.contains(" failed"), "{err}");
    }

    #[test]
    fn small_queries_answer_from_the_repository() {
        let r = Repo::new("git");
        r.write("a.txt", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base commit"]);
        let tip = r.run(&["rev-parse", "HEAD"]);
        assert_eq!(rev_parse(&r.dir, "main"), Some(tip.clone()));
        assert_eq!(rev_parse(&r.dir, "nope"), None);
        assert_eq!(head(&r.dir).unwrap(), tip);
        assert_eq!(current_branch(&r.dir).as_deref(), Some("main"));
        assert!(branch_exists(&r.dir, "main"));
        assert!(!branch_exists(&r.dir, "other"));
        assert!(valid_branch_name(&r.dir, "feature/x"));
        assert!(!valid_branch_name(&r.dir, "bad..name"));
        // Checkout-history expressions expand under `--branch`, but the list
        // stores the literal name every later command reads.
        r.run(&["checkout", "-q", "-b", "other"]);
        r.run(&["checkout", "-q", "main"]);
        assert!(!valid_branch_name(&r.dir, "@{-1}"));
        assert!(!valid_branch_name(&r.dir, "@{other}"));
        assert!(is_clean(&r.dir).unwrap());
        assert!(matches_head(&r.dir));
        assert_eq!(one_line(&r.dir, "HEAD").unwrap(), format!("{} base commit", &tip[..7]));
        assert!(is_ancestor(&r.dir, "HEAD", "main"));
        let err = must(&r.dir, &["rev-parse", "nope"]).unwrap_err().to_string();
        assert!(err.starts_with("git rev-parse failed: "), "{err}");
        assert!(require_version(&r.dir).is_ok());
        assert!(repo_root(&r.dir).is_ok());
        assert_eq!(lines("a\n\nb\n"), vec!["a", "b"]);
    }

    #[test]
    fn the_first_line_of_an_error_skips_blank_lines() {
        assert_eq!(first_line("\n  \n  fatal: gone  \nmore\n"), "fatal: gone");
        assert_eq!(first_line("one"), "one");
        assert_eq!(first_line(" \n\n"), "");
    }

    #[test]
    fn commit_tree_makes_a_commit_with_the_tree_and_parents_given_in_order() {
        let r = Repo::new("git-commit-tree");
        r.write("a.txt", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "one"]);
        let one = r.run(&["rev-parse", "HEAD"]);
        r.write("a.txt", "b\n");
        r.run(&["commit", "-q", "-a", "-m", "two"]);
        let two = r.run(&["rev-parse", "HEAD"]);
        let tree = tree_of(&r.dir, &two).unwrap();
        assert_eq!(tree, r.run(&["rev-parse", "HEAD^{tree}"]));
        assert_eq!(tree_of(&r.dir, "nope"), None);
        let message = "subject line\n\nbody\n\nKey: value\n";
        let made = commit_tree(&r.dir, &tree, &[&one, &two], message).unwrap();
        assert_eq!(r.run(&["log", "-1", "--format=%P", &made]), format!("{one} {two}"));
        assert_eq!(r.run(&["log", "-1", "--format=%B", &made]), message.trim_end());
        assert_eq!(
            r.run(&["log", "-1", "--format=%an %ae", &made]),
            "Test test@example.invalid"
        );
        let only = commit_tree(&r.dir, &tree, &[&two], "x").unwrap();
        assert_eq!(r.run(&["log", "-1", "--format=%P", &only]), two);
        let err = commit_tree(&r.dir, "0000000", &[], "x").unwrap_err();
        assert!(!err.is_empty());
    }

    #[test]
    fn a_missing_identity_is_told_before_a_commit_is_attempted() {
        let r = Repo::new("git-ident");
        assert_eq!(committer_ident(&r.dir), Ok(()));
        // Set empty here, which wins over any global identity of whoever runs the tests.
        r.run(&["config", "user.name", ""]);
        r.run(&["config", "user.email", ""]);
        r.run(&["config", "user.useConfigOnly", "true"]);
        let err = committer_ident(&r.dir).unwrap_err();
        assert!(!err.is_empty());
    }

    /// Spec 011, FR-015: commands name commits by git's unique abbreviation.
    #[test]
    fn short_ids_are_unique_abbreviations_from_one_git_call_or_the_full_ids() {
        let r = Repo::new("git-short-ids");
        r.write("a.txt", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "one"]);
        let one = r.run(&["rev-parse", "HEAD"]);
        r.write("a.txt", "b\n");
        r.run(&["commit", "-q", "-a", "-m", "two"]);
        let two = r.run(&["rev-parse", "HEAD"]);
        let short = short_ids(&r.dir, &[&one, &two, &one]);
        assert_eq!(short.len(), 2);
        let (a, b) = (&short[&one], &short[&two]);
        assert!(a.len() >= 7 && b.len() >= 7 && a != b, "{short:?}");
        assert!(one.starts_with(a.as_str()) && two.starts_with(b.as_str()));
        assert_eq!(r.run(&["rev-parse", "--verify", a]), one);
        assert_eq!(r.run(&["rev-parse", "--verify", b]), two);
        // No commit: no git call, no entry.
        assert!(short_ids(&r.dir, &[]).is_empty());
        // One id git does not know: every id stays whole.
        let unknown = "0123456789abcdef0123456789abcdef01234567";
        let whole = short_ids(&r.dir, &[&one, unknown]);
        assert_eq!(whole[&one], one);
        assert_eq!(whole[unknown], unknown);
        // A tag named like an abbreviation wins when git reads it back: that
        // commit's id stays whole, the other's is still short.
        let taken = short[&one].clone();
        r.run(&["tag", &taken, &two]);
        let short = short_ids(&r.dir, &[&one, &two]);
        assert_eq!(short[&one], one);
        assert_eq!(short[&two], *b);
    }

    #[test]
    fn ranges_are_counted_listed_newest_first_and_diffed_by_kind() {
        let r = Repo::new("git-ranges");
        r.write("keep.txt", "k\n");
        r.write("old.txt", "o\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        let base = r.run(&["rev-parse", "HEAD"]);
        for i in 1..=3 {
            r.write("keep.txt", &format!("k{i}\n"));
            r.run(&["commit", "-q", "-a", "-m", &format!("change {i}")]);
        }
        r.run(&["rm", "-q", "old.txt"]);
        r.write("new file.txt", "n\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "swap"]);
        let range = format!("{base}..HEAD");
        assert_eq!(count(&r.dir, &range), 4);
        assert_eq!(count(&r.dir, "nope..HEAD"), 0);
        let two = newest(&r.dir, &range, 2);
        assert_eq!(two.len(), 2);
        assert_eq!(two[0].1, "swap");
        assert_eq!(two[1].1, "change 3");
        assert_eq!(two[0].0.len(), 7);
        let mut changes = name_status(&r.dir, &base, "HEAD");
        changes.sort();
        assert_eq!(
            changes,
            vec![
                ('A', "new file.txt".to_string()),
                ('D', "old.txt".to_string()),
                ('M', "keep.txt".to_string())
            ]
        );
        assert!(name_status(&r.dir, "HEAD", "HEAD").is_empty());
    }
}
