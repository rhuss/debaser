//! Splitting one command-line argument into argv (spec 015, FR-005; research
//! R6): whitespace separates, single and double quotes keep their text
//! together, and a backslash escapes the next character, except before a
//! newline, where it continues the line.
//!
//! This is deliberately not a full shell: no expansion, no operators. It only
//! turns the value of `harness.command` into the argument array the patch list
//! stores.

/// Splits `command` like a shell command line. An unterminated quote, a
/// trailing backslash or a line that splits to no argument is refused.
pub fn split(command: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            '\'' => {
                started = true;
                let mut closed = false;
                for q in chars.by_ref() {
                    if q == '\'' {
                        closed = true;
                        break;
                    }
                    current.push(q);
                }
                if !closed {
                    return Err("the command ends inside a single quote".into());
                }
            }
            '"' => {
                started = true;
                let mut closed = false;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => {
                            closed = true;
                            break;
                        }
                        // As in a shell: inside double quotes a backslash
                        // escapes only `$`, `` ` ``, `"`, `\` and a newline;
                        // before anything else it stays.
                        '\\' => match chars.next() {
                            Some('\n') => {}
                            Some(escaped @ ('$' | '`' | '"' | '\\')) => current.push(escaped),
                            Some(other) => {
                                current.push('\\');
                                current.push(other);
                            }
                            None => return Err("the command ends inside a double quote".into()),
                        },
                        other => current.push(other),
                    }
                }
                if !closed {
                    return Err("the command ends inside a double quote".into());
                }
            }
            '\\' => match chars.next() {
                // A backslash before a newline continues the line, as in a
                // shell: the pair goes without ending or starting a word.
                Some('\n') => {}
                Some(escaped) => {
                    started = true;
                    current.push(escaped);
                }
                None => return Err("the command ends with a backslash".into()),
            },
            other => {
                started = true;
                current.push(other);
            }
        }
    }
    if started {
        args.push(current);
    }
    if args.is_empty() {
        return Err("the command is empty".into());
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn whitespace_separates_and_quotes_keep_their_text_together() {
        assert_eq!(
            split("claude-private -p {prompt_file} --allowedTools Read,Edit"),
            Ok(v(&[
                "claude-private",
                "-p",
                "{prompt_file}",
                "--allowedTools",
                "Read,Edit"
            ]))
        );
        assert_eq!(split("sh -c \"echo hi there\""), Ok(v(&["sh", "-c", "echo hi there"])));
        assert_eq!(split("say 'a b' c"), Ok(v(&["say", "a b", "c"])));
        assert_eq!(split("a\\ b"), Ok(v(&["a b"])));
        assert_eq!(split("  a   b  "), Ok(v(&["a", "b"])));
        // A quoted empty string is one (empty) argument, as in a shell.
        assert_eq!(split("\"\""), Ok(v(&[""])));
        assert_eq!(split("a\"b c\"d"), Ok(v(&["ab cd"])));
        // Inside double quotes a backslash stays before an ordinary character.
        assert_eq!(split(r#"grep -E "\d+" f"#), Ok(v(&["grep", "-E", r"\d+", "f"])));
        assert_eq!(split(r#"say "a \"b\" \$x \\""#), Ok(v(&["say", r#"a "b" $x \"#])));
        // A quoted empty argument after the program is kept.
        assert_eq!(split(r#"agent --label """#), Ok(v(&["agent", "--label", ""])));
    }

    #[test]
    fn a_backslash_before_a_newline_continues_the_line_without_starting_a_word() {
        // The pair goes and joins the words around it, as in a shell.
        assert_eq!(split("x\\\ny"), Ok(v(&["xy"])));
        assert_eq!(split("a \\\n  b"), Ok(v(&["a", "b"])));
        // A lone continuation neither starts nor keeps an empty argument.
        assert_eq!(split("\\\nagent"), Ok(v(&["agent"])));
        let err = split("\\\n").unwrap_err();
        assert!(err.contains("empty"), "{err}");
    }

    #[test]
    fn an_unterminated_quote_a_trailing_backslash_and_an_empty_line_are_refused() {
        for (line, why) in [
            ("say 'a", "single quote"),
            ("say \"a", "double quote"),
            ("a\\", "backslash"),
            ("", "empty"),
            ("   ", "empty"),
        ] {
            let err = split(line).unwrap_err();
            assert!(err.contains(why), "{line:?}: {err}");
        }
    }
}
