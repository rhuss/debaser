//! Sets `DEBASER_VERSION`, what `debaser --version` prints: the package
//! version, and for a development version (`0.2.1-dev`) the commit it was
//! built from as build metadata (`0.2.1-dev+5274919`, `.dirty` when the
//! crate's sources differ from that commit). A release version prints as it
//! is, so the release checks keep comparing it with the tag. Without git (a
//! source archive) a development version prints without the commit.
//!
//! It also sets `DEBASER_DATE`, the date of the commit the binary was built
//! from (`2026-12-12`; for a release, the tagged commit), which
//! `debaser --version --verbose` prints. It is empty without git.
//!
//! And it sets `DEBASER_BUILT`, when this script last ran, which is when the
//! crate's sources were last compiled, in UTC (`2026-12-14 15:42:07`), which
//! `debaser --version --verbose` prints too. `SOURCE_DATE_EPOCH`, when set,
//! takes the place of the current time, so a build can still be reproduced.

use std::path::Path;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `SOURCE_DATE_EPOCH` when set, otherwise now, as `YYYY-MM-DD HH:MM:SS` in UTC.
fn build_time() -> String {
    let secs = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        });
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Days since 1970-01-01 to a calendar date (Howard Hinnant's civil_from_days).
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// The files whose changes make a build `.dirty`, relative to this crate;
/// changing any of them also runs this script again.
const SOURCES: [&str; 5] = ["src", "build.rs", "Cargo.toml", "../../Cargo.toml", "../../Cargo.lock"];

fn main() {
    let version = env!("CARGO_PKG_VERSION");
    let mut shown = version.to_string();
    for path in SOURCES {
        println!("cargo:rerun-if-changed={path}");
    }
    let dev = version.split('+').next().unwrap_or("").contains("-dev");
    // An empty answer counts as none: a version must never end in a bare `+`.
    let commit = if dev {
        git(&["rev-parse", "--short=7", "HEAD"]).filter(|c| !c.is_empty())
    } else {
        None
    };
    let date = git(&["log", "-1", "--format=%cs", "HEAD"]).filter(|d| !d.is_empty());
    if (date.is_none() || (dev && commit.is_none())) && git(&["rev-parse", "--git-dir"]).is_some() {
        // Inside a repository git should have named the commit and its date;
        // when it did not (seen when two builds of this crate ran it at once),
        // a path that never exists makes cargo run this script again on the
        // next build instead of keeping the version without them.
        println!("cargo:rerun-if-changed=.debaser-version-retry");
    }
    if commit.is_some() || date.is_some() {
        // A new commit changes HEAD (a detached checkout) or the branch it names.
        // Only files that exist are watched: cargo counts a missing file as
        // always changed, so a repository without packed-refs (most fresh
        // clones) would rerun this script and rebuild debaser on every build.
        for name in ["HEAD", "packed-refs"] {
            if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", name])
                && Path::new(&path).exists()
            {
                println!("cargo:rerun-if-changed={path}");
            }
        }
        if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"])
            && let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", &branch])
            && Path::new(&path).exists()
        {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    if let Some(commit) = commit {
        // --no-optional-locks: never refresh the index from a build script,
        // which may run next to another build of this crate.
        let mut args = vec!["--no-optional-locks", "status", "--porcelain", "--"];
        args.extend(SOURCES);
        let dirty = git(&args).is_some_and(|s| !s.is_empty());
        shown = format!("{version}+{commit}{}", if dirty { ".dirty" } else { "" });
    }
    println!("cargo:rustc-env=DEBASER_VERSION={shown}");
    println!("cargo:rustc-env=DEBASER_DATE={}", date.unwrap_or_default());
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    println!("cargo:rustc-env=DEBASER_BUILT={}", build_time());
}
