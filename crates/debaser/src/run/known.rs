//! Where each live patch was last fetched to, without fetching (port of
//! `src/run/known.ts`).

use crate::core::context::Context;
use crate::core::errors::Result;
use crate::core::patchlist::Source;
use crate::git::query::RepoSnapshot;
use crate::plugins::sources::parse::{display, private_ref};

/// A live patch's display name and the ref or commit it was last fetched to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub display: String,
    pub r#ref: Option<String>,
}

/// The pin, an own branch's local copy (else origin's), or a PR's or fork
/// branch's private ref, for each live patch.
pub fn known_commits(ctx: &Context, snap: &RepoSnapshot) -> Result<Vec<Known>> {
    Ok(ctx
        .list_of()?
        .patches
        .iter()
        .map(|p| {
            let source = p.effective_source();
            let r#ref = match (&p.pin, source.as_ref()) {
                (Some(pin), _) => Some(pin.clone()),
                (None, Source::Branch { name }) => Some(if snap.branch_exists(name) {
                    format!("refs/heads/{name}")
                } else if p.substitution.is_some() && !crate::git::remotes::origin_tracks_fork(snap) {
                    crate::git::refs::fork(name)
                } else {
                    format!("refs/remotes/origin/{name}")
                }),
                (None, s) => private_ref(s),
            };
            Known {
                display: display(&p.source),
                r#ref,
            }
        })
        .collect())
}
