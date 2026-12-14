//! The record of agent fixes that wait for review (spec 013, FR-012a,
//! FR-015, FR-016, research R7): `fixes.json` in debaser's directory holds,
//! per own branch with agent fixes not pushed yet, the commit before the
//! first fix, the fix commits (with their subject and author time, which
//! survive a rebase) and whether they are accepted. It is the only record of
//! fixes that outlives a run; `RebaseResult.review` carries them through one.
//!
//! The record is read without the lock (`status`) and changed only by
//! commands that hold it. It returns data and prints nothing.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::errors::Result;
use crate::core::json::write_json_atomic;
use crate::core::paths::Paths;
use crate::core::runstate::{RebaseResult, Review};
use crate::git::git::{is_ancestor, lines, must};
use crate::git::query::RepoSnapshot;

/// The record format this debaser reads and writes.
pub const VERSION: u64 = 1;

/// `fixes.json`: one entry per own branch with agent fixes not pushed yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// `1`; another version is unreadable.
    pub version: u64,
    pub branches: BTreeMap<String, BranchFixes>,
}

impl Default for Record {
    fn default() -> Record {
        Record {
            version: VERSION,
            branches: BTreeMap::new(),
        }
    }
}

/// A branch's agent fixes not pushed yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchFixes {
    /// The commit before the first fix.
    pub base: String,
    /// The fix commits, oldest first.
    pub fixes: Vec<Fix>,
    /// The branch's fixes are accepted.
    pub accepted: bool,
}

/// One agent fix commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fix {
    /// Its full id.
    pub commit: String,
    /// Its subject, to find the commit again after a rebase.
    pub subject: String,
    /// Its author time (seconds), which a rebase keeps.
    pub authored: i64,
}

/// The record in debaser's directory `dir`: an empty record without the
/// file; `Err` with what is wrong for bad JSON or another version, which is
/// never treated as empty.
pub fn load(dir: &Path) -> std::result::Result<Record, String> {
    let path = Paths::new(dir).fixes();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Record::default()),
        Err(e) => return Err(e.to_string()),
    };
    let raw: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    match raw.get("version").and_then(Value::as_u64) {
        Some(VERSION) => {}
        Some(v) => return Err(format!("version {v} is not {VERSION}")),
        None => return Err(format!("expected version {VERSION}, found none")),
    }
    let record: Record = serde_json::from_value(raw).map_err(|e| e.to_string())?;
    // Every id goes to git as an argument: a full commit id, never an option or a range.
    for (branch, entry) in &record.branches {
        let ids = std::iter::once(&entry.base).chain(entry.fixes.iter().map(|f| &f.commit));
        if let Some(bad) = ids.into_iter().find(|id| !full_id(id)) {
            return Err(format!("{branch} names {bad:?}, which is not a full commit id"));
        }
    }
    Ok(record)
}

/// A full commit id: 40 (SHA-1) or 64 (SHA-256) hexadecimal digits.
fn full_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// What a command that records fixes or pushes says when the record cannot
/// be read (contracts/cli.md "`debaser push`").
pub fn unreadable(dir: &Path, error: &str) -> String {
    format!(
        "cannot read {}: {error}; fix or remove it: it records which agent fixes wait for review",
        Paths::new(dir).fixes().display()
    )
}

/// Writes the record atomically; an empty record removes the file.
pub fn save(dir: &Path, record: &Record) -> Result<()> {
    let path = Paths::new(dir).fixes();
    if record.branches.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(dir)?;
    write_json_atomic(&path, record)
}

/// A commit of a rebased branch, as one `git log` reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub commit: String,
    /// Its first parent; empty for a root commit.
    pub parent: String,
    pub authored: i64,
    pub subject: String,
}

/// The commits of `<from>..<to>`, oldest first, in one `git log`.
pub fn log_commits(repo: &Path, from: &str, to: &str) -> Result<Vec<Commit>> {
    let text = must(
        repo,
        &[
            "log",
            "--no-show-signature",
            "--format=%H%x1f%P%x1f%at%x1f%s",
            &format!("{from}..{to}"),
        ],
    )?;
    let mut out: Vec<Commit> = lines(&text)
        .iter()
        .filter_map(|l| {
            let mut f = l.splitn(4, '\u{1f}');
            let commit = f.next()?.to_string();
            let parent = f.next()?.split(' ').next().unwrap_or("").to_string();
            let authored = f.next()?.parse().ok()?;
            let subject = f.next().unwrap_or("").to_string();
            Some(Commit {
                commit,
                parent,
                authored,
                subject,
            })
        })
        .collect();
    out.reverse();
    Ok(out)
}

/// The fix commits `ids` with their subject and author time, in one `git
/// log`, so a copy made of one later (an amend) is still found by them.
pub fn described(repo: &Path, ids: &[String]) -> Result<Vec<Fix>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec![
        "log",
        "--no-walk=unsorted",
        "--no-show-signature",
        "--format=%H%x1f%at%x1f%s",
        "--end-of-options",
    ];
    args.extend(ids.iter().map(String::as_str));
    let text = must(repo, &args)?;
    Ok(lines(&text)
        .iter()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\u{1f}');
            Some(Fix {
                commit: f.next()?.to_string(),
                authored: f.next()?.parse().ok()?,
                subject: f.next().unwrap_or("").to_string(),
            })
        })
        .collect())
}

/// The copies in `commits` (oldest first) of the recorded `fixes`, in the
/// order of `commits`: a fix still on the branch is itself; any other is the
/// commit with the same subject and author time, matched one to one, oldest
/// first. A fix without a copy is dropped (research R7).
pub fn matched(fixes: &[Fix], commits: &[Commit]) -> Vec<Fix> {
    let mut used = vec![false; commits.len()];
    let mut at: Vec<Option<usize>> = vec![None; fixes.len()];
    // The same id first, so a commit of the user's with the same subject and
    // author time is never taken for a fix that is still there.
    for (k, f) in fixes.iter().enumerate() {
        if let Some(i) = commits.iter().position(|c| c.commit == f.commit)
            && !used[i]
        {
            used[i] = true;
            at[k] = Some(i);
        }
    }
    for (k, f) in fixes.iter().enumerate() {
        if at[k].is_some() {
            continue;
        }
        let found = (0..commits.len())
            .find(|&i| !used[i] && commits[i].subject == f.subject && commits[i].authored == f.authored);
        if let Some(i) = found {
            used[i] = true;
            at[k] = Some(i);
        }
    }
    let mut out: Vec<(usize, Fix)> = fixes
        .iter()
        .zip(&at)
        .filter_map(|(f, i)| {
            let i = (*i)?;
            Some((
                i,
                Fix {
                    commit: commits[i].commit.clone(),
                    subject: f.subject.clone(),
                    authored: f.authored,
                },
            ))
        })
        .collect();
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, f)| f).collect()
}

/// The recorded fixes of `entry` after a rebase of their branch onto
/// `upstream` to `to`: their rewritten copies, found by subject and author
/// time in one `git log` (FR-012a).
#[cfg(test)]
pub fn carry(repo: &Path, entry: &BranchFixes, upstream: &str, to: &str) -> Result<Vec<Fix>> {
    Ok(matched(&entry.fixes, &log_commits(repo, upstream, to)?))
}

/// The review of a branch whose fixes are `fixes` among `commits` (its
/// commits after upstream, oldest first): the commit before the first fix,
/// and whether every commit after it is a fix.
pub fn review_of(fixes: &[Fix], commits: &[Commit], accepted: bool, worktree: Option<String>) -> Option<Review> {
    let first = fixes.first()?;
    let at = commits.iter().position(|c| c.commit == first.commit)?;
    let newest = commits[at..].iter().all(|c| fixes.iter().any(|f| f.commit == c.commit));
    Some(Review {
        fixes: fixes.iter().map(|f| f.commit.clone()).collect(),
        accepted,
        base: commits[at].parent.clone(),
        newest,
        worktree,
    })
}

/// A branch's fixes after this run rebased it to the commits `commits` (its
/// commits after upstream, oldest first), research R7: the recorded fixes
/// carried by subject and author time, followed by this run's `made`;
/// accepted only when they were and this run made none. `None` without a
/// fix: the entry goes. A recorded fix is carried whether or not the branch
/// was a pending push: one whose copy is not among `commits` drops out by
/// itself, and one that is still there stays held (SC-003), say after origin
/// lost the branch and the lease no longer matched.
pub fn after_rebase(
    record: &Record,
    branch: &str,
    made: &[String],
    commits: &[Commit],
    worktree: Option<String>,
) -> Option<(BranchFixes, Review)> {
    let prior = record.branches.get(branch);
    let mut all = prior.map(|p| matched(&p.fixes, commits)).unwrap_or_default();
    for id in made {
        if all.iter().any(|f| &f.commit == id) {
            continue;
        }
        if let Some(c) = commits.iter().find(|c| &c.commit == id) {
            all.push(Fix {
                commit: c.commit.clone(),
                subject: c.subject.clone(),
                authored: c.authored,
            });
        }
    }
    all.sort_by_key(|f| commits.iter().position(|c| c.commit == f.commit));
    let accepted = prior.is_some_and(|p| p.accepted) && made.is_empty();
    let review = review_of(&all, commits, accepted, worktree)?;
    let entry = BranchFixes {
        base: review.base.clone(),
        fixes: all,
        accepted,
    };
    Some((entry, review))
}

/// Sets the review of each pending result with a record entry (research R7):
/// the recorded fixes still on the branch, found in one `git log
/// <base>..<tip>` per such branch by id or, for a copy the user rewrote
/// (`rebase -i`, `commit --amend`), by subject and author time; the commit
/// before the first of them, whether they are the newest commits, and the
/// worktree that has the branch checked out. No entry, no git process; a
/// result that has its review already is left as it is. When the log fails
/// (a base that is gone), each recorded fix the tip still contains is held
/// all the same: what cannot be told is never pushed (SC-003).
pub fn attach(repo: &Path, record: &Record, snap: &RepoSnapshot, results: &mut [RebaseResult]) {
    for r in results
        .iter_mut()
        .filter(|r| r.pending == Some(true) && r.review.is_none())
    {
        let Some(entry) = record.branches.get(&r.branch) else {
            continue;
        };
        let Some(tip) = r.to.clone().filter(|t| !t.is_empty()) else {
            continue;
        };
        let worktree = snap.checked_out_in(&r.branch).map(|w| w.path.display().to_string());
        let Ok(commits) = log_commits(repo, &entry.base, &tip) else {
            let fixes: Vec<String> = entry
                .fixes
                .iter()
                .filter(|f| is_ancestor(repo, &f.commit, &tip))
                .map(|f| f.commit.clone())
                .collect();
            if !fixes.is_empty() {
                r.review = Some(Review {
                    fixes,
                    accepted: entry.accepted,
                    base: entry.base.clone(),
                    newest: false,
                    worktree,
                });
            }
            continue;
        };
        let found = matched(&entry.fixes, &commits);
        r.review = review_of(&found, &commits, entry.accepted, worktree);
    }
}

/// Whether `entry` holds nothing any more: its branch is gone (`tip` is
/// `None`, as a loaded snapshot tells it), or none of its recorded fixes is
/// on `tip` (found as [`attach`] finds them, by id or a rewritten copy).
/// Anything that cannot be told holds (SC-003): when the log fails, a copy
/// may still be there.
pub fn holds_nothing(repo: &Path, tip: Option<&str>, entry: &BranchFixes) -> bool {
    let Some(tip) = tip else {
        return true;
    };
    log_commits(repo, &entry.base, tip).is_ok_and(|commits| matched(&entry.fixes, &commits).is_empty())
}

/// Accepts `r`'s fixes, in its review and in the record.
pub fn accept(record: &mut Record, r: &mut RebaseResult) {
    if let Some(v) = r.review.as_mut() {
        v.accepted = true;
    }
    if let Some(entry) = record.branches.get_mut(&r.branch) {
        entry.accepted = true;
    }
}

/// Drops `branch`'s entry: its fixes are pushed, or none are left.
pub fn forget(record: &mut Record, branch: &str) {
    record.branches.remove(branch);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;
    use crate::rebase::select::skipped;

    struct Scratch(std::path::PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let p = std::env::temp_dir().join(format!("debaser-fixes-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            Scratch(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fix(c: char, subject: &str, authored: i64) -> Fix {
        Fix {
            commit: c.to_string().repeat(40),
            subject: subject.into(),
            authored,
        }
    }

    #[test]
    fn a_saved_record_reads_back_and_an_empty_one_removes_the_file() {
        let s = Scratch::new("roundtrip");
        assert_eq!(load(&s.0), Ok(Record::default()));
        let mut record = Record::default();
        record.branches.insert(
            "mine".into(),
            BranchFixes {
                base: "b".repeat(40),
                fixes: vec![fix('a', "fix: pass test on upstream 4f5e6d7", 1797148800)],
                accepted: false,
            },
        );
        save(&s.0, &record).unwrap();
        let text = std::fs::read_to_string(s.0.join("fixes.json")).unwrap();
        assert!(
            text.starts_with("{\n  \"version\": 1,\n  \"branches\": {\n    \"mine\": {"),
            "{text}"
        );
        assert_eq!(load(&s.0), Ok(record.clone()));
        record.branches.clear();
        save(&s.0, &record).unwrap();
        assert!(!s.0.join("fixes.json").exists());
        save(&s.0, &record).unwrap();
    }

    /// Never treated as empty: bad JSON or another version is an error.
    #[test]
    fn bad_json_or_another_version_is_unreadable() {
        let s = Scratch::new("unreadable");
        std::fs::create_dir_all(&s.0).unwrap();
        std::fs::write(s.0.join("fixes.json"), "{ nope").unwrap();
        assert!(load(&s.0).is_err());
        std::fs::write(s.0.join("fixes.json"), r#"{"version": 2, "branches": {}}"#).unwrap();
        assert_eq!(load(&s.0), Err("version 2 is not 1".into()));
        std::fs::write(s.0.join("fixes.json"), r#"{"branches": {}}"#).unwrap();
        assert!(load(&s.0).is_err());
        assert_eq!(
            unreadable(Path::new("/d"), "version 2 is not 1"),
            "cannot read /d/fixes.json: version 2 is not 1; fix or remove it: it records which agent fixes wait for review"
        );
    }

    /// Matched one to one, oldest first; two fixes with the same subject and
    /// author time keep their order; an unmatched fix is dropped.
    #[test]
    fn fixes_are_matched_by_subject_and_author_time_one_to_one() {
        let commit = |c: char, subject: &str, authored: i64| Commit {
            commit: c.to_string().repeat(40),
            parent: String::new(),
            authored,
            subject: subject.into(),
        };
        let commits = [
            commit('1', "feat", 10),
            commit('2', "fix: pass test", 20),
            commit('3', "fix: pass test", 20),
            commit('4', "mine", 30),
        ];
        let recorded = [
            fix('a', "fix: pass test", 20),
            fix('b', "fix: pass test", 20),
            fix('c', "fix: pass lint", 25),
        ];
        let got: Vec<String> = matched(&recorded, &commits).into_iter().map(|f| f.commit).collect();
        assert_eq!(got, ["2".repeat(40), "3".repeat(40)]);
        assert!(matched(&recorded[2..], &commits).is_empty());
    }

    /// A repository with `up` (upstream) and branch `b`: one commit of its
    /// own, then a fix made at a known author time.
    fn branch_with_fix(r: &Repo) -> (String, String) {
        r.write("ctx.txt", "1\n2\n3\n4\n5\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        r.run(&["branch", "up"]);
        r.run(&["checkout", "-q", "-b", "b"]);
        r.write("ctx.txt", "1\n2\n3\n4\nFIVE\n");
        r.run(&["commit", "-q", "-am", "feat"]);
        let before = r.run(&["rev-parse", "HEAD"]);
        r.write("fix.txt", "fixed\n");
        r.run(&["add", "."]);
        r.run(&[
            "commit",
            "-q",
            "--date=1797148800 +0000",
            "-m",
            "fix: pass test on upstream 1234567",
        ]);
        let fixed = r.run(&["rev-parse", "HEAD"]);
        (before, fixed)
    }

    fn entry_of(r: &Repo, base: &str, fixed: &str) -> BranchFixes {
        let commits = log_commits(&r.dir, base, fixed).unwrap();
        let last = commits.last().unwrap();
        BranchFixes {
            base: base.into(),
            fixes: vec![Fix {
                commit: last.commit.clone(),
                subject: last.subject.clone(),
                authored: last.authored,
            }],
            accepted: false,
        }
    }

    /// FR-012a: after a rebase past changed context, the fix is found by its
    /// subject and author time, not its id.
    #[test]
    fn a_fix_is_carried_through_a_rebase_past_changed_context() {
        let r = Repo::new("fixes-carry");
        let (before, fixed) = branch_with_fix(&r);
        let entry = entry_of(&r, &before, &fixed);
        assert_eq!(entry.fixes[0].authored, 1797148800);
        r.run(&["checkout", "-q", "up"]);
        r.write("ctx.txt", "1\n2\nTHREE\n4\n5\n");
        r.run(&["commit", "-q", "-am", "upstream"]);
        r.run(&["rebase", "-q", "up", "b"]);
        let to = r.run(&["rev-parse", "b"]);
        let carried = carry(&r.dir, &entry, "up", &to).unwrap();
        assert_eq!(carried.len(), 1);
        assert_eq!(carried[0].commit, to);
        assert_ne!(carried[0].commit, fixed);
        let commits = log_commits(&r.dir, "up", &to).unwrap();
        let review = review_of(&carried, &commits, false, None).unwrap();
        assert_eq!(review.base, r.run(&["rev-parse", "b~1"]));
        assert!(review.newest);
    }

    /// A fix upstream took itself is dropped by the rebase, and by the record.
    #[test]
    fn a_fix_the_rebase_dropped_is_dropped_from_the_record() {
        let r = Repo::new("fixes-dropped");
        let (before, fixed) = branch_with_fix(&r);
        let entry = entry_of(&r, &before, &fixed);
        r.run(&["checkout", "-q", "up"]);
        r.write("fix.txt", "fixed\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "upstream fixes it"]);
        r.run(&["rebase", "-q", "up", "b"]);
        let to = r.run(&["rev-parse", "b"]);
        assert!(carry(&r.dir, &entry, "up", &to).unwrap().is_empty());
    }

    fn pending(r: &Repo, branch: &str) -> RebaseResult {
        let mut p = skipped(branch, branch, &r.run(&["rev-parse", branch]), "", String::new());
        p.to = Some(p.from.clone());
        p.pending = Some(true);
        p
    }

    /// FR-015: after either reject command no recorded fix is on the branch,
    /// so `attach` finds none; a user commit after the fix is not newest.
    #[test]
    fn attach_finds_the_fixes_still_on_the_branch_and_whether_they_are_newest() {
        let r = Repo::new("fixes-attach");
        let (before, fixed) = branch_with_fix(&r);
        let mut record = Record::default();
        record.branches.insert("b".into(), entry_of(&r, &before, &fixed));
        r.run(&["checkout", "-q", "up"]);
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        let mut results = [pending(&r, "b")];
        attach(&r.dir, &record, &snap, &mut results);
        let review = results[0].review.clone().unwrap();
        assert_eq!(
            (review.fixes, review.base.as_str(), review.newest),
            (vec![fixed.clone()], before.as_str(), true)
        );
        assert_eq!(review.worktree, None);
        // A commit of the user's after the fix.
        r.run(&["checkout", "-q", "b"]);
        r.write("mine.txt", "mine\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "mine"]);
        let mut results = [pending(&r, "b")];
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        attach(&r.dir, &record, &snap, &mut results);
        let review = results[0].review.clone().unwrap();
        assert!(!review.newest);
        assert!(review.worktree.is_some());
        // `rebase -i` that drops the fix's line.
        let editor = format!("sed -i.bak '/{}/d'", &fixed[..7]);
        let out = std::process::Command::new("git")
            .args(["rebase", "-q", "-i", &before, "b"])
            .env("GIT_SEQUENCE_EDITOR", &editor)
            .current_dir(&r.dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let mut results = [pending(&r, "b")];
        attach(&r.dir, &record, &snap, &mut results);
        assert_eq!(results[0].review, None);
        // `branch -f <b> <base>`.
        r.run(&["checkout", "-q", "up"]);
        r.run(&["branch", "-f", "b", &before]);
        let mut results = [pending(&r, "b")];
        attach(&r.dir, &record, &snap, &mut results);
        assert_eq!(results[0].review, None);
    }

    /// Research R7: carried fixes come first and keep their acceptance only
    /// without a new fix; a recorded fix whose copy is gone drops out.
    #[test]
    fn after_a_rebase_carried_fixes_and_this_runs_make_the_new_entry() {
        let commit = |c: char, parent: char, subject: &str, authored: i64| Commit {
            commit: c.to_string().repeat(40),
            parent: parent.to_string().repeat(40),
            authored,
            subject: subject.into(),
        };
        let commits = [
            commit('1', '0', "feat", 10),
            commit('2', '1', "fix: pass test", 20),
            commit('3', '2', "fix: pass lint", 30),
        ];
        let mut record = Record::default();
        record.branches.insert(
            "b".into(),
            BranchFixes {
                base: "9".repeat(40),
                fixes: vec![fix('a', "fix: pass test", 20)],
                accepted: true,
            },
        );
        // Carried, nothing new: still accepted, the base is the commit before it.
        let (entry, review) = after_rebase(&record, "b", &[], &commits[..2], None).unwrap();
        assert_eq!((entry.fixes.len(), entry.accepted), (1, true));
        assert_eq!(
            (review.base, review.newest, review.fixes),
            ("1".repeat(40), true, vec!["2".repeat(40)])
        );
        // Carried and a new fix: both, no longer accepted.
        let (entry, review) = after_rebase(&record, "b", &["3".repeat(40)], &commits, Some("/w".into())).unwrap();
        assert_eq!(
            entry.fixes.iter().map(|f| f.subject.as_str()).collect::<Vec<_>>(),
            ["fix: pass test", "fix: pass lint"]
        );
        assert!(!entry.accepted && !review.accepted);
        assert_eq!(review.worktree.as_deref(), Some("/w"));
        // A recorded fix without a copy drops out; this run's stays.
        let (entry, _) = after_rebase(&record, "b", &["3".repeat(40)], &commits[2..], None).unwrap();
        assert_eq!(entry.fixes.len(), 1);
        assert_eq!(entry.base, "2".repeat(40));
        assert_eq!(after_rebase(&record, "b", &[], &commits[2..], None), None);
        assert_eq!(after_rebase(&Record::default(), "b", &[], &commits, None), None);
    }

    /// A fix that is still on the branch is itself, even next to a commit
    /// of the user's with the same subject and author time.
    #[test]
    fn a_fix_still_on_the_branch_is_matched_by_its_id_first() {
        let commit = |c: char| Commit {
            commit: c.to_string().repeat(40),
            parent: String::new(),
            authored: 20,
            subject: "fix: pass test".into(),
        };
        let commits = [commit('1'), commit('2')];
        let recorded = [fix('2', "fix: pass test", 20)];
        let got: Vec<String> = matched(&recorded, &commits).into_iter().map(|f| f.commit).collect();
        assert_eq!(got, ["2".repeat(40)]);
    }

    /// Every id of the record goes to git as an argument: anything but a
    /// full commit id makes the record unreadable, never empty.
    #[test]
    fn a_record_with_an_id_that_is_no_full_commit_id_is_unreadable() {
        let s = Scratch::new("ids");
        std::fs::create_dir_all(&s.0).unwrap();
        let with = |base: &str, commit: &str| {
            format!(
                r#"{{"version": 1, "branches": {{"b": {{"base": "{base}", "fixes": [{{"commit": "{commit}", "subject": "s", "authored": 1}}], "accepted": false}}}}}}"#
            )
        };
        let good = "a".repeat(40);
        std::fs::write(s.0.join("fixes.json"), with(&good, &good)).unwrap();
        assert!(load(&s.0).is_ok());
        for (base, commit) in [
            ("--all", good.as_str()),
            (good.as_str(), "HEAD"),
            ("abc1234", good.as_str()),
        ] {
            std::fs::write(s.0.join("fixes.json"), with(base, commit)).unwrap();
            let err = load(&s.0).unwrap_err();
            assert!(err.contains("is not a full commit id"), "{err}");
        }
    }

    /// SC-003: when the log of `<base>..<tip>` fails (a base that is gone),
    /// every recorded fix the tip still contains is held, and only those.
    #[test]
    fn attach_holds_the_fixes_the_tip_contains_when_their_base_is_gone() {
        let r = Repo::new("fixes-fallback");
        let (before, fixed) = branch_with_fix(&r);
        let mut entry = entry_of(&r, &before, &fixed);
        entry.base = "f".repeat(40);
        entry.fixes.push(fix('e', "fix: elsewhere", 1));
        let mut record = Record::default();
        record.branches.insert("b".into(), entry);
        r.run(&["checkout", "-q", "up"]);
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        let mut results = [pending(&r, "b")];
        attach(&r.dir, &record, &snap, &mut results);
        let review = results[0].review.clone().expect("held");
        assert_eq!(
            (review.fixes, review.newest, review.accepted),
            (vec![fixed], false, false)
        );
    }

    /// An entry holds nothing only when its branch is gone or none of its
    /// fixes (a rewritten copy included) is on it; a log that fails holds.
    #[test]
    fn an_entry_holds_nothing_only_when_that_is_certain() {
        let r = Repo::new("fixes-holds");
        let (before, fixed) = branch_with_fix(&r);
        let entry = entry_of(&r, &before, &fixed);
        assert!(holds_nothing(&r.dir, None, &entry));
        assert!(!holds_nothing(&r.dir, Some(&fixed), &entry));
        assert!(holds_nothing(&r.dir, Some(&before), &entry));
        let mut gone = entry.clone();
        gone.base = "f".repeat(40);
        assert!(!holds_nothing(&r.dir, Some(&before), &gone));
        // An amend keeps the subject and author time: still held.
        r.write("fix.txt", "fixed better\n");
        r.run(&["commit", "-q", "-a", "--amend", "--no-edit"]);
        let amended = r.run(&["rev-parse", "HEAD"]);
        assert_ne!(amended, fixed);
        assert!(!holds_nothing(&r.dir, Some(&amended), &entry));
    }

    /// A fix is described by its subject and author time, so its amended
    /// copy is found by them.
    #[test]
    fn described_fixes_find_their_amended_copies() {
        let r = Repo::new("fixes-described");
        let (before, fixed) = branch_with_fix(&r);
        let fixes = described(&r.dir, std::slice::from_ref(&fixed)).unwrap();
        assert_eq!(
            (fixes[0].commit.as_str(), fixes[0].subject.as_str(), fixes[0].authored),
            (fixed.as_str(), "fix: pass test on upstream 1234567", 1797148800)
        );
        r.write("fix.txt", "fixed better\n");
        r.run(&["commit", "-q", "-a", "--amend", "--no-edit"]);
        let amended = r.run(&["rev-parse", "HEAD"]);
        let commits = log_commits(&r.dir, &before, &amended).unwrap();
        let found: Vec<String> = matched(&fixes, &commits).into_iter().map(|f| f.commit).collect();
        assert_eq!(found, [amended]);
        assert!(described(&r.dir, &[]).unwrap().is_empty());
    }

    /// Matched fixes come in the branch's order, whatever the record's, so
    /// the base is the commit before the first fix on the branch.
    #[test]
    fn matched_fixes_come_in_the_branchs_order() {
        let commit = |c: char, subject: &str| Commit {
            commit: c.to_string().repeat(40),
            parent: String::new(),
            authored: 20,
            subject: subject.into(),
        };
        let commits = [commit('1', "fix: one"), commit('2', "fix: two")];
        // `two` by its subject (a copy), `one` by its id, recorded the other way round.
        let recorded = [fix('9', "fix: two", 20), fix('1', "fix: one", 20)];
        let got: Vec<String> = matched(&recorded, &commits).into_iter().map(|f| f.commit).collect();
        assert_eq!(got, ["1".repeat(40), "2".repeat(40)]);
    }

    /// Without an entry no git process runs: a repository that does not
    /// exist leaves the results as they are.
    #[test]
    fn attach_without_an_entry_runs_no_git_and_accept_and_forget_change_the_record() {
        let r = Repo::new("fixes-none");
        r.run(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        let mut results = [pending(&r, "main")];
        let before = results.clone();
        attach(Path::new("/nonexistent/repo"), &Record::default(), &snap, &mut results);
        assert_eq!(results, before);
        let mut record = Record::default();
        record.branches.insert(
            "main".into(),
            BranchFixes {
                base: "b".repeat(40),
                fixes: vec![fix('a', "fix", 1)],
                accepted: false,
            },
        );
        let mut r1 = results[0].clone();
        r1.review = Some(Review {
            fixes: vec!["a".repeat(40)],
            accepted: false,
            base: "b".repeat(40),
            newest: true,
            worktree: None,
        });
        accept(&mut record, &mut r1);
        assert!(r1.review.as_ref().unwrap().accepted && record.branches["main"].accepted);
        forget(&mut record, "main");
        assert!(record.branches.is_empty());
    }
}
