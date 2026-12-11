//! `cargo xtask release <command>`: the release helpers the release and
//! channel workflows call (contracts/release.md, research R19). Port of the
//! command line of `scripts/release/version.ts` and `render.ts`.

pub mod render;
pub mod version;

// Slow tier: these tests run guard.sh, which runs cargo itself.
#[cfg(all(test, feature = "slow-tests"))]
mod guard;

use std::cmp::Ordering;
use std::io::Write;
use std::path::Path;

use version::{Target, asset_name, compare_versions, is_prerelease, parse_tag, quoted, sums_for, version_matches_tag};

const USAGE: &str = "usage: cargo xtask release <command>

  parse-tag <tag>                 print the version, or fail on a malformed tag
  matches-tag <tag> <version>     print true when the tag carries exactly that version
  is-prerelease <version>         print true or false
  compare <a> <b>                 print -1, 0 or 1
  is-newer <candidate> <served>   exit 0 when candidate > served, 1 when not,
                                  and 2 when a version cannot be parsed
  asset-name <version> <os> <arch>
  sums <dir> <version>            print SHA256SUMS for the four assets in dir
  render --version <v> --sums <dir|file> --out <dir> [--arch amd64|arm64]
                                  render the Homebrew, AUR and RPM packaging files";

/// Runs one release command, writing to `out` and `err`; the exit code.
/// Failures print `release: <message>` and exit 1; usage errors exit 2.
pub fn main(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    match command(args, out, err) {
        Ok(code) => code,
        Err(message) => {
            let _ = writeln!(err, "release: {}", message.trim_end());
            1
        }
    }
}

fn command(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> Result<u8, String> {
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let mut print = |text: &str| writeln!(out, "{text}").map_err(|e| e.to_string());
    match arg(0) {
        "parse-tag" => print(&parse_tag(arg(1))?)?,
        "matches-tag" => print(&version_matches_tag(arg(1), arg(2)).to_string())?,
        "is-prerelease" => print(&is_prerelease(arg(1)).to_string())?,
        "compare" => print(match compare_versions(arg(1), arg(2))? {
            Ordering::Less => "-1",
            Ordering::Equal => "0",
            Ordering::Greater => "1",
        })?,
        "is-newer" => {
            // 0: candidate is newer, 1: not newer, 2: a version could not be
            // parsed. The channels must not read a parse error as "not newer"
            // and skip a channel silently, so the cases have distinct codes.
            return Ok(match compare_versions(arg(1), arg(2)) {
                Ok(Ordering::Greater) => 0,
                Ok(_) => 1,
                Err(message) => {
                    let _ = writeln!(err, "release: {message}");
                    2
                }
            });
        }
        "asset-name" => {
            let os = match arg(2) {
                "linux" => "linux",
                "darwin" => "darwin",
                other => return Err(format!("unsupported os {}", quoted(other))),
            };
            let arch = match arg(3) {
                "amd64" => "amd64",
                "arm64" => "arm64",
                other => return Err(format!("unsupported arch {}", quoted(other))),
            };
            print(&asset_name(arg(1), Target { os, arch })?)?;
        }
        "sums" => {
            let (dir, version) = (arg(1), arg(2));
            if dir.is_empty() || version.is_empty() {
                return Err("sums needs <dir> and <version>".into());
            }
            write!(out, "{}", sums_for(version, Path::new(dir))?).map_err(|e| e.to_string())?;
        }
        "render" => {
            let rest = &args[1..];
            if rest.iter().any(|a| a == "--help" || a == "-h") {
                print(render::USAGE)?;
                return Ok(0);
            }
            for path in render::run(rest, &crate::repo_root())? {
                let _ = writeln!(err, "rendered {}", path.display());
            }
        }
        other => {
            let unknown = if other.is_empty() {
                String::new()
            } else {
                format!("unknown command {}\n\n", quoted(other))
            };
            let _ = writeln!(err, "{unknown}{USAGE}");
            return Ok(2);
        }
    }
    Ok(0)
}

/// A fresh, empty directory below the system temporary directory.
#[cfg(test)]
pub(crate) fn temp_dir(prefix: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "{prefix}{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[derive(Debug, PartialEq)]
    struct Ran {
        code: u8,
        out: String,
        err: String,
    }

    /// Runs the command line exactly as the workflows do, so argument order,
    /// stdout and exit codes are tested, not only the functions behind them.
    fn release(args: &[&str]) -> Ran {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = main(&args, &mut out, &mut err);
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    #[test]
    fn parse_tag_prints_the_version_and_refuses_a_malformed_tag() {
        assert_eq!(
            release(&["parse-tag", "v1.2.3"]),
            Ran {
                code: 0,
                out: "1.2.3\n".into(),
                err: String::new()
            }
        );
        assert_ne!(release(&["parse-tag", "1.2.3"]).code, 0);
    }

    #[test]
    fn matches_tag_prints_true_only_for_a_tag_carrying_the_given_version() {
        assert_eq!(release(&["matches-tag", "v1.2.3", "1.2.3"]).out, "true\n");
        assert_eq!(release(&["matches-tag", "v1.2.3", "1.2.4"]).out, "false\n");
        assert_eq!(release(&["matches-tag", "1.2.3", "1.2.3"]).out, "false\n");
    }

    #[test]
    fn is_prerelease_prints_true_or_false() {
        assert_eq!(release(&["is-prerelease", "1.2.3"]).out, "false\n");
        assert_eq!(release(&["is-prerelease", "1.2.3-rc.1"]).out, "true\n");
    }

    #[test]
    fn is_newer_distinguishes_newer_not_newer_and_an_unparseable_version() {
        assert_eq!(release(&["is-newer", "0.2.0", "0.1.0"]).code, 0);
        assert_eq!(release(&["is-newer", "0.1.0", "0.2.0"]).code, 1);
        let broken = release(&["is-newer", "0.2.0", "not-a-version"]);
        assert_eq!(broken.code, 2);
        assert!(broken.err.contains("semantic version"), "{}", broken.err);
    }

    #[test]
    fn asset_name_builds_a_contract_name_and_refuses_an_unknown_platform() {
        assert_eq!(
            release(&["asset-name", "1.2.3", "linux", "arm64"]).out,
            "debaser-1.2.3-linux-arm64\n"
        );
        assert_ne!(release(&["asset-name", "1.2.3", "windows", "amd64"]).code, 0);
    }

    #[test]
    fn sums_prints_a_checksum_line_for_each_of_the_four_assets() {
        let dir = temp_dir("debaser-cli-sums-");
        for name in [
            "debaser-1.2.3-linux-amd64",
            "debaser-1.2.3-linux-arm64",
            "debaser-1.2.3-darwin-arm64",
            "debaser-1.2.3-darwin-amd64",
        ] {
            fs::write(dir.join(name), format!("{name}\n")).unwrap();
        }
        let result = release(&["sums", dir.to_str().unwrap(), "1.2.3"]);
        assert_eq!(result.code, 0, "{}", result.err);
        assert_eq!(result.out.trim_end().split('\n').count(), 4);
        assert!(result.out.contains("  debaser-1.2.3-linux-amd64\n"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unknown_command_prints_the_usage_and_exits_2() {
        let result = release(&["publish"]);
        assert_eq!(result.code, 2);
        assert!(
            result
                .err
                .starts_with("unknown command \"publish\"\n\nusage: cargo xtask release")
        );
    }
}
