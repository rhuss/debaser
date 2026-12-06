//! The upgrade break (User Story 4, contracts/state-files.md, T103).
//!
//! Every command run against a debaser directory that debaser 0.1.x wrote
//! (`tests/data/v01-dir`, made by `regenerate_the_0_1_x_fixture` below with
//! the TypeScript build) refuses with exit 1 and the upgrade message, changes
//! no file and takes no lock. `--version`, `--help`, usage errors and
//! `recipe schema` skip the check.

#[path = "support/mod.rs"]
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use support::world::{Action, Change, Format, Invocation, Status, Variants, World};

/// The committed 0.1.x debaser directory.
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/v01-dir")
}

/// Copies the tree at `from` to `to` (created), keeping symbolic links as
/// links; `skip` names entries directly below `from` that are left out.
fn copy_tree(from: &Path, to: &Path, skip: &[&str]) {
    fs::create_dir_all(to).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
    let mut entries: Vec<_> = fs::read_dir(from)
        .unwrap_or_else(|e| panic!("{}: {e}", from.display()))
        .map(|e| e.unwrap())
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        if skip.iter().any(|s| name == *s) {
            continue;
        }
        let (source, target) = (entry.path(), to.join(&name));
        let kind = entry.file_type().unwrap();
        if kind.is_symlink() {
            symlink(fs::read_link(&source).unwrap(), &target).unwrap();
        } else if kind.is_dir() {
            copy_tree(&source, &target, &[]);
        } else {
            fs::copy(&source, &target).unwrap_or_else(|e| panic!("{}: {e}", source.display()));
        }
    }
}

/// Makes `tests/data/v01-dir` with a 0.1.x binary built with the test hooks
/// from commit `4a26da8`, the last with the TypeScript tree (see
/// `docs/release.md`, "Fixes to 0.1.x during the Rust port"): run with
/// `DEBASER_PARITY_REFERENCE=<absolute path> DEBASER_V01_FIXTURE_OUT=<dir>
/// cargo test --test upgrade -- --ignored regenerate_the_0_1_x_fixture`.
/// `<dir>` must not exist yet; see the fixture's README.md.
#[test]
#[ignore = "writes the 0.1.x fixture; needs the TypeScript build"]
fn regenerate_the_0_1_x_fixture() {
    let Some(out) = std::env::var_os("DEBASER_V01_FIXTURE_OUT").filter(|v| !v.is_empty()) else {
        eprintln!("DEBASER_V01_FIXTURE_OUT is not set: nothing written");
        return;
    };
    let out = PathBuf::from(out);
    assert!(!out.exists(), "{} exists already", out.display());
    let reference = std::env::var_os("DEBASER_PARITY_REFERENCE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .expect("DEBASER_PARITY_REFERENCE names the TypeScript build");
    let reference = if reference.is_absolute() {
        reference
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(reference)
    };
    let version = std::process::Command::new(&reference)
        .arg("--version")
        .output()
        .unwrap();
    let version = String::from_utf8_lossy(&version.stdout).trim().to_string();
    assert!(
        version.starts_with("debaser 0.1."),
        "{} prints {version:?}",
        reference.display()
    );

    let mut w = World::new(Format::V1).unwrap();
    // The local recipe (0.1.x format) replaces the steps; typecheck fails
    // while a .txt file says BROKEN.
    w.use_stub_steps().unwrap();
    // A repository recipe, so that --trust-recipe writes trust.json.
    w.apply(&Action::RepoRecipe(Variants {
        v1: "steps_replace = true\n\n[[steps]]\nname = \"test\"\nrun = [\"true\"]\n".into(),
        v2: String::new(),
    }))
    .unwrap();
    let change = |file: &str, text: &str| Change {
        file: Some(file.into()),
        text: Some(text.into()),
        ..Default::default()
    };
    w.own_branch("feature-a", "upstream/main", &change("a.txt", "a\n"))
        .unwrap();
    w.own_branch("feature-b", "upstream/main", &change("b.txt", "BROKEN\n"))
        .unwrap();
    let run = |args: &[&str], code: i32| {
        let o = w.run(&reference, &Invocation::new(args)).unwrap();
        assert_eq!(
            o.status,
            Status::Code(code),
            "debaser {}:\n{}{}",
            args.join(" "),
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
    };
    // A finished build writes trust.json, manifest.json, timings.json and a
    // report; the second build stops at typecheck (exit 3) with a run.json
    // and a newer report that `latest` points at.
    run(&["add", "feature-a", "--description", "the first feature"], 0);
    run(&["build", "--trust-recipe"], 0);
    run(&["add", "feature-b"], 0);
    run(&["build"], 3);

    let dir = w.dir();
    for (file, version) in [
        ("patches.json", Some(1)),
        ("run.json", None),
        ("trust.json", Some(1)),
        ("timings.json", Some(1)),
        ("manifest.json", Some(1)),
        ("reports/latest/result.json", Some(1)),
    ] {
        let text = fs::read_to_string(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(doc.get("version").and_then(|v| v.as_u64()), version, "{file}");
    }
    assert!(dir.join("recipe.toml").is_file());
    assert!(!dir.join("lock").exists());
    // The build directory is a checkout, which nothing here needs.
    copy_tree(&dir, &out, &["work"]);
    eprintln!("wrote {} (from {version})", out.display());
}

const BIN: &str = env!("CARGO_BIN_EXE_debaser");

/// The state files in the order of contracts/state-files.md "Versions", with
/// the version the fixture's copy carries.
const TABLE: [(&str, &str); 6] = [
    ("patches.json", "1"),
    ("run.json", "none"),
    ("trust.json", "1"),
    ("timings.json", "1"),
    ("manifest.json", "1"),
    ("reports/latest/result.json", "1"),
];

/// A world for the port whose debaser directory is a copy of the fixture.
fn old_world() -> World {
    let w = World::new(Format::V2).unwrap();
    copy_tree(&fixture(), &w.dir(), &["README.md"]);
    w
}

/// A world for the port with an empty debaser directory.
fn empty_world() -> World {
    let w = World::new(Format::V2).unwrap();
    fs::create_dir_all(w.dir()).unwrap();
    w
}

/// Copies the fixture's `file` (a name from [`TABLE`] or `recipe.toml`) into
/// `dir`; for the report's result, its run directory and the `latest` link.
fn place(dir: &Path, file: &str) {
    let from = fixture();
    if file == "reports/latest/result.json" {
        let target = fs::read_link(from.join("reports/latest")).unwrap();
        fs::create_dir_all(dir.join("reports").join(&target)).unwrap();
        fs::copy(
            from.join("reports").join(&target).join("result.json"),
            dir.join("reports").join(&target).join("result.json"),
        )
        .unwrap();
        symlink(&target, dir.join("reports/latest")).unwrap();
    } else {
        fs::copy(from.join(file), dir.join(file)).unwrap();
    }
}

/// Removes `file` (a name from [`TABLE`]) from `dir`; the report's `latest` link.
fn unplace(dir: &Path, file: &str) {
    let path = if file == "reports/latest/result.json" {
        dir.join("reports/latest")
    } else {
        dir.join(file)
    };
    fs::remove_file(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// Every entry below `dir`, by path: a file's SHA-256, a link's target, or `dir`.
fn hashes(dir: &Path) -> BTreeMap<String, String> {
    use sha2::{Digest, Sha256};
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(at).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let name = path.strip_prefix(root).unwrap().display().to_string();
            let kind = entry.file_type().unwrap();
            if kind.is_symlink() {
                out.insert(name, format!("-> {}", fs::read_link(&path).unwrap().display()));
            } else if kind.is_dir() {
                out.insert(name, "dir".into());
                walk(root, &path, out);
            } else {
                let digest = Sha256::digest(fs::read(&path).unwrap());
                out.insert(name, digest.iter().map(|b| format!("{b:02x}")).collect());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// Status, stdout and stderr of `inv` run with the port in the world.
fn run(w: &World, inv: &Invocation) -> (Status, String, String) {
    let o = w
        .run(Path::new(BIN), inv)
        .unwrap_or_else(|e| panic!("debaser {}: {e}", inv.args.join(" ")));
    (
        o.status,
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn debaser(w: &World, args: &[&str]) -> (Status, String, String) {
    run(w, &Invocation::new(args))
}

/// `path` quoted for a POSIX shell, as the message quotes it.
fn quoted(path: &str) -> String {
    if !path.is_empty() && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b)) {
        path.to_string()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

/// The 0.1.x refusal of contracts/state-files.md.
fn refusal(dir: &Path, aside: &Path, file: &str, version: &str, recipe: bool) -> String {
    let (d, a) = (dir.display().to_string(), aside.display().to_string());
    let (dq, aq) = (quoted(&d), quoted(&a));
    let mut text = format!(
        "debaser: {d} holds state from debaser 0.1.x ({file} has version {version}), which this version does not read\n\
         \x20 finish or roll back any stopped run with debaser 0.1.x before upgrading\n\
         \x20 to start afresh, move the old directory aside and add your patches again:\n\
         \x20   mv {dq} {aq}\n\
         \x20   debaser add <source>\n"
    );
    if recipe {
        text.push_str(&format!(
            "  then copy your local recipe back and rewrite it in the current recipe format (debaser recipe schema):\n\
             \x20   cp {aq}/recipe.toml {dq}/recipe.toml\n"
        ));
    }
    text
}

/// `<dir>` with `suffix` appended to its last component.
fn beside(dir: &Path, suffix: &str) -> PathBuf {
    let mut s = dir.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// Runs `refused` in a world on a copy of the fixture and checks the refusal
/// and that nothing changed.
fn assert_refused(args: &[&str]) {
    let w = old_world();
    let dir = w.dir();
    let before = hashes(&dir);
    let (status, out, err) = debaser(&w, args);
    let what = format!("debaser {}", args.join(" "));
    assert_eq!(status, Status::Code(1), "{what}: {err}");
    assert_eq!(out, "", "{what}");
    assert_eq!(
        err,
        refusal(&dir, &beside(&dir, ".0.1"), "patches.json", "1", true),
        "{what}"
    );
    assert_eq!(hashes(&dir), before, "{what} changed the directory");
    assert!(!dir.join("lock").exists(), "{what} took the lock");
    assert!(!beside(&dir, ".0.1").exists(), "{what} moved the directory");
}

#[test]
fn refuses_every_command_on_01x_state() {
    for args in [
        &["add", "feature-c"][..],
        &["add", "feature-c", "--description", "c"],
        &["remove", "feature-a"],
        &["remove", "--index", "1"],
        &["move", "feature-b", "--before", "feature-a"],
        &["move", "--propose"],
        &["list"],
        &["list", "--json"],
        &["build"],
        &["build", "--trust-recipe", "--json"],
        &["rebase"],
        &["continue"],
        &["rollback"],
        &["status"],
        &["status", "--fetch"],
        &["recipe"],
        &["recipe", "--json"],
        &["trust"],
    ] {
        assert_refused(args);
    }
}

#[test]
fn a_command_with_a_live_view_refuses_before_the_view_starts() {
    let w = old_world();
    let dir = w.dir();
    let before = hashes(&dir);
    for args in [&["build"][..], &["continue"], &["rollback"]] {
        let mut inv = Invocation::new(args);
        inv.tty = Some((100, 40));
        let o = w.run(Path::new(BIN), &inv).unwrap();
        assert_eq!(o.status, Status::Code(1), "{args:?}");
        assert_eq!(o.frames, 0, "{args:?}: a view was drawn");
        let shown = String::from_utf8_lossy(o.pty.as_deref().unwrap()).replace("\r\n", "\n");
        assert_eq!(
            shown,
            refusal(&dir, &beside(&dir, ".0.1"), "patches.json", "1", true),
            "{args:?}"
        );
    }
    assert_eq!(hashes(&dir), before);
    assert!(!dir.join("lock").exists());
}

#[test]
fn version_help_and_usage_errors_skip_the_check() {
    let w = old_world();
    let dir = w.dir();
    let before = hashes(&dir);
    for args in [&["--version"][..], &["-V"], &["--dir", "elsewhere", "--version"]] {
        assert_eq!(
            debaser(&w, args),
            (
                Status::Code(0),
                concat!("debaser ", env!("DEBASER_VERSION"), "\n").into(),
                String::new()
            ),
            "{args:?}"
        );
    }
    for args in [&["--help"][..], &["-h"], &["help"]] {
        let (status, out, err) = debaser(&w, args);
        assert_eq!((status, err.as_str()), (Status::Code(0), ""), "{args:?}");
        assert!(
            out.starts_with("usage: debaser [--dir <path>] <command> [options]\n"),
            "{out}"
        );
    }
    // A usage error is shown as one: the command line is wrong before any state matters.
    for (args, message) in [
        (&["frob"][..], "unknown command frob"),
        (&["list", "--bogus"], "unexpected --bogus"),
        (
            &["build", "--rebase", "sometimes"],
            "--rebase must be one of all, conflicting, off",
        ),
        (&["remove", "--reason"], "--reason needs a value"),
        (&["status", "extra"], "unexpected extra"),
        (&["--dir"], "--dir needs a value"),
    ] {
        let (status, out, err) = debaser(&w, args);
        assert_eq!((status, out.as_str()), (Status::Code(1), ""), "{args:?}");
        assert!(
            err.starts_with(&format!("debaser: {message}\nusage: debaser ")),
            "{args:?}: {err}"
        );
    }
    assert_eq!(hashes(&dir), before);
    assert!(!dir.join("lock").exists());
}

#[test]
fn recipe_schema_skips_the_check() {
    let w = old_world();
    let dir = w.dir();
    let before = hashes(&dir);
    let (status, out, err) = debaser(&w, &["recipe", "schema"]);
    assert_eq!((status, err.as_str()), (Status::Code(0), ""));
    let schema: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(schema["$id"], "https://ro14nd.de/debaser/schemas/recipe-2.json");
    assert_eq!(hashes(&dir), before);
}

#[test]
fn each_state_file_alone_triggers_the_check() {
    for (file, version) in TABLE {
        let w = empty_world();
        let dir = w.dir();
        place(&dir, file);
        let before = hashes(&dir);
        let (status, out, err) = debaser(&w, &["list"]);
        assert_eq!((status, out.as_str()), (Status::Code(1), ""), "{file}");
        assert_eq!(
            err,
            refusal(&dir, &beside(&dir, ".0.1"), file, version, false),
            "{file}"
        );
        assert_eq!(hashes(&dir), before, "{file}");
    }
}

#[test]
fn the_first_old_file_in_table_order_is_named() {
    let w = old_world();
    let dir = w.dir();
    for (file, version) in TABLE {
        let (status, _, err) = debaser(&w, &["status"]);
        assert_eq!(status, Status::Code(1), "{file}");
        assert_eq!(err, refusal(&dir, &beside(&dir, ".0.1"), file, version, true), "{file}");
        unplace(&dir, file);
    }
}

#[test]
fn a_missing_version_prints_none() {
    let w = empty_world();
    let dir = w.dir();
    let mut doc: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fixture().join("patches.json")).unwrap()).unwrap();
    doc.as_object_mut().unwrap().remove("version");
    fs::write(dir.join("patches.json"), doc.to_string()).unwrap();
    let (status, _, err) = debaser(&w, &["list"]);
    assert_eq!(status, Status::Code(1));
    assert_eq!(err, refusal(&dir, &beside(&dir, ".0.1"), "patches.json", "none", false));
}

#[test]
fn the_aside_name_is_the_first_free_one() {
    let w = old_world();
    let dir = w.dir();
    let expect = |suffix: &str| {
        let (status, _, err) = debaser(&w, &["list"]);
        assert_eq!(status, Status::Code(1));
        assert_eq!(
            err,
            refusal(&dir, &beside(&dir, suffix), "patches.json", "1", true),
            "{suffix}"
        );
    };
    expect(".0.1");
    fs::create_dir(beside(&dir, ".0.1")).unwrap();
    expect(".0.1-2");
    // Any kind of entry takes the name, a dangling link too.
    fs::write(beside(&dir, ".0.1-2"), "").unwrap();
    expect(".0.1-3");
    symlink("nowhere", beside(&dir, ".0.1-3")).unwrap();
    expect(".0.1-4");
    // A gap is used.
    fs::remove_dir(beside(&dir, ".0.1")).unwrap();
    expect(".0.1");
}

#[test]
fn paths_that_need_quoting_are_single_quoted_and_the_commands_work() {
    for (how, name) in [("--dir", "old state"), ("DEBASER_DIR", "it's (old) $HOME")] {
        let w = World::new(Format::V2).unwrap();
        let dir = w.clone.join(name);
        copy_tree(&fixture(), &dir, &["README.md"]);
        let before = hashes(&dir);
        let mut inv = match how {
            "--dir" => Invocation::new(&["--dir", name, "list"]),
            _ => Invocation::new(&["list"]),
        };
        if how == "DEBASER_DIR" {
            inv.env.insert("DEBASER_DIR".into(), dir.display().to_string());
        }
        let (status, _, err) = run(&w, &inv);
        assert_eq!(status, Status::Code(1), "{how}");
        let aside = beside(&dir, ".0.1");
        assert_eq!(err, refusal(&dir, &aside, "patches.json", "1", true), "{how}");
        assert!(err.contains(&format!(
            "    mv '{}' '",
            dir.display().to_string().replace('\'', "'\\''")
        )));
        assert_eq!(hashes(&dir), before, "{how}");
        // The printed commands are copy-pasteable: run them as a shell would.
        let line = |prefix: &str| {
            err.lines()
                .find_map(|l| l.strip_prefix(prefix))
                .map(|rest| format!("{}{rest}", prefix.trim_start()))
                .unwrap_or_else(|| panic!("no {prefix:?} line in {err}"))
        };
        shell(&w, &line("    mv "));
        assert!(!dir.exists(), "{how}");
        assert_eq!(hashes(&aside), before, "{how}");
        fs::create_dir(&dir).unwrap();
        shell(&w, &line("    cp "));
        assert_eq!(
            read_bytes(&dir.join("recipe.toml")),
            read_bytes(&fixture().join("recipe.toml"))
        );
    }
}

fn read_bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Runs `script` with `/bin/sh` in the clone; panics when it fails.
fn shell(w: &World, script: &str) {
    let out = std::process::Command::new("/bin/sh")
        .args(["-c", script])
        .current_dir(&w.clone)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{script}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn the_local_recipe_lines_follow_only_when_there_is_one() {
    let w = empty_world();
    let dir = w.dir();
    place(&dir, "trust.json");
    let (_, _, err) = debaser(&w, &["list"]);
    assert_eq!(err, refusal(&dir, &beside(&dir, ".0.1"), "trust.json", "1", false));
    assert!(!err.contains("recipe"), "{err}");
    place(&dir, "recipe.toml");
    let (_, _, err) = debaser(&w, &["list"]);
    assert_eq!(err, refusal(&dir, &beside(&dir, ".0.1"), "trust.json", "1", true));
}

#[test]
fn a_file_from_a_newer_debaser_gets_the_newer_message() {
    for (file, _) in TABLE {
        let w = empty_world();
        let dir = w.dir();
        place(&dir, file);
        let path = dir.join(file);
        let mut doc: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        doc["version"] = 3.into();
        fs::write(&path, doc.to_string()).unwrap();
        place(&dir, "recipe.toml");
        let before = hashes(&dir);
        let (status, out, err) = debaser(&w, &["status"]);
        assert_eq!((status, out.as_str()), (Status::Code(1), ""), "{file}");
        assert_eq!(
            err,
            format!(
                "debaser: {}: version 3 is newer than this debaser understands (2); upgrade debaser\n",
                path.display()
            ),
            "{file}"
        );
        assert_eq!(hashes(&dir), before, "{file}");
    }
}

/// An own branch `name` in the clone adding `<name>.txt`.
fn branch(w: &mut World, name: &str) {
    let change = Change {
        file: Some(format!("{name}.txt")),
        ..Default::default()
    };
    w.own_branch(name, "upstream/main", &change).unwrap();
}

/// A world for the port with a v2 patch list holding one own branch.
fn new_world() -> World {
    let mut w = World::new(Format::V2).unwrap();
    w.use_stub_steps().unwrap();
    branch(&mut w, "feature-a");
    let (status, _, err) = debaser(&w, &["add", "feature-a"]);
    assert_eq!(status, Status::Code(0), "{err}");
    w
}

#[test]
fn a_broken_patch_list_gets_the_loader_s_error() {
    let w = empty_world();
    let dir = w.dir();
    let path = dir.join("patches.json");
    for text in ["{\"version\": 1, \"upstr", "hello", "", "{\"version\": 1,}"] {
        fs::write(&path, text).unwrap();
        let (status, out, err) = debaser(&w, &["list"]);
        assert_eq!((status, out.as_str()), (Status::Code(1), ""), "{text:?}");
        assert!(
            err.starts_with(&format!("debaser: {}: ", path.display())),
            "{text:?}: {err}"
        );
        assert!(!err.contains("0.1.x") && !err.contains("newer"), "{text:?}: {err}");
        assert_eq!(err.lines().count(), 1, "{text:?}: {err}");
    }
    for text in ["[]", "[{\"version\": 1}]", "1", "null", "\"version\""] {
        fs::write(&path, text).unwrap();
        assert_eq!(
            debaser(&w, &["list"]),
            (
                Status::Code(1),
                String::new(),
                format!("debaser: {}: expected an object\n", path.display())
            ),
            "{text:?}"
        );
    }
}

#[test]
fn a_broken_run_state_gets_the_loader_s_error() {
    let w = new_world();
    let path = w.dir().join("run.json");
    for text in ["{\"kind\": \"build\", \"star", "hello", ""] {
        fs::write(&path, text).unwrap();
        for args in [&["status"][..], &["build"]] {
            let (status, _, err) = debaser(&w, args);
            assert_eq!(status, Status::Code(1), "{text:?} {args:?}");
            assert!(
                err.starts_with(&format!("debaser: {}: ", path.display())),
                "{text:?} {args:?}: {err}"
            );
            assert!(
                !err.contains("0.1.x") && !err.contains("newer"),
                "{text:?} {args:?}: {err}"
            );
        }
    }
    for text in ["[]", "7"] {
        fs::write(&path, text).unwrap();
        for args in [&["status"][..], &["build"]] {
            let (status, _, err) = debaser(&w, args);
            assert_eq!(status, Status::Code(1), "{text:?} {args:?}");
            assert_eq!(
                err,
                format!("debaser: {}: expected an object\n", path.display()),
                "{text:?} {args:?}"
            );
        }
    }
    assert!(!w.dir().join("lock").exists());
}

#[test]
fn leftovers_of_an_atomic_write_are_ignored() {
    let w = new_world();
    let dir = w.dir();
    let (status, _, err) = debaser(&w, &["build"]);
    assert_eq!(status, Status::Code(0), "{err}");
    let list = debaser(&w, &["list"]);
    let status_before = debaser(&w, &["status"]);
    assert_eq!(list.0, Status::Code(0), "{}", list.2);
    assert_eq!(status_before.0, Status::Code(0), "{}", status_before.2);
    // A crash between writing the temporary file and renaming it leaves these;
    // their content is 0.1.x's, which the check would refuse under the real name.
    fs::copy(fixture().join("patches.json"), dir.join("patches.json.tmp-12345")).unwrap();
    fs::copy(fixture().join("run.json"), dir.join("run.json.tmp-12345")).unwrap();
    let report = fs::read_link(dir.join("reports/latest")).unwrap();
    symlink(&report, dir.join("reports/latest.tmp-12345")).unwrap();
    let leftovers = [
        "patches.json.tmp-12345",
        "run.json.tmp-12345",
        "reports/latest.tmp-12345",
    ];
    assert_eq!(debaser(&w, &["list"]), list);
    assert_eq!(debaser(&w, &["status"]), status_before);
    let (status, _, err) = debaser(&w, &["build"]);
    assert_eq!(status, Status::Code(0), "{err}");
    assert!(!err.contains("tmp-12345"), "{err}");
    for left in leftovers {
        assert!(dir.join(left).symlink_metadata().is_ok(), "{left}");
    }
}

#[test]
fn after_the_printed_move_add_starts_a_fresh_directory() {
    let mut w = old_world();
    let dir = w.dir();
    let before = hashes(&dir);
    let (_, _, err) = debaser(&w, &["list"]);
    let mv = err
        .lines()
        .find_map(|l| l.strip_prefix("    "))
        .filter(|l| l.starts_with("mv "))
        .unwrap_or_else(|| panic!("no mv line in {err}"))
        .to_string();
    shell(&w, &mv);
    let aside = beside(&dir, ".0.1");
    assert!(!dir.exists());
    assert_eq!(hashes(&aside), before);

    branch(&mut w, "feature-c");
    let (status, _, err) = debaser(&w, &["add", "feature-c"]);
    assert_eq!(status, Status::Code(0), "{err}");
    let doc: serde_json::Value = serde_json::from_str(&fs::read_to_string(dir.join("patches.json")).unwrap()).unwrap();
    assert_eq!(doc["version"], 2);
    assert_eq!(doc["patches"].as_array().map(Vec::len), Some(1));
    let (status, out, err) = debaser(&w, &["list"]);
    assert_eq!(status, Status::Code(0), "{err}");
    assert!(out.contains("feature-c") && !out.contains("feature-a"), "{out}");
    assert_eq!(hashes(&aside), before, "the moved directory changed");
}

#[test]
fn a_command_in_a_subdirectory_checks_the_repository_s_directory() {
    let w = old_world();
    let dir = w.dir();
    let sub = w.clone.join("sub/dir");
    fs::create_dir_all(&sub).unwrap();
    let mut inv = Invocation::new(&["status"]);
    inv.cwd = Some(sub.strip_prefix(&w.root).unwrap().display().to_string());
    let (status, _, err) = run(&w, &inv);
    assert_eq!(status, Status::Code(1));
    assert_eq!(err, refusal(&dir, &beside(&dir, ".0.1"), "patches.json", "1", true));
}

/// The TypeScript build named by `DEBASER_PARITY_REFERENCE`.
fn reference() -> PathBuf {
    let path = PathBuf::from(
        std::env::var_os("DEBASER_PARITY_REFERENCE")
            .filter(|v| !v.is_empty())
            .expect("DEBASER_PARITY_REFERENCE names the TypeScript build"),
    );
    if path.is_absolute() {
        path
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)
    }
}

#[test]
#[ignore = "needs DEBASER_PARITY_REFERENCE, the TypeScript build: run with --include-ignored"]
fn a_downgrade_to_0_1_x_refuses_the_new_files_and_changes_nothing() {
    let program = reference();
    let w = new_world();
    let (status, _, err) = debaser(&w, &["build"]);
    assert_eq!(status, Status::Code(0), "{err}");
    let dir = w.dir();
    let before = hashes(&dir);
    let newer = format!(
        "debaser: {}: version 2 is newer than this debaser understands (1); upgrade debaser\n",
        dir.join("patches.json").display()
    );
    for args in [
        &["list"][..],
        &["status"],
        &["build"],
        &["add", "feature-b"],
        &["remove", "feature-a"],
        &["rollback"],
        &["recipe"],
        &["trust"],
    ] {
        let o = w.run(&program, &Invocation::new(args)).unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(
            (o.status, err.as_ref()),
            (Status::Code(1), newer.as_str()),
            "0.1.x {args:?}"
        );
        assert_eq!(hashes(&dir), before, "0.1.x {args:?} changed the directory");
    }
}
