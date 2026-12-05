//! The live view and the run events every view reads.

pub mod event_log;
pub mod events;
// `live/live.rs` mirrors `src/live/live.ts` (tasks.md path conventions).
#[allow(clippy::module_inception)]
pub mod live;
pub mod render;
pub mod screen;
pub mod state;
pub mod task_view;
pub mod term;
pub mod view;
pub mod width;
