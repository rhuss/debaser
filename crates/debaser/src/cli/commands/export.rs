//! `debaser export` (spec 014, FR-009 to FR-015; contracts/cli.md): the
//! patch list as one shared file, on stdout or written to `--output`.

use std::path::{Path, PathBuf};

use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result};
use crate::core::json::{to_pretty, write_atomic};
use crate::core::paths::{Paths, resolve};
use crate::share::export::export;

pub fn run(ctx: &mut Context, o: &Options) -> Result<Outcome> {
    // `--output` is refused before anything is fetched or probed when it
    // names debaser's own state (FR-009): a shared file written over the
    // active patch list would leave this debaser unable to read it back.
    let dest = match &o.output {
        Some(file) => {
            let dest = resolve(&ctx.cwd, Path::new(file));
            refuse_state(ctx, file, &dest)?;
            Some((file.clone(), dest))
        }
        None => None,
    };
    let (shared, warnings) = export(ctx)?;
    for w in &warnings {
        ctx.progress(&format!("warning: {w}"));
    }
    let text = to_pretty(&shared);
    let Some((file, dest)) = dest else {
        return Ok(Outcome::new(Exit::Ok, text.lines().map(String::from).collect()));
    };
    write_atomic(&dest, text.as_bytes())?;
    let n = shared.patches.len();
    Ok(Outcome::new(
        Exit::Ok,
        vec![format!(
            "exported {n} {} to {file}",
            if n == 1 { "patch" } else { "patches" }
        )],
    ))
}

/// The debaser state beside the patch list that `--output` must never
/// overwrite (FR-009): the active list above all, and every other state file
/// and directory with it.
fn state_of(dir: &Path) -> Vec<PathBuf> {
    let p = Paths::new(dir);
    vec![
        p.patch_list(),
        p.local_recipe(),
        p.trust(),
        p.run(),
        p.lock(),
        p.timings(),
        p.manifest(),
        p.published(),
        p.fixes(),
        p.work(),
        p.reports(),
        p.builds(),
    ]
}

/// Refuses a `--output` destination that names debaser's own state, however
/// the destination is spelled: each side is compared as the filesystem
/// resolves it, through `.` and `..` and symlinked ancestors.
fn refuse_state(ctx: &Context, shown: &str, dest: &Path) -> Result<()> {
    for state in state_of(&ctx.dir) {
        if real(dest) == real(&state) {
            return Err(Error::msg(format!(
                "cannot export to {shown}: {} is debaser's own state; export to a separate file instead",
                state.display()
            )));
        }
    }
    Ok(())
}

/// The path as the filesystem names it: `..` and symlinked ancestors
/// resolved, and a missing tail (a destination need not exist yet) kept as
/// it is below the deepest ancestor that does.
fn real(path: &Path) -> PathBuf {
    let mut at = path.to_path_buf();
    let mut tail = PathBuf::new();
    loop {
        match std::fs::canonicalize(&at) {
            Ok(resolved) => {
                return if tail.components().next().is_some() {
                    resolved.join(tail)
                } else {
                    resolved
                };
            }
            Err(_) => match (at.parent(), at.file_name()) {
                (Some(parent), Some(name)) => {
                    tail = PathBuf::from(name).join(tail);
                    at = parent.to_path_buf();
                }
                _ => return path.to_path_buf(),
            },
        }
    }
}
