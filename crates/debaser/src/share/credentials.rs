//! Credentials in the text an export inlines (spec 014, FR-014): the local
//! recipe and its prompt files travel as they are, so a URL with a user and
//! password or a token, or a token on its own, stops the export. The check is
//! pattern-based: the shapes credentials are known to take (known token
//! prefixes, AWS access-key ids, URLs with a user and password), not every
//! secret a text can hold.

use crate::plugins::sources::fork_branch::url_problem;

/// Where a token of one of these kinds starts: GitHub's personal, OAuth, app,
/// app-user and refresh tokens, its fine-grained tokens and GitLab's personal
/// tokens.
const TOKEN_PREFIXES: [&str; 7] = ["ghp_", "gho_", "ghs_", "ghu_", "ghr_", "github_pat_", "glpat-"];

/// The 1-based number of the first line of `text` that looks like it holds a
/// credential, or `None`.
pub fn credential_line(text: &str) -> Option<usize> {
    text.lines().position(has_credential).map(|i| i + 1)
}

/// Whether `line` holds a URL with credentials (as a fork URL is refused for,
/// [`url_problem`]), a token with one of [`TOKEN_PREFIXES`], or an AWS
/// access-key id.
fn has_credential(line: &str) -> bool {
    urls_in(line).any(|url| url_problem(url).is_some()) || has_token(line) || has_aws_key(line)
}

/// The `scheme://...` words of `line`, up to a space or a quote.
fn urls_in(line: &str) -> impl Iterator<Item = &str> {
    let scheme_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-');
    let end_char = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>');
    line.match_indices("://").map(move |(at, _)| {
        // The scheme starts after the whole character that ends it: a
        // multi-byte one (an em dash before the URL, say) would leave the
        // slice inside the character and panic.
        let start = line[..at]
            .char_indices()
            .rev()
            .find(|(_, c)| !scheme_char(*c))
            .map_or(0, |(i, c)| i + c.len_utf8());
        let end = line[at..].find(end_char).map_or(line.len(), |i| at + i);
        &line[start..end]
    })
}

/// The names of the query parameters that authenticate a request, as git
/// hosts know them (GitLab's `access_token` and `private_token`, for
/// example): a URL whose query holds one carries a credential, wherever the
/// host puts it.
const AUTH_PARAMS: [&str; 8] = [
    "token",
    "access_token",
    "private_token",
    "password",
    "secret",
    "api_key",
    "apikey",
    "auth",
];

/// Whether `url`'s query string or fragment looks like it holds a credential
/// (FR-014): one of its parameters is named for authentication, or a value
/// takes one of the shapes credentials are known to take. `without_credentials`
/// drops authority userinfo only, so a git host that authenticates through the
/// URL's query would otherwise travel into a shared file unscanned.
pub fn credential_query(url: &str) -> bool {
    let Some(at) = url.find(['?', '#']) else {
        return false;
    };
    url[at + 1..].split('&').any(|pair| {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        AUTH_PARAMS.contains(&name.to_ascii_lowercase().as_str()) || has_token(value) || has_aws_key(value)
    })
}

/// Whether a token prefix starts a word of `line` and a token follows it.
fn has_token(line: &str) -> bool {
    let word_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    TOKEN_PREFIXES.iter().any(|prefix| {
        line.match_indices(prefix).any(|(at, _)| {
            let starts_word = !line[..at].chars().next_back().is_some_and(word_char);
            let token = line[at + prefix.len()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric());
            starts_word && token
        })
    })
}

/// Whether an AWS access-key id starts a word of `line`: `AKIA` for the
/// classic kind, `ASIA` for temporary ones, each followed by sixteen
/// uppercase alphanumeric characters.
fn has_aws_key(line: &str) -> bool {
    let word_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    ["AKIA", "ASIA"].iter().any(|prefix| {
        line.match_indices(prefix).any(|(at, _)| {
            let starts_word = !line[..at].chars().next_back().is_some_and(word_char);
            let key = line[at + prefix.len()..]
                .chars()
                .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                .count();
            starts_word && key >= 16
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_with_a_user_and_password_or_a_token_is_a_credential() {
        for line in [
            "run = [\"git\", \"clone\", \"https://me:secret@git.example.org/x.git\"]",
            "url = 'https://x-access-token@github.com/me/widget.git'",
            "fetch from ssh://me:pw@host/x.git first",
            "<https://token@example.org/x>",
        ] {
            assert_eq!(credential_line(line), Some(1), "{line}");
        }
    }

    #[test]
    fn a_known_token_prefix_is_a_credential() {
        for token in [
            "ghp_abc123",
            "gho_abc123",
            "ghs_abc123",
            "ghu_abc123",
            "ghr_abc123",
            "github_pat_11AB_cd",
            "glpat-abc123",
        ] {
            let text = format!("[steps.build]\nenv = {{ TOKEN = \"{token}\" }}\n");
            assert_eq!(credential_line(&text), Some(2), "{token}");
        }
    }

    #[test]
    fn an_aws_access_key_id_is_a_credential() {
        for key in ["AKIAIOSFODNN7EXAMPLE", "ASIAIOSFODNN7EXAMPLE"] {
            let text = format!("[steps.build]\nenv = {{ KEY = \"{key}\" }}\n");
            assert_eq!(credential_line(&text), Some(2), "{key}");
        }
    }

    #[test]
    fn plain_urls_ssh_users_and_lookalike_words_are_not() {
        let text = "\
# Build with https://example.org/docs and git@github.com:me/widget.git
run = [\"make\", \"ssh://git@host/x.git\"]
note = \"mail me@example.org; use a ghp_ token from the keychain; keys AKIA1234 stay out\"
name = \"telegraph_ghp_x\"
mid = \"XAKIAIOSFODNN7EXAMPLE\"
joined = \"tokenXAKIAIOSFODNN7EXAMPLE\"
lower = \"AKIAiosfodnn7example\"
edge = \"AKIA123456789012345\"
";
        assert_eq!(credential_line(text), None);
    }

    #[test]
    fn the_first_line_with_one_is_named() {
        let text = "a = 1\nb = \"https://example.org\"\nc = \"ghp_x1\"\nd = \"https://u:p@h/x\"\n";
        assert_eq!(credential_line(text), Some(3));
    }

    /// A URL after a multi-byte character must not panic the scan, and still
    /// counts as a URL: the slice starts after the whole character.
    #[test]
    fn a_url_after_an_em_dash_is_checked_whole() {
        for line in [
            "see \u{2014}https://me:secret@git.example.org/x.git",
            "see https://me:secret@git.example.org/x.git",
        ] {
            assert_eq!(credential_line(line), Some(1), "{line:?}");
        }
        // The em dash is not part of the URL: no credential, no panic.
        assert_eq!(credential_line("see \u{2014}https://git.example.org/x.git"), None);
    }

    #[test]
    fn a_query_string_holds_a_credential_when_a_parameter_is_named_for_auth_or_shaped_like_a_token() {
        for url in [
            "https://git.example.org/me/widget.git?access_token=glpat-example123",
            "https://git.example.org/me/widget.git?token=anything",
            "https://git.example.org/me/widget.git?a=1&private_token=x",
            "https://git.example.org/me/widget.git?go_get=ghp_abc123",
            "https://git.example.org/me/widget.git?x=AKIAIOSFODNN7EXAMPLE",
            "https://git.example.org/me/widget.git#access_token=glpat-x",
        ] {
            assert!(credential_query(url), "{url}");
        }
        for url in [
            "https://git.example.org/me/widget.git",
            "https://git.example.org/me/widget.git?branch=topic",
            "https://git.example.org/me/widget.git?access=1",
            "https://git.example.org/me/widget.git?x=Xglpat-a",
            "https://git.example.org/me/widget.git?note=words",
        ] {
            assert!(!credential_query(url), "{url}");
        }
    }
}
