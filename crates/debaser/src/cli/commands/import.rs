//! `debaser import <file>` (spec 014, FR-016 to FR-023; contracts/cli.md):
//! runs without a repository, so `cli/main.rs` calls it before loading one.
//! It prints what `share::import` did and the commands to run next.

use serde_json::json;

use crate::ask::Asker;
use crate::cli::args::Options;
use crate::cli::outcome::Outcome;
use crate::core::errors::{Error, Exit, Result};
use crate::core::paths::Env;
use crate::share::import::{ImportArgs, import};

pub fn run(o: &Options, dir: Option<&str>, cwd: &std::path::Path, env: &Env, asker: &dyn Asker) -> Result<Outcome> {
    let Some(file) = o.positionals.first() else {
        return Err(Error::Usage(
            "import needs the shared file: debaser import <file>".into(),
        ));
    };
    let done = import(
        &ImportArgs {
            file: file.clone(),
            into: o.into.clone(),
            branch: o.branch.clone(),
            yes: o.yes,
            dir: dir.map(String::from),
            cwd: cwd.to_path_buf(),
            env: env.clone(),
        },
        asker,
    )?;
    let n = done.patches;
    let base = match &done.pin {
        Some(pin) => format!("pinned at {}", pin.named()),
        None => format!("following {}", done.upstream_branch),
    };
    let mut lines = vec![
        format!(
            "imported {n} {} for {}, {base}",
            if n == 1 { "patch" } else { "patches" },
            done.repo
        ),
        "next:".to_string(),
    ];
    lines.extend(done.next.iter().map(|c| format!("  {c}")));
    Ok(Outcome {
        json: Some(json!({
            "directory": done.directory.display().to_string(),
            "cloned": done.cloned,
            "patches": n,
            "pin": done.pin.as_ref().map(|p| json!({ "commit": p.commit, "tag": p.tag })),
            "next": done.next,
        })),
        ..Outcome::new(Exit::Ok, lines)
    })
}
