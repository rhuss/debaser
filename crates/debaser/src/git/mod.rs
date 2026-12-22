//! Every git helper (port of `src/git/`). git always runs as a child process.

pub mod cherry;
// `git/git.rs` mirrors `src/git/git.ts` (tasks.md path conventions).
#[allow(clippy::module_inception)]
pub mod git;
pub mod merge;
pub mod query;
pub mod rebase;
pub mod refs;
pub mod remotes;
pub mod snapshot;
pub mod upstream;
pub mod worktree;
