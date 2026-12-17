//! The record of a finished build (FR-008, research R10): what the publish
//! commit message names, kept as `builds/<tip>.json` under the integration
//! branch tip the run finished at, and the ref `refs/debaser/last_build` that
//! names that tip for the last build debaser finished (or the one `rollback`
//! restored). The tip differs from the build commit inside the record when the
//! after-build command committed on the integration branch: `debaser publish`
//! finds the record by the tip and publishes the build (SC-002). Written only
//! when the patch list has a publish target.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::core::clock::now_iso;
use crate::core::context::Context;
use crate::core::errors::Result;
use crate::core::json::write_json_atomic;
use crate::core::patchlist::{PatchList, Source, UpstreamPin, describe};
use crate::core::paths::Paths;
use crate::core::runstate::RunState;
use crate::git::git::rev_parse;
use crate::git::refs::{self, Old, RefUpdate, update_refs};
use crate::report::manifest::manifest_of;

/// The build record format this debaser writes.
pub const VERSION: u64 = 1;

/// How many build records are kept.
pub const KEEP: usize = 10;

/// The upstream commit a build was made on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordUpstream {
    pub repo: String,
    pub branch: String,
    pub commit: String,
    /// The pin the build was made on, only when pinned (spec 014).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<UpstreamPin>,
}

/// A patch the build merged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordPatch {
    pub source: Source,
    /// As `debaser list` shows it.
    pub display: String,
    pub description: String,
    /// The patch's commit that was merged.
    pub commit: String,
    pub pinned: bool,
}

impl RecordPatch {
    /// The source as the patch list spells it in messages.
    pub fn spelling(&self) -> String {
        describe(&self.source)
    }
}

/// A finished build: the commit every step and check passed and what it was made of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildRecord {
    pub version: u64,
    /// The build commit: the integration branch tip every step and acceptance
    /// check passed, which a publish publishes.
    pub commit: String,
    /// The integration branch.
    pub branch: String,
    pub finished_at: String,
    pub upstream: RecordUpstream,
    /// The merged patches, in merge order (skipped ones are not listed).
    pub patches: Vec<RecordPatch>,
}

impl BuildRecord {
    /// The record of the run's build at `commit`: the manifest's data, with each
    /// merged patch's description.
    pub fn of_run(ctx: &Context, run: &RunState, commit: &str) -> Result<BuildRecord> {
        let list: &PatchList = ctx.list_of()?;
        let m = manifest_of(ctx, run, commit)?;
        let description = |display: &str| {
            run.plan
                .iter()
                .find(|p| p.display == display && p.skip.is_none() && p.merge.is_some())
                .map(|p| p.description.clone())
                .unwrap_or_default()
        };
        Ok(BuildRecord {
            version: VERSION,
            commit: commit.to_string(),
            branch: list.branch.clone(),
            finished_at: now_iso(),
            upstream: RecordUpstream {
                repo: m.upstream.repo,
                branch: m.upstream.branch,
                commit: m.upstream.commit,
                pin: run.upstream.pin.clone(),
            },
            patches: m
                .patches
                .into_iter()
                .map(|p| RecordPatch {
                    description: description(&p.display),
                    source: p.source,
                    display: p.display,
                    commit: p.commit,
                    pinned: p.pinned,
                })
                .collect(),
        })
    }
}

/// Where the records live.
fn builds(dir: &Path) -> std::path::PathBuf {
    Paths::new(dir).builds()
}

/// Saves `r` as `builds/<tip>.json` (atomically), `tip` being the
/// integration branch tip the run finished at.
pub fn save(dir: &Path, tip: &str, r: &BuildRecord) -> Result<()> {
    let at = builds(dir);
    std::fs::create_dir_all(&at)?;
    write_json_atomic(&at.join(format!("{tip}.json")), r)
}

/// The record at `tip` in whatever version it was written.
fn read(dir: &Path, tip: &str) -> Option<BuildRecord> {
    let text = std::fs::read_to_string(builds(dir).join(format!("{tip}.json"))).ok()?;
    serde_json::from_str(&text).ok()
}

/// The record of the build that finished at the integration branch tip `tip`,
/// or `None` when there is none, it can't be read, or it is of another
/// [`VERSION`] (as an unknown `result.json` is no result).
pub fn load(dir: &Path, tip: &str) -> Option<BuildRecord> {
    read(dir, tip).filter(|r| r.version == VERSION)
}

/// Keeps the `keep` newest records by finish time, and always the records of
/// the `protect` tips (what `refs/debaser/last_build` and `<branch>-prev` name).
pub fn prune(dir: &Path, keep: usize, protect: &[&str]) {
    let Ok(entries) = std::fs::read_dir(builds(dir)) else {
        return;
    };
    let mut records: Vec<(String, String)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let commit = name.strip_suffix(".json")?.to_string();
            let finished = read(dir, &commit).map(|r| r.finished_at).unwrap_or_default();
            Some((finished, commit))
        })
        .collect();
    // Newest first; the same time keeps a stable order.
    records.sort_by(|a, b| b.cmp(a));
    for (finished_rank, (_, commit)) in records.iter().enumerate() {
        if finished_rank < keep || protect.contains(&commit.as_str()) {
            continue;
        }
        let _ = std::fs::remove_file(builds(dir).join(format!("{commit}.json")));
    }
}

/// Points `refs/debaser/last_build` at `tip`, the integration branch tip of the
/// last build debaser finished (or of the one `rollback` restored).
pub fn set_built(repo: &Path, tip: &str) -> bool {
    update_refs(
        repo,
        &[RefUpdate {
            name: refs::built(),
            value: tip.to_string(),
            old: Old::Any,
        }],
    )
}

/// The commit `refs/debaser/last_build` names, or `None`.
pub fn built(repo: &Path) -> Option<String> {
    rev_parse(repo, &refs::built())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;

    fn record(commit: &str, finished_at: &str) -> BuildRecord {
        BuildRecord {
            version: VERSION,
            commit: commit.into(),
            branch: "debaser".into(),
            finished_at: finished_at.into(),
            upstream: RecordUpstream {
                repo: "acme/widget".into(),
                branch: "main".into(),
                commit: "u".repeat(40),
                pin: None,
            },
            patches: vec![RecordPatch {
                source: Source::Pr {
                    repo: "acme/widget".into(),
                    number: 12,
                },
                display: "acme/widget#12".into(),
                description: "podman rewrite support".into(),
                commit: "9".repeat(40),
                pinned: false,
            }],
        }
    }

    #[test]
    fn a_saved_record_reads_back_by_its_tip_in_camel_case() {
        let repo = Repo::new("record-save");
        let dir = repo.dir.join("debaser");
        let r = record(&"a".repeat(40), "2026-12-10T00:00:00.000Z");
        assert_eq!(load(&dir, &r.commit), None);
        save(&dir, &r.commit, &r).unwrap();
        assert_eq!(load(&dir, &r.commit), Some(r.clone()));
        // An after-build command that committed: the record goes by the tip, the build inside.
        let tip = "d".repeat(40);
        save(&dir, &tip, &r).unwrap();
        assert_eq!(load(&dir, &tip).map(|x| x.commit), Some(r.commit.clone()));
        let text = std::fs::read_to_string(dir.join("builds").join(format!("{}.json", r.commit))).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(raw["finishedAt"], "2026-12-10T00:00:00.000Z");
        assert_eq!(raw["version"], 1);
        assert_eq!(raw["patches"][0]["source"]["kind"], "pr");
        assert_eq!(r.patches[0].spelling(), "acme/widget#12");
        // A record of another version is no record to publish.
        let newer = BuildRecord {
            version: VERSION + 1,
            ..r.clone()
        };
        save(&dir, &tip, &newer).unwrap();
        assert_eq!(load(&dir, &tip), None);
    }

    #[test]
    fn pruning_keeps_the_newest_and_the_protected_records() {
        let repo = Repo::new("record-prune");
        let dir = repo.dir.join("debaser");
        let commits: Vec<String> = (0..14).map(|i| format!("{i:040x}")).collect();
        for (i, c) in commits.iter().enumerate() {
            save(&dir, c, &record(c, &format!("2026-12-10T00:00:{i:02}.000Z"))).unwrap();
        }
        // The oldest is protected (say, the build rollback restored).
        prune(&dir, 10, &[&commits[0]]);
        let mut left: Vec<String> = std::fs::read_dir(dir.join("builds"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().trim_end_matches(".json").to_string())
            .collect();
        left.sort();
        let mut want: Vec<String> = commits[4..].to_vec();
        want.push(commits[0].clone());
        want.sort();
        assert_eq!(left, want);
        // Nothing to prune in a directory without records.
        prune(&repo.dir.join("nowhere"), 10, &[]);
    }

    #[test]
    fn the_built_ref_names_the_last_finished_build() {
        let repo = Repo::new("record-built");
        repo.write("a.txt", "a\n");
        repo.run(&["add", "."]);
        repo.run(&["commit", "-q", "-m", "one"]);
        let one = repo.run(&["rev-parse", "HEAD"]);
        assert_eq!(built(&repo.dir), None);
        assert!(set_built(&repo.dir, &one));
        assert_eq!(built(&repo.dir), Some(one.clone()));
        assert_eq!(repo.run(&["rev-parse", "refs/debaser/last_build"]), one);
    }
}
