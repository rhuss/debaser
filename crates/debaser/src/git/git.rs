//! The git runner (port of `src/git/git.ts`): git always runs as a child
//! process (FR-009).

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
/// prompts, unless the environment already sets them.
const NETWORK_ENV: [(&str, &str); 3] = [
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

/// Runs `git <args>` in `cwd` with options. Stops the process when git was
/// interrupted. A network command that runs past its timeout gives code 1 and
/// a message on stderr; a git that can't be started gives code 1 and the reason.
pub fn git_with(cwd: &Path, args: &[&str], o: &GitOpts) -> ProcOutput {
    let remote = args.first().is_some_and(|a| NETWORK.contains(a));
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
            args.first().unwrap_or(&"")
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

pub fn branch_exists(cwd: &Path, name: &str) -> bool {
    rev_parse(cwd, &format!("refs/heads/{name}")).is_some()
}

pub fn valid_branch_name(cwd: &Path, name: &str) -> bool {
    git(cwd, &["check-ref-format", "--branch", name]).success()
}

/// Fetches `refspec` from a URL or remote; the error text on failure. See [`fetch_refs`].
pub fn fetch(cwd: &Path, from: &str, refspec: &str) -> Option<String> {
    fetch_refs(cwd, from, &[refspec], None)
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
    let mut cmd = Cmd::new("git")
        .cwd(cwd)
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
        .args([
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--end-of-options",
            from,
        ])
        .args(refspecs)
        .session(true)
        .timeout(Duration::from_secs(NETWORK_TIMEOUT_SECONDS));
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

pub fn delete_ref(cwd: &Path, name: &str) {
    git(cwd, &["update-ref", "-d", name]);
}

/// Whether the index and the files match HEAD.
pub fn matches_head(cwd: &Path) -> bool {
    git(cwd, &["diff", "--quiet", "--cached", "HEAD"]).success() && git(cwd, &["diff", "--quiet"]).success()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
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
}
