//! The build manifest (port of `src/report/manifest.ts`; data-model.md
//! "Manifest"): what a project can stamp into its build (FR-045).
//!
//! `manifest.json` has format v2. The environment steps get keeps its 0.1.2
//! values: `DEBASER_PATCHES` is still 0.1.2's patch array.

use serde::Serialize;

use crate::core::context::Context;
use crate::core::errors::Result;
use crate::core::json::{to_compact, write_json_atomic};
use crate::core::patchlist::{Source, UpstreamPin};
use crate::core::paths::{Env, Paths};
use crate::core::runstate::{RunState, SubstitutedCommit};
use crate::git::git::head;
use crate::git::remotes::{push_url, without_credentials};
use std::path::Path;

/// The manifest format this debaser writes.
pub const VERSION: u64 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManifestUpstream {
    pub repo: String,
    pub branch: String,
    /// The commit the build was made on: the pinned commit when pinned.
    pub commit: String,
    /// The pin, only when the list was pinned (spec 014, FR-007).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<ManifestPin>,
}

/// The pin as the JSON outputs show it (FR-007): `commit`, and `tag` or null.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManifestPin {
    pub commit: String,
    pub tag: Option<String>,
}

impl From<&UpstreamPin> for ManifestPin {
    fn from(p: &UpstreamPin) -> ManifestPin {
        ManifestPin {
            commit: p.commit.clone(),
            tag: p.tag.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManifestPatch {
    pub source: Source,
    pub display: String,
    pub commit: String,
    pub pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub substitution: Option<SubstitutedCommit>,
}

/// A patch as 0.1.2's manifest listed it, for `DEBASER_PATCHES`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct PatchV1<'a> {
    source: &'a Source,
    display: &'a str,
    commit: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pin: Option<&'a str>,
}

/// The build's identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Manifest {
    pub version: u64,
    pub upstream: ManifestUpstream,
    /// The integration commit that was built.
    pub commit: String,
    /// Origin's push URL without credentials, or `None` without origin.
    pub fork_url: Option<String>,
    pub patches: Vec<ManifestPatch>,
    /// The pins of `patches`, for `DEBASER_PATCHES`.
    #[serde(skip)]
    pins: Vec<Option<String>>,
}

/// The manifest of the run's build at `commit`.
pub fn manifest_of(ctx: &Context, run: &RunState, commit: &str) -> Result<Manifest> {
    let list = ctx.list_of()?;
    let merged: Vec<_> = run
        .plan
        .iter()
        .filter(|p| p.skip.is_none() && p.merge.is_some())
        .collect();
    Ok(Manifest {
        version: VERSION,
        upstream: ManifestUpstream {
            repo: list.upstream.repo.clone(),
            branch: list.upstream.branch.clone(),
            commit: run.upstream.tip.clone(),
            pin: run.upstream.pin.as_ref().map(ManifestPin::from),
        },
        commit: commit.to_string(),
        fork_url: push_url(ctx.snapshot()?, "origin").map(|u| without_credentials(&u)),
        patches: merged
            .iter()
            .map(|p| ManifestPatch {
                source: p.source.clone(),
                display: p.display.clone(),
                commit: p.commit.clone().unwrap_or_default(),
                pinned: p.pin.is_some(),
                substitution: p.substituted_commit(),
            })
            .collect(),
        pins: merged.iter().map(|p| p.pin.clone()).collect(),
    })
}

/// The environment a step gets from the manifest at `path`.
pub fn manifest_env(m: &Manifest, path: &Path) -> Env {
    let patches: Vec<PatchV1> = m
        .patches
        .iter()
        .zip(&m.pins)
        .map(|(p, pin)| PatchV1 {
            source: &p.source,
            display: &p.display,
            commit: &p.commit,
            pin: pin.as_deref(),
        })
        .collect();
    Env::from([
        ("DEBASER_PATCHES".to_string(), to_compact(&patches)),
        ("DEBASER_FORK_URL".to_string(), m.fork_url.clone().unwrap_or_default()),
        ("DEBASER_COMMIT".to_string(), m.commit.clone()),
        ("DEBASER_MANIFEST".to_string(), path.display().to_string()),
    ])
}

/// Writes `manifest.json` (atomically) and returns the environment steps get.
pub fn write_manifest(ctx: &Context, run: &RunState, commit: &str) -> Result<Env> {
    let m = manifest_of(ctx, run, commit)?;
    let path = Paths::new(&ctx.dir).manifest();
    std::fs::create_dir_all(&ctx.dir)?;
    write_json_atomic(&path, &m)?;
    Ok(manifest_env(&m, &path))
}

/// The step environment for `tree`: the context's, with the manifest's for
/// `tree`'s commit standing in for the integration commit.
pub fn step_env(ctx: &Context, run: &RunState, tree: &Path) -> Result<Env> {
    let m = manifest_of(ctx, run, &head(tree)?)?;
    let mut env = ctx.env.clone();
    env.extend(manifest_env(&m, &Paths::new(&ctx.dir).manifest()));
    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::Output;
    use crate::core::patchlist::{Upstream, create};
    use crate::core::runstate::{Phase, PlannedPatch, Skip, Start, UpstreamTip};
    use crate::git::git::tests::Repo;
    use crate::timings::Command;

    fn planned(
        source: Source,
        display: &str,
        pin: Option<&str>,
        skip: Option<Skip>,
        merge: Option<&str>,
    ) -> PlannedPatch {
        PlannedPatch {
            substitution: None,
            source,
            display: display.into(),
            description: String::new(),
            commit: Some(format!("{display}-commit")),
            r#ref: "ref".into(),
            pr_link: None,
            pr_body: None,
            pr_state: None,
            pin: pin.map(String::from),
            acceptance: None,
            skip,
            merge: merge.map(String::from),
            older: None,
            replaced: None,
            held: None,
            divergence: None,
        }
    }

    #[test]
    fn the_fork_url_in_the_manifest_carries_no_credentials() {
        use crate::git::remotes::without_credentials;
        assert_eq!(
            without_credentials("https://x-access-token:ghp_abc@github.com/me/widget.git"),
            "https://github.com/me/widget.git"
        );
        assert_eq!(
            without_credentials("https://me@github.com/me/widget.git"),
            "https://github.com/me/widget.git"
        );
        assert_eq!(
            without_credentials("git@github.com:me/widget.git"),
            "git@github.com:me/widget.git"
        );
        assert_eq!(without_credentials("/tmp/fork.git"), "/tmp/fork.git");
        // 0.1.2's `null` (no origin) is `fork_url: null` without a URL to clean.
    }

    #[test]
    fn the_manifest_lists_the_merged_patches_and_origin_without_credentials() {
        let repo = Repo::new("manifest");
        repo.run(&["commit", "-q", "--allow-empty", "-m", "base"]);
        repo.run(&["remote", "add", "origin", "https://me:secret@github.com/me/widget.git"]);
        let dir = repo.dir.join(".git/debaser");
        let mut ctx = Context::new(
            repo.dir.clone(),
            dir.clone(),
            Env::from([("HOME".to_string(), "/home/me".to_string())]),
            Output::capture().0,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: false,
            }),
        );
        ctx.list = Some(create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        }));
        let mut run = RunState::new(
            Command::Build,
            "2026-12-03T10:00:00.000Z".into(),
            Start::default(),
            UpstreamTip {
                r#ref: "refs/remotes/upstream/main".into(),
                tip: "u".repeat(40),
                tracked: None,
                pin: None,
            },
            Phase::Verify {
                step: None,
                attempts: 0,
            },
        );
        let pr = Source::Pr {
            repo: "acme/widget".into(),
            number: 12,
        };
        let branch = Source::Branch { name: "mine".into() };
        run.plan = vec![
            planned(pr, "#12", Some("p1n"), None, Some("m1")),
            planned(branch, "mine", None, None, Some("m2")),
            planned(
                Source::Branch { name: "gone".into() },
                "gone",
                None,
                Some(Skip::Merged),
                None,
            ),
        ];
        let env = write_manifest(&ctx, &run, "c0ffee").unwrap();
        let written = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
        let tip = "u".repeat(40);
        assert_eq!(
            written,
            format!(
                r##"{{
  "version": 2,
  "upstream": {{
    "repo": "acme/widget",
    "branch": "main",
    "commit": "{tip}"
  }},
  "commit": "c0ffee",
  "fork_url": "https://github.com/me/widget.git",
  "patches": [
    {{
      "source": {{
        "kind": "pr",
        "repo": "acme/widget",
        "number": 12
      }},
      "display": "#12",
      "commit": "#12-commit",
      "pinned": true
    }},
    {{
      "source": {{
        "kind": "branch",
        "name": "mine"
      }},
      "display": "mine",
      "commit": "mine-commit",
      "pinned": false
    }}
  ]
}}
"##
            )
        );
        assert_eq!(
            env["DEBASER_PATCHES"],
            r##"[{"source":{"kind":"pr","repo":"acme/widget","number":12},"display":"#12","commit":"#12-commit","pin":"p1n"},{"source":{"kind":"branch","name":"mine"},"display":"mine","commit":"mine-commit"}]"##
        );
        assert_eq!(env["DEBASER_FORK_URL"], "https://github.com/me/widget.git");
        assert_eq!(env["DEBASER_COMMIT"], "c0ffee");
        assert_eq!(env["DEBASER_MANIFEST"], dir.join("manifest.json").display().to_string());

        // A step's environment names the tree's own commit, on top of the context's.
        let step = step_env(&ctx, &run, &repo.dir).unwrap();
        assert_eq!(step["HOME"], "/home/me");
        assert_eq!(step["DEBASER_COMMIT"], repo.run(&["rev-parse", "HEAD"]));
        repo.run(&["remote", "remove", "origin"]);
        // A new command reads the remotes afresh.
        ctx.snapshot = std::sync::OnceLock::new();
        assert_eq!(step_env(&ctx, &run, &repo.dir).unwrap()["DEBASER_FORK_URL"], "");
    }
}
