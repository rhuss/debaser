//! The adapters by name (port of `src/plugins/harness/registry.ts`).

use super::HarnessAdapter;
use super::claude::CLAUDE;
use super::codex::CODEX;
use super::opencode::OPENCODE;
use super::pi::PI;
use super::plain::PLAIN;

/// Every adapter, in 0.1.2's order.
static ADAPTERS: [&HarnessAdapter; 5] = [&CLAUDE, &CODEX, &PI, &OPENCODE, &PLAIN];

/// The adapter whose kind is `name`.
pub fn get(name: &str) -> Option<&'static HarnessAdapter> {
    ADAPTERS.iter().copied().find(|a| a.kind().as_str() == name)
}

/// The adapter names: claude, codex, pi, opencode, plain.
pub fn names() -> Vec<&'static str> {
    ADAPTERS.iter().map(|a| a.kind().as_str()).collect()
}
