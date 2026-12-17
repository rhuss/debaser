//! `debaser export` (spec 014, FR-009 to FR-015; contracts/cli.md): the
//! patch list as one shared file, on stdout or written to `--output`.

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Exit, Result};
use crate::core::json::{to_pretty, write_atomic};
use crate::core::paths::resolve;
use crate::share::export::export;

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    let (shared, warnings) = export(ctx)?;
    for w in &warnings {
        ctx.progress(&format!("warning: {w}"));
    }
    let text = to_pretty(&shared);
    let Some(file) = &o.output else {
        return Ok(Outcome::new(Exit::Ok, text.lines().map(String::from).collect()));
    };
    write_atomic(&resolve(&ctx.cwd, std::path::Path::new(file)), text.as_bytes())?;
    let n = shared.patches.len();
    Ok(Outcome::new(
        Exit::Ok,
        vec![format!(
            "exported {n} {} to {file}",
            if n == 1 { "patch" } else { "patches" }
        )],
    ))
}
