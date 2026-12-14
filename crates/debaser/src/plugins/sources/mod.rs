//! Patch sources: where a patch comes from and how it is fetched (port of
//! `src/plugins/sources/`, contracts/plugins.md).
//!
//! `types.ts` lives here. The [`Source`] enum itself is defined with the patch
//! list (`core::patchlist`), which stores it; each kind's behavior is in its own
//! module ([`pr`], [`fork_branch`], [`branch`]) and [`parse`] dispatches on the kind.

use std::path::Path;

pub use crate::core::patchlist::Source;
use crate::core::paths::Env;
use crate::git::query::RepoSnapshot;
pub use crate::github::gh::PrState;
use crate::proc::Canceller;

pub mod branch;
pub mod fork_branch;
pub mod github;
pub mod parse;
pub mod pr;
pub mod registry;

/// What parsing an `add` argument needs: the upstream repository, for bare PR numbers.
#[derive(Debug, Clone, Copy)]
pub struct ParseContext<'a> {
    pub upstream_repo: &'a str,
}

/// The upstream a fetch happens against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchUpstream {
    pub repo: String,
    pub remote: String,
    pub branch: String,
    pub tip: String,
}

/// What fetching a source needs: the repository, the environment, the
/// upstream, and the command's snapshot for the remotes (refs are read from
/// git, since fetching changes them).
#[derive(Debug, Clone, Copy)]
pub struct FetchContext<'a> {
    pub repo: &'a Path,
    pub env: &'a Env,
    pub upstream: &'a FetchUpstream,
    pub snap: &'a RepoSnapshot,
    /// Ends the fetch's gh lookups along with its fetches (R15).
    pub cancel: Option<&'a Canceller>,
}

/// The one `git fetch` a source needs: where from, and the refspec. Sources
/// fetching from the same place can share one fetch (R15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchSpec {
    pub from: String,
    pub refspec: String,
}

/// What gh told about a fetched pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedPr {
    pub state: PrState,
    pub title: String,
    pub merge_commit: Option<String>,
    pub url: String,
    pub body: String,
}

/// A fetched patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedPatch {
    /// The commit to merge.
    pub commit: String,
    /// Where it was fetched to (a private ref, a local branch or origin's copy).
    pub r#ref: String,
    pub pr: Option<FetchedPr>,
    /// Notes for the report: which copy of an own branch was used and why.
    pub notes: Vec<String>,
    /// The local branch is an older copy of the copy fetched; holds the local
    /// commit (spec 008).
    pub older: Option<String>,
    /// The local branch diverged from the copy fetched, and the local branch
    /// is merged: its local-only commits and origin's commit (spec 011).
    pub divergence: Option<crate::core::runstate::Divergence>,
}
