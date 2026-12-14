//! Which commits of a local branch its copy on origin already holds (spec 008,
//! FR-001; spec 011, FR-001 to FR-003, research R1). One `git log
//! --left-right` over the symmetric difference of the two commits lists both
//! sides; a local commit is a candidate when a commit on origin's side has the
//! same full message, and it has an equivalent when such a commit also has the
//! same change apart from unchanged context lines and line numbers: the same
//! files, file-level changes and binary data, and the same added and removed
//! lines in the same order, whitespace included (`git show -U0`). So a commit
//! rebased past changed surroundings is the same commit, while one reworded,
//! amended or re-indented on the other machine is not. Each commit on
//! origin's side stands for one local commit only, so a change made again
//! after its revert needs a counterpart of its own. A merge commit, on either
//! side, never counts.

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
    /// Origin's side has a commit with the same full message and the same
    /// change apart from context lines and line numbers, whitespace included;
    /// never for a merge commit.
    pub equivalent: bool,
}

/// One commit of `git log --left-right`: on origin's side or the local one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Side {
    sha: String,
    /// Two or more parents: never equivalent, never in origin's pool.
    merge: bool,
    /// The full message, trailing whitespace trimmed.
    message: String,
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
/// its patch against its parent without context lines (`-U0`, and
/// `--inter-hunk-context=0` so `diff.interHunkContext` cannot bring them back
/// between close hunks), a binary file's with its data, without the blob ids
/// and the hunk headers, which differ when the same change sits at another
/// place. `Err`: git's first error line, or that the output cannot be told
/// apart by commit (a patch holding a NUL byte, a commit id and a line break),
/// so nothing passes for the same change unchecked.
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
        "-U0",
        "--inter-hunk-context=0",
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
            let mut fields = r.trim_start_matches('\n').splitn(4, '\x1f');
            let mark = fields.next().and_then(|m| m.chars().next()).unwrap_or(' ');
            (mark, fields.collect())
        })
        .collect()
}

/// Both sides of `<origin>...<local>`, newest first: origin's commits and the
/// local ones, from one `git log --left-right`; `Err`: git's first error line.
fn sides(cwd: &Path, origin: &str, local: &str) -> Result<(Vec<Side>, Vec<Side>), String> {
    let range = format!("{origin}...{local}");
    let out = git(
        cwd,
        &[
            "log",
            "--no-show-signature",
            "--topo-order",
            "--left-right",
            "-z",
            "--format=%m%x1f%H%x1f%P%x1f%B",
            "--end-of-options",
            &range,
        ],
    );
    if !out.success() {
        return Err(first_line(&failure(&out, "git log")).to_string());
    }
    let (mut theirs, mut mine) = (Vec::new(), Vec::new());
    for (mark, fields) in records(&out.stdout_text()) {
        let side = Side {
            sha: fields.first().map_or("", |f| f).to_string(),
            merge: fields.get(1).is_some_and(|p| p.split_whitespace().count() >= 2),
            message: fields.get(2).map_or("", |m| m.trim_end()).to_string(),
        };
        match mark {
            '<' => theirs.push(side),
            '>' => mine.push(side),
            _ => {}
        }
    }
    Ok((theirs, mine))
}

/// The commits of `<origin>...<local>` on the local side, newest first: every
/// commit since the two met that origin's copy lacks, each with whether
/// origin's side holds an equivalent (FR-001). One git process when no
/// message matches, two otherwise. `Err`: git's first error line.
pub fn local_commits(cwd: &Path, origin: &str, local: &str) -> Result<Vec<LocalCommit>, String> {
    let (theirs, mine) = sides(cwd, origin, local)?;
    // Origin's non-merge commits whose message a local non-merge commit has:
    // only they can stand for one, so only their changes are compared.
    let candidate = |m: &Side| !m.merge && theirs.iter().any(|t| !t.merge && t.message == m.message);
    let pool: Vec<&Side> = theirs
        .iter()
        .filter(|t| !t.merge && mine.iter().any(|m| !m.merge && m.message == t.message))
        .collect();
    let mut commits: Vec<(LocalCommit, &Side)> = mine
        .iter()
        .map(|m| {
            let commit = LocalCommit {
                sha: m.sha.clone(),
                subject: m.message.lines().next().unwrap_or("").to_string(),
                equivalent: candidate(m),
            };
            (commit, m)
        })
        .collect();
    if commits.iter().any(|(c, _)| c.equivalent) {
        let shas: Vec<&str> = commits
            .iter()
            .filter(|(c, _)| c.equivalent)
            .map(|(c, _)| c.sha.as_str())
            .chain(pool.iter().map(|t| t.sha.as_str()))
            .collect();
        let change = changes(cwd, &shas)?;
        let mut pairs: Vec<(&[u8], &str)> = pool
            .iter()
            .filter_map(|t| change.get(&t.sha).map(|c| (c.as_slice(), t.message.as_str())))
            .collect();
        // Only ever takes a candidate away: a commit without a matching change
        // stays local-only (SC-004). Each commit on origin's side stands for one
        // local commit, the oldest first: a change made again after its revert
        // needs a counterpart of its own.
        for (c, side) in commits.iter_mut().rev() {
            let mine = change.get(&c.sha).map(Vec::as_slice).filter(|_| c.equivalent);
            let at = mine.and_then(|m| pairs.iter().position(|p| *p == (m, side.message.as_str())));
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

    /// The subjects of the local commits whose message a non-merge commit on
    /// origin's side has: those whose changes are compared, newest first.
    fn candidates(r: &Repo, origin: &str, local: &str) -> Vec<String> {
        let (theirs, mine) = sides(&r.dir, origin, local).unwrap();
        mine.iter()
            .filter(|m| !m.merge && theirs.iter().any(|t| !t.merge && t.message == m.message))
            .map(|m| m.message.lines().next().unwrap_or("").to_string())
            .collect()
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
            // Both messages match: their changes decide, whitespace included.
            assert_eq!(candidates(&r, name, "local"), ["B subject", "A"], "{name}");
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
        // Every message matches; the NUL byte does not hide the whitespace.
        assert_eq!(candidates(&r, "spaced", "local"), ["C", "B subject", "A"]);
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
        // Every local message is on origin's side: the changes decide, one each.
        assert_eq!(candidates(&r, "origin", "local"), ["A", "R", "A"]);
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

    // --- spec 011: context lines do not count (FR-001 to FR-003) -------------

    /// `x.txt` of nine lines; `local` changes line 5; `main` then changes
    /// line 3, a context line of that change; `origin` is `local` rebased
    /// onto it.
    fn context_world() -> Repo {
        let r = Repo::new("cherry-context");
        commit(&r, "x.txt", "1\n2\n3\n4\n5\n6\n7\n8\n9\n", "base");
        r.run(&["checkout", "-q", "-b", "local"]);
        commit(&r, "x.txt", "1\n2\n3\n4\nFIVE\n6\n7\n8\n9\n", "A");
        r.run(&["checkout", "-q", "main"]);
        commit(&r, "x.txt", "1\n2\nTHREE\n4\n5\n6\n7\n8\n9\n", "U");
        r.run(&["checkout", "-q", "-b", "origin", "local"]);
        r.run(&["rebase", "-q", "main"]);
        r.run(&["checkout", "-q", "main"]);
        r
    }

    #[test]
    fn a_commit_rebased_past_a_change_to_its_context_lines_is_equivalent() {
        let r = context_world();
        // The patches with context differ: git's patch id tells them apart.
        let patch_id = |rev: &str| {
            let shown = git(&r.dir, &["show", rev]).stdout;
            let o = crate::git::git::GitOpts {
                stdin: Some(shown),
                ..Default::default()
            };
            crate::git::git::git_with(&r.dir, &["patch-id", "--stable"], &o)
                .stdout_text()
                .split(' ')
                .next()
                .unwrap_or("")
                .to_string()
        };
        assert_ne!(patch_id("local"), patch_id("origin"));
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("A", true)]));
    }

    /// The same message, but the other machine amended an added line, added
    /// a binary file or changed a file's mode next to the change.
    #[test]
    fn an_amended_line_an_added_binary_file_or_a_mode_change_is_not_equivalent() {
        use std::os::unix::fs::PermissionsExt;
        let r = context_world();
        let amend = |name: &str, change: &dyn Fn()| {
            r.run(&["checkout", "-q", "-b", name, "origin"]);
            change();
            r.run(&["add", "-A"]);
            r.run(&["commit", "-q", "--amend", "--no-edit"]);
            r.run(&["checkout", "-q", "main"]);
        };
        amend("line", &|| r.write("x.txt", "1\n2\nTHREE\n4\nFIVE!\n6\n7\n8\n9\n"));
        amend("binary", &|| r.write("b.bin", "B\0"));
        amend("mode", &|| {
            std::fs::set_permissions(r.dir.join("x.txt"), std::fs::Permissions::from_mode(0o755)).unwrap()
        });
        for name in ["line", "binary", "mode"] {
            assert_eq!(candidates(&r, name, "local"), ["A"], "{name}");
            let found = local_commits(&r.dir, name, "local").unwrap();
            assert_eq!(marks(&found), pairs(&[("A", false)]), "{name}");
        }
    }

    /// A merge on origin's side never stands for a local commit, even with
    /// its message and its change.
    #[test]
    fn a_merge_on_origins_side_never_stands_for_a_local_commit() {
        let r = Repo::new("cherry-merge-theirs");
        commit(&r, "a.txt", "a\n", "base");
        r.run(&["checkout", "-q", "-b", "side"]);
        commit(&r, "s.txt", "s\n", "S");
        r.run(&["checkout", "-q", "-b", "local", "main"]);
        commit(&r, "s.txt", "s\n", "M");
        r.run(&["checkout", "-q", "-b", "origin", "main"]);
        commit(&r, "o.txt", "o\n", "O");
        r.run(&["merge", "-q", "--no-ff", "-m", "M", "side"]);
        r.run(&["checkout", "-q", "main"]);
        assert!(candidates(&r, "origin", "local").is_empty());
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("M", false)]));
    }

    /// Renamed on origin's side: the same lines in another file are another change.
    #[test]
    fn a_change_rebased_onto_a_renamed_file_is_not_equivalent() {
        let r = Repo::new("cherry-rename");
        commit(&r, "x.txt", "1\n2\n3\n4\n5\n6\n7\n8\n9\n", "base");
        r.run(&["checkout", "-q", "-b", "local"]);
        commit(&r, "x.txt", "1\n2\n3\n4\nFIVE\n6\n7\n8\n9\n", "A");
        r.run(&["checkout", "-q", "main"]);
        r.run(&["mv", "x.txt", "y.txt"]);
        r.run(&["commit", "-q", "-m", "U"]);
        r.run(&["checkout", "-q", "-b", "origin", "local"]);
        r.run(&["rebase", "-q", "main"]);
        assert!(std::fs::read_to_string(r.dir.join("y.txt")).unwrap().contains("FIVE"));
        r.run(&["checkout", "-q", "main"]);
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("A", false)]));
    }

    /// A reworded commit is no candidate, even with the very same change.
    #[test]
    fn a_commit_whose_message_origins_side_lacks_is_no_candidate_whatever_its_change() {
        let r = context_world();
        r.run(&["checkout", "-q", "-b", "reworded", "origin"]);
        r.run(&["commit", "-q", "--amend", "-m", "A, reworded"]);
        r.run(&["checkout", "-q", "main"]);
        assert!(candidates(&r, "reworded", "local").is_empty());
        let found = local_commits(&r.dir, "reworded", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("A", false)]));
    }

    /// FR-002: a commit without added or removed text lines is compared by
    /// its whole change: made alike on both sides, it is equivalent.
    #[test]
    fn an_empty_commit_and_a_mode_change_made_alike_on_both_sides_are_equivalent() {
        use std::os::unix::fs::PermissionsExt;
        let r = Repo::new("cherry-no-lines");
        commit(&r, "x.txt", "x\n", "base");
        let make = |name: &str| {
            r.run(&["checkout", "-q", "-b", name, "main"]);
            r.run(&["commit", "-q", "--allow-empty", "-m", "E"]);
            std::fs::set_permissions(r.dir.join("x.txt"), std::fs::Permissions::from_mode(0o755)).unwrap();
            r.run(&["add", "x.txt"]);
            r.run(&["commit", "-q", "-m", "X"]);
            r.run(&["checkout", "-q", "main"]);
        };
        make("local");
        commit(&r, "u.txt", "u\n", "U");
        make("origin");
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("X", true), ("E", true)]));
    }

    /// `diff.interHunkContext` would show the context lines between close
    /// hunks again under `-U0`; `--inter-hunk-context=0` keeps them out.
    #[test]
    fn close_hunks_rebased_past_a_change_between_them_stay_equivalent_whatever_inter_hunk_context_says() {
        let r = Repo::new("cherry-inter-hunk");
        r.run(&["config", "diff.interHunkContext", "5"]);
        commit(&r, "x.txt", "1\n2\n3\n4\n5\n6\n7\n8\n9\n", "base");
        r.run(&["checkout", "-q", "-b", "local"]);
        commit(&r, "x.txt", "1\nTWO\n3\n4\n5\nSIX\n7\n8\n9\n", "A");
        r.run(&["checkout", "-q", "main"]);
        commit(&r, "x.txt", "1\n2\n3\nFOUR\n5\n6\n7\n8\n9\n", "U");
        r.run(&["checkout", "-q", "-b", "origin", "local"]);
        r.run(&["rebase", "-q", "main"]);
        r.run(&["checkout", "-q", "-b", "amended", "origin"]);
        r.write("x.txt", "1\nTWO!\n3\nFOUR\n5\nSIX\n7\n8\n9\n");
        r.run(&["commit", "-q", "-a", "--amend", "--no-edit"]);
        r.run(&["checkout", "-q", "main"]);
        // Under -U0 alone, git fuses the hunks over the changed line 4.
        let fused = git(&r.dir, &["show", "-U0", "--format=", "origin"]).stdout_text();
        assert!(fused.contains("\n FOUR\n"), "{fused}");
        let found = local_commits(&r.dir, "origin", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("A", true)]));
        let found = local_commits(&r.dir, "amended", "local").unwrap();
        assert_eq!(marks(&found), pairs(&[("A", false)]));
    }
}
