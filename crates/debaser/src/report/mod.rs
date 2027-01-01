//! Reports, results, the build manifest and notes about the merge order.

pub mod handoff;
pub mod manifest;
pub mod order_note;
// `report/report.rs` mirrors `src/report/report.ts` (tasks.md path conventions).
#[allow(clippy::module_inception)]
pub mod report;
pub(crate) mod substitution;
