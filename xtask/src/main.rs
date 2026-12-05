//! Developer and release tooling for debaser. Never shipped.
//!
//! Run it as `cargo xtask <command>` (the alias lives in `.cargo/config.toml`).

mod inventory;
mod lint;
mod parity;
mod release;
mod schema;
mod size_check;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask <command> [args]

commands:
  schema       [--check] | check-guide: generate or check the published JSON Schemas,
               or read the guide's recipe examples with the debaser loader
  size-check   <binary> [--limit-mb 10]: fail when a binary is over the size limit
  inventory    check: the test inventory and behavior contract
  lint         check the output, input and dependency boundaries (FR-021, FR-022, FR-024)
  parity       record (--reference <binary> | --v2) [--filter <id>]: record expected parity results
  release      parse-tag | matches-tag | is-prerelease | compare | is-newer | asset-name | sums | render:
               the release helpers of the release and channel workflows
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    };
    let result = match command.as_str() {
        "size-check" => size_check::run(rest),
        "inventory" => inventory::run(rest),
        "lint" => lint::run(rest),
        "parity" => parity::run(rest),
        "schema" => schema::run(rest),
        "release" => {
            let code = release::main(rest, &mut std::io::stdout(), &mut std::io::stderr());
            return ExitCode::from(code);
        }
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            Ok(())
        }
        other => Err(format!("unknown xtask command: {other}\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{}", message.trim_end());
            ExitCode::FAILURE
        }
    }
}

/// The repository root, independent of the directory cargo was started in.
pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives one level below the repository root")
        .to_path_buf()
}
