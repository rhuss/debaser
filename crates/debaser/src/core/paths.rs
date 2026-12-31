//! debaser's directory and the paths in it (port of `src/core/paths.ts`).

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use crate::core::errors::{Error, Result};
use crate::git::git;

/// The process environment, captured once in `main` and passed down, so tests
/// can inject one.
pub type Env = BTreeMap<String, String>;

/// Node's `path.resolve(base, p)`: `p` taken from `base` when relative, with
/// `.` and `..` resolved lexically and no trailing slash.
pub fn resolve(base: &Path, p: &Path) -> PathBuf {
    normalize(&if p.is_absolute() { p.to_path_buf() } else { base.join(p) })
}

/// Resolves `.` and `..` without touching the file system.
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in p.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                // `..` above the root stays at the root, as in Node.
                if !matches!(
                    out.components().next_back(),
                    None | Some(Component::RootDir | Component::Prefix(_))
                ) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

/// `pathToFileURL(path).href` of Bun 1.4.5 for an absolute path: `file://`
/// plus the normalized path (a trailing slash kept), with control characters,
/// space, `"#%<>?[\]^`{|}~`, DEL and every non-ASCII byte percent-encoded
/// (probed character by character against Bun).
pub fn file_url(path: &str) -> String {
    let mut resolved = normalize(Path::new(path)).to_string_lossy().into_owned();
    if path.ends_with('/') && !resolved.ends_with('/') {
        resolved.push('/');
    }
    let mut out = String::from("file://");
    for b in resolved.bytes() {
        let encode = matches!(
            b,
            0..=0x20
                | b'"'
                | b'#'
                | b'%'
                | b'<'
                | b'>'
                | b'?'
                | b'['
                | b'\\'
                | b']'
                | b'^'
                | b'`'
                | b'{'
                | b'|'
                | b'}'
                | b'~'
                | 0x7f..=0xff
        );
        if encode {
            out.push_str(&format!("%{b:02X}"));
        } else {
            out.push(b as char);
        }
    }
    out
}

/// Node's `path.relative(from, to)` for absolute paths: the way from `from` to
/// `to` with `..` segments, `""` when they are the same.
pub fn relative(from: &Path, to: &Path) -> String {
    let from = normalize(from);
    let to = normalize(to);
    let a: Vec<_> = from.components().collect();
    let b: Vec<_> = to.components().collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = vec!["..".to_string(); a.len() - common];
    parts.extend(b[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    parts.join("/")
}

/// debaser's data directory: `--dir` > `DEBASER_DIR` > `<git-common-dir>/debaser`,
/// relative paths taken from `cwd`. An empty value counts as unset.
pub fn resolve_dir(dir: Option<&str>, env: &Env, cwd: &Path, common_dir: Option<&Path>) -> Result<PathBuf> {
    if let Some(d) = dir.filter(|d| !d.is_empty()) {
        return Ok(resolve(cwd, Path::new(d)));
    }
    if let Some(d) = env.get("DEBASER_DIR").filter(|d| !d.is_empty()) {
        return Ok(resolve(cwd, Path::new(d)));
    }
    let common = match common_dir {
        Some(c) => c.to_path_buf(),
        None => common_dir_of(cwd)?,
    };
    Ok(common.join("debaser"))
}

/// The checkout's shared git directory, absolute.
pub fn common_dir_of(cwd: &Path) -> Result<PathBuf> {
    let out = git::git(cwd, &["rev-parse", "--git-common-dir"]);
    if !out.success() {
        return Err(Error::msg("not inside a git repository"));
    }
    let dir = PathBuf::from(out.stdout_text().trim());
    Ok(if dir.is_absolute() { dir } else { resolve(cwd, &dir) })
}

/// Every path in data-model.md's directory layout, under one debaser directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub dir: PathBuf,
}

impl Paths {
    pub fn new(dir: impl Into<PathBuf>) -> Paths {
        Paths { dir: dir.into() }
    }
    pub fn patch_list(&self) -> PathBuf {
        self.dir.join("patches.json")
    }
    pub fn local_recipe(&self) -> PathBuf {
        self.dir.join("recipe.toml")
    }
    pub fn trust(&self) -> PathBuf {
        self.dir.join("trust.json")
    }
    pub fn run(&self) -> PathBuf {
        self.dir.join("run.json")
    }
    pub fn lock(&self) -> PathBuf {
        self.dir.join("lock")
    }
    /// The file commands lock, never deleted (issue #24); [`Paths::lock`] names the holder.
    pub fn run_lock(&self) -> PathBuf {
        self.dir.join("run.lock")
    }
    pub fn timings(&self) -> PathBuf {
        self.dir.join("timings.json")
    }
    pub fn manifest(&self) -> PathBuf {
        self.dir.join("manifest.json")
    }
    pub fn work(&self) -> PathBuf {
        self.dir.join("work")
    }
    pub fn reports(&self) -> PathBuf {
        self.dir.join("reports")
    }
    pub fn latest(&self) -> PathBuf {
        self.dir.join("reports").join("latest")
    }
    pub fn start_artifact(&self) -> PathBuf {
        self.dir.join("work").join("artifact.start")
    }
    /// The records of finished builds, kept only with a publish target (spec 009).
    pub fn builds(&self) -> PathBuf {
        self.dir.join("builds")
    }
    /// What debaser last saw of the published branch, only with a publish target (spec 009).
    pub fn published(&self) -> PathBuf {
        self.dir.join("published.json")
    }
    /// Which agent fixes on own branches wait for review (spec 013, research R7).
    pub fn fixes(&self) -> PathBuf {
        self.dir.join("fixes.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn the_config_directory_comes_from_dir_then_the_environment_then_the_checkout() {
        let common = Some(Path::new("/repo/.git"));
        let repo = Path::new("/repo");
        let resolved = |dir, e: &Env, cwd| resolve_dir(dir, e, cwd, common).unwrap();
        assert_eq!(resolved(None, &env(&[]), repo), PathBuf::from("/repo/.git/debaser"));
        assert_eq!(
            resolved(None, &env(&[("DEBASER_DIR", "/dots/widget")]), repo),
            PathBuf::from("/dots/widget")
        );
        assert_eq!(
            resolved(None, &env(&[("DEBASER_DIR", "")]), repo),
            PathBuf::from("/repo/.git/debaser")
        );
        assert_eq!(
            resolved(Some("/opt/db"), &env(&[("DEBASER_DIR", "/dots/widget")]), repo),
            PathBuf::from("/opt/db")
        );
        assert_eq!(
            resolved(Some("rel"), &env(&[]), Path::new("/here")),
            PathBuf::from("/here/rel")
        );
    }

    #[test]
    fn relative_directories_resolve_dots_like_node() {
        assert_eq!(
            resolve(Path::new("/a/b"), Path::new("../c/./d/")),
            PathBuf::from("/a/c/d")
        );
        assert_eq!(resolve(Path::new("/"), Path::new("../../x")), PathBuf::from("/x"));
        assert_eq!(resolve(Path::new("/a"), Path::new("/abs/../y")), PathBuf::from("/y"));
    }

    #[test]
    fn relative_paths_go_up_and_down_like_node() {
        assert_eq!(relative(Path::new("/a/b"), Path::new("/a/b/c/d")), "c/d");
        assert_eq!(relative(Path::new("/a/b"), Path::new("/a/x")), "../x");
        assert_eq!(relative(Path::new("/a/b"), Path::new("/a/b")), "");
        assert_eq!(relative(Path::new("/a/b/"), Path::new("/c")), "../../c");
    }

    #[test]
    fn every_path_of_the_layout_sits_under_the_directory() {
        let p = Paths::new("/d");
        let all = [
            (p.patch_list(), "/d/patches.json"),
            (p.local_recipe(), "/d/recipe.toml"),
            (p.trust(), "/d/trust.json"),
            (p.run(), "/d/run.json"),
            (p.lock(), "/d/lock"),
            (p.run_lock(), "/d/run.lock"),
            (p.timings(), "/d/timings.json"),
            (p.manifest(), "/d/manifest.json"),
            (p.work(), "/d/work"),
            (p.reports(), "/d/reports"),
            (p.latest(), "/d/reports/latest"),
            (p.start_artifact(), "/d/work/artifact.start"),
            (p.builds(), "/d/builds"),
            (p.published(), "/d/published.json"),
            (p.fixes(), "/d/fixes.json"),
        ];
        for (got, want) in all {
            assert_eq!(got, PathBuf::from(want));
        }
    }
}
