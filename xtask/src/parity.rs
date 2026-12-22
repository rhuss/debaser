//! `cargo xtask parity record --reference <binary> [--filter <id>]`: records
//! the reference (TypeScript) binary's results for the parity scenarios into
//! `crates/debaser/tests/parity/expected/<id>/<n>.{code,stdout,stderr,pty,screen,report.md,files}`.
//!
//! `cargo xtask parity record --v2 [--filter <id>]` records the Rust binary's
//! results of the scenarios tagged `recipe-format`, `stop-layout`,
//! `propose-note`, `own-block`, `ending` or `attribution` into
//! `tests/parity/expected-v2/<id>/` instead: their full v2 output, which no
//! reference can give (the recipe format of spec 006, the stop layout of spec
//! 007, the propose notes of spec 010, the own-branch block of spec 011, the
//! end of a build of spec 013, the attribution of spec 016).
//!
//! The parity runner (`crates/debaser/tests/parity.rs`) does the work in its
//! record mode, so recording and comparing share one world, one set of masks
//! and one file layout. Recording covers every scenario file, enabled or not;
//! `--filter` narrows it to ids containing the text.

use std::path::{Path, PathBuf};
use std::process::Command;

const USAGE: &str = "usage: cargo xtask parity record (--reference <binary> | --v2) [--filter <id>]\n  --v2 records the Rust binary's output of the recipe-format, stop-layout, propose-note, own-block, ending and attribution scenarios into expected-v2/";

#[derive(Debug, PartialEq, Eq)]
struct Plan {
    /// The TypeScript binary, or `None` to record the Rust binary's v2 output.
    reference: Option<PathBuf>,
    filter: Option<String>,
}

fn plan(args: &[String], cwd: &Path) -> Result<Plan, String> {
    let Some((command, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    if command != "record" {
        return Err(format!("unknown parity command {command}\n{USAGE}"));
    }
    let (mut reference, mut filter, mut v2) = (None, None, false);
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| it.next().cloned())
                .ok_or(format!("{name} needs a value\n{USAGE}"))
        };
        match name {
            "--v2" if inline.is_none() => v2 = true,
            "--reference" => reference = Some(value()?),
            "--filter" => filter = Some(value()?),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    let reference = match (reference, v2) {
        (Some(_), true) => return Err(format!("--reference and --v2 exclude each other\n{USAGE}")),
        (None, true) => {
            return Ok(Plan {
                reference: None,
                filter,
            });
        }
        (None, false) => return Err(format!("--reference is required\n{USAGE}")),
        (Some(r), false) => r,
    };
    let path = cwd.join(&reference);
    if !path.is_file() {
        return Err(format!("{reference}: no such file (a debaser 0.1.x binary)"));
    }
    Ok(Plan {
        reference: Some(path),
        filter,
    })
}

/// The cargo arguments and environment that run the record mode.
fn command(plan: &Plan) -> (Vec<String>, Vec<(String, String)>) {
    // parity belongs to the slow test tier (feature slow-tests).
    let mut args: Vec<String> = [
        "test",
        "--package",
        "debaser",
        "--features",
        "slow-tests",
        "--test",
        "parity",
        "--",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.extend(plan.filter.clone());
    let env = match &plan.reference {
        Some(reference) => vec![
            ("DEBASER_PARITY_RECORD".to_string(), "1".to_string()),
            ("DEBASER_PARITY_REFERENCE".to_string(), reference.display().to_string()),
        ],
        None => vec![("DEBASER_PARITY_RECORD_V2".to_string(), "1".to_string())],
    };
    (args, env)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let plan = plan(args, &cwd)?;
    let (args, env) = command(&plan);
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .args(&args)
        .envs(env)
        .current_dir(crate::repo_root())
        .status()
        .map_err(|e| format!("cargo: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("parity record failed".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn cwd() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    #[test]
    fn record_needs_an_existing_reference() {
        let err = plan(&args(&["record"]), &cwd()).unwrap_err();
        assert!(err.starts_with("--reference is required"), "{err}");
        let err = plan(&args(&["record", "--reference", "nope/debaser"]), &cwd()).unwrap_err();
        assert_eq!(err, "nope/debaser: no such file (a debaser 0.1.x binary)");
        assert!(plan(&args(&[]), &cwd()).unwrap_err().starts_with("usage:"));
        assert!(
            plan(&args(&["replay"]), &cwd())
                .unwrap_err()
                .starts_with("unknown parity command replay")
        );
        let err = plan(&args(&["record", "--reference", "Cargo.toml", "--all"]), &cwd()).unwrap_err();
        assert!(err.starts_with("unknown option --all"), "{err}");
    }

    #[test]
    fn record_runs_the_parity_binary_in_record_mode() {
        let p = plan(&args(&["record", "--reference=Cargo.toml", "--filter", "cli-"]), &cwd()).unwrap();
        assert_eq!(
            p,
            Plan {
                reference: Some(cwd().join("Cargo.toml")),
                filter: Some("cli-".into())
            }
        );
        let (cargo_args, env) = command(&p);
        assert_eq!(
            cargo_args,
            args(&[
                "test",
                "--package",
                "debaser",
                "--features",
                "slow-tests",
                "--test",
                "parity",
                "--",
                "cli-"
            ])
        );
        assert_eq!(env[0], ("DEBASER_PARITY_RECORD".to_string(), "1".to_string()));
        assert_eq!(env[1].1, cwd().join("Cargo.toml").display().to_string());
    }

    #[test]
    fn record_v2_runs_the_rust_binary_into_expected_v2() {
        let p = plan(&args(&["record", "--v2", "--filter", "recipe-"]), &cwd()).unwrap();
        assert_eq!(
            p,
            Plan {
                reference: None,
                filter: Some("recipe-".into())
            }
        );
        assert_eq!(
            command(&p).1,
            [("DEBASER_PARITY_RECORD_V2".to_string(), "1".to_string())]
        );
        let err = plan(&args(&["record", "--v2", "--reference", "Cargo.toml"]), &cwd()).unwrap_err();
        assert!(err.starts_with("--reference and --v2 exclude each other"), "{err}");
    }

    #[test]
    fn record_v2_records_stop_layout_scenarios_by_id() {
        let p = plan(&args(&["record", "--v2", "--filter=stop-conflict-continue"]), &cwd()).unwrap();
        let (cargo_args, env) = command(&p);
        assert_eq!(
            cargo_args,
            args(&[
                "test",
                "--package",
                "debaser",
                "--features",
                "slow-tests",
                "--test",
                "parity",
                "--",
                "stop-conflict-continue"
            ])
        );
        assert_eq!(env, [("DEBASER_PARITY_RECORD_V2".to_string(), "1".to_string())]);
        assert!(USAGE.contains("stop-layout"), "{USAGE}");
        assert!(USAGE.contains("attribution"), "{USAGE}");
    }

    #[test]
    fn without_a_filter_every_scenario_is_recorded() {
        let p = plan(&args(&["record", "--reference", "Cargo.toml"]), &cwd()).unwrap();
        assert_eq!(command(&p).0.last().map(String::as_str), Some("--"));
    }
}
