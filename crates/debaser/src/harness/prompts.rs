//! Prompt templates (port of `src/harness/prompts.ts`): the ones shipped inside
//! the binary (FR-024), a recipe's `prompts.<name>` overrides, and filling
//! their `{{name}}` placeholders.

use std::collections::BTreeMap;

use crate::recipes::format::PromptName;

/// The template shipped for `name`.
pub fn shipped(name: PromptName) -> &'static str {
    match name {
        PromptName::Conflict => include_str!("../prompts/conflict.md"),
        PromptName::Check => include_str!("../prompts/check.md"),
        PromptName::Acceptance => include_str!("../prompts/acceptance.md"),
        PromptName::RebaseConflict => include_str!("../prompts/rebase-conflict.md"),
        PromptName::RebaseCheck => include_str!("../prompts/rebase-check.md"),
        PromptName::Handoff => include_str!("../prompts/handoff.md"),
    }
}

/// A template: the recipe's or local override's replacement, else the shipped one.
pub fn template(name: PromptName, overrides: &BTreeMap<PromptName, String>) -> &str {
    overrides
        .get(&name)
        .map(String::as_str)
        .unwrap_or_else(|| shipped(name))
}

/// What a placeholder stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Var {
    Text(String),
    /// Becomes `- item` lines, or `- none` when empty.
    List(Vec<String>),
    /// 0.1.2's `null` or `undefined`: `none`.
    Absent,
}

impl From<&str> for Var {
    fn from(s: &str) -> Var {
        Var::Text(s.into())
    }
}

impl From<String> for Var {
    fn from(s: String) -> Var {
        Var::Text(s)
    }
}

impl From<&String> for Var {
    fn from(s: &String) -> Var {
        Var::Text(s.clone())
    }
}

impl From<Vec<String>> for Var {
    fn from(items: Vec<String>) -> Var {
        Var::List(items)
    }
}

impl<T: Into<Var>> From<Option<T>> for Var {
    fn from(v: Option<T>) -> Var {
        v.map_or(Var::Absent, Into::into)
    }
}

/// Fills `{{name}}` placeholders (`name` of ASCII letters, digits and `_`);
/// lists become `- item` lines, empty values `none`. A name `vars` lacks stays
/// as written.
pub fn fill(template: &str, vars: &[(&str, Var)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(at) = rest.find("{{") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let name_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let name = &after[..name_len];
        if name_len > 0 && after[name_len..].starts_with("}}") {
            let whole = &rest[at..at + 2 + name_len + 2];
            match vars.iter().find(|(n, _)| *n == name) {
                None => out.push_str(whole),
                Some((_, value)) => out.push_str(&value_text(value)),
            }
            rest = &rest[at + whole.len()..];
        } else {
            // Not a placeholder here: keep one `{` and look again from the next one.
            out.push('{');
            rest = &rest[at + 1..];
        }
    }
    out.push_str(rest);
    out
}

fn value_text(value: &Var) -> String {
    match value {
        Var::List(items) if items.is_empty() => "- none".into(),
        Var::List(items) => items.iter().map(|i| format!("- {i}")).collect::<Vec<_>>().join("\n"),
        Var::Text(t) if t.is_empty() => "none".into(),
        Var::Text(t) => t.clone(),
        Var::Absent => "none".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_fill_with_text_lists_and_none() {
        let vars = [
            ("project", Var::from("widget")),
            ("patches", Var::from(vec!["#1: one".to_string(), "#2: two".to_string()])),
            ("files", Var::List(vec![])),
            ("prBody", Var::from("")),
            ("prLink", Var::from(None::<String>)),
        ];
        assert_eq!(
            fill(
                "{{project}}\n{{patches}}\n{{files}}\n{{prBody}} {{prLink}} {{unknown}}",
                &vars
            ),
            "widget\n- #1: one\n- #2: two\n- none\nnone none {{unknown}}"
        );
    }

    #[test]
    fn only_whole_placeholders_are_filled() {
        let vars = [("a", Var::from("x"))];
        assert_eq!(fill("{{{a}}}", &vars), "{x}");
        assert_eq!(fill("{{ a }} {{a-b}} {{}} {{a}", &vars), "{{ a }} {{a-b}} {{}} {{a}");
        assert_eq!(fill("{{a}}{{a}}", &vars), "xx");
        // A value is never filled again.
        assert_eq!(fill("{{a}}", &[("a", Var::from("{{a}}"))]), "{{a}}");
    }

    #[test]
    fn a_recipe_override_replaces_the_shipped_template() {
        let mut overrides = BTreeMap::new();
        assert!(template(PromptName::Check, &overrides).starts_with("# Fix a failing step"));
        overrides.insert(PromptName::Check, "Fix {{step}}.".to_string());
        assert_eq!(template(PromptName::Check, &overrides), "Fix {{step}}.");
        assert_eq!(
            template(PromptName::Conflict, &overrides),
            shipped(PromptName::Conflict)
        );
    }
    /// The shipped templates are 0.1.2's, byte for byte: the SHA-256 of each
    /// `src/prompts/<name>.md` of 0.1.x (last in commit `4a26da8`, before the
    /// TypeScript tree was removed). Three of them (acceptance, rebase-conflict,
    /// rebase-check) appear in no parity recording, so only this pins them.
    #[test]
    fn the_shipped_templates_are_0_1_2s() {
        use sha2::{Digest, Sha256};
        for (name, digest) in [
            (
                PromptName::Conflict,
                "36fdf1cd928668132bb10228fa18ad08177b0d380fe000c1bcd8c60a977f0b15",
            ),
            (
                PromptName::Check,
                "e83b5b23a64c01f1ccec405274d4e392eb42195f2f3c0e7fc554bc82409cbc60",
            ),
            (
                PromptName::Acceptance,
                "51ee1e86c79ac93cfecd1a45a7dc9b36909363e02b1aa82c007c9fa4e0054b6d",
            ),
            (
                PromptName::RebaseConflict,
                "065a6084f764a3933cc38f263b3b174570b39e0bad1bef22e7806c03e46737b4",
            ),
            (
                PromptName::RebaseCheck,
                "a6ec8c593839cf60965f5364dd1cf4740e56e2e600ee77827f03feddf445da06",
            ),
            (
                PromptName::Handoff,
                "182ec53c48363add9de7f2b77ccbb037923e2f392f9c3d0d01745a6eba4752c5",
            ),
        ] {
            let hex: String = Sha256::digest(shipped(name).as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(hex, digest, "{name:?}");
        }
    }
}
