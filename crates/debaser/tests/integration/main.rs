//! The integration tests (T074 to T077): the TypeScript integration tests
//! under `tests/integration/` that no parity scenario covers, ported to drive
//! the debaser binary in the test world (`tests/support/world.rs`). Each
//! module ports one TypeScript file; `docs/test-inventory.md` maps every
//! TypeScript test to its Rust test, its parity scenario, or a drop reason.
//!
//! The unit tests of the shared test support (`tests/support/`) run in this
//! binary too, because the `parity` binary has no libtest harness.

#[path = "../support/mod.rs"]
mod support;

mod common;

mod acceptance;
mod build;
mod config;
mod fetch_failures;
mod fetch_stress;
mod handoffs;
mod harness;
mod live;
mod live_parallel_fetch;
mod order;
mod origin_copy;
mod patchlist;
mod pin;
mod propose_merged;
mod publish;
mod push;
mod rebase;
mod recipes;
mod rename;
mod share;
mod status;
mod stop_layout;
mod stops;
mod substitution;
mod tree;

use support::mask::ADDED_USAGE_LINES;

/// The lines the `usage` allowed difference removes are the ones the binary prints.
#[test]
fn the_removed_usage_line_is_the_binarys() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_debaser"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = out.stdout;
    for line in ADDED_USAGE_LINES {
        assert!(
            text.windows(line.len()).any(|w| w == line),
            "{:?} not in\n{}",
            String::from_utf8_lossy(line),
            String::from_utf8_lossy(&text)
        );
    }
}
