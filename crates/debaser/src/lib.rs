//! debaser keeps a patched build of an upstream project current.
//!
//! The modules mirror the TypeScript tree one to one (plan.md, "Source Code").

pub mod ask;
pub mod cli;
pub mod core;
pub mod git;
pub mod github;
pub mod harness;
pub mod live;
pub mod plugins;
pub mod proc;
pub mod publish;
pub mod rebase;
pub mod recipes;
pub mod report;
pub mod run;
#[cfg(feature = "schema")]
pub mod schemas;
pub mod share;
pub mod steps;
pub mod timings;
pub mod views;
