//! GitHub helpers shared by the source kinds (port of `src/plugins/sources/github.ts`).

use crate::core::paths::Env;

/// GitHub's base URL; tests point it at local bare repositories with `DEBASER_GITHUB`.
pub fn github_base(env: &Env) -> String {
    let base = env
        .get("DEBASER_GITHUB")
        .filter(|v| !v.is_empty())
        .map(String::as_str)
        .unwrap_or("https://github.com");
    base.strip_suffix('/').unwrap_or(base).to_string()
}

/// The pattern of an `owner/repo` name.
pub const REPO_NAME: &str = r"[\w.-]+/[\w.-]+";

/// A display string as a file name: lowercase, runs of other characters as `-`.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in text.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let out = out.strip_prefix('-').unwrap_or(&out);
    let out = out.strip_suffix('-').unwrap_or(out);
    if out.is_empty() { "patch".into() } else { out.into() }
}

/// A branch name as a URL path: each segment encoded, the `/` between them kept.
pub fn branch_path(branch: &str) -> String {
    branch
        .split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/")
}

/// JavaScript's `encodeURIComponent`: everything but `A-Z a-z 0-9 - _ . ! ~ * ' ( )`
/// percent-encoded as UTF-8.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_github_base_comes_from_debaser_github_without_a_trailing_slash() {
        let mut env = Env::new();
        assert_eq!(github_base(&env), "https://github.com");
        env.insert("DEBASER_GITHUB".into(), "file:///tmp/gh/".into());
        assert_eq!(github_base(&env), "file:///tmp/gh");
        env.insert("DEBASER_GITHUB".into(), String::new());
        assert_eq!(github_base(&env), "https://github.com");
    }

    #[test]
    fn branch_paths_encode_each_segment() {
        assert_eq!(branch_path("a/b#c"), "a/b%23c");
        assert_eq!(branch_path("ü x"), "%C3%BC%20x");
        assert_eq!(slug("---"), "patch");
    }
}
