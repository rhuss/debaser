//! The upgrade check (contracts/state-files.md, research R14, FR-017 to FR-019).
//!
//! debaser 0.1.x kept its state in the same files under the same names, in
//! formats this version does not read. `check` runs once per command, after
//! the command line and the directory are known and before the lock is taken
//! or any state is read, and refuses a directory that holds a 0.1.x state
//! file (version 1 or none) or a file from a newer debaser. It reads each file
//! only for its `version` and never changes anything; a file that is missing,
//! can't be read or isn't a JSON object is left to the normal loaders, which
//! report it as they always did.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::core::errors::{Error, Result};
use crate::core::json::js_number_string;

/// The state format version this debaser reads and writes.
pub const VERSION: u64 = 2;

/// The state files, in the order of the contract's "Versions" table: the
/// first one that is old or newer decides the message. The local recipe
/// (`recipe.toml`) is the user's input and never a trigger here; the recipe
/// loader refuses a 0.1.x recipe on its own (FR-031).
pub const STATE_FILES: [&str; 6] = [
    "patches.json",
    "run.json",
    "trust.json",
    "timings.json",
    "manifest.json",
    "reports/latest/result.json",
];

/// What a state file's `version` tells, when it is not this version's.
#[derive(Debug, PartialEq)]
enum Found {
    /// From debaser 0.1.x: version 1, shown as `1`, or none, shown as `none`.
    Old(&'static str),
    /// From a newer debaser.
    Newer(f64),
}

/// Refuses debaser's directory `dir` when it holds state of debaser 0.1.x or
/// of a newer debaser; reads nothing but the state files' versions.
pub fn check(dir: &Path) -> Result<()> {
    for file in STATE_FILES {
        let path = dir.join(file);
        match version_of(&path) {
            Some(Found::Old(version)) => return Err(old_state(dir, file, version)),
            Some(Found::Newer(n)) => {
                return Err(Error::msg(format!(
                    "{}: version {} is newer than this debaser understands ({VERSION}); upgrade debaser",
                    path.display(),
                    js_number_string(n)
                )));
            }
            None => {}
        }
    }
    Ok(())
}

/// What the `version` of the JSON object in `path` tells; `None` for this
/// version, for a missing or unreadable file, for anything but a JSON object,
/// and for a version that is neither 1 nor above this one (the loader says
/// what it expected).
fn version_of(path: &Path) -> Option<Found> {
    let text = std::fs::read(path).ok()?;
    let doc: Value = serde_json::from_slice(&text).ok()?;
    match doc.as_object()?.get("version") {
        None => Some(Found::Old("none")),
        Some(v) => match v.as_f64()? {
            1.0 => Some(Found::Old("1")),
            n if n > VERSION as f64 => Some(Found::Newer(n)),
            _ => None,
        },
    }
}

/// The refusal for 0.1.x state: `file` (a name below `dir`) has `version`.
fn old_state(dir: &Path, file: &str, version: &str) -> Error {
    let aside = aside_of(dir);
    let (dir_q, aside_q) = (quote(&dir.display().to_string()), quote(&aside.display().to_string()));
    let mut lines = vec![
        "  finish or roll back any stopped run with debaser 0.1.x before upgrading".to_string(),
        "  to start afresh, move the old directory aside and add your patches again:".to_string(),
        format!("    mv {dir_q} {aside_q}"),
        "    debaser add <source>".to_string(),
    ];
    if dir.join("recipe.toml").exists() {
        lines.push(
            "  then copy your local recipe back and rewrite it in the current recipe format (debaser recipe schema):"
                .to_string(),
        );
        lines.push(format!("    cp {aside_q}/recipe.toml {dir_q}/recipe.toml"));
    }
    Error::explained(
        format!(
            "{} holds state from debaser 0.1.x ({file} has version {version}), which this version does not read",
            dir.display()
        ),
        lines,
    )
}

/// Where the message moves `dir` to: `<dir>.0.1`, or the first of
/// `<dir>.0.1-2`, `<dir>.0.1-3`, … that nothing (not even a dangling link) takes.
fn aside_of(dir: &Path) -> PathBuf {
    let with = |suffix: &str| {
        let mut name = dir.as_os_str().to_os_string();
        name.push(suffix);
        PathBuf::from(name)
    };
    std::iter::once(with(".0.1"))
        .chain((2u64..).map(|n| with(&format!(".0.1-{n}"))))
        .find(|p| p.symlink_metadata().is_err())
        .expect("a free name")
}

/// `path` quoted for a POSIX shell: bare when it has only `[A-Za-z0-9_./-]`,
/// single-quoted otherwise (a `'` written as `'\''`).
fn quote(path: &str) -> String {
    let bare = !path.is_empty()
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-'));
    if bare {
        path.to_string()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::output::Output;
    use crate::core::errors::report_error;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A fresh directory, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Scratch {
            static SEQ: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "debaser-upgrade-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("state")).unwrap();
            Scratch(dir)
        }

        /// The debaser directory.
        fn dir(&self) -> PathBuf {
            self.0.join("state")
        }

        fn write(&self, file: &str, text: &str) {
            let path = self.dir().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What `check` prints, as debaser shows an error.
    fn shown(dir: &Path) -> Option<String> {
        let err = check(dir).err()?;
        let (out, buf) = Output::capture();
        report_error(&err, &out);
        assert_eq!(err.exit().code(), 1);
        Some(buf.lock().unwrap().stderr_text())
    }

    fn refusal(dir: &Path, aside: &str, file: &str, version: &str, recipe: bool) -> String {
        let d = dir.display();
        let (dq, aq) = (quote(&d.to_string()), quote(&format!("{d}{aside}")));
        let mut text = format!(
            "debaser: {d} holds state from debaser 0.1.x ({file} has version {version}), which this version does not read\n  \
             finish or roll back any stopped run with debaser 0.1.x before upgrading\n  \
             to start afresh, move the old directory aside and add your patches again:\n    \
             mv {dq} {aq}\n    \
             debaser add <source>\n"
        );
        if recipe {
            text += &format!(
                "  then copy your local recipe back and rewrite it in the current recipe format (debaser recipe schema):\n    \
                 cp {aq}/recipe.toml {dq}/recipe.toml\n"
            );
        }
        text
    }

    #[test]
    fn a_directory_of_this_version_or_without_state_passes() {
        let s = Scratch::new();
        assert!(check(&s.dir()).is_ok());
        assert!(check(&s.0.join("missing")).is_ok());
        for file in STATE_FILES {
            s.write(file, "{\"version\": 2}");
        }
        s.write("recipe.toml", "steps_replace = true\n");
        assert!(check(&s.dir()).is_ok());
    }

    #[test]
    fn version_1_or_none_is_0_1_x_and_the_first_file_in_table_order_is_named() {
        let s = Scratch::new();
        for file in STATE_FILES {
            s.write(file, "{\"version\": 1}");
        }
        for (i, file) in STATE_FILES.iter().enumerate() {
            assert_eq!(
                shown(&s.dir()),
                Some(refusal(&s.dir(), ".0.1", file, "1", false)),
                "{file}"
            );
            s.write(file, "{}");
            assert_eq!(
                shown(&s.dir()),
                Some(refusal(&s.dir(), ".0.1", file, "none", false)),
                "{file}"
            );
            s.write(file, "{\"version\": 2}");
            if i + 1 == STATE_FILES.len() {
                assert_eq!(shown(&s.dir()), None);
            }
        }
    }

    #[test]
    fn a_newer_file_is_refused_with_0_1_2_s_wording() {
        for (version, printed) in [("3", "3"), ("2.5", "2.5"), ("1e3", "1000")] {
            let s = Scratch::new();
            s.write("timings.json", &format!("{{\"version\": {version}, \"runs\": []}}"));
            assert_eq!(
                shown(&s.dir()),
                Some(format!(
                    "debaser: {}/timings.json: version {printed} is newer than this debaser understands (2); upgrade debaser\n",
                    s.dir().display()
                ))
            );
        }
    }

    #[test]
    fn what_is_not_a_versioned_object_is_left_to_the_loaders() {
        let s = Scratch::new();
        for text in [
            "",
            "{",
            "{\"version\": 1",
            "not json",
            "[]",
            "[{\"version\": 1}]",
            "1",
            "null",
            "{\"version\": null}",
            "{\"version\": \"1\"}",
            "{\"version\": 0}",
            "{\"version\": 1.5}",
        ] {
            s.write("patches.json", text);
            assert_eq!(shown(&s.dir()), None, "{text:?}");
        }
        // A directory where a file should be, and a dangling `latest` link.
        std::fs::remove_file(s.dir().join("patches.json")).unwrap();
        std::fs::create_dir(s.dir().join("patches.json")).unwrap();
        std::fs::create_dir(s.dir().join("reports")).unwrap();
        symlink("gone", s.dir().join("reports/latest")).unwrap();
        assert_eq!(shown(&s.dir()), None);
    }

    #[test]
    fn the_report_s_result_is_read_through_the_latest_link() {
        let s = Scratch::new();
        s.write(
            "reports/20261104-100000/result.json",
            "{\"version\": 1, \"outcome\": \"built\"}",
        );
        assert_eq!(shown(&s.dir()), None, "only latest is read");
        symlink("20261104-100000", s.dir().join("reports/latest")).unwrap();
        assert_eq!(
            shown(&s.dir()),
            Some(refusal(&s.dir(), ".0.1", "reports/latest/result.json", "1", false))
        );
    }

    #[test]
    fn leftover_temporary_files_are_not_state_files() {
        let s = Scratch::new();
        s.write("patches.json.tmp-12345", "{\"version\": 1}");
        s.write("run.json.tmp-12345", "{}");
        s.write("reports/20261104-100000/result.json", "{\"version\": 1}");
        symlink("20261104-100000", s.dir().join("reports/latest.tmp-12345")).unwrap();
        assert_eq!(shown(&s.dir()), None);
    }

    #[test]
    fn the_local_recipe_adds_the_copy_lines_but_is_no_trigger() {
        let s = Scratch::new();
        s.write("recipe.toml", "steps_replace = true\n");
        assert_eq!(shown(&s.dir()), None);
        s.write("run.json", "{\"kind\": \"build\"}");
        assert_eq!(
            shown(&s.dir()),
            Some(refusal(&s.dir(), ".0.1", "run.json", "none", true))
        );
    }

    #[test]
    fn the_aside_name_is_the_first_free_one() {
        let s = Scratch::new();
        s.write("trust.json", "{\"version\": 1, \"trusted\": {}}");
        let taken = |suffix: &str| s.0.join(format!("state{suffix}"));
        assert_eq!(
            shown(&s.dir()),
            Some(refusal(&s.dir(), ".0.1", "trust.json", "1", false))
        );
        std::fs::create_dir(taken(".0.1")).unwrap();
        assert_eq!(
            shown(&s.dir()),
            Some(refusal(&s.dir(), ".0.1-2", "trust.json", "1", false))
        );
        std::fs::write(taken(".0.1-2"), "").unwrap();
        symlink("nowhere", taken(".0.1-3")).unwrap();
        assert_eq!(
            shown(&s.dir()),
            Some(refusal(&s.dir(), ".0.1-4", "trust.json", "1", false))
        );
        // Nothing was created or moved.
        assert!(!taken(".0.1-4").exists());
        assert!(s.dir().join("trust.json").is_file());
    }

    #[test]
    fn paths_are_quoted_for_a_posix_shell_only_when_needed() {
        for (path, quoted) in [
            ("/a/b/.git/debaser", "/a/b/.git/debaser"),
            ("/a/My_Dir-2.0/x", "/a/My_Dir-2.0/x"),
            ("/a/old state", "'/a/old state'"),
            ("/a/it's", "'/a/it'\\''s'"),
            ("/a/$HOME/`x`", "'/a/$HOME/`x`'"),
            ("/a/~b", "'/a/~b'"),
            ("/a/ünï", "'/a/ünï'"),
            ("", "''"),
        ] {
            assert_eq!(quote(path), quoted, "{path}");
        }
    }

    #[test]
    fn a_path_with_spaces_is_quoted_in_both_commands_and_bare_in_the_message() {
        let s = Scratch::new();
        let dir = s.0.join("old state");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("patches.json"), "{\"version\": 1}").unwrap();
        std::fs::write(dir.join("recipe.toml"), "").unwrap();
        let (d, q) = (dir.display().to_string(), format!("'{}", dir.display()));
        assert_eq!(
            shown(&dir).unwrap(),
            format!(
                "debaser: {d} holds state from debaser 0.1.x (patches.json has version 1), which this version does not read\n  \
                 finish or roll back any stopped run with debaser 0.1.x before upgrading\n  \
                 to start afresh, move the old directory aside and add your patches again:\n    \
                 mv {q}' {q}.0.1'\n    \
                 debaser add <source>\n  \
                 then copy your local recipe back and rewrite it in the current recipe format (debaser recipe schema):\n    \
                 cp {q}.0.1'/recipe.toml {q}'/recipe.toml\n"
            )
        );
    }
}
