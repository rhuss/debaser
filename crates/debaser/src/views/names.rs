//! Names of patches, branches and commits as the user reads them (spec 013,
//! FR-018 to FR-020, research R11): on a terminal each name links to its page
//! and has the color of its kind, in `report.md` it is a Markdown link, and
//! anywhere else it is its text alone.
//!
//! [`Names`] is built once per command from the patch list and the snapshot;
//! it returns text and prints nothing.

use std::collections::BTreeMap;

use crate::core::patchlist::{PatchList, Source};
use crate::git::query::RepoSnapshot;
use crate::git::remotes::{Direction, remote_target};
use crate::live::term::{Tone, link, paint};
use crate::plugins::sources::github::branch_path;
use crate::plugins::sources::parse::{display, link as source_link};
use crate::views::list::kind_tone;

/// How names are written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NameMode {
    /// The text alone, no escape code (FR-019).
    #[default]
    Plain,
    /// The kind's color and an OSC 8 link; the caller picks it only when
    /// colors are on.
    Terminal,
    /// `[text](url)`, for `report.md`.
    Markdown,
}

/// Links and colors for every name a command prints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    mode: NameMode,
    /// `https://github.com/<owner>/<repo>` from origin's push target, when it
    /// is on github.com.
    origin: Option<String>,
    /// The build branch (the patch list's `branch`).
    build: String,
    /// Patch display to its source, for PR and fork pages and the kind color.
    sources: BTreeMap<String, Source>,
}

impl Names {
    /// The names of `list`'s patches, own branches linked into the fork origin
    /// pushes to (as `list` links them).
    pub fn new(mode: NameMode, list: &PatchList, snap: &RepoSnapshot) -> Names {
        let target = if snap.has_remote("origin") {
            remote_target(snap, "origin", Direction::Push)
        } else {
            String::new()
        };
        Names::of_target(mode, &target, list)
    }

    /// [`Names::new`] with origin's push target as [`remote_target`] gives it.
    pub(crate) fn of_target(mode: NameMode, target: &str, list: &PatchList) -> Names {
        let origin = target.starts_with("github.com/").then(|| format!("https://{target}"));
        let sources = list
            .patches
            .iter()
            .map(|p| (display(&p.source), p.source.clone()))
            .collect();
        Names {
            mode,
            origin,
            build: list.branch.clone(),
            sources,
        }
    }

    /// No list: every method returns its text unchanged.
    pub fn plain() -> Names {
        Names::default()
    }

    /// The same names written in `mode`.
    pub fn with_mode(&self, mode: NameMode) -> Names {
        Names { mode, ..self.clone() }
    }

    /// How these names are written.
    #[cfg(test)]
    pub fn mode(&self) -> NameMode {
        self.mode
    }

    /// Origin's web page, `https://github.com/<owner>/<repo>`, when known.
    pub fn origin(&self) -> Option<&str> {
        self.origin.as_deref()
    }

    /// The page of the own branch `name` on origin.
    pub fn branch_page(&self, name: &str) -> Option<String> {
        self.origin.as_ref().map(|o| format!("{o}/tree/{}", branch_path(name)))
    }

    /// The page of the patch shown as `display`: its PR, its branch on
    /// origin or its fork's branch.
    pub fn patch_page(&self, display: &str) -> Option<String> {
        match self.sources.get(display)? {
            Source::Branch { name } => self.branch_page(name),
            other => source_link(other),
        }
    }

    /// A patch by its display: linked to its PR, its branch on origin or its
    /// fork, in its kind's color.
    pub fn patch(&self, display: &str) -> String {
        let Some(source) = self.sources.get(display) else {
            return display.to_string();
        };
        self.write(display, self.patch_page(display), Some(kind_tone(source)))
    }

    /// The displays of every patch the names know.
    pub fn displays(&self) -> impl Iterator<Item = &str> {
        self.sources.keys().map(String::as_str)
    }

    /// An own branch: blue, linked to its page on origin.
    pub fn branch(&self, name: &str) -> String {
        self.write(name, self.branch_page(name), Some(Tone::Blue))
    }

    /// The build branch's name, as it is.
    pub fn build_name(&self) -> &str {
        &self.build
    }

    /// The build branch: linked to its page on origin, its style unchanged (FR-020).
    pub fn build_branch(&self) -> String {
        self.write(&self.build, self.branch_page(&self.build), None)
    }

    /// A commit known to be on origin, shown as `shown`, linked to its page there.
    pub fn commit(&self, full: &str, shown: &str) -> String {
        let page = self.origin.as_ref().map(|o| format!("{o}/commit/{full}"));
        self.write(shown, page, None)
    }

    /// The kind color of a patch, by its display.
    #[cfg(test)]
    pub fn tone(&self, display: &str) -> Option<Tone> {
        self.sources.get(display).map(kind_tone)
    }

    fn write(&self, text: &str, page: Option<String>, tone: Option<Tone>) -> String {
        match self.mode {
            NameMode::Plain => text.to_string(),
            NameMode::Terminal => paint(&link(text, page.as_deref(), true), tone, true),
            NameMode::Markdown => match page {
                Some(url) => format!("[{}]({})", markdown_text(text), markdown_url(&url)),
                None => text.to_string(),
            },
        }
    }
}

/// A link's text for Markdown: a branch named `a]b` or `<x>` cannot end
/// the link early or open an HTML tag.
fn markdown_text(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if matches!(c, '\\' | '[' | ']' | '<' | '>') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A link's target for Markdown: the characters that end it or open a tag
/// percent-encoded, so `fix)x` links to its own page.
fn markdown_url(url: &str) -> String {
    let mut out = String::new();
    for c in url.chars() {
        match c {
            '(' | ')' | '<' | '>' | ' ' | '\\' => out.push_str(&format!("%{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::{Patch, Upstream, create};

    fn list() -> PatchList {
        let mut list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        let patch = |source: Source| Patch {
            source,
            description: String::new(),
            added: "2026-12-13".into(),
            substitution: None,
            pin: None,
            acceptance: None,
        };
        list.patches = vec![
            patch(Source::Pr {
                repo: "acme/widget".into(),
                number: 12,
            }),
            patch(Source::Branch {
                name: "fix/jump".into(),
            }),
            patch(Source::ForkBranch {
                repo: Some("them/widget".into()),
                url: None,
                branch: "theirs".into(),
            }),
        ];
        list
    }

    const ORIGIN: &str = "github.com/me/widget";

    #[test]
    fn plain_names_are_their_text() {
        let names = Names::of_target(NameMode::Plain, ORIGIN, &list());
        assert_eq!(names.patch("acme/widget#12"), "acme/widget#12");
        assert_eq!(names.patch("fix/jump"), "fix/jump");
        assert_eq!(names.branch("fix/jump"), "fix/jump");
        assert_eq!(names.build_branch(), "debaser");
        assert_eq!(names.commit(&"a".repeat(40), "aaaaaaa"), "aaaaaaa");
        assert_eq!(names.tone("acme/widget#12"), Some(Tone::Cyan));
        let none = Names::plain();
        assert_eq!(none.patch("acme/widget#12"), "acme/widget#12");
        assert_eq!(none.branch("x"), "x");
        assert_eq!(none.build_branch(), "");
        assert_eq!(none.commit("abc", "a"), "a");
        assert_eq!((none.tone("acme/widget#12"), none.origin()), (None, None));
    }

    #[test]
    fn markdown_names_link_to_their_pages() {
        let names = Names::of_target(NameMode::Markdown, ORIGIN, &list());
        assert_eq!(names.origin(), Some("https://github.com/me/widget"));
        assert_eq!(
            names.patch("acme/widget#12"),
            "[acme/widget#12](https://github.com/acme/widget/pull/12)"
        );
        assert_eq!(
            names.patch("fix/jump"),
            "[fix/jump](https://github.com/me/widget/tree/fix/jump)"
        );
        assert_eq!(
            names.patch("them/widget:theirs"),
            "[them/widget:theirs](https://github.com/them/widget/tree/theirs)"
        );
        assert_eq!(names.branch("x y"), "[x y](https://github.com/me/widget/tree/x%20y)");
        // A name that would end the link early, or open a tag, stays text.
        assert_eq!(
            names.branch("fix)x"),
            "[fix)x](https://github.com/me/widget/tree/fix%29x)"
        );
        assert!(
            names.branch("a]b<i>").starts_with("[a\\]b\\<i\\>]("),
            "{}",
            names.branch("a]b<i>")
        );
        assert_eq!(
            names.build_branch(),
            "[debaser](https://github.com/me/widget/tree/debaser)"
        );
        let full = "a".repeat(40);
        assert_eq!(
            names.commit(&full, "aaaaaaa"),
            format!("[aaaaaaa](https://github.com/me/widget/commit/{full})")
        );
        // An unknown display is its text.
        assert_eq!(names.patch("ghost"), "ghost");
    }

    #[test]
    fn terminal_names_have_their_kinds_color_and_a_link() {
        let names = Names::of_target(NameMode::Terminal, ORIGIN, &list());
        let pr = names.patch("acme/widget#12");
        assert!(
            pr.starts_with("\x1b[36m\x1b]8;;https://github.com/acme/widget/pull/12\x1b\\"),
            "{pr:?}"
        );
        assert!(pr.contains("acme/widget#12") && pr.ends_with("\x1b[0m"), "{pr:?}");
        assert!(
            names
                .patch("fix/jump")
                .starts_with("\x1b[34m\x1b]8;;https://github.com/me/widget/tree/fix/jump")
        );
        assert!(
            names
                .patch("them/widget:theirs")
                .starts_with("\x1b[35m\x1b]8;;https://github.com/them/widget/tree/theirs")
        );
        assert!(
            names
                .branch("mine")
                .starts_with("\x1b[34m\x1b]8;;https://github.com/me/widget/tree/mine")
        );
        // The build branch keeps its style: a link only.
        let build = names.build_branch();
        assert!(
            build.starts_with("\x1b]8;;https://github.com/me/widget/tree/debaser\x1b\\"),
            "{build:?}"
        );
        assert!(!build.contains("\x1b[3"), "{build:?}");
        let commit = names.commit(&"b".repeat(40), "bbbbbbb");
        assert!(commit.starts_with(&format!(
            "\x1b]8;;https://github.com/me/widget/commit/{}",
            "b".repeat(40)
        )));
        assert_eq!(names.tone("them/widget:theirs"), Some(Tone::Magenta));
        assert_eq!(names.tone("fix/jump"), Some(Tone::Blue));
        // With mode: the same names, written another way.
        assert_eq!(
            names.with_mode(NameMode::Plain).patch("acme/widget#12"),
            "acme/widget#12"
        );
        assert_eq!(names.with_mode(NameMode::Plain).mode(), NameMode::Plain);
    }

    #[test]
    fn without_a_github_origin_branches_and_commits_have_no_page() {
        for target in ["/tmp/fork", "gitlab.com/me/widget", ""] {
            for mode in [NameMode::Markdown, NameMode::Terminal] {
                let names = Names::of_target(mode, target, &list());
                assert_eq!(names.origin(), None, "{target}");
                assert_eq!(names.commit("abc", "a"), "a");
                assert_eq!(names.build_branch(), "debaser");
                assert!(!names.branch("mine").contains("]8;;"), "{target}");
                assert!(!names.patch("fix/jump").contains("]8;;"), "{target}");
                // A PR still has its page.
                assert!(
                    names
                        .patch("acme/widget#12")
                        .contains("https://github.com/acme/widget/pull/12")
                );
            }
        }
        assert_eq!(
            Names::of_target(NameMode::Markdown, "/tmp/fork", &list()).branch("mine"),
            "mine"
        );
    }

    #[test]
    fn origin_is_read_from_the_push_url_in_every_github_form() {
        use crate::git::git::tests::Repo;
        for url in [
            "git@github.com:Me/widget.git",
            "https://github.com/me/widget.git",
            "ssh://git@github.com/me/widget",
        ] {
            let r = Repo::new("names-origin");
            r.run(&["remote", "add", "origin", url]);
            let snap = RepoSnapshot::load(&r.dir).unwrap();
            let names = Names::new(NameMode::Markdown, &list(), &snap);
            assert_eq!(names.origin(), Some("https://github.com/me/widget"), "{url}");
        }
        let r = Repo::new("names-no-origin");
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        assert_eq!(Names::new(NameMode::Markdown, &list(), &snap).origin(), None);
    }
}
