//! The parity suite (contracts/parity.md, research R18): a custom harness that
//! runs scenario files against debaser binaries, each in a fresh test world,
//! and compares what they print, return and write.
//!
//! Modes:
//! - **compare** (`DEBASER_PARITY_REFERENCE=<TypeScript binary>`): the subject
//!   against the reference, both run now.
//! - **check** (default): the subject against `tests/parity/expected/`.
//! - **record** (`DEBASER_PARITY_RECORD=1` plus a reference, used by
//!   `cargo xtask parity record`): writes the reference's results to
//!   `tests/parity/expected/<id>/`.
//! - **record v2** (`DEBASER_PARITY_RECORD_V2=1`, used by
//!   `cargo xtask parity record --v2`): writes the subject's (Rust) results of
//!   the tagged scenarios (`scenario::TAGS`) to `tests/parity/expected-v2/<id>/`.
//!
//! A `stop-layout` scenario (spec 007) is compared with its 0.1.2 recording
//! after the stop block is cut out of standard output and standard error,
//! without its terminal frames; `expected-v2/` pins its whole new output.
//!
//! An `attribution` scenario (spec 016) is compared after the attribution is
//! cut out of standard error, and from its first run that attributes on without
//! `report.md` and the report files, as a later `continue` or `rollback` reports
//! the same result again. The terminal output of the runs that attribute and the
//! `handoff:` lines of the runs after them are left out too. `expected-v2/` pins
//! it all.
//!
//! Only the ids in `tests/parity/enabled.txt` run, unless `DEBASER_PARITY_ALL=1`
//! (record mode runs every scenario). Arguments filter by id as libtest's do
//! (`cargo test --test parity -- <filter>`, `--skip`, `--exact`).
//!
//! Further variables: `DEBASER_PARITY_SUBJECT` (a binary instead of this
//! crate's), `DEBASER_PARITY_SUBJECT_FORMAT` (`v1` or `v2`; by default `v1`
//! when the subject reports a 0.1.x version), `DEBASER_PARITY_JOBS`
//! (scenarios at a time), `DEBASER_PARITY_KEEP=1` (keep the worlds),
//! `DEBASER_PARITY_FETCH_JOBS` (the subject's fetches at a time, 1 by
//! default; plain output must not change with more, while the live view's
//! fetch section may, FR-014).

mod support;

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};

use support::diff;
use support::mask::{self, Masks};
use support::scenario::{self, CompareMode, Scenario, Selection, Strictness};
use support::world::{Action, DEFAULT_CLOCK, Format, Invocation, Outcome, World};

type Res<T> = Result<T, String>;

fn parity_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity")
}

#[derive(Clone, Debug)]
struct Bin {
    path: PathBuf,
    format: Format,
}

#[derive(Clone, Debug)]
enum Mode {
    Compare(Bin),
    Check,
    Record(Bin),
    /// the subject's results of the tagged scenarios into `expected-v2/`
    RecordV2,
}

#[derive(Clone, Debug)]
struct Config {
    mode: Mode,
    subject: Bin,
    selection: Selection,
    jobs: usize,
    keep: bool,
}

/// What the command line asks for (the libtest options that matter here).
#[derive(Default, Debug)]
struct Args {
    filters: Vec<String>,
    skips: Vec<String>,
    exact: bool,
    list: bool,
    ignored: bool,
    jobs: Option<usize>,
}

fn parse_args(args: &[String]) -> Res<Args> {
    let mut out = Args::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = |name: &str| {
            inline
                .clone()
                .or_else(|| it.next().cloned())
                .ok_or(format!("{name} needs a value"))
        };
        match name {
            "--list" => out.list = true,
            "--ignored" => out.ignored = true,
            "--exact" => out.exact = true,
            "--skip" => out.skips.push(value(name)?),
            "--test-threads" => {
                let v = value(name)?;
                out.jobs = Some(v.parse().map_err(|_| format!("--test-threads {v}: not a number"))?);
            }
            "--format" | "--color" | "--logfile" | "-Z" | "--shuffle-seed" | "--report-time" => {
                if inline.is_none() && name != "--report-time" {
                    value(name)?;
                }
            }
            flag if flag.starts_with('-') => {}
            filter => out.filters.push(filter.to_string()),
        }
    }
    Ok(out)
}

/// A path from the environment: absolute, or relative to the current
/// directory, or (cargo runs tests in the crate directory) to the workspace.
fn resolve_path(value: &str) -> Res<PathBuf> {
    let p = PathBuf::from(value);
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let candidates = if p.is_absolute() {
        vec![p.clone()]
    } else {
        vec![
            std::env::current_dir().map_err(|e| e.to_string())?.join(&p),
            workspace.join(&p),
        ]
    };
    candidates
        .iter()
        .find(|c| c.is_file())
        .map(|c| fs::canonicalize(c).map_err(|e| e.to_string()))
        .unwrap_or_else(|| {
            Err(format!(
                "{value}: no such file (relative paths start at the workspace root)"
            ))
        })
}

fn version_of(path: &Path) -> Res<String> {
    let out = Command::new(path)
        .arg("--version")
        .current_dir(std::env::temp_dir())
        .output()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn config(args: &Args) -> Res<Config> {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let subject_path = match var("DEBASER_PARITY_SUBJECT") {
        Some(v) => resolve_path(&v)?,
        None => PathBuf::from(env!("CARGO_BIN_EXE_debaser")),
    };
    let subject_format = match var("DEBASER_PARITY_SUBJECT_FORMAT").as_deref() {
        Some("v1") => Format::V1,
        Some("v2") => Format::V2,
        Some(other) => return Err(format!("DEBASER_PARITY_SUBJECT_FORMAT={other}: use v1 or v2")),
        None if version_of(&subject_path)?.starts_with("debaser 0.1.") => Format::V1,
        None => Format::V2,
    };
    let reference = match var("DEBASER_PARITY_REFERENCE") {
        Some(v) => {
            let path = resolve_path(&v)?;
            let version = version_of(&path)?;
            if !version.starts_with("debaser 0.1.") {
                return Err(format!(
                    "DEBASER_PARITY_REFERENCE must be the TypeScript build (debaser 0.1.x); {} prints {version:?}",
                    path.display()
                ));
            }
            Some(Bin {
                path,
                format: Format::V1,
            })
        }
        None => None,
    };
    let record = var("DEBASER_PARITY_RECORD").is_some_and(|v| v == "1");
    let record_v2 = var("DEBASER_PARITY_RECORD_V2").is_some_and(|v| v == "1");
    if record_v2 && subject_format != Format::V2 {
        return Err("DEBASER_PARITY_RECORD_V2 records a v2 subject (the Rust binary)".into());
    }
    let mode = match (record, reference) {
        _ if record_v2 => Mode::RecordV2,
        (true, Some(r)) => Mode::Record(r),
        (true, None) => return Err("DEBASER_PARITY_RECORD needs DEBASER_PARITY_REFERENCE".into()),
        (false, Some(r)) => Mode::Compare(r),
        (false, None) => Mode::Check,
    };
    let all = record || record_v2 || var("DEBASER_PARITY_ALL").is_some_and(|v| v == "1");
    let jobs = match (args.jobs, var("DEBASER_PARITY_JOBS")) {
        (Some(n), _) => n,
        (None, Some(v)) => v
            .parse()
            .map_err(|_| format!("DEBASER_PARITY_JOBS={v}: not a number"))?,
        (None, None) => std::thread::available_parallelism()
            .map_or(2, |n| n.get().div_ceil(2))
            .min(8),
    };
    Ok(Config {
        mode,
        subject: Bin {
            path: subject_path,
            format: subject_format,
        },
        selection: Selection {
            all,
            filters: args.filters.clone(),
            skips: args.skips.clone(),
            exact: args.exact,
        },
        jobs: jobs.max(1),
        keep: var("DEBASER_PARITY_KEEP").is_some_and(|v| v == "1"),
    })
}

/// What one `[[run]]` produced, masked, in the form the expected files hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct RunRecord {
    code: String,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    pty: Option<Vec<u8>>,
    /// the final terminal screen, for readable diffs only
    screen: Option<String>,
    report: Option<Vec<u8>>,
    files: Option<Vec<u8>>,
}

/// The files of `reports/latest`, by path, plus the link's target; `None`
/// before the first report.
fn report_files(dir: &Path) -> Option<BTreeMap<String, Vec<u8>>> {
    let latest = dir.join("reports/latest");
    let target = fs::read_link(&latest).ok();
    let real = fs::canonicalize(&latest).ok()?;
    let mut files = BTreeMap::new();
    if let Some(t) = target {
        files.insert("\0target".to_string(), t.display().to_string().into_bytes());
    }
    let mut todo = vec![real.clone()];
    while let Some(d) = todo.pop() {
        for entry in fs::read_dir(&d).ok()?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                todo.push(path);
            } else if let Ok(bytes) = fs::read(&path) {
                let rel = path
                    .strip_prefix(&real)
                    .expect("below the report")
                    .display()
                    .to_string();
                files.insert(rel, bytes);
            }
        }
    }
    Some(files)
}

/// The final screen of terminal output `bytes`, replaying the resizes.
fn screen_of(bytes: &[u8], size: (u16, u16), resizes: &[(usize, u16, u16)]) -> String {
    let mut parser = vt100::Parser::new(size.1, size.0, 0);
    let mut at = 0;
    for &(offset, cols, rows) in resizes {
        parser.process(&bytes[at..offset.min(bytes.len())]);
        parser.screen_mut().set_size(rows, cols);
        at = offset.min(bytes.len());
    }
    parser.process(&bytes[at..]);
    parser.screen().contents()
}

impl RunRecord {
    fn new(
        out: &Outcome,
        tty: Option<(u16, u16)>,
        report: Option<&BTreeMap<String, Vec<u8>>>,
        masks: &Masks,
        format: Format,
    ) -> RunRecord {
        let finish = |bytes: &[u8]| {
            let masked = mask::mask(bytes, masks);
            if format == Format::V2 {
                mask::drop_usage_line(&masked)
            } else {
                masked
            }
        };
        let screen = match (&out.pty, tty) {
            (Some(bytes), Some(size)) => {
                let text = screen_of(bytes, size, &out.resizes);
                Some(String::from_utf8_lossy(&finish(text.as_bytes())).into_owned())
            }
            _ => None,
        };
        let (report_md, files) = match report {
            Some(files) => {
                let mut listing = Vec::new();
                for (path, bytes) in files.iter().filter(|(p, _)| !p.starts_with('\0') && *p != "report.md") {
                    if path.ends_with(".md") {
                        let content = finish(bytes);
                        listing.extend_from_slice(format!("file {path} {}\n", content.len()).as_bytes());
                        listing.extend_from_slice(&content);
                        listing.push(b'\n');
                    } else {
                        listing.extend_from_slice(format!("path {path}\n").as_bytes());
                    }
                }
                (
                    files.get("report.md").map(|b| finish(b)),
                    Some(finish(&listing)).filter(|l| !l.is_empty()),
                )
            }
            None => (None, None),
        };
        RunRecord {
            code: out.status.text(),
            stdout: finish(&out.stdout),
            stderr: finish(&out.stderr),
            pty: out.pty.as_deref().map(finish),
            screen,
            report: report_md,
            files,
        }
    }
}

/// The debaser directory a run uses: `--dir`, then `DEBASER_DIR`, then the
/// world's default.
fn debaser_dir(w: &World, inv: &Invocation) -> PathBuf {
    let cwd = w.cwd_of(inv);
    let mut args = inv.args.iter();
    while let Some(arg) = args.next() {
        if arg == "--dir" {
            if let Some(v) = args.next() {
                return cwd.join(v);
            }
        } else if let Some(v) = arg.strip_prefix("--dir=") {
            return cwd.join(v);
        }
    }
    match inv.env.get("DEBASER_DIR").filter(|v| !v.is_empty()) {
        Some(v) => cwd.join(v),
        None => w.dir(),
    }
}

/// Runs scenario `sc` with `bin` in a fresh world.
fn record(sc: &Scenario, bin: &Bin) -> Res<(Vec<RunRecord>, PathBuf)> {
    let mut w = World::with_clock(bin.format, sc.world.clock.unwrap_or(DEFAULT_CLOCK))?;
    if let Some(gh) = sc.world.gh {
        w.set_gh(gh)?;
    }
    if sc.world.steps.is_some() {
        w.use_stub_steps()?;
    }
    if let Some(r) = &sc.recipe {
        w.write_local_recipe(r.of(bin.format))?;
    }
    if let Some(r) = &sc.repo_recipe {
        w.apply(&Action::RepoRecipe(r.clone()))?;
    }
    for (i, a) in sc.setup.iter().enumerate() {
        w.apply(a).map_err(|e| format!("setup {}: {e}", i + 1))?;
    }
    let mut records = Vec::new();
    for (n, spec) in sc.run.iter().enumerate() {
        let at = |e: String| format!("run {} ({}): {e}", n + 1, spec.label());
        w.apply_pending().map_err(at)?;
        for a in &spec.setup {
            w.apply(a).map_err(at)?;
        }
        let inv = spec.invocation();
        let dir = debaser_dir(&w, &inv);
        let before = report_files(&dir);
        let out = w.run(&bin.path, &inv).map_err(at)?;
        let after = report_files(&dir);
        let report = after.as_ref().filter(|a| before.as_ref() != Some(*a));
        let masks = Masks::new(&w.root_forms(), &w.forms_of(&dir));
        records.push(RunRecord::new(&out, inv.tty, report, &masks, bin.format));
    }
    Ok((records, w.root.clone()))
}

fn write_expected(dir: &Path, records: &[RunRecord]) -> Res<()> {
    if dir.exists() {
        fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for (i, r) in records.iter().enumerate() {
        let n = i + 1;
        let put = |ext: &str, bytes: &[u8]| {
            fs::write(dir.join(format!("{n}.{ext}")), bytes).map_err(|e| format!("{}: {e}", dir.display()))
        };
        put("code", format!("{}\n", r.code).as_bytes())?;
        put("stdout", &r.stdout)?;
        put("stderr", &r.stderr)?;
        if let Some(b) = &r.pty {
            put("pty", b)?;
        }
        if let Some(s) = &r.screen {
            put("screen", s.as_bytes())?;
        }
        if let Some(b) = &r.report {
            put("report.md", b)?;
        }
        if let Some(b) = &r.files {
            put("files", b)?;
        }
    }
    Ok(())
}

fn load_expected(dir: &Path, runs: usize) -> Res<Vec<RunRecord>> {
    if !dir.exists() {
        return Err(format!(
            "no recorded results in {}; record them with cargo xtask parity record",
            dir.display()
        ));
    }
    let read = |n: usize, ext: &str| fs::read(dir.join(format!("{n}.{ext}"))).ok();
    if read(runs + 1, "code").is_some() {
        return Err(format!(
            "{} holds more runs than the scenario has ({runs}); record it again",
            dir.display()
        ));
    }
    (1..=runs)
        .map(|n| {
            let code = read(n, "code").ok_or_else(|| format!("{} has no {n}.code; record it again", dir.display()))?;
            Ok(RunRecord {
                code: String::from_utf8_lossy(&code).trim().to_string(),
                stdout: read(n, "stdout").unwrap_or_default(),
                stderr: read(n, "stderr").unwrap_or_default(),
                pty: read(n, "pty"),
                screen: read(n, "screen").map(|b| String::from_utf8_lossy(&b).into_owned()),
                report: read(n, "report.md"),
                files: read(n, "files"),
            })
        })
        .collect()
}

fn bytes_diff(what: &str, a: &[u8], b: &[u8]) -> String {
    format!(
        "{what} differs:\n{}",
        diff::lines(&diff::escape(a), &diff::escape(b), 3, 80)
    )
}

fn frames_diff(a: &[u8], b: &[u8]) -> String {
    format!(
        "bytes differ:\n{}",
        diff::lines(&diff::escape_frames(a), &diff::escape_frames(b), 3, 80)
    )
}

/// The differences between `a` (`-`) and `b` (`+`) for run `n`;
/// `reference`: `a` is the 0.1.x recording, so what spec 013 changed on
/// purpose is masked (research R13).
fn compare_run(
    sc: &Scenario,
    n: usize,
    a: &[RunRecord],
    b: &[RunRecord],
    how: Strictness,
    reference: bool,
) -> Vec<String> {
    let label = format!("run {} ({})", n + 1, sc.run[n].label());
    let mut out = Vec::new();
    if how == Strictness::Nothing {
        return out;
    }
    // `attribution`: other runs of the step, and other patches named.
    let attribution = reference && sc.attribution();
    let attributed = |n: usize| {
        [&a[n], &b[n]]
            .iter()
            .any(|r| mask::shows_attribution(&r.stderr) || r.pty.as_deref().is_some_and(mask::shows_attribution))
    };
    let attributes = attribution && attributed(n);
    // A later run reports the stored result of an earlier attribution again.
    let after_attribution = attribution && (0..n).any(attributed);
    let (a, b) = (&a[n], &b[n]);
    if a.code != b.code {
        out.push(format!("{label}: exit code {} became {}", a.code, b.code));
    }
    if how == Strictness::CodeOnly {
        return out;
    }
    // `ending`: the push commands cut after the other tag's mask.
    let ending = reference && sc.ending();
    let shape = |x: &[u8]| -> Vec<u8> {
        let shaped = match how {
            Strictness::RepoRecipe => mask::mask_hex(&mask::drop_trust_recipe_text(x)),
            Strictness::StopLayout => mask::cut_stop_block(x),
            Strictness::ProposeNote => mask::cut_propose_note(x),
            Strictness::OwnBlock => mask::cut_own_block(x),
            _ => x.to_vec(),
        };
        if ending {
            mask::cut_push_commands(&shaped)
        } else {
            shaped
        }
    };
    for (what, x, y) in [("stdout", &a.stdout, &b.stdout), ("stderr", &a.stderr, &b.stderr)] {
        let (x, y) = if attribution && what == "stderr" {
            (shape(&mask::cut_attribution(x)), shape(&mask::cut_attribution(y)))
        } else if after_attribution && what == "stdout" {
            (shape(&mask::drop_handoff_lines(x)), shape(&mask::drop_handoff_lines(y)))
        } else {
            (shape(x), shape(y))
        };
        if x != y {
            out.push(format!("{label}: {}", bytes_diff(what, &x, &y)));
        }
    }
    match (&a.pty, &b.pty) {
        // The stop's frames and the short ending are new; expected-v2/ pins them.
        _ if how == Strictness::StopLayout || ending || attributes => {}
        (Some(x), Some(y)) => {
            let terminal = |t: &[u8]| shape(&mask::collapse_carriage_returns(t));
            let (x, y) = (terminal(x), terminal(y));
            if x != y {
                let mut text = format!("{label}: terminal output differs");
                if let (Some(sa), Some(sb)) = (&a.screen, &b.screen)
                    && sa != sb
                {
                    text.push_str(&format!("\nfinal screen:\n{}", diff::lines(sa, sb, 2, 40)));
                }
                text.push_str(&format!("\n{}", frames_diff(&x, &y)));
                out.push(text);
            }
        }
        (None, None) => {}
        _ => out.push(format!("{label}: only one side ran on a terminal")),
    }
    if how == Strictness::RepoRecipe || attributes || after_attribution {
        return out;
    }
    // 0.1.x wrote names bare, without Markdown links; an `ending` scenario's
    // report has push and fix sections 0.1.x never wrote.
    let report = |r: &Option<Vec<u8>>| -> Option<Vec<u8>> {
        r.as_ref().map(|r| match (reference, ending) {
            (true, true) => mask::cut_report_sections(&mask::unlink_markdown(r)),
            (true, false) => mask::unlink_markdown(r),
            _ => r.clone(),
        })
    };
    let (report_a, report_b) = (report(&a.report), report(&b.report));
    for (what, x, y) in [
        ("report.md", &report_a, &report_b),
        ("report files", &a.files, &b.files),
    ] {
        match (x, y) {
            (Some(x), Some(y)) if x != y => out.push(format!("{label}: {}", bytes_diff(what, x, y))),
            (Some(_), None) => out.push(format!("{label}: {what} is missing")),
            (None, Some(_)) => out.push(format!("{label}: {what} is new")),
            _ => {}
        }
    }
    out
}

fn compare(sc: &Scenario, a: &[RunRecord], b: &[RunRecord], how: Strictness, reference: bool) -> Vec<String> {
    (0..sc.run.len())
        .flat_map(|n| compare_run(sc, n, a, b, how, reference))
        .collect()
}

/// Runs whose exit code is not the scenario's `expect_code`.
fn expectations(sc: &Scenario, who: &str, records: &[RunRecord]) -> Vec<String> {
    sc.run
        .iter()
        .zip(records)
        .enumerate()
        .filter_map(|(n, (spec, r))| {
            let want = spec.expect_code?;
            (r.code != want.to_string()).then(|| {
                format!(
                    "run {} ({}): the {who} exited with {}, the scenario expects {want}\n{}",
                    n + 1,
                    spec.label(),
                    r.code,
                    diff::escape(&[&r.stdout[..], &r.stderr[..], r.pty.as_deref().unwrap_or_default()].concat())
                )
            })
        })
        .collect()
}

/// The reference's exit codes are expected too, unless the scenario compares
/// nothing with it (`compare = "none"`: the codes differ on purpose).
fn reference_expectations(sc: &Scenario, records: &[RunRecord]) -> Vec<String> {
    if sc.compare == Some(CompareMode::None) {
        return Vec::new();
    }
    expectations(sc, "reference", records)
}

/// The full Rust output pinned in `expected-v2/` for `recipe-format`,
/// `stop-layout`, `propose-note`, `own-block`, `ending` and `attribution` scenarios.
fn expected_v2(sc: &Scenario, subject: &Bin, records: &[RunRecord]) -> Res<Vec<String>> {
    let dir = parity_dir().join("expected-v2").join(&sc.id);
    if subject.format != Format::V2 || !sc.pins_v2() {
        return Ok(Vec::new());
    }
    if !dir.exists() {
        // Without a full 0.1.2 comparison, expected-v2/ is what pins the new output.
        if matches!(
            sc.strictness(),
            Strictness::Nothing
                | Strictness::StopLayout
                | Strictness::ProposeNote
                | Strictness::OwnBlock
                | Strictness::Ending
        ) || sc.ending()
            || sc.attribution()
        {
            return Err(format!(
                "no recorded results in {}; record them with cargo xtask parity record --v2",
                dir.display()
            ));
        }
        return Ok(Vec::new());
    }
    let pinned = load_expected(&dir, sc.run.len())?;
    Ok(compare(sc, &pinned, records, Strictness::Full, false)
        .into_iter()
        .map(|d| format!("expected-v2: {d}"))
        .collect())
}

/// Runs one scenario in the configured mode; the failures it found.
fn execute(cfg: &Config, path: &Path) -> Res<Vec<String>> {
    let sc = Scenario::load(path)?;
    let mut worlds = Vec::new();
    let failures = match &cfg.mode {
        Mode::Record(reference) => {
            let (records, root) = record(&sc, reference)?;
            worlds.push(root);
            let failures = reference_expectations(&sc, &records);
            if failures.is_empty() {
                write_expected(&parity_dir().join("expected").join(&sc.id), &records)?;
            }
            failures
        }
        Mode::Compare(reference) => {
            let (a, root_a) = record(&sc, reference)?;
            let (b, root_b) = record(&sc, &cfg.subject)?;
            worlds.extend([root_a, root_b]);
            let mut failures = reference_expectations(&sc, &a);
            failures.extend(expectations(&sc, "subject", &b));
            failures.extend(compare(&sc, &a, &b, sc.strictness(), true));
            failures.extend(expected_v2(&sc, &cfg.subject, &b)?);
            failures
        }
        Mode::RecordV2 => {
            if !sc.pins_v2() {
                return Ok(Vec::new());
            }
            let (records, root) = record(&sc, &cfg.subject)?;
            worlds.push(root);
            let failures = expectations(&sc, "subject", &records);
            if failures.is_empty() {
                write_expected(&parity_dir().join("expected-v2").join(&sc.id), &records)?;
            }
            failures
        }
        Mode::Check => {
            let dir = parity_dir().join("expected").join(&sc.id);
            // A scenario that compares nothing with 0.1.2 may have no recording of it.
            let expected = if sc.strictness() == Strictness::Nothing && !dir.exists() {
                None
            } else {
                Some(load_expected(&dir, sc.run.len())?)
            };
            let (b, root) = record(&sc, &cfg.subject)?;
            worlds.push(root);
            let mut failures = expectations(&sc, "subject", &b);
            if let Some(expected) = &expected {
                failures.extend(compare(&sc, expected, &b, sc.strictness(), true));
            }
            failures.extend(expected_v2(&sc, &cfg.subject, &b)?);
            failures
        }
    };
    if cfg.keep && !failures.is_empty() {
        let kept = worlds
            .iter()
            .map(|w| w.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Ok(failures.into_iter().chain([format!("worlds kept at {kept}")]).collect());
    }
    Ok(failures)
}

fn describe(cfg: &Config) -> String {
    let subject = format!(
        "{} ({})",
        cfg.subject.path.display(),
        if cfg.subject.format == Format::V1 { "v1" } else { "v2" }
    );
    match &cfg.mode {
        Mode::Compare(r) => format!("compare: {subject} against {}", r.path.display()),
        Mode::Check => format!("check: {subject} against tests/parity/expected"),
        Mode::Record(r) => format!("record: {} into tests/parity/expected", r.path.display()),
        Mode::RecordV2 => format!("record v2: {subject} into tests/parity/expected-v2"),
    }
}

fn run(args: &[String]) -> Res<bool> {
    let args = parse_args(args)?;
    // Scenarios are not libtest tests: nothing to list, nothing ignored.
    if args.list || args.ignored {
        return Ok(true);
    }
    let cfg = config(&args)?;
    let enabled = scenario::enabled(&parity_dir().join("enabled.txt"))?;
    let paths = scenario::select(&parity_dir().join("scenarios"), &enabled, &cfg.selection)?;
    let count = paths.len();
    println!(
        "\nrunning {count} parity scenario{} ({})",
        if count == 1 { "" } else { "s" },
        describe(&cfg)
    );
    let queue = Arc::new(Mutex::new(paths.into_iter().collect::<VecDeque<_>>()));
    let (tx, rx) = mpsc::channel();
    let mut failed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    std::thread::scope(|s| {
        for _ in 0..cfg.jobs.min(count.max(1)) {
            let (queue, tx, cfg) = (queue.clone(), tx.clone(), &cfg);
            s.spawn(move || {
                loop {
                    let Some(path) = queue.lock().unwrap().pop_front() else {
                        break;
                    };
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| execute(cfg, &path)))
                        .unwrap_or_else(|p| {
                            let why = p
                                .downcast_ref::<String>()
                                .cloned()
                                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                                .unwrap_or_default();
                            Err(format!("panicked: {why}"))
                        });
                    let _ = tx.send((path, result));
                }
            });
        }
        drop(tx);
        for (path, result) in rx {
            let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let failures = result.unwrap_or_else(|e| vec![e]);
            println!(
                "scenario {id} ... {}",
                if failures.is_empty() { "ok" } else { "FAILED" }
            );
            if !failures.is_empty() {
                failed.insert(id, failures);
            }
        }
    });
    if !failed.is_empty() {
        println!("\nfailures:");
        for (id, failures) in &failed {
            println!("\n---- {id} ----");
            for f in failures {
                println!("{f}\n");
            }
        }
    }
    let ok = failed.is_empty();
    println!(
        "\ntest result: {}. {} passed; {} failed\n",
        if ok { "ok" } else { "FAILED" },
        count - failed.len(),
        failed.len()
    );
    Ok(ok)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match run(&args) {
        Ok(true) => 0,
        Ok(false) => 101,
        Err(e) => {
            eprintln!("parity: {e}");
            101
        }
    };
    std::process::exit(code);
}
