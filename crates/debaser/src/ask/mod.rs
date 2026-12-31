//! The single point where debaser asks the user something (FR-022, R24;
//! data-model.md "Question").
//!
//! Every question is a [`Question`] value, and every way of answering one is an
//! [`Asker`]: the plain terminal ([`TerminalAsker`]), no terminal at all
//! ([`NoTerminalAsker`]) and below the live view ([`live::LiveAsker`]). The wording and the
//! re-asking on invalid input are those of 0.1.2. Only this module reads
//! standard input (checked by `cargo xtask lint`).

pub mod live;

use std::io::{BufRead, BufReader};
use std::sync::Mutex;

use crate::cli::output::Output;
use crate::core::errors::{Error, Result};
use crate::core::text::js_trim;

/// Something debaser asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// Whether to trust the project's recipe `path` of `repo` at `sha7`. `text` is
    /// the whole question as a terminal shows it (a run and `debaser trust` word
    /// it differently); `changed` says whether an earlier version was trusted.
    TrustRecipe {
        repo: String,
        path: String,
        sha7: String,
        text: String,
        changed: bool,
    },
    /// Whether to force-push the rebased `branches` to origin.
    ForcePush { branches: Vec<String> },
    /// Which of `count` patches to move; a number, or Enter to finish.
    MovePick { count: usize },
    /// To which of `count` positions.
    MoveTarget { count: usize },
    /// Whether to move another patch.
    MoveAnother,
    /// Whether to apply the proposed order.
    ApplyProposal,
    /// Why the patch `display` is retired (`remove` without `--reason`); the
    /// answer is [`Answer::Text`].
    RetireReason { display: String },
    /// Whether to publish the build `build` (short) to `target`
    /// (`<remote>/<branch>`); with `consent`, a yes also consents to replacing
    /// what debaser did not publish there (spec 009, FR-007, FR-012). `shown`
    /// are the lines above the question (the commits debaser did not publish
    /// and what the build changes), part of it like a recipe's commands are,
    /// so the live view shows them too.
    Publish {
        target: String,
        build: String,
        consent: bool,
        shown: Vec<String>,
    },
    /// Whether to accept the agent's fixes on own branch `branch` and push it
    /// (`debaser push`, spec 013, FR-014); `shown` are the fix lines above
    /// the question, part of it as for [`Question::Publish`].
    AcceptFixes { branch: String, shown: Vec<String> },
    /// Whether to import the commands and agent prompts a shared file brings
    /// (`debaser import`, spec 014, FR-021); `lines` lists every one of them.
    ImportCommands { lines: Vec<String> },
}

impl Question {
    /// The question as 0.1.2 printed it.
    pub fn text(&self) -> String {
        match self {
            Question::TrustRecipe { text, .. } => text.clone(),
            Question::ForcePush { branches } => {
                let n = branches.len();
                format!(
                    "Force-push {n} rebased branch{} to origin ({})? [y/N] ",
                    if n == 1 { "" } else { "es" },
                    branches.join(", ")
                )
            }
            Question::MovePick { count } => format!("Move which patch? (1-{count}, Enter to finish) "),
            Question::MoveTarget { count } => format!("To which position? (1-{count}) "),
            Question::MoveAnother => "Move another patch? [y/N] ".into(),
            Question::ApplyProposal => "Apply this order? [y/N] ".into(),
            Question::RetireReason { display } => format!("Why is {display} retired? "),
            Question::Publish {
                target,
                build,
                consent,
                shown,
            } => {
                let question = if *consent {
                    format!("Publish {build} to {target}, replacing what debaser did not publish? [y/N] ")
                } else {
                    format!("Publish {build} to {target}? [y/N] ")
                };
                shown.iter().map(|l| format!("{l}\n")).collect::<String>() + &question
            }
            Question::AcceptFixes { branch, shown } => {
                shown.iter().map(|l| format!("{l}\n")).collect::<String>()
                    + &format!("Accept them and push {branch}? [y/N] ")
            }
            Question::ImportCommands { lines } => {
                "The file brings these commands:\n".to_string()
                    + &lines.iter().map(|l| format!("  {l}\n")).collect::<String>()
                    + "Import these commands into your local recipe? [y/N] "
            }
        }
    }

    /// Whether 0.1.2 asked this with Bun's `prompt` (which adds a space after the
    /// question and answers null to an empty line) rather than its line reader.
    fn prompted(&self) -> bool {
        matches!(
            self,
            Question::TrustRecipe { .. }
                | Question::ForcePush { .. }
                | Question::RetireReason { .. }
                | Question::Publish { .. }
                | Question::AcceptFixes { .. }
                | Question::ImportCommands { .. }
        )
    }
}

/// An answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// A position, from 1.
    Number(usize),
    /// Enter at [`Question::MovePick`]: no more moves.
    Finish,
    /// A line of text, trimmed; empty when nothing was typed.
    Text(String),
}

/// A way of answering questions.
pub trait Asker: Send + Sync {
    /// Asks `q` until it has a valid answer.
    fn ask(&self, q: &Question) -> Result<Answer>;

    /// Asks `q` and also returns the answer as it was typed, which a verbose
    /// live view keeps in the log it replays; `None` when nothing was typed
    /// (Bun's `prompt` answered null to an empty line).
    fn ask_logged(&self, q: &Question) -> Result<(Answer, Option<String>)> {
        Ok((self.ask(q)?, None))
    }

    /// Whether someone can answer at all. Commands that word their refusal
    /// differently than the asker would (`move`, `move --propose`, `trust`) check
    /// this before asking, as 0.1.2 checked for its `ask` and `line`.
    fn terminal(&self) -> bool {
        true
    }
}

/// `/^y(es)?$/i` on the trimmed answer.
fn yes(text: &str) -> bool {
    let t = js_trim(text);
    t.eq_ignore_ascii_case("y") || t.eq_ignore_ascii_case("yes")
}

/// The refusal when the input ends during an interactive `move`.
fn input_ended() -> Error {
    Error::msg("the input ended; the patch list is unchanged")
}

/// Answers read line by line from an input (port of `src/cli/lines.ts`): `""`
/// for Enter, `None` at the end of input and from then on. A blocking read
/// keeps signals working, because the signal thread ends the process (R7).
pub struct LineReader {
    input: Box<dyn BufRead + Send>,
    ended: bool,
}

impl LineReader {
    pub fn new(input: Box<dyn BufRead + Send>) -> LineReader {
        LineReader { input, ended: false }
    }

    /// Writes `question` to `out`'s stdout and reads one line.
    pub fn line(&mut self, out: &Output, question: &str) -> Option<String> {
        out.out(question.as_bytes());
        if self.ended {
            return None;
        }
        let mut buf = Vec::new();
        match self.input.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => {
                self.ended = true;
                None
            }
            Ok(_) => {
                if buf.last() == Some(&b'\n') {
                    buf.pop();
                    if buf.last() == Some(&b'\r') {
                        buf.pop();
                    }
                }
                Some(String::from_utf8_lossy(&buf).into_owned())
            }
        }
    }
}

/// Asks on a terminal: questions go to stdout, answers come from stdin.
pub struct TerminalAsker {
    out: Output,
    reader: Mutex<LineReader>,
}

impl TerminalAsker {
    /// Asks through `out`, reading answers from `input`.
    pub fn new(out: Output, input: Box<dyn BufRead + Send>) -> TerminalAsker {
        TerminalAsker {
            out,
            reader: Mutex::new(LineReader::new(input)),
        }
    }

    /// Asks through `out`, reading answers from the process's standard input.
    pub fn stdin(out: Output) -> TerminalAsker {
        TerminalAsker::new(out, Box::new(BufReader::new(std::io::stdin())))
    }

    fn line(&self, question: &str) -> Option<String> {
        self.reader
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .line(&self.out, question)
    }

    /// A number from 1 to `count`, asked again until it is one; `Finish` for
    /// Enter when `optional`.
    fn number(&self, q: &Question, count: usize, optional: bool) -> Result<Answer> {
        let question = q.text();
        loop {
            let text = self.line(&question).ok_or_else(input_ended)?;
            let text = js_trim(&text);
            if text.is_empty() && optional {
                return Ok(Answer::Finish);
            }
            // `/^\d+$/` and the range; a number too large to parse is out of range too.
            let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            if let Some(n) = digits.then(|| text.parse::<usize>().ok()).flatten()
                && (1..=count).contains(&n)
            {
                return Ok(Answer::Number(n));
            }
            self.out.out(format!("answer a number from 1 to {count}\n").as_bytes());
        }
    }
}

impl Asker for TerminalAsker {
    fn ask(&self, q: &Question) -> Result<Answer> {
        self.ask_logged(q).map(|(answer, _)| answer)
    }

    fn ask_logged(&self, q: &Question) -> Result<(Answer, Option<String>)> {
        if q.prompted() {
            // Bun's `prompt` writes the question and a space; an empty line is null.
            let answer = self.line(&format!("{} ", q.text())).filter(|a| !a.is_empty());
            if let Question::RetireReason { .. } = q {
                let reason = answer.as_deref().map(|a| js_trim(a).to_string()).unwrap_or_default();
                return Ok((Answer::Text(reason), answer));
            }
            let yes = answer.as_deref().is_some_and(yes);
            return Ok((if yes { Answer::Yes } else { Answer::No }, answer));
        }
        let answer = match q {
            Question::MovePick { count } => self.number(q, *count, true)?,
            Question::MoveTarget { count } => self.number(q, *count, false)?,
            Question::MoveAnother => {
                let text = self.line(&q.text()).ok_or_else(input_ended)?;
                if yes(&text) { Answer::Yes } else { Answer::No }
            }
            _ => {
                if self.line(&q.text()).is_some_and(|a| yes(&a)) {
                    Answer::Yes
                } else {
                    Answer::No
                }
            }
        };
        Ok((answer, None))
    }
}

/// No one to ask: standard input is not a terminal. Questions get 0.1.2's
/// headless answers: a push is not made, and an untrusted recipe is refused
/// with the hint to trust it.
pub struct NoTerminalAsker {
    /// The running command accepts `--trust-recipe`, so a refusal may suggest it.
    pub offers_trust_recipe: bool,
}

impl Asker for NoTerminalAsker {
    fn ask(&self, q: &Question) -> Result<Answer> {
        match q {
            Question::TrustRecipe {
                path, sha7, changed, ..
            } => {
                let what = if *changed {
                    "changed since you trusted it"
                } else {
                    "not trusted yet"
                };
                Err(Error::explained(
                    format!("the project's recipe {path} at {sha7} is {what}"),
                    vec![format!(
                        "  review it, then run `debaser trust`{}",
                        if self.offers_trust_recipe {
                            ", or pass --trust-recipe"
                        } else {
                            ""
                        }
                    )],
                ))
            }
            Question::ForcePush { .. }
            | Question::ApplyProposal
            | Question::Publish { .. }
            | Question::AcceptFixes { .. } => Ok(Answer::No),
            // No one to confirm: the commands are listed, and `--yes` imports them (FR-021).
            Question::ImportCommands { lines } => {
                let mut shown: Vec<String> = lines.iter().map(|l| format!("  {l}")).collect();
                shown.push("  read them above and pass --yes to import".into());
                Err(Error::explained("cannot import: the file brings commands", shown))
            }
            // `remove` then refuses without `--reason`.
            Question::RetireReason { .. } => Ok(Answer::Text(String::new())),
            Question::MovePick { .. } | Question::MoveTarget { .. } | Question::MoveAnother => Err(Error::Usage(
                "move without a patch needs a terminal; use move <patch> --after|--before <patch> or move --propose"
                    .into(),
            )),
        }
    }

    fn terminal(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn asker(
        input: &str,
    ) -> (
        TerminalAsker,
        std::sync::Arc<std::sync::Mutex<crate::cli::output::Captured>>,
    ) {
        let (out, buf) = Output::capture();
        (
            TerminalAsker::new(out, Box::new(Cursor::new(input.as_bytes().to_vec()))),
            buf,
        )
    }

    /// Spec 014: the import question lists the commands; without a terminal
    /// it refuses, listing them and naming `--yes`.
    #[test]
    fn the_import_question_lists_the_commands_and_needs_yes_off_a_terminal() {
        let q = Question::ImportCommands {
            lines: vec!["build: make".into(), "after_install: ./install.sh".into()],
        };
        let (yes, buf) = asker("y\n");
        assert_eq!(yes.ask(&q).unwrap(), Answer::Yes);
        assert_eq!(
            buf.lock().unwrap().stdout_text(),
            "The file brings these commands:\n  build: make\n  after_install: ./install.sh\nImport these commands into your local recipe? [y/N]  "
        );
        let (no, _) = asker("\n");
        assert_eq!(no.ask(&q).unwrap(), Answer::No);
        let refused = NoTerminalAsker {
            offers_trust_recipe: false,
        }
        .ask(&q)
        .unwrap_err();
        assert_eq!(refused.to_string(), "cannot import: the file brings commands");
        assert_eq!(
            refused.lines(),
            [
                "  build: make",
                "  after_install: ./install.sh",
                "  read them above and pass --yes to import"
            ]
        );
    }

    #[test]
    fn an_empty_line_answers_an_empty_string_and_only_the_end_of_input_answers_null() {
        let (out, buf) = Output::capture();
        let mut reader = LineReader::new(Box::new(Cursor::new(b"3\n\nyes\n".to_vec())));
        assert_eq!(reader.line(&out, "Move which patch? ").as_deref(), Some("3"));
        assert_eq!(reader.line(&out, "To which position? ").as_deref(), Some(""));
        assert_eq!(reader.line(&out, "Move another patch? ").as_deref(), Some("yes"));
        assert_eq!(reader.line(&out, "Move which patch? "), None);
        assert_eq!(reader.line(&out, "Move which patch? "), None);
        assert_eq!(
            buf.lock().unwrap().stdout_text(),
            "Move which patch? To which position? Move another patch? Move which patch? Move which patch? "
        );
    }

    #[test]
    fn questions_are_worded_as_in_0_1_2() {
        let push = |names: &[&str]| Question::ForcePush {
            branches: names.iter().map(|s| s.to_string()).collect(),
        };
        assert_eq!(push(&["a"]).text(), "Force-push 1 rebased branch to origin (a)? [y/N] ");
        assert_eq!(
            push(&["a", "b"]).text(),
            "Force-push 2 rebased branches to origin (a, b)? [y/N] "
        );
        assert_eq!(
            Question::MovePick { count: 3 }.text(),
            "Move which patch? (1-3, Enter to finish) "
        );
        assert_eq!(Question::MoveTarget { count: 3 }.text(), "To which position? (1-3) ");
    }

    /// Spec 013: `debaser push` asks per held branch, its fix lines first.
    #[test]
    fn the_accept_fixes_question_lists_the_fixes_and_names_the_branch() {
        let q = Question::AcceptFixes {
            branch: "fix-jump-to-blocked".into(),
            shown: vec![
                "fix-jump-to-blocked has fixes the agent made after its rebase:".into(),
                "  1a2b3c4 fix: pass test on upstream 4f5e6d7".into(),
            ],
        };
        assert_eq!(
            q.text(),
            "fix-jump-to-blocked has fixes the agent made after its rebase:\n  1a2b3c4 fix: pass test on upstream 4f5e6d7\nAccept them and push fix-jump-to-blocked? [y/N] "
        );
        let (a, _) = asker("y\n");
        assert_eq!(a.ask(&q).unwrap(), Answer::Yes);
        let (a, _) = asker("\n");
        assert_eq!(a.ask(&q).unwrap(), Answer::No);
        let none = NoTerminalAsker {
            offers_trust_recipe: false,
        };
        assert_eq!(none.ask(&q).unwrap(), Answer::No);
    }

    #[test]
    fn the_publish_question_names_the_build_and_target_and_says_when_it_replaces_content() {
        let q = |consent| Question::Publish {
            target: "downstream/main".into(),
            build: "1b2c3d4".into(),
            consent,
            shown: Vec::new(),
        };
        assert_eq!(q(false).text(), "Publish 1b2c3d4 to downstream/main? [y/N] ");
        assert_eq!(
            q(true).text(),
            "Publish 1b2c3d4 to downstream/main, replacing what debaser did not publish? [y/N] "
        );
        // What would be replaced comes first, as part of the question.
        let listed = Question::Publish {
            target: "downstream/main".into(),
            build: "1b2c3d4".into(),
            consent: true,
            shown: vec![
                "downstream/main has 1 commit debaser did not publish:".into(),
                "  abc1234 hotfix".into(),
            ],
        };
        assert_eq!(
            listed.text(),
            "downstream/main has 1 commit debaser did not publish:\n  abc1234 hotfix\nPublish 1b2c3d4 to downstream/main, replacing what debaser did not publish? [y/N] "
        );
        let (a, buf) = asker("y\n");
        assert_eq!(a.ask(&q(false)).unwrap(), Answer::Yes);
        assert_eq!(
            buf.lock().unwrap().stdout_text(),
            "Publish 1b2c3d4 to downstream/main? [y/N]  "
        );
        let (a, _) = asker("\n");
        assert_eq!(a.ask(&q(true)).unwrap(), Answer::No);
        let none = NoTerminalAsker {
            offers_trust_recipe: false,
        };
        assert_eq!(none.ask(&q(true)).unwrap(), Answer::No);
    }

    #[test]
    fn a_prompted_question_gets_bun_s_extra_space_and_only_y_or_yes_is_yes() {
        for (input, answer) in [
            ("y\n", Answer::Yes),
            (" YES \n", Answer::Yes),
            ("yEs\r\n", Answer::Yes),
            ("ye\n", Answer::No),
            ("\n", Answer::No),
            ("", Answer::No),
        ] {
            let (a, buf) = asker(input);
            let q = Question::ForcePush {
                branches: vec!["mine".into()],
            };
            assert_eq!(a.ask(&q).unwrap(), answer, "{input:?}");
            assert_eq!(
                buf.lock().unwrap().stdout_text(),
                "Force-push 1 rebased branch to origin (mine)? [y/N]  "
            );
        }
    }

    #[test]
    fn a_retire_reason_is_asked_like_bun_s_prompt_and_trimmed() {
        let (a, buf) = asker("  merged upstream \n");
        let q = Question::RetireReason {
            display: "acme/widget#1".into(),
        };
        assert_eq!(a.ask(&q).unwrap(), Answer::Text("merged upstream".into()));
        assert_eq!(buf.lock().unwrap().stdout_text(), "Why is acme/widget#1 retired?  ");
        let (a, _) = asker("");
        assert_eq!(a.ask(&q).unwrap(), Answer::Text(String::new()));
        let none = NoTerminalAsker {
            offers_trust_recipe: false,
        };
        assert_eq!(none.ask(&q).unwrap(), Answer::Text(String::new()));
    }

    #[test]
    fn a_move_number_is_asked_again_until_it_is_in_range_and_enter_finishes_only_the_pick() {
        let (a, buf) = asker("x\n0\n4\n 2 \n\n03\n");
        assert_eq!(a.ask(&Question::MovePick { count: 3 }).unwrap(), Answer::Number(2));
        assert_eq!(a.ask(&Question::MoveTarget { count: 3 }).unwrap(), Answer::Number(3));
        assert_eq!(
            buf.lock().unwrap().stdout_text(),
            [
                "Move which patch? (1-3, Enter to finish) answer a number from 1 to 3\n",
                "Move which patch? (1-3, Enter to finish) answer a number from 1 to 3\n",
                "Move which patch? (1-3, Enter to finish) answer a number from 1 to 3\n",
                "Move which patch? (1-3, Enter to finish) ",
                "To which position? (1-3) answer a number from 1 to 3\n",
                "To which position? (1-3) ",
            ]
            .concat()
        );
        let (a, _) = asker("\n");
        assert_eq!(a.ask(&Question::MovePick { count: 3 }).unwrap(), Answer::Finish);
    }

    #[test]
    fn the_end_of_input_ends_a_move_but_only_declines_a_proposal() {
        let (a, _) = asker("");
        let err = a.ask(&Question::MovePick { count: 2 }).unwrap_err();
        assert_eq!(err.to_string(), "the input ended; the patch list is unchanged");
        assert!(a.ask(&Question::MoveAnother).is_err());
        assert_eq!(a.ask(&Question::ApplyProposal).unwrap(), Answer::No);
        let (a, _) = asker("yes\n");
        assert_eq!(a.ask(&Question::ApplyProposal).unwrap(), Answer::Yes);
    }

    #[test]
    fn without_a_terminal_a_push_is_declined_and_a_recipe_refused_with_the_hint() {
        let none = NoTerminalAsker {
            offers_trust_recipe: true,
        };
        assert!(!none.terminal());
        assert_eq!(none.ask(&Question::ForcePush { branches: vec![] }).unwrap(), Answer::No);
        let q = Question::TrustRecipe {
            repo: "acme/widget".into(),
            path: ".debaser/recipe.toml".into(),
            sha7: "abc1234".into(),
            text: String::new(),
            changed: false,
        };
        let err = none.ask(&q).unwrap_err();
        assert_eq!(
            err.to_string(),
            "the project's recipe .debaser/recipe.toml at abc1234 is not trusted yet"
        );
        assert_eq!(
            err.lines(),
            ["  review it, then run `debaser trust`, or pass --trust-recipe"]
        );
        let plain = NoTerminalAsker {
            offers_trust_recipe: false,
        };
        let changed = Question::TrustRecipe {
            repo: "acme/widget".into(),
            path: ".debaser/recipe.toml".into(),
            sha7: "abc1234".into(),
            text: String::new(),
            changed: true,
        };
        let err = plain.ask(&changed).unwrap_err();
        assert!(err.to_string().ends_with("is changed since you trusted it"));
        assert_eq!(err.lines(), ["  review it, then run `debaser trust`"]);
    }
}
