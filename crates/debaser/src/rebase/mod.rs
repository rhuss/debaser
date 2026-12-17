//! Rebasing own branches onto upstream (port of `src/rebase/`): which
//! branches to rebase, rebasing one, and pushing them.

pub mod cut;
pub mod fix_block;
pub mod fixes;
pub mod origin_copy;
pub mod own_block;
pub mod push;
// `rebase/rebase.rs` mirrors `src/rebase/rebase.ts` (tasks.md path conventions).
#[allow(clippy::module_inception)]
pub mod rebase;
pub mod select;
