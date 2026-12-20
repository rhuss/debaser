//! Paths on this machine in the text an export inlines (spec 014, FR-011):
//! the local recipe and its prompt files travel as they are, so an absolute
//! path (an `install_to`, a tool in a home directory) means nothing on the
//! receiver's machine. Unlike a credential, it only warns.

/// The 1-based number of the first line of `text` that names an absolute
/// local path, or `None`.
pub fn local_path_line(text: &str) -> Option<usize> {
    text.lines().position(has_local_path).map(|i| i + 1)
}

/// Whether a word of `line`, with its quotes and brackets taken off, is an
/// absolute local path.
fn has_local_path(line: &str) -> bool {
    let separator = |c: char| c.is_whitespace() || matches!(c, ',' | '=' | '[' | ']' | '(' | ')' | '{' | '}');
    // Not `<`: a closing HTML tag (`</div>`) in a prompt is no path.
    let wrapper = |c: char| matches!(c, '"' | '\'' | '`');
    line.split(separator)
        .map(|word| word.trim_matches(wrapper))
        .any(is_local_path)
}

/// `/x`, `~/x` or a Windows drive path `C:\x` (or `C:/x`); `//`, a lone `/`
/// and a URL (`x://`) are not. A shell redirection or pipe before the path
/// (`>/x`, `>>~/x`, `|/x`) is skipped first, so a step that writes to an
/// absolute path in one word warns too; a leading `<` is not skipped, or a
/// closing HTML tag (`</div>`) would read as a path.
fn is_local_path(word: &str) -> bool {
    let word = word.trim_start_matches(['>', '|']);
    if word.contains("://") {
        return false;
    }
    let mut chars = word.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some('/'), Some(c), _) => c != '/',
        (Some('~'), Some('/'), _) => true,
        (Some(drive), Some(':'), Some('\\' | '/')) => drive.is_ascii_alphabetic(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absolute_unix_home_or_windows_path_is_local() {
        for line in [
            "install_to = \"/usr/local/bin/widget\"",
            "install_to = '~/bin/widget'",
            "run = [\"cp\", \"dist/w\", \"/opt/widget\"]",
            "install_to = \"C:\\\\tools\\\\widget.exe\"",
            "install_to = \"D:/tools/widget.exe\"",
            "Read the notes in `~/notes/widget.md` first.",
            "Run (/home/me/bin/check) before you push.",
            "run = [\"/bin/sh\", \"-c\", \"build >/tmp/widget.log\"]",
            "run = [\"sh\", \"-c\", \"cat version >>~/notes/versions\"]",
            "log = \"|/usr/bin/tee\"",
        ] {
            assert_eq!(local_path_line(line), Some(1), "{line}");
        }
    }

    #[test]
    fn relative_paths_urls_and_lookalikes_are_not() {
        let text = "\
#:schema https://ro14nd.de/debaser/schemas/recipe-2.json
install_to = \"dist/widget\"
run = [\"./scripts/build.sh\", \"--out\", \"target/x\"]
note = \"and/or // a comment, ~user, a ratio 1/2, http://example.org/x\"
lone = \"/\"
html = \"</div>\"
scheme = \"c://not-a-drive\"
";
        assert_eq!(local_path_line(text), None);
    }

    #[test]
    fn the_first_line_with_one_is_named() {
        let text = "version = 2\n[artifact]\ninstall_to = \"/srv/widget\"\nafter_install = [\"~/bin/reload\"]\n";
        assert_eq!(local_path_line(text), Some(3));
    }
}
