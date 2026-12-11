//! Tests of `scripts/release/guard.sh`, port of `scripts/release/guard.test.ts`.
//! They run the script as the release workflow does, with `cargo xtask
//! release` and `cargo metadata` behind it. The refusals tested here happen
//! before the guard reaches git or gh, or with both stubbed, so no network or
//! release is needed.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

use super::temp_dir;
use crate::repo_root;

/// The version `[workspace.package]` in `Cargo.toml` declares.
fn cargo_version() -> String {
    let text = fs::read_to_string(repo_root().join("Cargo.toml")).unwrap();
    let manifest: toml::Table = text.parse().unwrap();
    manifest["workspace"]["package"]["version"]
        .as_str()
        .unwrap()
        .to_string()
}

fn other_version() -> &'static str {
    if cargo_version() == "9.9.9" { "9.9.8" } else { "9.9.9" }
}

/// Runs guard.sh with `env` set and `remove` taken out of the environment.
fn guard(env: &[(&str, String)], remove: &[&str], path_prefix: Option<&Path>) -> Output {
    let mut command = Command::new("bash");
    command
        .arg(repo_root().join("scripts/release/guard.sh"))
        .current_dir(repo_root());
    let mut vars: BTreeMap<String, String> = std::env::vars().collect();
    for (k, v) in env {
        vars.insert(k.to_string(), v.clone());
    }
    for k in remove {
        vars.remove(*k);
    }
    if let Some(prefix) = path_prefix {
        let path = vars.get("PATH").cloned().unwrap_or_default();
        vars.insert("PATH".into(), format!("{}:{path}", prefix.display()));
    }
    // guard.sh runs `cargo xtask`. These tests only exist in the slow tier,
    // which `cargo test-all` builds with the features below; the same
    // features let that inner build reuse the outer one instead of compiling
    // debaser and xtask again (about 100 s per CI run). A config value set in
    // the environment takes precedence over the alias in .cargo/config.toml.
    vars.insert(
        "CARGO_ALIAS_XTASK".into(),
        "run --quiet --package xtask --features debaser/slow-tests,xtask/slow-tests --".into(),
    );
    command.env_clear().envs(vars).output().unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn inputs(tag: &str) -> Vec<(&'static str, String)> {
    vec![
        ("TAG", tag.to_string()),
        ("SHA", "deadbeef".into()),
        ("GH_TOKEN", "x".into()),
    ]
}

#[test]
fn a_tag_that_disagrees_with_cargo_toml_is_refused() {
    let result = guard(&inputs(&format!("v{}", other_version())), &[], None);
    assert!(!result.status.success());
    assert!(
        stderr(&result).contains(&format!("Cargo.toml declares {}", cargo_version())),
        "{}",
        stderr(&result)
    );
}

#[test]
fn a_malformed_tag_is_refused_before_any_build() {
    let result = guard(&inputs("release-1.0.0"), &[], None);
    assert!(!result.status.success());
    assert!(
        stderr(&result).contains("not v<semantic-version>"),
        "{}",
        stderr(&result)
    );
}

/// Stub `git` and `gh` so the release-exists check is reachable without a
/// repository or network.
fn stubs(release: &str) -> std::path::PathBuf {
    stubs_with(release, "exit 0", "1")
}

/// Stubs whose `git` runs `git` (shell code) and whose `gh run list` prints
/// `runs`, the number of green ci.yml push runs.
fn stubs_with(release: &str, git: &str, runs: &str) -> std::path::PathBuf {
    let bin = temp_dir("debaser-guard-bin-");
    let write = |name: &str, text: String| {
        let path = bin.join(name);
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    write("git", format!("#!/bin/sh\n{git}\n"));
    let api = if release == "exists" {
        "  exit 0"
    } else {
        "  echo \"HTTP 404: Not Found\" >&2; exit 1"
    };
    write(
        "gh",
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"run\" ] && [ \"$2\" = \"list\" ]; then echo {runs}; exit 0; fi\nif [ \"$1\" = \"api\" ]; then\n{api}\nfi\nexit 0\n"
        ),
    );
    bin
}

#[test]
fn an_existing_release_is_refused_instead_of_passing_the_guard() {
    let bin = stubs("exists");
    let result = guard(&inputs(&format!("v{}", cargo_version())), &[], Some(&bin));
    assert!(!result.status.success());
    assert!(stderr(&result).contains("already exists"), "{}", stderr(&result));
    fs::remove_dir_all(bin).unwrap();
}

#[test]
fn a_missing_release_passes_the_guard_when_every_other_check_is_green() {
    let bin = stubs("missing");
    let result = guard(&inputs(&format!("v{}", cargo_version())), &[], Some(&bin));
    assert!(!stderr(&result).contains("already exists"), "{}", stderr(&result));
    assert!(result.status.success(), "{}", stderr(&result));
    fs::remove_dir_all(bin).unwrap();
}

#[test]
fn a_missing_input_refuses_the_release_instead_of_proceeding() {
    for missing in ["TAG", "SHA", "GH_TOKEN"] {
        let result = guard(&inputs("v0.1.0"), &[missing], None);
        assert!(!result.status.success(), "{missing}");
        assert!(
            stderr(&result).contains(&format!("{missing} is required")),
            "{}",
            stderr(&result)
        );
    }
}

/// Spec 006, T124: a dry run from a branch before merge. The commit is not on
/// origin/main and has no green ci.yml run; a dry run only warns about both,
/// a real release refuses.
#[test]
fn a_dry_run_only_warns_about_a_commit_off_main_without_a_green_ci_run() {
    // `git merge-base --is-ancestor` fails: the commit is not on origin/main.
    let bin = stubs_with("missing", "[ \"$1\" = \"merge-base\" ] && exit 1; exit 0", "0");
    let tag = format!("v{}", cargo_version());
    let mut dry = inputs(&tag);
    dry.push(("DRY_RUN", "true".into()));
    let result = guard(&dry, &[], Some(&bin));
    assert!(result.status.success(), "{}", stderr(&result));
    assert!(
        stderr(&result).contains("dry run, a release would be refused: commit deadbeef is not on origin/main"),
        "{}",
        stderr(&result)
    );
    assert!(
        stderr(&result).contains("dry run, a release would be refused: no successful push run of ci.yml"),
        "{}",
        stderr(&result)
    );
    let real = guard(&inputs(&tag), &[], Some(&bin));
    assert!(!real.status.success());
    assert!(
        stderr(&real).contains("guard: commit deadbeef is not on origin/main"),
        "{}",
        stderr(&real)
    );
    fs::remove_dir_all(bin).unwrap();
}

#[test]
fn a_dry_run_still_refuses_an_existing_release_and_a_version_mismatch() {
    let bin = stubs("exists");
    let mut dry = inputs(&format!("v{}", cargo_version()));
    dry.push(("DRY_RUN", "true".into()));
    let result = guard(&dry, &[], Some(&bin));
    assert!(!result.status.success());
    assert!(stderr(&result).contains("already exists"), "{}", stderr(&result));
    let mut other = inputs(&format!("v{}", other_version()));
    other.push(("DRY_RUN", "true".into()));
    let mismatch = guard(&other, &[], Some(&bin));
    assert!(!mismatch.status.success());
    assert!(
        stderr(&mismatch).contains("Cargo.toml declares"),
        "{}",
        stderr(&mismatch)
    );
    fs::remove_dir_all(bin).unwrap();
}
