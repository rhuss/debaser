//! Which commits of a local branch its copy on origin already holds (spec 008,
//! FR-001, research R2): git's cherry-pick check (`log --cherry-mark` over the
//! symmetric difference of the two commits) finds the candidates, and each one
//! then needs a commit of its own on origin's side with the very same change,
//! whitespace included, and the same full message. git's patch id leaves out
//! both and lets one commit stand for several, so a commit reworded or
//! re-indented on the other machine, or a change made again after its revert,
//! would pass for the same commit. A merge commit has no patch id, so it never
//! counts as having an equivalent.

use std::collections::HashMap;
use std::path::Path;

use crate::git::git::{failure, first_line, git};

/// One commit of the local branch that origin's copy lacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalCommit {
    /// The full commit id.
    pub sha: String,
    /// The first line of its message.
    pub subject: String,
    /// Origin's side has a commit with the same change, whitespace included,
    /// and the same full message; never for a merge commit.
    pub equivalent: bool,
}

/// Where each commit's record starts in `git show`'s output, with its commit:
/// at a NUL byte right before one of `shas` and a line break. Any other NUL
/// byte belongs to a patch (a text file with a NUL byte late in it).
fn record_starts<'s>(out: &[u8], shas: &[&'s str]) -> Vec<(usize, &'s str)> {
    out.iter()
        .enumerate()
        .filter(|(_, b)| **b == 0)
        .filter_map(|(at, _)| {
            let rest = &out[at + 1..];
            shas.iter()
                .find(|sha| {
                    rest.strip_prefix(sha.as_bytes())
                        .is_some_and(|r| r.first() == Some(&b'\n'))
                })
                .map(|sha| (at, *sha))
        })
        .collect()
}

/// Each commit's change as bytes that keep every whitespace and line ending:
/// its patch against its parent (a binary file's with its data) without the
/// blob ids and the hunk headers, which differ when the same change sits at
/// another place. `Err`: git's first error line, or that the output cannot be
/// told apart by commit (a patch holding a NUL byte, a commit id and a line
/// break), so nothing passes for the same change unchecked.
fn changes(cwd: &Path, shas: &[&str]) -> Result<HashMap<String, Vec<u8>>, String> {
    let mut args = vec![
        "show",
        "--no-show-signature",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--binary",
        "--patch",
        "--format=%x00%H",
        "--end-of-options",
    ];
    args.extend_from_slice(shas);
    let out = git(cwd, &args);
    if !out.success() {
        return Err(first_line(&failure(&out, "git show")).to_string());
    }
    let apart = || "cannot tell the commits' changes apart".to_string();
    let stdout = &out.stdout;
    let starts = record_starts(stdout, shas);
    if !stdout.is_empty() && starts.first().map(|(at, _)| *at) != Some(0) {
        return Err(apart());
    }
    let mut found: HashMap<String, Vec<u8>> = HashMap::new();
    for (k, (at, sha)) in starts.iter().enumerate() {
        // A commit seen twice: a patch holds what looks like a record's start.
        if found.contains_key(*sha) {
            return Err(apart());
        }
        let end = starts.get(k + 1).map_or(stdout.len(), |(next, _)| *next);
        // After the NUL byte, the commit id and its line break.
        let lines = stdout[at + sha.len() + 2..end].split(|b| *b == b'\n');
        let kept: Vec<&[u8]> = lines
            .filter(|l| !l.starts_with(b"index ") && !l.starts_with(b"@@"))
            .collect();
        let patch = kept.join(&b'\n');
        let start = patch.iter().position(|b| *b != b'\n').unwrap_or(patch.len());
        let end = patch.iter().rposition(|b| *b != b'\n').map_or(start, |e| e + 1);
        found.insert(sha.to_string(), patch[start..end.max(start)].to_vec());
    }
    Ok(found)
}

/// One `git log` record: its mark, and its fields after the mark.
fn records(text: &str) -> Vec<(char, Vec<&str>)> {
    text.split('\0')
        .filter(|r| !r.trim().is_empty())
        .map(|r| {
            // The message, the last field, may hold the separator itself.
            let mut fields = r.trim_start_matches('\n').splitn(3, '\x1f');
            let mark = fields.next().and_then(|m| m.chars().next()).unwrap_or(' ');
            (mark, fields.collect())
        })
        .collect()
}

/// `git log <side> --cherry-mark <origin>...<local>` with `format`; its
/// records, or git's first error line.
fn marked(cwd: &Path, side: &str, format: &str, origin: &str, local: &str) -> Result<Vec<(char, Vec<String>)>, String> {
    let range = format!("{origin}...{local}");
    let out = git(
        cwd,
        &[
            "log",
            "--no-show-signature",
            "--topo-order",
            side,
            "--cherry-mark",
            "-z",
            format,
            "--end-of-options",
            &range,
        ],
    );
    if !out.success() {
        return Err(first_line(&failure(&out, "git log")).to_string());
    }
    Ok(records(&out.stdout_text())
        .into_iter()
        .map(|(mark, fields)| (mark, fields.into_iter().map(str::to_string).collect()))
        .collect())
}

/// The commits of `<origin>...<local>` on the local side, newest first: every
/// commit since the two met that origin's copy lacks, each with whether
/// origin's side holds an equivalent (FR-001). `Err`: git's first error line.
pub fn local_commits(cwd: &Path, origin: &str, local: &str) -> Result<Vec<LocalCommit>, String> {
    let found = marked(cwd, "--right-only", "--format=%m%x1f%H%x1f%B", origin, local)?;
    let mut commits: Vec<(LocalCommit, String)> = found
        .into_iter()
        .map(|(mark, fields)| {
            let message = fields.get(1).map_or("", |m| m.trim_end()).to_string();
            let commit = LocalCommit {
                sha: fields.first().cloned().unwrap_or_default(),
                subject: message.lines().next().unwrap_or("").to_string(),
                equivalent: mark == '=',
            };
            (commit, message)
        })
        .collect();
    // git's patch id leaves the message and every whitespace out: a commit
    // reworded or re-indented on origin's side still counts as the same patch.
    // Each candidate needs one commit on origin's side with both the same
    // change and the same message. Asked only when some patch has a match.
    if commits.iter().any(|(c, _)| c.equivalent) {
        let theirs: Vec<(String, String)> = marked(cwd, "--left-only", "--format=%m%x1f%H%x1f%B", origin, local)?
            .into_iter()
            .filter(|(mark, _)| *mark == '=')
            .map(|(_, fields)| {
                let sha = fields.first().cloned().unwrap_or_default();
                (sha, fields.get(1).map_or("", |m| m.trim_end()).to_string())
            })
            .collect();
        let shas: Vec<&str> = commits
            .iter()
            .filter(|(c, _)| c.equivalent)
            .map(|(c, _)| c.sha.as_str())
            .chain(theirs.iter().map(|(sha, _)| sha.as_str()))
            .collect();
        let change = changes(cwd, &shas)?;
        let mut pairs: Vec<(&[u8], &str)> = theirs
            .iter()
            .filter_map(|(sha, message)| change.get(sha).map(|c| (c.as_slice(), message.as_str())))
            .collect();
        // Only ever takes an equivalence away: a commit without a matching patch,
        // or a merge, stays local-only whatever its message (SC-002). Each commit
        // on origin's side stands for one local commit, the oldest first: a change
        // made again after its revert needs a counterpart of its own.
        for (c, message) in commits.iter_mut().rev() {
            let mine = change.get(&c.sha).map(Vec::as_slice).filter(|_| c.equivalent);
            let at = mine.and_then(|m| pairs.iter().position(|p| *p == (m, message.as_str())));
            c.equivalent = at.is_some();
            if let Some(at) = at {
                pairs.swap_remove(at);
            }
        }
    }
    Ok(commits.into_iter().map(|(c, _)| c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;

    fn commit(r: &Repo, file: &str, text: &str, message: &str) -> String {
        r.write(file, text);
        r.run(&["add", file]);
        r.run(&["commit", "-q", "-m", message]);
        r.run(&["rev-parse", "HEAD"])
    }

    /// `main` with a base commit; `local` off it with commits A and B (B with
    /// a body); `main` then moves on with U; `origin` is `local` rebased onto it.
    fn world() -> Repo {
        let r = Repo::new("cherry");
        commit(&r, "a.txt", "a\n", "base");
        r.run(&["checkout", "-q", "-b", "local"]);
        commit(&r, "x.txt", "x\n", "A");
        commit(&r, "y.txt", "y\n", "B subject\n\nB body");
        r.run(&["checkout", "-q", "main"]);
        commit(&r, "u.txt", "u\n", "U");
        r.run(&["checkout", "-q", "-b", "origin", "local"]);
        r.run(&["rebase", "-q", "main"]);
        r.run(&["checkout", "-q", "main"]);
        r
    }

    fn marks(commits: &[LocalCommit]) -> Vec<(String, bool)> {
        commits.iter().map(|c| (c.subject.clone(), c.equivalent)).collect()
    }

    fn pairs(list: &[(&str, bool)]) -> Vec<(String, bool)> {
        list.iter().map(|(s, e)| (s.to_string(), *e)).collect()
    }

    #[test]
    fn commits_rebased_onto_a_newer_base_are_equivalent_newest_first_with_their_subject() {
        let r = world();
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("B subject", true), ("A", true)]));
        assert_eq!(found[0].sha, r.run(&["rev-parse", "local"]));
        assert_eq!(found[1].sha, r.run(&["rev-parse", "local~1"]));
    }

    /// Rebased over an upstream change to the same file, a commit has other
    /// blob ids and hunk lines: it is still the same change.
    #[test]
    fn a_commit_rebased_over_upstream_changes_to_its_file_is_equivalent() {
        let r = Repo::new("cherry-shifted");
        commit(&r, "x.txt", "1\n2\n3\n4\n5\n6\n7\n8\n", "base");
        r.run(&["checkout", "-q", "-b", "local"]);
        commit(&r, "x.txt", "1\n2\n3\n4\n5\n6\n7\nEIGHT\n", "A");
        r.run(&["checkout", "-q", "main"]);
        commit(&r, "x.txt", "a\nb\n1\n2\n3\n4\n5\n6\n7\n8\n", "U");
        r.run(&["checkout", "-q", "-b", "origin", "local"]);
        r.run(&["rebase", "-q", "main"]);
        r.run(&["checkout", "-q", "main"]);
        let headers = |rev: &str| -> Vec<String> {
            git(&r.dir, &["show", "--format=", rev])
                .stdout_text()
                .lines()
                .filter(|l| l.starts_with("index ") || l.starts_with("@@"))
                .map(String::from)
                .collect()
        };
        let (mine, theirs) = (headers("local"), headers("origin"));
        assert_eq!(mine.len(), 2, "{mine:?}");
        assert!(mine.iter().zip(&theirs).all(|(m, t)| m != t), "{mine:?} {theirs:?}");
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("A", true)]));
    }

    #[test]
    fn a_commit_reworded_on_origins_side_is_not_equivalent() {
        let r = world();
        r.run(&["checkout", "-q", "origin"]);
        r.run(&["commit", "-q", "--amend", "-m", "B reworded"]);
        r.run(&["checkout", "-q", "main"]);
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("B subject", false), ("A", true)]));
    }

    /// git's patch id drops whitespace: a commit that differs only in it is
    /// marked the same patch, yet it is not the same change (SC-002).
    #[test]
    fn a_commit_that_differs_only_in_whitespace_or_line_endings_is_not_equivalent() {
        let r = world();
        for (name, text) in [("spaced", "y \n"), ("indented", "  y\n"), ("crlf", "y\r\n")] {
            r.run(&["checkout", "-q", "-b", name, "origin~1"]);
            r.write("y.txt", text);
            // Kept as written, whatever the user's core.autocrlf says.
            r.run(&["-c", "core.autocrlf=false", "add", "y.txt"]);
            r.run(&["commit", "-q", "-m", "B subject\n\nB body"]);
            r.run(&["checkout", "-q", "main"]);
            let seen: Vec<char> = marked(&r.dir, "--right-only", "--format=%m%x1f%H", name, "local")
                .unwrap()
                .into_iter()
                .map(|(m, _)| m)
                .collect();
            assert_eq!(seen, ['=', '='], "{name}: git takes them for the same patches");
            let found = local_commits(&r.dir, name, "local").unwrap();
            assert_eq!(marks(&found), pairs(&[("B subject", false), ("A", true)]), "{name}");
        }
    }

    /// Each local commit needs its message on the very commit that has its change.
    #[test]
    fn commits_whose_messages_were_swapped_on_origins_side_are_not_equivalent() {
        let r = world();
        r.run(&["checkout", "-q", "-b", "swapped", "main"]);
        commit(&r, "x.txt", "x\n", "B subject\n\nB body");
        commit(&r, "y.txt", "y\n", "A");
        r.run(&["checkout", "-q", "main"]);
        let found = local_commits(&r.dir, "swapped", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("B subject", false), ("A", false)]));
    }

    /// A binary change is compared by its data, so swapped messages show there too.
    #[test]
    fn binary_changes_are_told_apart_by_their_data() {
        let r = Repo::new("cherry-binary");
        commit(&r, "a.txt", "a\n", "base");
        commit(&r, "x.bin", "B1\0", "add x");
        r.run(&["checkout", "-q", "-b", "local"]);
        commit(&r, "x.bin", "B2\0", "M");
        commit(&r, "x.bin", "B3\0", "N");
        r.run(&["checkout", "-q", "main"]);
        commit(&r, "u.txt", "u\n", "U");
        for (name, first, second) in [("swapped", "N", "M"), ("same", "M", "N")] {
            r.run(&["checkout", "-q", "-b", name, "main"]);
            commit(&r, "x.bin", "B2\0", first);
            commit(&r, "x.bin", "B3\0", second);
            r.run(&["checkout", "-q", "main"]);
        }
        let found = local_commits(&r.dir, "swapped", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("N", false), ("M", false)]));
        let found = local_commits(&r.dir, "same", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("N", true), ("M", true)]));
    }

    /// git takes a file with a NUL byte late in it for text, so its patch holds
    /// the NUL byte: it is compared like any other patch.
    #[test]
    fn a_patch_with_a_nul_byte_is_compared_like_any_other() {
        let r = world();
        let long = "a".repeat(9000);
        r.run(&["checkout", "-q", "local"]);
        commit(&r, "z.txt", &format!("{long}\n\0 y \n"), "C");
        for (name, text) in [("same", " y \n"), ("spaced", " y\n")] {
            r.run(&["checkout", "-q", "-b", name, "origin"]);
            commit(&r, "z.txt", &format!("{long}\n\0{text}"), "C");
        }
        r.run(&["checkout", "-q", "main"]);
        let shown = git(&r.dir, &["show", "--format=", "local"]).stdout;
        assert!(shown.contains(&0), "git shows the NUL byte in the patch");
        let found = local_commits(&r.dir, "same", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("C", true), ("B subject", true), ("A", true)]));
        // git takes them for the same patch; the NUL byte does not hide the whitespace.
        let seen: Vec<char> = marked(&r.dir, "--right-only", "--format=%m%x1f%H", "spaced", "local")
            .unwrap()
            .into_iter()
            .map(|(m, _)| m)
            .collect();
        assert_eq!(seen, ['=', '=', '=']);
        let found = local_commits(&r.dir, "spaced", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("C", false), ("B subject", true), ("A", true)]));
    }

    /// A patch that holds a NUL byte, a commit id and a line break looks like
    /// the start of that commit's record: the comparison fails instead of guessing.
    #[test]
    fn a_patch_holding_what_looks_like_a_records_start_cannot_pass_for_the_same_change() {
        let r = world();
        let a = r.run(&["rev-parse", "local~1"]);
        let text = format!("{}\n\0{a}\n", "a".repeat(9000));
        for name in ["local", "origin"] {
            r.run(&["checkout", "-q", name]);
            commit(&r, "z.txt", &text, "C");
        }
        r.run(&["checkout", "-q", "main"]);
        let err = local_commits(&r.dir, "origin", "local").unwrap_err();
        assert_eq!(err, "cannot tell the commits' changes apart");
    }

    /// A message may hold the separator of `git log`'s fields: it is compared
    /// whole, so messages that differ only after it are told apart (SC-002).
    #[test]
    fn a_commit_reworded_after_a_field_separator_on_origins_side_is_not_equivalent() {
        let r = Repo::new("cherry-separator");
        commit(&r, "a.txt", "a\n", "base");
        r.run(&["checkout", "-q", "-b", "local"]);
        commit(&r, "x.txt", "x\n", "A\n\nkept\x1fmine");
        r.run(&["checkout", "-q", "main"]);
        commit(&r, "u.txt", "u\n", "U");
        for (name, message) in [("same", "A\n\nkept\x1fmine"), ("reworded", "A\n\nkept\x1ftheirs")] {
            r.run(&["checkout", "-q", "-b", name, "main"]);
            commit(&r, "x.txt", "x\n", message);
            r.run(&["checkout", "-q", "main"]);
        }
        let found = local_commits(&r.dir, "same", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("A", true)]));
        let found = local_commits(&r.dir, "reworded", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("A", false)]));
    }

    /// Each commit on origin's side stands for one local commit only: a change
    /// made again after its revert needs a counterpart of its own (SC-002).
    #[test]
    fn a_change_made_again_after_its_revert_needs_a_counterpart_of_its_own() {
        let r = Repo::new("cherry-again");
        commit(&r, "a.txt", "a\n", "base");
        commit(&r, "x.txt", "0\n", "x");
        r.run(&["checkout", "-q", "-b", "local"]);
        commit(&r, "x.txt", "1\n", "A");
        commit(&r, "x.txt", "0\n", "R");
        r.run(&["checkout", "-q", "main"]);
        commit(&r, "u.txt", "u\n", "U");
        r.run(&["checkout", "-q", "-b", "origin", "local"]);
        r.run(&["rebase", "-q", "main"]);
        r.run(&["checkout", "-q", "local"]);
        commit(&r, "x.txt", "1\n", "A");
        r.run(&["checkout", "-q", "main"]);
        let seen: Vec<char> = marked(&r.dir, "--right-only", "--format=%m%x1f%H", "origin", "local")
            .unwrap()
            .into_iter()
            .map(|(m, _)| m)
            .collect();
        assert_eq!(seen, ['=', '=', '='], "git takes all three for patches origin has");
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("A", false), ("R", true), ("A", true)]));
        // Origin's side made the change again too: each local commit has its own.
        r.run(&["checkout", "-q", "-b", "again", "origin"]);
        commit(&r, "x.txt", "1\n", "A");
        r.run(&["checkout", "-q", "main"]);
        let found = local_commits(&r.dir, "again", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("A", true), ("R", true), ("A", true)]));
    }

    #[test]
    fn a_reworded_commit_is_not_equivalent_beside_a_local_commit_without_a_counterpart() {
        let r = world();
        r.run(&["checkout", "-q", "origin"]);
        r.run(&["commit", "-q", "--amend", "-m", "B reworded"]);
        r.run(&["checkout", "-q", "local"]);
        commit(&r, "z.txt", "z\n", "C");
        r.run(&["checkout", "-q", "main"]);
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("C", false), ("B subject", false), ("A", true)]));
    }

    /// SC-002: the message check only takes an equivalence away, never gives one.
    #[test]
    fn a_local_only_commit_sharing_a_message_with_an_equivalent_one_stays_local_only() {
        let r = world();
        r.run(&["checkout", "-q", "local"]);
        commit(&r, "z.txt", "z\n", "A");
        r.run(&["checkout", "-q", "main"]);
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("A", false), ("B subject", true), ("A", true)]));
    }

    #[test]
    fn a_commit_changed_differently_or_squashed_on_origins_side_is_not_equivalent() {
        let r = world();
        // B's conflict resolved differently: another change to y.txt.
        r.run(&["checkout", "-q", "-b", "resolved", "origin~1"]);
        commit(&r, "y.txt", "y2\n", "B subject\n\nB body");
        let found = local_commits(&r.dir, "resolved", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("B subject", false), ("A", true)]));
        // A and B squashed into one commit.
        r.run(&["checkout", "-q", "-b", "squashed", "main"]);
        r.write("x.txt", "x\n");
        r.run(&["add", "x.txt"]);
        commit(&r, "y.txt", "y\n", "A and B");
        r.run(&["checkout", "-q", "main"]);
        let found = local_commits(&r.dir, "squashed", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("B subject", false), ("A", false)]));
    }

    #[test]
    fn a_local_merge_and_the_side_commit_it_brought_in_are_never_equivalent() {
        let r = world();
        r.run(&["checkout", "-q", "-b", "side", "local~2"]);
        commit(&r, "s.txt", "s\n", "S");
        r.run(&["checkout", "-q", "local"]);
        r.run(&["merge", "-q", "--no-ff", "-m", "Merge side", "side"]);
        r.run(&["checkout", "-q", "main"]);
        let mut found = marks(&local_commits(&r.dir, "origin", "local").unwrap());
        assert_eq!(found[0], ("Merge side".to_string(), false));
        found.sort();
        assert_eq!(
            found,
            pairs(&[("A", true), ("B subject", true), ("Merge side", false), ("S", false)])
        );
    }

    #[test]
    fn a_local_commit_without_a_counterpart_is_not_equivalent() {
        let r = world();
        r.run(&["checkout", "-q", "local"]);
        commit(&r, "z.txt", "z\n", "C");
        r.run(&["checkout", "-q", "main"]);
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("C", false), ("B subject", true), ("A", true)]));
    }

    #[test]
    fn upstream_commits_the_local_branch_has_and_origins_copy_lacks_are_listed_too() {
        let r = world();
        commit(&r, "v.txt", "v\n", "U2");
        r.run(&["checkout", "-q", "local"]);
        r.run(&["rebase", "-q", "main"]);
        r.run(&["checkout", "-q", "main"]);
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("B subject", true), ("A", true), ("U2", false)]));
    }

    #[test]
    fn an_unknown_commit_gives_gits_first_error_line() {
        let r = world();
        let err = local_commits(&r.dir, "nope", "local").unwrap_err();
        assert!(err.starts_with("fatal: ") && !err.contains('\n'), "{err}");
    }
}
