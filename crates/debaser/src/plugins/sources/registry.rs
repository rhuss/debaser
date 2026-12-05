//! The source kinds (port of `src/plugins/sources/registry.ts`).
//!
//! TypeScript keeps one object per kind in a map. Here the kinds are the
//! variants of [`Source`](super::Source) and [`parse`](super::parse) matches on
//! them; this module keeps the parse order.

use super::{ParseContext, Source, branch, fork_branch, pr};

/// One kind's parser: an `add` argument to a source, or `None`.
pub type Parser = fn(&str, &ParseContext) -> Option<Source>;

/// In parse order: the most specific forms first, a plain branch name last.
pub const KINDS: [(&str, Parser); 3] = [
    (pr::KIND, pr::parse),
    (fork_branch::KIND, |text, _| fork_branch::parse(text)),
    (branch::KIND, |text, _| branch::parse(text)),
];

/// The kinds' names, in parse order.
pub fn names() -> Vec<&'static str> {
    KINDS.iter().map(|(name, _)| *name).collect()
}

/// The kind of a source.
pub fn kind_of(s: &Source) -> &'static str {
    match s {
        Source::Branch { .. } => branch::KIND,
        Source::Pr { .. } => pr::KIND,
        Source::ForkBranch { .. } => fork_branch::KIND,
    }
}
