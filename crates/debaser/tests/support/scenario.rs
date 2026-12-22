//! Parity scenario files (contracts/parity.md "Scenario file"):
//! `tests/parity/scenarios/<id>.toml`, the list of enabled ids, and the
//! selection of scenarios a parity run covers.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::world::{Action, GhMode, InterruptAfter, Invocation, Resize, Variants};

/// The tags a scenario may carry: `recipe-format` (FR-031 of spec 006),
/// `stop-layout` (spec 007: the stop block changed on purpose),
/// `propose-note` (spec 010: the plain `move --propose` prints a merged-state
/// note the 0.1.x reference never had), `own-block` (spec 011: `status`
/// ends its hints with the own-branch block the reference never had) and
/// `ending` (spec 013: the live view's short ending, `debaser push` in the
/// push commands, the report's `## Pushes` and `## Agent fixes to review`) and
/// `attribution` (spec 016: other runs, and other patches named).
/// `ending` and `attribution` combine with any other tag: each is read on its own.
pub const TAGS: &[&str] = &[
    "recipe-format",
    "stop-layout",
    "propose-note",
    "own-block",
    "ending",
    "attribution",
];

/// How strictly two records of a scenario are compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strictness {
    /// every recorded artifact, byte for byte
    Full,
    /// allowed difference `recipe-format`: the exit code only
    CodeOnly,
    /// `recipe-format` with a repository recipe: the exit code, and the
    /// output with hex ids masked and the trust question's recipe text removed
    RepoRecipe,
    /// `compare = "none"`: the v2 output differs on purpose, exit code too
    Nothing,
    /// `stop-layout` (spec 007): everything but the stop block, which is cut
    /// out of standard output and standard error; terminal frames are left
    /// to `expected-v2/`
    StopLayout,
    /// `propose-note` (spec 010): everything, but the plain `move --propose`'s
    /// merged-state note line, which the reference never printed and is cut;
    /// the whole new output is pinned in `expected-v2/`
    ProposeNote,
    /// `own-block` (spec 011): everything, but `status`'s own-branch block
    /// (its heading and indented lines), which the reference never printed and
    /// is cut; the whole new output is pinned in `expected-v2/`
    OwnBlock,
    /// `ending` alone (spec 013): everything but the push commands, the
    /// pushed-branch status hint and the report's push and fix sections,
    /// which are cut; terminal frames are left to `expected-v2/`. With another
    /// tag, that tag's strictness, and the `ending` cuts on top
    /// ([`Scenario::ending`]).
    Ending,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub id: String,
    pub title: String,
    /// behavior-contract rows the scenario covers
    #[serde(default)]
    pub covers: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// with `recipe-format`: what is compared against the reference when the
    /// v2 output differs on purpose (FR-031): `code` (exit codes only, also
    /// with a repository recipe) or `none` (only the pinned `expected-v2/`);
    /// with `stop-layout`, `none` marks a scenario added after the port, which
    /// has no 0.1.2 recording
    pub compare: Option<CompareMode>,
    #[serde(default)]
    pub world: WorldSpec,
    /// the local recipe, per format
    pub recipe: Option<Variants>,
    /// `.debaser/recipe.toml` at the upstream tip, per format
    pub repo_recipe: Option<Variants>,
    #[serde(default)]
    pub setup: Vec<Action>,
    pub run: Vec<RunSpec>,
}

/// A scenario's `compare` key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompareMode {
    /// exit codes only
    Code,
    /// nothing: the reference's results are recorded but not compared
    None,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldSpec {
    /// `DEBASER_TEST_CLOCK`; the git dates derive from it
    pub clock: Option<u64>,
    pub gh: Option<GhMode>,
    /// `"stub"`: the stub steps as the local recipe
    pub steps: Option<StepsMode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepsMode {
    Stub,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TtySpec {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunSpec {
    pub args: Vec<String>,
    pub tty: Option<TtySpec>,
    #[serde(default)]
    pub answers: Vec<String>,
    /// on a terminal, each answer waits until the output since the previous
    /// answer contains this text
    pub answer_after: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub expect_code: Option<i32>,
    #[serde(default)]
    pub resize: Vec<Resize>,
    /// world actions applied just before this run
    #[serde(default)]
    pub setup: Vec<Action>,
    /// the working directory, relative to the world root (default `clone`)
    pub cwd: Option<String>,
    pub interrupt_after: Option<InterruptAfter>,
    /// seconds (default 120)
    pub timeout: Option<u64>,
}

impl RunSpec {
    pub fn invocation(&self) -> Invocation {
        let mut inv = Invocation::new(&[]);
        inv.args = self.args.clone();
        inv.tty = self.tty.map(|t| (t.cols, t.rows));
        inv.answers = self.answers.clone();
        inv.answer_after = self.answer_after.clone();
        inv.env = self.env.clone();
        inv.cwd = self.cwd.clone();
        inv.resize = self.resize.clone();
        inv.interrupt = self.interrupt_after.clone();
        if let Some(secs) = self.timeout {
            inv.timeout = Duration::from_secs(secs);
        }
        inv
    }

    /// A short label for messages: the arguments.
    pub fn label(&self) -> String {
        if self.args.is_empty() {
            "(no arguments)".into()
        } else {
            self.args.join(" ")
        }
    }
}

impl Scenario {
    /// Reads and checks the scenario file at `path`.
    pub fn load(path: &Path) -> Result<Scenario, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let scenario: Scenario = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        scenario.check(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(scenario)
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    /// How the scenario is compared with its 0.1.2 recording.
    pub fn strictness(&self) -> Strictness {
        match self.compare {
            Some(CompareMode::Code) => return Strictness::CodeOnly,
            Some(CompareMode::None) => return Strictness::Nothing,
            None => {}
        }
        match (self.has_tag("recipe-format"), self.has_repo_recipe()) {
            (true, false) => Strictness::CodeOnly,
            (true, true) => Strictness::RepoRecipe,
            (false, _) if self.has_tag("stop-layout") => Strictness::StopLayout,
            (false, _) if self.has_tag("propose-note") => Strictness::ProposeNote,
            (false, _) if self.has_tag("own-block") => Strictness::OwnBlock,
            (false, _) if self.ending() => Strictness::Ending,
            (false, _) => Strictness::Full,
        }
    }

    /// Whether its comparison with 0.1.x cuts what spec 013 changed on
    /// purpose, after any other tag's mask, and leaves its terminal output to
    /// `expected-v2/` (research R13).
    pub fn ending(&self) -> bool {
        self.has_tag("ending")
    }

    /// Whether its comparison with 0.1.x leaves out what spec 016 changed on
    /// purpose, together with any other tag's mask: the attribution on standard
    /// error; `report.md` and the report files from the first run that
    /// attributes on, as later runs report its result again; the terminal
    /// output of the runs that attribute and the `handoff:` lines of the runs
    /// after them. `expected-v2/` pins it all.
    pub fn attribution(&self) -> bool {
        self.has_tag("attribution")
    }

    /// Whether its full Rust output is pinned in `expected-v2/` too.
    pub fn pins_v2(&self) -> bool {
        self.has_tag("recipe-format")
            || self.has_tag("stop-layout")
            || self.has_tag("propose-note")
            || self.has_tag("own-block")
            || self.ending()
            || self.attribution()
    }

    /// Whether any part of the scenario commits a repository recipe.
    pub fn has_repo_recipe(&self) -> bool {
        let repo = |actions: &[Action]| actions.iter().any(|a| matches!(a, Action::RepoRecipe(_)));
        self.repo_recipe.is_some() || repo(&self.setup) || self.run.iter().any(|r| repo(&r.setup))
    }

    fn check(&self, path: &Path) -> Result<(), String> {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        if self.id != stem {
            return Err(format!("id {:?} differs from the file name {stem:?}", self.id));
        }
        if let Some(tag) = self.tags.iter().find(|t| !TAGS.contains(&t.as_str())) {
            return Err(format!("unknown tag {tag:?} (known: {})", TAGS.join(", ")));
        }
        if self.compare.is_some() && !self.pins_v2() {
            return Err("compare needs tags = [\"recipe-format\"] or [\"stop-layout\"]".into());
        }
        if self.compare == Some(CompareMode::Code) && !self.has_tag("recipe-format") {
            return Err("compare = \"code\" needs tags = [\"recipe-format\"]".into());
        }
        if self.has_repo_recipe() && !self.has_tag("recipe-format") {
            return Err("a scenario with a repository recipe must carry tags = [\"recipe-format\"]".into());
        }
        if self.recipe.is_some() && self.world.steps.is_some() {
            return Err("[recipe] and world.steps both write the local recipe; use one".into());
        }
        if self.run.is_empty() {
            return Err("no [[run]]".into());
        }
        for (n, run) in self.run.iter().enumerate() {
            let at = |e: String| format!("run {}: {e}", n + 1);
            if !run.resize.is_empty() && run.tty.is_none() {
                return Err(at("resize needs tty".into()));
            }
            if run.answer_after.is_some() && run.tty.is_none() {
                return Err(at("answer_after needs tty".into()));
            }
            if let Some(i) = &run.interrupt_after {
                i.check(run.tty.is_some()).map_err(at)?;
            }
            if let Some(t) = run.tty
                && (t.cols == 0 || t.rows == 0)
            {
                return Err(at("tty needs cols and rows above 0".into()));
            }
        }
        Ok(())
    }
}

/// The ids in `enabled.txt`: one per line; blank lines and `#` comments skipped.
pub fn enabled(path: &Path) -> Result<Vec<String>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect())
}

/// Which scenarios a run covers.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    /// every scenario file, not only the enabled ones
    pub all: bool,
    /// substrings of ids to run (any of them); empty runs all
    pub filters: Vec<String>,
    /// substrings of ids to skip
    pub skips: Vec<String>,
    /// filters match whole ids
    pub exact: bool,
}

/// The scenario files to run, sorted by id. Fails when `enabled.txt` names an
/// id without a scenario file.
pub fn select(dir: &Path, enabled_ids: &[String], sel: &Selection) -> Result<Vec<PathBuf>, String> {
    let mut files: BTreeMap<String, PathBuf> = BTreeMap::new();
    if dir.exists() {
        for entry in fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .flatten()
        {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "toml")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                files.insert(stem.to_string(), path);
            }
        }
    }
    let missing: Vec<&String> = enabled_ids.iter().filter(|id| !files.contains_key(*id)).collect();
    if !missing.is_empty() {
        return Err(format!(
            "enabled.txt names scenarios without a file in {}: {}",
            dir.display(),
            missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    let matches = |id: &str, f: &String| if sel.exact { id == f } else { id.contains(f.as_str()) };
    Ok(files
        .into_iter()
        .filter(|(id, _)| sel.all || enabled_ids.contains(id))
        .filter(|(id, _)| sel.filters.is_empty() || sel.filters.iter().any(|f| matches(id, f)))
        .filter(|(id, _)| !sel.skips.iter().any(|s| id.contains(s.as_str())))
        .map(|(_, path)| path)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn dir(files: &[(&str, &str)]) -> Dir {
        static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("debaser-scenarios-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        for (name, text) in files {
            fs::write(d.join(name), text).unwrap();
        }
        Dir(d)
    }

    const MINIMAL: &str = "id = \"a\"\ntitle = \"t\"\n[[run]]\nargs = [\"list\"]\n";

    #[test]
    fn the_contract_example_loads() {
        let text = r##"
id = "build-three-sources"
title = "a PR, a fork branch and an own branch merge and build"
covers = ["contract:14", "contract:15"]

[world]
clock = 1793786400000
gh = "stub"
steps = "stub"

[[setup]]
pull_request = { repo = "acme/widget", number = 1, file = "a.txt" }
[[setup]]
fork_branch = { name = "feature", file = "b.txt" }
[[setup]]
stub_gh."acme/widget#1" = { state = "OPEN", title = "one" }

[[run]]
args = ["add", "#1"]
[[run]]
args = ["build"]
tty = { cols = 100, rows = 40 }
answers = ["y"]
env = { NO_COLOR = "1" }
expect_code = 0
resize = [{ after_event = 12, cols = 80, rows = 24 }]
setup = [{ upstream_moves = { file = "c.txt" } }]
[[run]]
args = ["rebase"]
tty = { cols = 100, rows = 40 }
answers = ["y"]
answer_after = "[y/N]"
resize = [{ after_event = 3, cols = 80, rows = 24, touch = "held" }]
"##;
        let d = dir(&[("build-three-sources.toml", text)]);
        let s = Scenario::load(&d.0.join("build-three-sources.toml")).unwrap();
        assert_eq!(s.setup.len(), 3);
        assert_eq!(s.run[1].invocation().tty, Some((100, 40)));
        assert_eq!(s.run[1].setup.len(), 1);
        let inv = s.run[2].invocation();
        assert_eq!(inv.answer_after.as_deref(), Some("[y/N]"));
        assert_eq!(inv.resize[0].touch.as_deref(), Some("held"));
    }

    #[test]
    fn a_repository_recipe_without_the_tag_is_rejected() {
        let text = format!("{MINIMAL}[repo_recipe]\nv1 = \"x\"\nv2 = \"y\"\n");
        let d = dir(&[("a.toml", &text)]);
        let err = Scenario::load(&d.0.join("a.toml")).unwrap_err();
        assert!(
            err.ends_with("a scenario with a repository recipe must carry tags = [\"recipe-format\"]"),
            "{err}"
        );
        let action = "id = \"a\"\ntitle = \"t\"\n[[run]]\nargs = [\"list\"]\nsetup = [{ repo_recipe = { v1 = \"x\", v2 = \"y\" } }]\n";
        let d = dir(&[("a.toml", action)]);
        assert!(Scenario::load(&d.0.join("a.toml")).is_err());
        let tagged = format!("tags = [\"recipe-format\"]\n{MINIMAL}[repo_recipe]\nv1 = \"x\"\nv2 = \"y\"\n");
        let d = dir(&[("a.toml", &tagged)]);
        assert!(Scenario::load(&d.0.join("a.toml")).unwrap().has_repo_recipe());
    }

    /// Spec 013, research R13: `ending` alone has its own strictness; with
    /// `stop-layout` the stop cut stays and the `ending` cuts come on top.
    #[test]
    fn a_scenario_tagged_stop_layout_and_ending_keeps_the_stop_cut_and_gains_the_push_cut() {
        let load = |text: &str| {
            let d = dir(&[("a.toml", text)]);
            Scenario::load(&d.0.join("a.toml")).unwrap()
        };
        let ending = load(&format!("tags = [\"ending\"]\n{MINIMAL}"));
        assert_eq!(ending.strictness(), Strictness::Ending);
        assert!(ending.ending() && ending.pins_v2());
        let both = load(&format!("tags = [\"stop-layout\", \"ending\"]\n{MINIMAL}"));
        assert_eq!(both.strictness(), Strictness::StopLayout);
        assert!(both.ending() && both.pins_v2());
        let stop = load(&format!("tags = [\"stop-layout\"]\n{MINIMAL}"));
        assert!(!stop.ending());
        assert!(!load(MINIMAL).ending());
    }

    #[test]
    fn the_tags_pick_how_strictly_a_scenario_is_compared() {
        let load = |text: &str| {
            let d = dir(&[("a.toml", text)]);
            Scenario::load(&d.0.join("a.toml")).unwrap()
        };
        let plain = load(MINIMAL);
        assert_eq!(plain.strictness(), Strictness::Full);
        assert!(!plain.pins_v2());
        let stop = load(&format!("tags = [\"stop-layout\"]\n{MINIMAL}"));
        assert_eq!(stop.strictness(), Strictness::StopLayout);
        assert!(stop.pins_v2());
        // Spec 010's merged-state note: cut from the 0.1.2 comparison, pinned in expected-v2/.
        let note = load(&format!("tags = [\"propose-note\"]\n{MINIMAL}"));
        assert_eq!(note.strictness(), Strictness::ProposeNote);
        assert!(note.pins_v2());
        let recipe = load(&format!("tags = [\"recipe-format\"]\n{MINIMAL}"));
        assert_eq!(recipe.strictness(), Strictness::CodeOnly);
        // The recipe format's allowed difference is the wider one.
        let both = load(&format!("tags = [\"recipe-format\", \"stop-layout\"]\n{MINIMAL}"));
        assert_eq!(both.strictness(), Strictness::CodeOnly);
        let none = load(&format!("tags = [\"recipe-format\"]\ncompare = \"none\"\n{MINIMAL}"));
        assert_eq!(none.strictness(), Strictness::Nothing);
        // A stop added after the port has no 0.1.2 recording: expected-v2/ alone pins it.
        let new = load(&format!("tags = [\"stop-layout\"]\ncompare = \"none\"\n{MINIMAL}"));
        assert_eq!(new.strictness(), Strictness::Nothing);
        let d = dir(&[(
            "a.toml",
            &format!("tags = [\"stop-layout\"]\ncompare = \"code\"\n{MINIMAL}"),
        )]);
        let err = Scenario::load(&d.0.join("a.toml")).unwrap_err();
        assert!(
            err.ends_with("compare = \"code\" needs tags = [\"recipe-format\"]"),
            "{err}"
        );
    }

    /// Spec 016, research R8: `attribution` does not pick a strictness, so it
    /// also applies where `stop-layout` or nothing else does.
    #[test]
    fn the_attribution_tag_adds_to_any_other_comparison() {
        let load = |tags: &str| {
            let d = dir(&[("a.toml", &format!("tags = [{tags}]\n{MINIMAL}"))]);
            Scenario::load(&d.0.join("a.toml")).unwrap()
        };
        let alone = load("\"attribution\"");
        assert_eq!(alone.strictness(), Strictness::Full);
        assert!(alone.attribution() && alone.pins_v2());
        let stop = load("\"stop-layout\", \"attribution\"");
        assert_eq!(stop.strictness(), Strictness::StopLayout);
        assert!(stop.attribution() && !stop.ending());
        assert!(!load("\"stop-layout\"").attribution());
    }

    #[test]
    fn mistakes_in_a_scenario_are_named() {
        let cases = [
            (
                "id = \"b\"\ntitle = \"t\"\n[[run]]\nargs = []\n",
                "differs from the file name",
            ),
            (
                "id = \"a\"\ntitle = \"t\"\ntags = [\"slow\"]\n[[run]]\nargs = []\n",
                "unknown tag",
            ),
            ("id = \"a\"\ntitle = \"t\"\n", "missing field `run`"),
            ("id = \"a\"\ntitle = \"t\"\nrun = []\n", "no [[run]]"),
            (
                "id = \"a\"\ntitle = \"t\"\n[[run]]\nargs = []\nbogus = 1\n",
                "unknown field `bogus`",
            ),
            (
                "id = \"a\"\ntitle = \"t\"\n[[run]]\nargs = []\nresize = [{ after_event = 1, cols = 80, rows = 24 }]\n",
                "resize needs tty",
            ),
            (
                "id = \"a\"\ntitle = \"t\"\n[[run]]\nargs = []\nanswers = [\"y\"]\nanswer_after = \"?\"\n",
                "answer_after needs tty",
            ),
            (
                "id = \"a\"\ntitle = \"t\"\n[[run]]\nargs = []\ninterrupt_after = { event = 3, signal = \"INT\" }\n",
                "needs tty",
            ),
            (
                "id = \"a\"\ntitle = \"t\"\n[[run]]\nargs = []\ninterrupt_after = { text = \"x\", signal = \"KILL\" }\n",
                "unknown signal",
            ),
            (
                "id = \"a\"\ntitle = \"t\"\n[world]\nsteps = \"stub\"\n[recipe]\nv1 = \"\"\nv2 = \"\"\n[[run]]\nargs = []\n",
                "use one",
            ),
            (
                "id = \"a\"\ntitle = \"t\"\n[[setup]]\npull_request = { number = 1, file = \"a\", bogus = 1 }\n[[run]]\nargs = []\n",
                "unknown field `bogus`",
            ),
            (
                "id = \"a\"\ntitle = \"t\"\n[[setup]]\nmerge_everything = {}\n[[run]]\nargs = []\n",
                "unknown variant `merge_everything`",
            ),
        ];
        for (text, want) in cases {
            let d = dir(&[("a.toml", text)]);
            let err = Scenario::load(&d.0.join("a.toml")).unwrap_err();
            assert!(err.contains(want), "{want:?} not in {err}");
        }
    }

    #[test]
    fn selection_follows_enabled_all_and_filters() {
        let d = dir(&[
            ("cli-help.toml", ""),
            ("cli-version.toml", ""),
            ("build-pr.toml", ""),
            ("notes.md", ""),
        ]);
        let ids = |paths: Vec<PathBuf>| -> Vec<String> {
            paths
                .iter()
                .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        let enabled = vec!["cli-help".to_string()];
        assert_eq!(
            ids(select(&d.0, &enabled, &Selection::default()).unwrap()),
            ["cli-help"]
        );
        let all = Selection {
            all: true,
            ..Default::default()
        };
        assert_eq!(
            ids(select(&d.0, &enabled, &all).unwrap()),
            ["build-pr", "cli-help", "cli-version"]
        );
        let cli = Selection {
            all: true,
            filters: vec!["cli-".into()],
            skips: vec!["version".into()],
            exact: false,
        };
        assert_eq!(ids(select(&d.0, &enabled, &cli).unwrap()), ["cli-help"]);
        let exact = Selection {
            all: true,
            filters: vec!["cli".into()],
            exact: true,
            ..Default::default()
        };
        assert!(select(&d.0, &enabled, &exact).unwrap().is_empty());
        let err = select(&d.0, &["gone".to_string()], &Selection::default()).unwrap_err();
        assert!(
            err.contains("enabled.txt names scenarios without a file") && err.ends_with(": gone"),
            "{err}"
        );
    }

    #[test]
    fn enabled_ids_skip_blank_lines_and_comments() {
        let d = dir(&[("enabled.txt", "# US1\n\ncli-help\n  status-clean  \n")]);
        assert_eq!(enabled(&d.0.join("enabled.txt")).unwrap(), ["cli-help", "status-clean"]);
    }
}
