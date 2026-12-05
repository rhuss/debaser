//! Shared support for the integration tests and the parity runner
//! (contracts/parity.md): the test world, the pseudo-terminal, the masks,
//! scenario files and readable diffs.
//!
//! Each test binary includes this module with `mod support;` and uses only
//! part of it, so unused items are expected. The unit tests of these modules
//! run in the `integration` test binary; `parity` uses no libtest harness.
#![allow(dead_code)]

pub mod diff;
pub mod mask;
pub mod pty;
pub mod scenario;
pub mod world;
