//! Credentials in the text an export inlines (spec 014, FR-014): the local
//! recipe and its prompt files travel as they are, so a URL with a user and
//! password or a token, or a token on its own, stops the export.

use crate::plugins::sources::fork_branch::url_problem;

/// Where a token of one of these kinds starts: GitHub's personal, OAuth and
/// app tokens, its fine-grained tokens and GitLab's personal tokens.
const TOKEN_PREFIXES: [&str; 5] = ["ghp_", "gho_", "ghs_", "github_pat_", "glpat-"];

/// The 1-based number of the first line of `text` that looks like it holds a
/// credential, or `None`.
pub fn credential_line(text: &str) -> Option<usize> {
    text.lines().position(has_credential).map(|i| i + 1)
}

/// Whether `line` holds a URL with credentials (as a fork URL is refused for,
/// [`url_problem`]) or a token with one of [`TOKEN_PREFIXES`].
fn has_credential(line: &str) -> bool {
    urls_in(line).any(|url| url_problem(url).is_some()) || has_token(line)
}

/// The `scheme://...` words of `line`, up to a space or a quote.
fn urls_in(line: &str) -> impl Iterator<Item = &str> {
    let scheme_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-');
    let end_char = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>');
    line.match_indices("://").map(move |(at, _)| {
        let start = line[..at].rfind(|c: char| !scheme_char(c)).map_or(0, |i| i + 1);
        let end = line[at..].find(end_char).map_or(line.len(), |i| at + i);
        &line[start..end]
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
            "github_pat_11AB_cd",
            "glpat-abc123",
        ] {
            let text = format!("[steps.build]\nenv = {{ TOKEN = \"{token}\" }}\n");
            assert_eq!(credential_line(&text), Some(2), "{token}");
        }
    }

    #[test]
    fn plain_urls_ssh_users_and_lookalike_words_are_not() {
        let text = "\
# Build with https://example.org/docs and git@github.com:me/widget.git
run = [\"make\", \"ssh://git@host/x.git\"]
note = \"mail me@example.org; use a ghp_ token from the keychain\"
name = \"telegraph_ghp_x\"
";
        assert_eq!(credential_line(text), None);
    }

    #[test]
    fn the_first_line_with_one_is_named() {
        let text = "a = 1\nb = \"https://example.org\"\nc = \"ghp_x1\"\nd = \"https://u:p@h/x\"\n";
        assert_eq!(credential_line(text), Some(3));
    }
}
