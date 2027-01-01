//! The shared patch list file, version 1 (spec 014, research R7;
//! data-model.md "SharedList", contracts/shared-json.md).
//!
//! Every type refuses unknown fields, so a malformed file is refused with the
//! field. Sources and acceptance checks have their own types: a shared file
//! never holds an own branch (`kind: branch`), only the fork branch it was
//! pushed as.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::patchlist::{AcceptanceCheck, Patch, Source, UpstreamPin, is_full_sha, is_repo_name, is_tag_name};
use crate::share::credentials::credential_query;
use crate::share::urls::{github_repo_of, upstream_url};

/// The `$schema` URL every exported file carries.
pub const SCHEMA_URL: &str = "https://ro14nd.de/debaser/schemas/shared-1.json";
/// The shared file format this debaser reads and writes.
pub const VERSION: u64 = 1;

#[cfg(feature = "schema")]
const EXAMPLE_RUN: [&str; 2] = ["{output}", "--version"];

/// A shared, portable description of a build: what to rebuild it from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SharedList {
    /// The schema of this file.
    #[serde(rename = "$schema", default = "schema_url")]
    #[cfg_attr(feature = "schema", schemars(example = &SCHEMA_URL))]
    pub schema: String,
    /// The format version, always 1.
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 1), example = 1))]
    pub version: u64,
    /// The upstream repository the patches go on top of.
    #[cfg_attr(feature = "schema", schemars(example = examples::upstream()))]
    pub upstream: SharedUpstream,
    /// The integration branch; it must differ from `upstream.branch`.
    #[cfg_attr(feature = "schema", schemars(example = &"debaser"))]
    pub branch: String,
    /// The built-in base recipe the list chose, when it chose one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"bun-ts"))]
    pub base_recipe: Option<String>,
    /// The live patches, in merge order.
    #[cfg_attr(feature = "schema", schemars(example = examples::patches()))]
    pub patches: Vec<SharedPatch>,
    /// The local recipe override, inlined; absent without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::recipe()))]
    pub recipe: Option<SharedRecipe>,
}

/// The upstream repository, by its public URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SharedUpstream {
    /// `https://github.com/<owner>/<repo>.git`.
    #[cfg_attr(
        feature = "schema",
        schemars(regex(pattern = r"^https://github\.com/[\w.-]+/[\w.-]+\.git$"), example = &"https://github.com/acme/widget.git")
    )]
    pub url: String,
    /// The upstream branch builds follow.
    #[cfg_attr(feature = "schema", schemars(example = &"main"))]
    pub branch: String,
    /// The commit builds start from; absent: the build follows the branch head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::pin()))]
    pub pin: Option<UpstreamPin>,
}

/// Where a shared patch comes from: a pull request or a branch of a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum SharedSource {
    /// A pull request on GitHub.
    #[serde(rename = "pr")]
    Pr {
        /// The repository the pull request is opened on, `owner/repo`.
        #[cfg_attr(feature = "schema", schemars(example = &"acme/widget"))]
        repo: String,
        /// The pull request number.
        #[cfg_attr(feature = "schema", schemars(range(min = 1), example = 109))]
        number: u64,
    },
    /// A branch of another repository (own branches are shared as branches of
    /// the fork), by `owner/repo` on GitHub or by an HTTPS URL; exactly one of them.
    // The `schema` feature enforces that rule in the generated schema too, as
    // [`SharedList::check`] does at read time: one alternative requires a
    // non-null `repo`, the other a non-null `url`, and oneOf admits exactly
    // one of them, so a file holding both (or neither) matches none.
    #[serde(rename = "fork-branch")]
    #[cfg_attr(
        feature = "schema",
        schemars(extend(
            "oneOf" = [
                {
                    "required": ["repo"],
                    "properties": {
                        "repo": {
                            "type": "string",
                            "description": "The GitHub repository, `owner/repo`, and no `url` beside it.",
                            "examples": ["other/widget"]
                        }
                    }
                },
                {
                    "required": ["url"],
                    "properties": {
                        "url": {
                            "type": "string",
                            "description": "An HTTPS URL without credentials, and no `repo` beside it.",
                            "examples": ["https://git.example.org/x/widget.git"]
                        }
                    }
                }
            ]
        ))
    )]
    ForkBranch {
        /// The GitHub repository, `owner/repo`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "schema", schemars(example = &"other/widget"))]
        repo: Option<String>,
        /// An HTTPS URL without credentials.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "schema", schemars(example = &"https://git.example.org/x/widget.git"))]
        url: Option<String>,
        /// The branch in that repository.
        #[cfg_attr(feature = "schema", schemars(example = &"voice/dictation"))]
        branch: String,
    },
}

/// A check of the built artifact, as the patch list has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SharedAcceptance {
    /// The command as an argument array; `{output}` stands for the artifact.
    #[cfg_attr(feature = "schema", schemars(length(min = 1), example = &EXAMPLE_RUN))]
    pub run: Vec<String>,
    /// The exit code the check expects (default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = 0))]
    pub exit: Option<i64>,
    /// A regular expression the output must match.
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = &"widget \\d+"))]
    pub r#match: Option<String>,
    /// Seconds after which the check fails; always more than zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("exclusiveMinimum" = 0), example = 60))]
    pub timeout: Option<f64>,
}

/// One patch in merge order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SharedPatch {
    /// Where the patch comes from.
    #[cfg_attr(feature = "schema", schemars(example = examples::source()))]
    pub source: SharedSource,
    /// One line that says what the patch does.
    #[cfg_attr(feature = "schema", schemars(example = &"Faster startup"))]
    pub description: String,
    /// The day the patch was added, `YYYY-MM-DD`.
    #[cfg_attr(feature = "schema", schemars(example = &"2026-11-02"))]
    pub added: String,
    /// A full commit SHA the patch is held at; absent: it follows its source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "schema",
        schemars(regex(pattern = r"^[0-9a-f]{40}$"), example = &"a1b2c3d4e5f60718293a4b5c6d7e8f9012345678")
    )]
    pub pin: Option<String>,
    /// A check of the built artifact for this patch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::acceptance()))]
    pub acceptance: Option<SharedAcceptance>,
}

/// The local recipe override (`recipe.toml` beside the patch list), inlined.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SharedRecipe {
    /// The recipe file's text, verbatim.
    #[cfg_attr(feature = "schema", schemars(example = &"version = 2\n"))]
    pub text: String,
    /// The prompt files the recipe references (`prompts.<name>.file`), by that
    /// relative path, with their text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(example = examples::prompts()))]
    pub prompts: Option<BTreeMap<String, String>>,
}

/// Example values for the schema: every property has one (SC-011).
#[cfg(feature = "schema")]
mod examples {
    use serde_json::{Value, json};

    pub fn pin() -> Value {
        json!({ "commit": "3f2a1b0c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a", "tag": "v1.2.3" })
    }
    pub fn upstream() -> Value {
        json!({ "url": "https://github.com/acme/widget.git", "branch": "main", "pin": pin() })
    }
    pub fn source() -> Value {
        json!({ "kind": "pr", "repo": "acme/widget", "number": 109 })
    }
    pub fn acceptance() -> Value {
        json!({ "run": ["{output}", "--version"], "match": "widget \\d+" })
    }
    pub fn patches() -> Value {
        json!([{ "source": source(), "description": "Faster startup", "added": "2026-11-02" }])
    }
    pub fn prompts() -> Value {
        json!({ "prompts/conflict.md": "Resolve conflicts by keeping upstream's API.\n" })
    }
    pub fn recipe() -> Value {
        json!({ "text": "version = 2\n\n[prompts.conflict]\nfile = \"prompts/conflict.md\"\n", "prompts": prompts() })
    }
}

fn schema_url() -> String {
    SCHEMA_URL.to_string()
}

/// Why a shared file cannot be read: a version this debaser does not read, or
/// a malformed file (`<field>: <reason>`, or serde's message).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    Version(String),
    Malformed(String),
}

/// Reads a shared file: the version first, then the shape (unknown fields
/// refused), then the values (FR-016).
pub fn parse(text: &str) -> Result<SharedList, Problem> {
    let raw: Value = serde_json::from_str(text).map_err(|e| Problem::Malformed(e.to_string()))?;
    match raw.get("version") {
        Some(Value::Number(n)) if n.as_u64() == Some(VERSION) => {}
        Some(v) => return Err(Problem::Version(v.to_string())),
        None => return Err(Problem::Malformed("version: missing".into())),
    }
    let list: SharedList = serde_json::from_value(raw).map_err(|e| Problem::Malformed(e.to_string()))?;
    list.check().map_err(Problem::Malformed)?;
    Ok(list)
}

/// `YYYY-MM-DD`.
fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

impl SharedList {
    /// The rules serde cannot express, as `<field>: <reason>`.
    pub fn check(&self) -> Result<(), String> {
        // The URL names upstream as the file spells it (contracts/shared-json.md):
        // the canonical GitHub HTTPS form. `github_repo_of` accepts the other
        // spellings when it matches a clone's remotes, so this is the check the
        // schema's pattern stands for (FR-016a).
        if github_repo_of(&self.upstream.url, "https://github.com")
            .is_none_or(|repo| upstream_url(&repo) != self.upstream.url)
        {
            return Err(format!(
                "upstream.url: {} is not https://github.com/<owner>/<repo>.git",
                self.upstream.url
            ));
        }
        if let Some(pin) = &self.upstream.pin {
            if !is_full_sha(&pin.commit) {
                return Err("upstream.pin.commit: must be a full commit SHA".into());
            }
            if pin.tag.as_deref().is_some_and(|t| !is_tag_name(t)) {
                return Err("upstream.pin.tag: must be a tag name".into());
            }
        }
        if self.upstream.branch.is_empty() {
            return Err("upstream.branch: must name a branch".into());
        }
        if self.branch.is_empty() || self.branch == self.upstream.branch {
            return Err("branch: must name a branch other than upstream.branch".into());
        }
        if self.base_recipe.as_deref().is_some_and(str::is_empty) {
            return Err("base_recipe: must name a base recipe".into());
        }
        for (i, p) in self.patches.iter().enumerate() {
            let at = format!("patches[{i}]");
            match &p.source {
                SharedSource::Pr { repo, number } => {
                    if !is_repo_name(repo) || *number == 0 {
                        return Err(format!("{at}.source: a pr needs repo owner/repo and a number from 1"));
                    }
                }
                SharedSource::ForkBranch { repo, url, branch } => {
                    if repo.is_some() == url.is_some() {
                        return Err(format!("{at}.source: a fork-branch has exactly one of repo or url"));
                    }
                    if repo.as_deref().is_some_and(|r| !is_repo_name(r)) {
                        return Err(format!("{at}.source.repo: must be owner/repo"));
                    }
                    if let Some(url) = url
                        && (!url.starts_with("https://")
                            || crate::git::remotes::without_credentials(url) != *url
                            || credential_query(url))
                    {
                        return Err(format!("{at}.source.url: must be an https URL without credentials"));
                    }
                    if branch.is_empty() {
                        return Err(format!("{at}.source.branch: must name a branch"));
                    }
                }
            }
            if p.description.contains(['\r', '\n']) {
                return Err(format!("{at}.description: must be a single line"));
            }
            if !is_date(&p.added) {
                return Err(format!("{at}.added: must be a date, YYYY-MM-DD"));
            }
            if p.pin.as_deref().is_some_and(|pin| !is_full_sha(pin)) {
                return Err(format!("{at}.pin: must be a full commit SHA"));
            }
            if let Some(a) = &p.acceptance {
                if a.run.is_empty() {
                    return Err(format!("{at}.acceptance.run: must be a non-empty array of strings"));
                }
                if a.r#match.as_deref().is_some_and(|m| regex_lite::Regex::new(m).is_err()) {
                    return Err(format!("{at}.acceptance.match: is not a valid regular expression"));
                }
            }
        }
        Ok(())
    }
}

impl SharedSource {
    /// The patch list's source.
    pub fn to_source(&self) -> Source {
        match self.clone() {
            SharedSource::Pr { repo, number } => Source::Pr { repo, number },
            SharedSource::ForkBranch { repo, url, branch } => Source::ForkBranch { repo, url, branch },
        }
    }

    /// A pull request or fork branch of the patch list as shared; `None` for
    /// an own branch, which the export rewrites as a branch of the fork.
    pub fn of(source: &Source) -> Option<SharedSource> {
        match source.clone() {
            Source::Branch { .. } => None,
            Source::Pr { repo, number } => Some(SharedSource::Pr { repo, number }),
            Source::ForkBranch { repo, url, branch } => Some(SharedSource::ForkBranch { repo, url, branch }),
        }
    }
}

impl From<&AcceptanceCheck> for SharedAcceptance {
    fn from(a: &AcceptanceCheck) -> SharedAcceptance {
        SharedAcceptance {
            run: a.run.clone(),
            exit: a.exit,
            r#match: a.r#match.clone(),
            timeout: a.timeout,
        }
    }
}

impl From<&SharedAcceptance> for AcceptanceCheck {
    fn from(a: &SharedAcceptance) -> AcceptanceCheck {
        AcceptanceCheck {
            run: a.run.clone(),
            exit: a.exit,
            r#match: a.r#match.clone(),
            timeout: a.timeout,
        }
    }
}

impl SharedPatch {
    /// The patch list's patch.
    pub fn to_patch(&self) -> Patch {
        Patch {
            source: self.source.to_source(),
            description: self.description.clone(),
            added: self.added.clone(),
            pin: self.pin.clone(),
            acceptance: self.acceptance.as_ref().map(AcceptanceCheck::from),
            substitution: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn example() -> Value {
        json!({
            "$schema": SCHEMA_URL,
            "version": 1,
            "upstream": {
                "url": "https://github.com/acme/widget.git",
                "branch": "main",
                "pin": { "commit": "3f2a1b0c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a", "tag": "v1.2.3" }
            },
            "branch": "debaser",
            "base_recipe": "bun-ts",
            "patches": [
                {
                    "source": { "kind": "pr", "repo": "acme/widget", "number": 109 },
                    "description": "Faster startup",
                    "added": "2026-11-02",
                    "acceptance": { "run": ["{output}", "--version"], "match": "widget \\d+" }
                },
                {
                    "source": { "kind": "fork-branch", "repo": "other/widget", "branch": "voice/dictation" },
                    "description": "Voice dictation",
                    "added": "2026-11-20",
                    "pin": "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678"
                }
            ],
            "recipe": {
                "text": "version = 2\n",
                "prompts": { "prompts/conflict.md": "Keep the API.\n" }
            }
        })
    }

    fn malformed(v: &Value) -> String {
        match parse(&v.to_string()) {
            Err(Problem::Malformed(m)) => m,
            other => panic!("not malformed: {other:?}"),
        }
    }

    #[test]
    fn the_contract_example_round_trips() {
        let list = parse(&example().to_string()).unwrap();
        assert_eq!(serde_json::to_value(&list).unwrap(), example());
        assert_eq!(
            list.patches[0].to_patch().source.clone(),
            Source::Pr {
                repo: "acme/widget".into(),
                number: 109
            }
        );
        assert_eq!(
            list.patches[1].to_patch().pin.as_deref(),
            Some("a1b2c3d4e5f60718293a4b5c6d7e8f9012345678")
        );
    }

    #[test]
    fn unknown_fields_are_refused_at_every_level() {
        let mut v = example();
        v["harness"] = json!({ "command": ["claude"] });
        assert!(malformed(&v).contains("unknown field `harness`"), "{}", malformed(&v));
        for (path, key) in [
            (&["upstream"][..], "remote"),
            (&["upstream", "pin"], "x"),
            (&["recipe"], "path"),
        ] {
            let mut v = example();
            let mut at = &mut v;
            for p in path {
                at = &mut at[*p];
            }
            at[key] = json!("x");
            assert!(
                malformed(&v).contains(&format!("unknown field `{key}`")),
                "{path:?}: {}",
                malformed(&v)
            );
        }
        let mut v = example();
        v["patches"][0]["source"]["url"] = json!("https://x.org/y.git");
        assert!(malformed(&v).contains("unknown field `url`"), "{}", malformed(&v));
        let mut v = example();
        v["patches"][0]["acceptance"]["shell"] = json!(true);
        assert!(malformed(&v).contains("unknown field `shell`"), "{}", malformed(&v));
        let mut v = example();
        v["patches"][0]["retired"] = json!("2026-12-01");
        assert!(malformed(&v).contains("unknown field `retired`"), "{}", malformed(&v));
    }

    #[test]
    fn an_own_branch_source_is_refused() {
        let mut v = example();
        v["patches"][0]["source"] = json!({ "kind": "branch", "name": "mine" });
        assert!(malformed(&v).contains("unknown variant `branch`"), "{}", malformed(&v));
    }

    #[test]
    fn a_newer_or_missing_version_is_refused() {
        let mut v = example();
        v["version"] = json!(2);
        assert_eq!(parse(&v.to_string()), Err(Problem::Version("2".into())));
        v.as_object_mut().unwrap().remove("version");
        assert_eq!(
            parse(&v.to_string()),
            Err(Problem::Malformed("version: missing".into()))
        );
    }

    #[test]
    fn values_serde_cannot_check_are_refused_with_their_field() {
        type Change = fn(&mut Value);
        let cases: Vec<(Change, &str)> = vec![
            (
                |v| v["branch"] = json!("main"),
                "branch: must name a branch other than upstream.branch",
            ),
            (
                |v| v["upstream"]["pin"]["commit"] = json!("3f2a"),
                "upstream.pin.commit: must be a full commit SHA",
            ),
            (
                |v| v["upstream"]["url"] = json!("http://github.com/acme/widget"),
                "upstream.url: http://github.com/acme/widget is not https://github.com/<owner>/<repo>.git",
            ),
            (
                |v| v["upstream"]["url"] = json!("ssh://git@github.com/acme/widget.git"),
                "upstream.url: ssh://git@github.com/acme/widget.git is not https://github.com/<owner>/<repo>.git",
            ),
            (
                |v| v["patches"][0]["added"] = json!("today"),
                "patches[0].added: must be a date, YYYY-MM-DD",
            ),
            (
                |v| v["patches"][1]["pin"] = json!("a1b2"),
                "patches[1].pin: must be a full commit SHA",
            ),
            (
                |v| v["patches"][1]["source"]["url"] = json!("https://x.org/y.git"),
                "patches[1].source: a fork-branch has exactly one of repo or url",
            ),
            (
                |v| v["patches"][0]["acceptance"]["run"] = json!([]),
                "patches[0].acceptance.run: must be a non-empty array of strings",
            ),
        ];
        for (change, want) in cases {
            let mut v = example();
            change(&mut v);
            assert_eq!(malformed(&v), want);
        }
        let mut v = example();
        v["patches"][1]["source"] = json!({ "kind": "fork-branch", "url": "https://u:p@x.org/y.git", "branch": "b" });
        assert_eq!(
            malformed(&v),
            "patches[1].source.url: must be an https URL without credentials"
        );
        // The query string is part of the credentials the rule refuses.
        let mut v = example();
        v["patches"][1]["source"] =
            json!({ "kind": "fork-branch", "url": "https://x.org/y.git?access_token=glpat-x", "branch": "b" });
        assert_eq!(
            malformed(&v),
            "patches[1].source.url: must be an https URL without credentials"
        );
    }
}

#[cfg(all(test, feature = "schema"))]
mod schema_tests {
    #[test]
    fn every_shared_list_key_has_a_description_and_an_example() {
        let schema = serde_json::to_value(schemars::schema_for!(super::SharedList)).unwrap();
        assert_eq!(
            crate::recipes::format::schema_tests::undocumented(&schema),
            Vec::<String>::new()
        );
    }
}
