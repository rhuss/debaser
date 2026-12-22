//! Trusting the recipe a project commits (layer 3, FR-042; port of
//! `src/recipes/trust.ts`) with the trust record v2 (data-model.md "Trust record").

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ask::{Answer, Question};
use crate::core::clock;
use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::json::write_json_atomic;
use crate::core::paths::Paths;
use crate::core::text::visible;
use crate::git::git::git;
use crate::recipes::format::RecipeFile;
use crate::recipes::resolve::Layer;
use crate::recipes::validate::{LayerKind, parse_recipe};

/// Where a project keeps the recipe it shares with debaser users.
pub const REPO_RECIPE_PATH: &str = ".debaser/recipe.toml";
/// The trust record's format version.
pub const VERSION: u64 = 2;

/// `trust.json`: the recipe hash trusted per upstream repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustStore {
    pub version: u64,
    pub trusted: BTreeMap<String, Trusted>,
}

/// One trusted recipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trusted {
    pub sha256: String,
    pub trusted_at: String,
}

impl Default for TrustStore {
    fn default() -> TrustStore {
        TrustStore {
            version: VERSION,
            trusted: BTreeMap::new(),
        }
    }
}

/// The trust record; empty when there is none or it can't be read.
pub fn load_trust(dir: &Path) -> TrustStore {
    std::fs::read_to_string(Paths::new(dir).trust())
        .ok()
        .and_then(|text| serde_json::from_str::<TrustStore>(&text).ok())
        .filter(|t| t.version == VERSION)
        .unwrap_or_default()
}

pub fn save_trust(dir: &Path, store: &TrustStore) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    write_json_atomic(&Paths::new(dir).trust(), store)
}

/// The SHA-256 of `text`, as lowercase hex.
pub fn fingerprint(text: &[u8]) -> String {
    Sha256::digest(text).iter().map(|b| format!("{b:02x}")).collect()
}

/// The project's recipe at a commit, as read from git.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoRecipe {
    pub text: String,
    pub recipe: RecipeFile,
    /// The hash a trust covers: the recipe and the prompt files it names.
    pub sha256: String,
    /// The layer id, `repo:.debaser/recipe.toml@<sha7>`.
    pub id: String,
}

/// `.debaser/<path>` at `tip` (a leading `./` dropped), or `None`.
fn show(repo: &Path, tip: &str, path: &str) -> Option<String> {
    let spec = format!("{tip}:.debaser/{}", path.strip_prefix("./").unwrap_or(path));
    let out = git(repo, &["show", &spec]);
    out.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The project's recipe at `tip`, read from git, never from a patch or the
/// merged tree (FR-042); `None` when the project has none. A recipe in the
/// 0.1.x format, or one that isn't valid, is refused here, before any hash
/// or trust question.
pub fn read_repo_recipe(repo: &Path, tip: &str) -> Result<Option<RepoRecipe>> {
    let out = git(repo, &["show", &format!("{tip}:{REPO_RECIPE_PATH}")]);
    if !out.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let sha7 = &tip[..tip.len().min(7)];
    let recipe = parse_recipe(&text, &format!("{REPO_RECIPE_PATH} at {sha7}"), LayerKind::Repository)?;
    // The prompt files the recipe names are part of what is trusted: a change to
    // one asks again, as a change to the recipe does (FR-042).
    let mut hashed = text.clone();
    let mut files = prompt_files(&recipe);
    files.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    for path in files {
        hashed.push('\0');
        hashed.push_str(path);
        hashed.push('\0');
        hashed.push_str(&show(repo, tip, path).unwrap_or_default());
    }
    Ok(Some(RepoRecipe {
        sha256: fingerprint(hashed.as_bytes()),
        id: format!("repo:{REPO_RECIPE_PATH}@{sha7}"),
        text,
        recipe,
    }))
}

/// The prompt files a recipe names, in prompt order.
fn prompt_files(recipe: &RecipeFile) -> Vec<&str> {
    recipe
        .prompts
        .iter()
        .flat_map(|p| p.iter())
        .filter_map(|(_, over)| over.file.as_deref())
        .collect()
}

/// What a recipe would run or write, for the trust question.
pub fn commands_of(recipe: &RecipeFile) -> Vec<String> {
    let mut all = runs_of(recipe);
    all.extend(
        prompt_files(recipe)
            .iter()
            .map(|p| visible(&format!("agent prompt from: .debaser/{p}"))),
    );
    all
}

/// An argument as a confirmation shows it: quoted with its escapes when it is
/// empty or holds spaces, quotes or control characters, so two different
/// argument lists never read the same (`["sh", "-c", "echo safe"]` and
/// `["sh", "-c", "echo", "safe"]` run differently and show differently).
pub fn shown_arg(arg: &str) -> String {
    let plain = !arg.is_empty()
        && !arg
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '\\'));
    if plain { arg.to_string() } else { format!("{arg:?}") }
}

/// The runs of a recipe, their prompts left out, each argument through
/// `show`. `{tests}` is filled by the rule a full run uses
/// ([`crate::steps::commands::expand_tests`]): with the step's own scope, or
/// nothing when the step names none, so a step without one shows the command
/// that runs every test. `{artifact}` and `{root}` stay as written: only a
/// run knows them.
fn runs_with(recipe: &RecipeFile, show: fn(&str) -> String) -> Vec<String> {
    let mut all: Vec<String> = recipe
        .steps
        .iter()
        .flatten()
        .map(|s| {
            let run: Vec<String> = s
                .run
                .iter()
                .flat_map(|arg| crate::steps::commands::expand_tests(arg, s.tests.as_deref().unwrap_or(&[])))
                .map(|arg| show(&arg))
                .collect();
            format!("{}: {}", s.name, run.join(" "))
        })
        .collect();
    if let Some(a) = &recipe.artifact {
        if let Some(command) = a.after_install.as_ref().filter(|c| !c.is_empty()) {
            let run: Vec<String> = command.iter().map(|arg| show(arg)).collect();
            all.push(format!("after_install: {}", run.join(" ")));
        }
        if let Some(to) = &a.install_to {
            all.push(format!("installs the build at: {to}"));
        }
    }
    all.iter().map(|c| visible(c)).collect()
}

/// What a recipe would run or write, its prompts left out, as the trust
/// question and the reports show it: plain arguments, the run's
/// [`expand_tests`](crate::steps::commands::expand_tests) output joined with
/// spaces. The parity recordings pin this rendering to the reference
/// implementation's, so it must not change shape.
pub fn runs_of(recipe: &RecipeFile) -> Vec<String> {
    runs_with(recipe, str::to_string)
}

/// The same runs as the import confirmation shows them (spec 014, FR-021):
/// each argument through [`shown_arg`], so two argument lists that run
/// differently never read the same.
pub fn runs_of_shown(recipe: &RecipeFile) -> Vec<String> {
    runs_with(recipe, shown_arg)
}

/// Records `sha256` as trusted for the patch list's upstream.
pub fn record_trust(ctx: &Context, sha256: &str) -> Result<()> {
    let mut store = load_trust(&ctx.dir);
    store.trusted.insert(
        ctx.list_of()?.upstream.repo.clone(),
        Trusted {
            sha256: sha256.to_string(),
            trusted_at: clock::now_iso(),
        },
    );
    save_trust(&ctx.dir, &store)
}

/// The question `debaser trust` and a run ask about `found`.
pub fn trust_question(repo: &str, tip: &str, found: &RepoRecipe, changed: bool) -> Question {
    let sha7 = &tip[..tip.len().min(7)];
    let what = if changed {
        "changed since you trusted it"
    } else {
        "not trusted yet"
    };
    let mut lines = vec![format!(
        "The project's recipe {REPO_RECIPE_PATH} at {sha7} is {what}. It runs:"
    )];
    lines.extend(commands_of(&found.recipe).iter().map(|c| format!("  {c}")));
    lines.push("Trust it? [y/N] ".into());
    Question::TrustRecipe {
        repo: repo.to_string(),
        path: REPO_RECIPE_PATH.to_string(),
        sha7: sha7.to_string(),
        text: lines.join("\n"),
        changed,
    }
}

/// The repository layer of `found`: its prompt files are read from git at
/// `tip` and carried as text, since they are not on disk.
fn layer_of(repo: &Path, tip: &str, found: RepoRecipe) -> Result<Layer> {
    let mut file = found.recipe;
    if let Some(prompts) = file.prompts.as_mut() {
        for over in [
            &mut prompts.conflict,
            &mut prompts.check,
            &mut prompts.acceptance,
            &mut prompts.rebase_conflict,
            &mut prompts.rebase_check,
            &mut prompts.handoff,
        ]
        .into_iter()
        .flatten()
        {
            if let Some(path) = over.file.take() {
                let Some(text) = show(repo, tip, &path) else {
                    return Err(Error::msg(format!("{}: prompt file {path} does not exist", found.id)));
                };
                over.text = Some(text);
            }
        }
    }
    Ok(Layer {
        id: found.id,
        file,
        base_dir: None,
    })
}

/// Layer 3 at `tip`: the project's own recipe once trusted (FR-042). An
/// untrusted or changed one is asked about on a terminal, taken with
/// `--trust-recipe`, and refused (exit 1) without a terminal. With `peek`, an
/// untrusted recipe is left out instead of asked about.
pub fn repo_layer(ctx: &Context, tip: &str, peek: bool) -> Result<Option<Layer>> {
    let Some(found) = read_repo_recipe(&ctx.repo, tip)? else {
        return Ok(None);
    };
    let repo = ctx.list_of()?.upstream.repo.clone();
    let known = load_trust(&ctx.dir).trusted.remove(&repo);
    if known.as_ref().is_some_and(|k| k.sha256 == found.sha256) {
        return layer_of(&ctx.repo, tip, found).map(Some);
    }
    if peek {
        return Ok(None);
    }
    if ctx.trust_recipe {
        record_trust(ctx, &found.sha256)?;
        ctx.progress(&format!(
            "trusting {REPO_RECIPE_PATH} at {} (--trust-recipe)",
            &tip[..tip.len().min(7)]
        ));
        return layer_of(&ctx.repo, tip, found).map(Some);
    }
    let question = trust_question(&repo, tip, &found, known.is_some());
    if ctx.asker.ask(&question)? == Answer::Yes {
        record_trust(ctx, &found.sha256)?;
        return layer_of(&ctx.repo, tip, found).map(Some);
    }
    Err(Error::msg(format!(
        "the project's recipe {REPO_RECIPE_PATH} was not trusted; nothing was changed"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::{Asker, NoTerminalAsker};
    use crate::cli::output::{Captured, Output};
    use crate::core::patchlist::{Upstream, create};
    use crate::core::paths::Env;
    use crate::git::git::tests::Repo;
    use crate::recipes::format::PromptName;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    const RECIPE: &str = "version = 2\nbase = \"bun-ts\"\n[[steps]]\nname = \"lint\"\nrun = [\"bun\", \"lint\"]\nbefore = \"test\"\n[prompts.check]\nfile = \"check.md\"\n";

    /// A repository whose HEAD commits `.debaser/recipe.toml` (and `check.md`
    /// when given); returns it and the tip.
    fn project(recipe: Option<&str>, check: Option<&str>) -> (Repo, String) {
        let repo = Repo::new("trust");
        std::fs::create_dir_all(repo.dir.join(".debaser")).unwrap();
        repo.write("README.md", "x\n");
        if let Some(text) = recipe {
            repo.write(".debaser/recipe.toml", text);
        }
        if let Some(text) = check {
            repo.write(".debaser/check.md", text);
        }
        repo.run(&["add", "-A"]);
        repo.run(&["commit", "-q", "-m", "seed"]);
        let tip = repo.run(&["rev-parse", "HEAD"]);
        (repo, tip)
    }

    /// Answers every question with `answer` and remembers the questions.
    struct Scripted {
        answer: Answer,
        asked: Mutex<Vec<Question>>,
    }
    impl Asker for Scripted {
        fn ask(&self, q: &Question) -> Result<Answer> {
            self.asked.lock().unwrap().push(q.clone());
            Ok(self.answer.clone())
        }
    }

    fn context(repo: &Repo, asker: Box<dyn Asker>) -> (Context, Arc<Mutex<Captured>>, PathBuf) {
        let (out, buf) = Output::capture();
        let dir = repo.dir.join(".git/debaser");
        let mut ctx = Context::new(repo.dir.clone(), dir.clone(), Env::new(), out, asker);
        ctx.list = Some(create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        }));
        (ctx, buf, dir)
    }

    #[test]
    fn a_project_without_a_recipe_has_no_repository_layer() {
        let (repo, tip) = project(None, None);
        assert_eq!(read_repo_recipe(&repo.dir, &tip).unwrap(), None);
    }

    #[test]
    fn the_hash_covers_the_recipe_and_the_prompt_files_it_names() {
        let (repo, tip) = project(Some(RECIPE), Some("Fix it.\n"));
        let found = read_repo_recipe(&repo.dir, &tip).unwrap().unwrap();
        assert_eq!(found.id, format!("repo:.debaser/recipe.toml@{}", &tip[..7]));
        assert_eq!(
            found.sha256,
            fingerprint(format!("{RECIPE}\0check.md\0Fix it.\n").as_bytes())
        );
        let (other, other_tip) = project(Some(RECIPE), Some("Fix it better.\n"));
        assert_ne!(
            read_repo_recipe(&other.dir, &other_tip).unwrap().unwrap().sha256,
            found.sha256
        );
    }

    #[test]
    fn a_0_1_x_repository_recipe_is_refused_before_any_hash() {
        let (repo, tip) = project(Some("extends = \"bun-ts\"\n"), None);
        let err = read_repo_recipe(&repo.dir, &tip).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                ".debaser/recipe.toml at {} uses the recipe format of debaser 0.1.x",
                &tip[..7]
            )
        );
    }

    #[test]
    fn the_trust_question_lists_what_the_recipe_runs_with_control_characters_made_visible() {
        let recipe = parse_recipe(
            "version = 2\n[artifact]\ninstall_to = \"bin/x\"\nafter_install = [\"reload\", \"\\u001b[2J\"]\n[[steps]]\nname = \"t\"\nrun = [\"echo\", \"a\\u202eb\"]\n[prompts.handoff]\nfile = \"./handoff.md\"\n",
            "x",
            LayerKind::Repository,
        )
        .unwrap();
        assert_eq!(
            commands_of(&recipe),
            [
                "t: echo a\\u202eb",
                "after_install: reload \\u001b[2J",
                "installs the build at: bin/x",
                "agent prompt from: .debaser/./handoff.md",
            ]
        );
    }

    /// `{tests}` shows as the command a full run runs: the step's scope, or
    /// nothing when the step names none (every test runs then).
    #[test]
    fn the_trust_question_shows_the_command_with_tests_filled() {
        let recipe = parse_recipe(
            "version = 2\n\
             [[steps]]\nname = \"test\"\nrun = [\"bun\", \"test\", \"{tests}\", \"--timeout\", \"60000\"]\ntests = [\"src\"]\n\
             [[steps]]\nname = \"all\"\nrun = [\"bun\", \"test\", \"{tests}\"]\n\
             [[steps]]\nname = \"quoted\"\nrun = [\"sh\", \"-c\", \"bun test {tests}\"]\ntests = [\"a test.ts\", \"src\"]\n",
            "x",
            LayerKind::Repository,
        )
        .unwrap();
        assert_eq!(
            runs_of(&recipe),
            [
                "test: bun test src --timeout 60000".to_string(),
                "all: bun test".to_string(),
                "quoted: sh -c bun test 'a test.ts' src".to_string(),
            ]
        );
    }

    /// The question shows the command a run executes: every step's line is
    /// exactly the run's [`expand`] output, so the two cannot drift apart.
    #[test]
    fn the_tests_placeholder_fills_the_same_in_the_question_and_a_full_run() {
        let recipe = parse_recipe(
            "version = 2\n\
             [[steps]]\nname = \"test\"\nrun = [\"bun\", \"test\", \"{tests}\", \"--timeout\", \"60000\"]\ntests = [\"src\"]\n\
             [[steps]]\nname = \"all\"\nrun = [\"bun\", \"test\", \"{tests}\"]\n\
             [[steps]]\nname = \"quoted\"\nrun = [\"sh\", \"-c\", \"bun test {tests}\"]\ntests = [\"a test.ts\", \"src\"]\n\
             [[steps]]\nname = \"noscope\"\nrun = [\"make\", \"{artifact}\"]\n",
            "x",
            LayerKind::Repository,
        )
        .unwrap();
        let shown = runs_of(&recipe);
        let steps: Vec<_> = recipe.steps.iter().flatten().collect();
        assert_eq!(shown.len(), steps.len());
        for (step, line) in steps.iter().zip(&shown) {
            let vars = crate::steps::commands::Vars {
                // The run's own placeholders, kept as written: the question
                // leaves them literal, so equality holds for them too.
                artifact: "{artifact}".into(),
                root: "{root}".into(),
                tests: None,
            };
            let full = crate::steps::commands::expand(&step.run, &vars, step.tests.as_deref());
            assert_eq!(line, &format!("{}: {}", step.name, full.join(" ")), "{}", step.name);
        }
    }

    /// Recipe steps and `after_install` keep their argument boundaries in the
    /// import confirmation, as acceptance checks do: two argument lists that
    /// run differently never read the same there, while the trust question
    /// keeps its parity-pinned plain rendering.
    #[test]
    fn steps_and_after_install_show_their_argument_boundaries() {
        let recipe = parse_recipe(
            "version = 2\n\
             [[steps]]\nname = \"apart\"\nrun = [\"sh\", \"-c\", \"echo\", \"safe\"]\n\
             [[steps]]\nname = \"joined\"\nrun = [\"sh\", \"-c\", \"echo safe\"]\n\
             [artifact]\ninstall_to = \"dist/widget-custom\"\nafter_install = [\"sh\", \"-c\", \"./install.sh >log\", \"\"]\n",
            "x",
            LayerKind::Repository,
        )
        .unwrap();
        assert_eq!(
            runs_of_shown(&recipe),
            [
                "apart: sh -c echo safe".to_string(),
                "joined: sh -c \"echo safe\"".to_string(),
                "after_install: sh -c \"./install.sh >log\" \"\"".to_string(),
                "installs the build at: dist/widget-custom".to_string(),
            ]
        );
        assert_eq!(
            runs_of(&recipe),
            [
                "apart: sh -c echo safe".to_string(),
                "joined: sh -c echo safe".to_string(),
                "after_install: sh -c ./install.sh >log ".to_string(),
                "installs the build at: dist/widget-custom".to_string(),
            ]
        );
    }

    #[test]
    fn a_trusted_recipe_is_used_and_its_prompt_files_come_from_the_tip() {
        let (repo, tip) = project(Some(RECIPE), Some("Fix it.\n"));
        let (ctx, buf, dir) = context(
            &repo,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: true,
            }),
        );
        let sha256 = read_repo_recipe(&repo.dir, &tip).unwrap().unwrap().sha256;
        save_trust(
            &dir,
            &TrustStore {
                version: 2,
                trusted: BTreeMap::from([(
                    "acme/widget".into(),
                    Trusted {
                        sha256,
                        trusted_at: "2026-12-01T00:00:00.000Z".into(),
                    },
                )]),
            },
        )
        .unwrap();
        let layer = repo_layer(&ctx, &tip, false).unwrap().unwrap();
        assert_eq!(layer.id, format!("repo:.debaser/recipe.toml@{}", &tip[..7]));
        let check = layer.file.prompts.unwrap().get(PromptName::Check).cloned().unwrap();
        assert_eq!((check.text.as_deref(), check.file), (Some("Fix it.\n"), None));
        assert_eq!(buf.lock().unwrap().stderr_text(), "");
    }

    #[test]
    fn an_untrusted_recipe_is_left_out_when_peeking_and_refused_without_a_terminal() {
        let (repo, tip) = project(Some(RECIPE), Some("Fix it.\n"));
        let (ctx, _, dir) = context(
            &repo,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: true,
            }),
        );
        assert_eq!(repo_layer(&ctx, &tip, true).unwrap(), None);
        let err = repo_layer(&ctx, &tip, false).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "the project's recipe .debaser/recipe.toml at {} is not trusted yet",
                &tip[..7]
            )
        );
        assert_eq!(
            err.lines(),
            ["  review it, then run `debaser trust`, or pass --trust-recipe"]
        );
        assert!(!Paths::new(&dir).trust().exists());
    }

    #[test]
    fn trust_recipe_records_the_trust_and_says_so() {
        let (repo, tip) = project(Some(RECIPE), Some("Fix it.\n"));
        let (mut ctx, buf, dir) = context(
            &repo,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: true,
            }),
        );
        ctx.trust_recipe = true;
        assert!(repo_layer(&ctx, &tip, false).unwrap().is_some());
        assert_eq!(
            buf.lock().unwrap().stderr_text(),
            format!(
                "debaser: trusting .debaser/recipe.toml at {} (--trust-recipe)\n",
                &tip[..7]
            )
        );
        let store = load_trust(&dir);
        assert_eq!(store.version, 2);
        assert_eq!(
            store.trusted["acme/widget"].sha256,
            read_repo_recipe(&repo.dir, &tip).unwrap().unwrap().sha256
        );
        let text = std::fs::read_to_string(Paths::new(&dir).trust()).unwrap();
        assert!(text.starts_with("{\n  \"version\": 2,\n  \"trusted\": {\n    \"acme/widget\": {\n      \"sha256\": "));
        assert!(text.contains("\"trusted_at\": "));
        // Trusted now: no question the next time.
        ctx.trust_recipe = false;
        assert!(repo_layer(&ctx, &tip, false).unwrap().is_some());
    }

    #[test]
    fn a_terminal_is_asked_and_a_no_changes_nothing() {
        let (repo, tip) = project(Some(RECIPE), Some("Fix it.\n"));
        let no = Box::new(Scripted {
            answer: Answer::No,
            asked: Mutex::new(Vec::new()),
        });
        let (ctx, _, dir) = context(&repo, no);
        assert_eq!(
            repo_layer(&ctx, &tip, false).unwrap_err().to_string(),
            "the project's recipe .debaser/recipe.toml was not trusted; nothing was changed"
        );
        assert!(!Paths::new(&dir).trust().exists());
        let yes = Scripted {
            answer: Answer::Yes,
            asked: Mutex::new(Vec::new()),
        };
        let found = read_repo_recipe(&repo.dir, &tip).unwrap().unwrap();
        let q = trust_question("acme/widget", &tip, &found, false);
        assert_eq!(
            q.text(),
            format!(
                "The project's recipe .debaser/recipe.toml at {} is not trusted yet. It runs:\n  lint: bun lint\n  agent prompt from: .debaser/check.md\nTrust it? [y/N] ",
                &tip[..7]
            )
        );
        let (ctx, _, dir) = context(&repo, Box::new(yes));
        assert!(repo_layer(&ctx, &tip, false).unwrap().is_some());
        assert!(load_trust(&dir).trusted.contains_key("acme/widget"));
    }

    #[test]
    fn a_changed_recipe_is_asked_about_as_changed() {
        let (repo, tip) = project(Some(RECIPE), Some("Fix it.\n"));
        let asker = Arc::new(Scripted {
            answer: Answer::No,
            asked: Mutex::new(Vec::new()),
        });
        struct Shared(Arc<Scripted>);
        impl Asker for Shared {
            fn ask(&self, q: &Question) -> Result<Answer> {
                self.0.ask(q)
            }
        }
        let (ctx, _, dir) = context(&repo, Box::new(Shared(asker.clone())));
        let mut store = TrustStore::default();
        store.trusted.insert(
            "acme/widget".into(),
            Trusted {
                sha256: "0".repeat(64),
                trusted_at: "2026-12-01T00:00:00.000Z".into(),
            },
        );
        save_trust(&dir, &store).unwrap();
        assert!(repo_layer(&ctx, &tip, false).is_err());
        let asked = asker.asked.lock().unwrap();
        assert!(matches!(&asked[..], [Question::TrustRecipe { changed: true, .. }]));
        assert!(asked[0].text().contains(" is changed since you trusted it. It runs:\n"));
    }

    #[test]
    fn a_trust_record_of_another_version_or_unreadable_counts_as_empty() {
        let dir = std::env::temp_dir().join(format!("debaser-trust-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(Paths::new(&dir).trust(), "{\"version\":1,\"trusted\":{}}").unwrap();
        assert_eq!(load_trust(&dir), TrustStore::default());
        std::fs::write(Paths::new(&dir).trust(), "not json").unwrap();
        assert_eq!(load_trust(&dir), TrustStore::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
