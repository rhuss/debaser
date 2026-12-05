//! Command-line entry point, arguments, usage and output.

pub mod args;
pub mod commands;
pub mod main;
pub mod outcome;
pub mod output;
pub mod usage;

pub use self::main::main;
