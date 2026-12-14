//! The release binary's platform check (T118, contracts/release.md), port of
//! `tests/smoke/binary.test.ts`. The release workflow runs it on each runner
//! against the binary it is about to upload:
//!
//! ```text
//! DEBASER_BINARY=target/<triple>/release/debaser \
//! DEBASER_EXPECTED_VERSION=<version> DEBASER_EXPECTED_TARGET=<triple> \
//!   cargo test --test smoke
//! ```
//!
//! - `DEBASER_BINARY`: the binary under test. When it is set, the release
//!   check is on and `DEBASER_EXPECTED_VERSION` is required. Unset, the test
//!   takes `target/release/debaser` when that file is at least as new as the
//!   debug binary cargo built for this test run, and the debug binary
//!   otherwise, so `cargo test --workspace` never checks a stale release build
//!   left in `target/` (a cached CI `target/`, an old local build).
//! - `DEBASER_EXPECTED_VERSION`: `--version` must print exactly this (FR-002).
//! - `DEBASER_EXPECTED_TARGET`: the Rust target triple of the asset. The
//!   runner must be that platform, and the binary's own header must name that
//!   architecture; a Linux binary must be static (User Story 5, scenario 3).
//!
//! The Rust port has no live view worker; the "worker" check of the
//! TypeScript test remains as "no panic or crash line".

#[path = "support/mod.rs"]
mod support;

#[path = "integration/common.rs"]
mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::*;

/// The binary under test (see the module comment).
fn binary() -> PathBuf {
    if let Some(path) = std::env::var_os("DEBASER_BINARY") {
        let path = PathBuf::from(path);
        return if path.is_absolute() {
            path
        } else {
            workspace().join(path)
        };
    }
    let debug = PathBuf::from(env!("CARGO_BIN_EXE_debaser"));
    let release = workspace().join("target/release/debaser");
    let modified = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    match (modified(&release), modified(&debug)) {
        (Some(r), Some(d)) if r >= d => release,
        _ => debug,
    }
}

/// True when the release check is on: the workflow named the binary.
fn release_check() -> bool {
    std::env::var_os("DEBASER_BINARY").is_some()
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `debaser <args>` in the world, with the binary under test.
fn smoke(w: &mut World, args: &[&str]) -> Run {
    run_with(
        w,
        With {
            binary: Some(binary()),
            ..Default::default()
        },
        args,
    )
}

/// `debaser <args>` outside any world, from the workspace root.
fn bare(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(binary())
        .args(args)
        .current_dir(workspace())
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("{}: {e}", binary().display()));
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// A `debaser <version>` line: digits, an optional pre-release and build part.
fn is_version_line(line: &str) -> bool {
    let Some(version) = line.strip_prefix("debaser ").and_then(|v| v.strip_suffix('\n')) else {
        return false;
    };
    let (rest, build) = version.split_once('+').map_or((version, None), |(r, b)| (r, Some(b)));
    let (core, pre) = rest.split_once('-').map_or((rest, None), |(c, p)| (c, Some(p)));
    let tail_ok = |s: Option<&str>| {
        s.is_none_or(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
    };
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && tail_ok(pre)
        && tail_ok(build)
}

/// The operating system and architecture a target triple names, in Rust's
/// `std::env::consts` spelling.
fn platform_of(triple: &str) -> (&'static str, &'static str) {
    let arch = match triple.split('-').next() {
        Some("x86_64") => "x86_64",
        Some("aarch64") => "aarch64",
        other => panic!("unknown architecture in target {triple}: {other:?}"),
    };
    let os = if triple.contains("-apple-darwin") {
        "macos"
    } else if triple.contains("-linux-") {
        "linux"
    } else {
        panic!("unknown operating system in target {triple}")
    };
    (os, arch)
}

/// What an executable's header says: its format, architecture and, for ELF,
/// whether it asks for a dynamic loader.
#[derive(Debug, PartialEq)]
struct Header {
    os: &'static str,
    arch: &'static str,
    dynamic: bool,
}

fn header(bytes: &[u8]) -> Header {
    let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    if bytes.starts_with(b"\x7fELF") {
        assert_eq!(bytes[4], 2, "a 64-bit ELF file");
        assert_eq!(bytes[5], 1, "a little-endian ELF file");
        let arch = match u16_at(18) {
            0x3e => "x86_64",
            0xb7 => "aarch64",
            other => panic!("unknown ELF machine {other:#x}"),
        };
        let (phoff, phentsize, phnum) = (u64_at(32) as usize, u16_at(54) as usize, u16_at(56) as usize);
        // PT_INTERP (3) names the dynamic loader; a static binary has none.
        let dynamic = (0..phnum).any(|i| u32_at(phoff + i * phentsize) == 3);
        return Header {
            os: "linux",
            arch,
            dynamic,
        };
    }
    if bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe]) {
        let arch = match u32_at(4) {
            0x0100_0007 => "x86_64",
            0x0100_000c => "aarch64",
            other => panic!("unknown Mach-O CPU type {other:#x}"),
        };
        return Header {
            os: "macos",
            arch,
            dynamic: true,
        };
    }
    panic!("neither a 64-bit ELF nor a Mach-O executable")
}

/// The text of a terminal recording without its escape sequences (CSI and OSC).
fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.peek() == Some(&'\\')) {
                        if c == '\x1b' {
                            chars.next();
                        }
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[test]
fn version_with_verbose_adds_the_date_of_the_commit_it_was_built_from() {
    let (code, out, err) = bare(&["--version", "--verbose"]);
    assert_eq!(code, 0, "{err}");
    let (first, rest) = out.split_once('\n').unwrap_or((&out, ""));
    assert!(is_version_line(&format!("{first}\n")), "{out:?}");
    // Built in a git checkout (here and in the release workflow), so the date is known.
    let date = rest.lines().next().and_then(|d| d.strip_prefix("date: "));
    let is_date = |d: &str| {
        d.len() == 10
            && d.bytes().enumerate().all(|(i, b)| {
                if i == 4 || i == 7 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
    };
    assert!(date.is_some_and(is_date), "{out:?}");
    // Without --verbose, --version stays one line.
    assert_eq!(bare(&["--version"]).1.lines().count(), 1);
}

#[test]
fn version_with_verbose_adds_the_time_the_binary_was_built_in_utc() {
    let (code, out, err) = bare(&["--version", "--verbose"]);
    assert_eq!(code, 0, "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out:?}");
    let date = lines[1].strip_prefix("date: ").expect("the commit date line");
    let built = lines[2]
        .strip_prefix("built: ")
        .and_then(|b| b.strip_suffix(" UTC"))
        .unwrap_or_else(|| panic!("a `built: <time> UTC` line: {out:?}"));
    let digits = |s: &str, at: &[usize]| {
        s.bytes()
            .enumerate()
            .all(|(i, b)| if at.contains(&i) { true } else { b.is_ascii_digit() })
    };
    assert!(
        built.len() == 19
            && &built[4..5] == "-"
            && &built[7..8] == "-"
            && &built[10..11] == " "
            && &built[13..14] == ":"
            && &built[16..17] == ":"
            && digits(built, &[4, 7, 10, 13, 16]),
        "{built:?}"
    );
    // Not before the commit it was built from, and not in the future: `date`
    // is an oracle independent of the build script's own conversion.
    assert!(built[..10] >= *date, "built {built} before the commit date {date}");
    let now = std::process::Command::new("date")
        .args(["-u", "+%Y-%m-%d %H:%M:%S"])
        .output()
        .expect("date runs");
    let now = String::from_utf8_lossy(&now.stdout).trim().to_string();
    assert!(*built <= *now, "built {built} after now {now}");
}

#[test]
fn the_compiled_binary_prints_its_version_and_usage() {
    let binary = binary();
    assert!(binary.exists(), "{}", binary.display());
    let (code, out, err) = bare(&["--version"]);
    assert_eq!(code, 0, "{err}");
    // A pre-release version carries a hyphen (the tag v0.2.0-rc.1 reports 0.2.0-rc.1).
    assert!(is_version_line(&out), "{out:?}");
    // The release check pins the tag's version: a binary reporting another
    // version must not be published (FR-002). A release run must name it.
    let expected = std::env::var("DEBASER_EXPECTED_VERSION").ok().filter(|v| !v.is_empty());
    if release_check() {
        assert!(
            expected.is_some(),
            "DEBASER_BINARY is set, so DEBASER_EXPECTED_VERSION must be"
        );
    }
    if let Some(expected) = expected {
        assert_eq!(out, format!("debaser {expected}\n"));
    }
    // The release check also pins the platform: a runner label that resolves
    // to the wrong architecture must not produce a mislabeled asset, and the
    // binary itself must be built for the asset's target.
    if let Ok(target) = std::env::var("DEBASER_EXPECTED_TARGET")
        && !target.is_empty()
    {
        let (os, arch) = platform_of(&target);
        assert_eq!(
            (std::env::consts::OS, std::env::consts::ARCH),
            (os, arch),
            "runner for {target}"
        );
        let found = header(&fs::read(&binary).unwrap());
        assert_eq!((found.os, found.arch), (os, arch), "binary header for {target}");
        if os == "linux" {
            assert!(!found.dynamic, "the Linux binary for {target} must be static");
        }
    }
    assert!(bare(&["help"]).1.contains("usage: debaser"));
}

#[test]
fn the_compiled_binary_adds_builds_and_reports_status_in_a_test_world() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &[], Extra::default());
    let added = smoke(&mut w, &["add", "mine", "Mine"]);
    assert_eq!(added.code, 0, "{}", added.all());
    assert_eq!(added.out, "added mine: Mine\n");
    let rebuilt = smoke(&mut w, &["build"]);
    assert_eq!(rebuilt.code, 0, "{}", rebuilt.all());
    assert!(
        rebuilt.out.contains("debaser: built dist/widget-custom"),
        "{}",
        rebuilt.out
    );
    let clone = w.clone.clone();
    assert_eq!(git(&w, &clone, &["branch", "--show-current"]), "debaser");
    let status = smoke(&mut w, &["status", "--json"]);
    assert_eq!(status.code, 0, "{}", status.all());
    let status: serde_json::Value = serde_json::from_str(&status.out).unwrap();
    let shown: Vec<&str> = status["patches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["display"].as_str().unwrap())
        .collect();
    assert_eq!(shown, ["mine"]);
    // The built-in recipes travel inside the binary.
    fs::write(dir_of(&w).join("recipe.toml"), "version = 2\nbase = \"rust-cargo\"\n").unwrap();
    let recipe = smoke(&mut w, &["recipe", "--json"]);
    assert_eq!(recipe.code, 0, "{}", recipe.all());
    let recipe: serde_json::Value = serde_json::from_str(&recipe.out).unwrap();
    let steps: Vec<&str> = recipe["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert!(steps.contains(&"fetch"), "{steps:?}");
    assert!(read(dir_of(&w).join("patches.json")).contains("\"name\": \"mine\""));
}

#[test]
fn a_warm_start_of_the_compiled_binary_takes_under_100_ms() {
    bare(&["--version"]);
    let fastest = (0..3)
        .map(|_| {
            let started = Instant::now();
            bare(&["--version"]);
            started.elapsed()
        })
        .min()
        .unwrap();
    assert!(fastest < Duration::from_millis(100), "{fastest:?}");
}

#[test]
fn the_live_view_starts_from_the_binary_under_a_pseudo_terminal() {
    let mut w = world();
    branch(&mut w, "mine", &[("mine.txt", "mine\n")]);
    configure(&w, &["mine"], Extra::default());
    let binary = binary();
    let mut command = Command::new("script");
    if cfg!(target_os = "macos") {
        command.args(["-q", "/dev/null"]).arg(&binary).arg("build");
    } else {
        command
            .arg("-qec")
            .arg(format!("'{}' build", binary.display()))
            .arg("/dev/null");
    }
    // The world's environment without the test hooks: the view draws on its
    // own clock, as it does for a user.
    let mut inv = support::world::Invocation::new(&["build"]);
    inv.hooks = false;
    let mut env = w.run_env(&inv);
    env.remove("NO_COLOR");
    env.insert("TERM".into(), "xterm-256color".into());
    let out = command
        .current_dir(&w.clone)
        .env_clear()
        .envs(&env)
        .stdin(Stdio::null())
        .output()
        .expect("script(1)");
    let text = strip_escapes(&String::from_utf8_lossy(&out.stdout));
    assert_eq!(
        out.status.code(),
        Some(0),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // The view drew and ended in its card, not the plain fallback.
    assert!(text.contains("debaser build"), "{text}");
    assert!(text.contains("✓ built dist/widget-custom"), "{text}");
    assert!(text.contains("build done · artifact"), "{text}");
    // A crash must not be masked by a final success card.
    let lower = text.to_lowercase();
    assert!(!lower.contains("panicked"), "{text}");
    assert!(
        !lower
            .lines()
            .any(|l| l.contains("worker") && ["error", "failed", "crash"].iter().any(|w| l.contains(w))),
        "{text}"
    );
}

#[test]
fn off_a_terminal_the_binary_refuses_an_untrusted_project_recipe_with_the_trust_recipe_hint() {
    let mut w = world();
    let seed = w.seed.clone();
    commit(
        &w,
        &seed,
        &[(".debaser/recipe.toml", &recipe_text(&stub_recipe(), ""))],
        "share a debaser recipe",
    );
    git(&w, &seed, &["push", "-q", "origin", "main"]);
    configure(
        &w,
        &[],
        Extra {
            recipe: None,
            ..Default::default()
        },
    );
    let refused = smoke(&mut w, &["build"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(refused.err.contains("not trusted yet"), "{}", refused.err);
    assert!(refused.err.contains("or pass --trust-recipe"), "{}", refused.err);
}

#[test]
fn the_header_reader_knows_the_four_targets() {
    // A minimal static ELF header for aarch64 and one with PT_INTERP for x86_64.
    let elf = |machine: u16, interp: bool| {
        let mut b = vec![0u8; 64 + 56];
        b[..4].copy_from_slice(b"\x7fELF");
        b[4] = 2;
        b[5] = 1;
        b[18..20].copy_from_slice(&machine.to_le_bytes());
        b[32..40].copy_from_slice(&64u64.to_le_bytes());
        b[54..56].copy_from_slice(&56u16.to_le_bytes());
        b[56..58].copy_from_slice(&1u16.to_le_bytes());
        b[64..68].copy_from_slice(&(if interp { 3u32 } else { 1 }).to_le_bytes());
        b
    };
    assert_eq!(
        header(&elf(0xb7, false)),
        Header {
            os: "linux",
            arch: "aarch64",
            dynamic: false
        }
    );
    assert!(header(&elf(0x3e, true)).dynamic);
    let macho = |cpu: u32| {
        let mut b = vec![0xcf, 0xfa, 0xed, 0xfe];
        b.extend_from_slice(&cpu.to_le_bytes());
        b
    };
    assert_eq!(header(&macho(0x0100_000c)).arch, "aarch64");
    assert_eq!(header(&macho(0x0100_0007)).arch, "x86_64");
    for triple in [
        "x86_64-unknown-linux-musl",
        "aarch64-unknown-linux-musl",
        "aarch64-apple-darwin",
        "x86_64-apple-darwin",
    ] {
        platform_of(triple);
    }
    assert_eq!(platform_of("aarch64-apple-darwin"), ("macos", "aarch64"));
}
