//! Sharing a patch list (spec 014, research R7 to R10): the portable file
//! `debaser export` writes and `debaser import` reads, the public URLs it
//! holds, and the two commands' work. Every function here returns data; the
//! commands in `cli/commands/` print.

pub mod credentials;
pub mod export;
pub mod format;
pub mod import;
pub mod local_paths;
pub mod urls;
