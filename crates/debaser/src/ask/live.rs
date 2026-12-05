//! Questions asked below the live view (T091; 0.1.2's `ctx.ask` under a view,
//! `src/cli/commands/index.ts` and `src/live/worker.ts:78-95`): the view
//! suspends its frame and notifies, the terminal asker reads the answer, then
//! the view draws again. A verbose view keeps the question and the answer as
//! typed for the log it replays at the end.

use crate::ask::{Answer, Asker, Question};
use crate::core::errors::Result;
use crate::live::live::Live;

/// Asks through `inner` (the terminal) below the live view `live`.
pub struct LiveAsker {
    live: Live,
    inner: Box<dyn Asker>,
}

impl LiveAsker {
    pub fn new(live: Live, inner: Box<dyn Asker>) -> LiveAsker {
        LiveAsker { live, inner }
    }
}

impl Asker for LiveAsker {
    fn ask(&self, q: &Question) -> Result<Answer> {
        self.live.ask_with(&q.text(), || match self.inner.ask_logged(q) {
            Ok((answer, typed)) => (Ok(answer), typed),
            Err(e) => (Err(e), None),
        })
    }

    fn terminal(&self) -> bool {
        self.inner.terminal()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::TerminalAsker;
    use crate::cli::output::Output;
    use crate::live::live::{InlineIo, LiveOptions};
    use crate::live::term;
    use crate::live::view::tests::{begin, end, log};
    use std::io::Cursor;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_question_is_asked_below_the_view_and_kept_with_its_answer_for_the_replayed_log() {
        let shown = Arc::new(Mutex::new(String::new()));
        let s = shown.clone();
        let live = Live::inline(
            LiveOptions {
                command: crate::live::events::BeginCommand::Rebase,
                verbose: true,
                color: false,
            },
            InlineIo {
                write: Arc::new(move |t| s.lock().unwrap().push_str(t)),
                rows: 30,
                cols: 100,
                card: None,
                frames: true,
            },
        );
        let (out, typed) = Output::capture();
        let asker = LiveAsker::new(
            live.clone(),
            Box::new(TerminalAsker::new(out, Box::new(Cursor::new(b"y\n".to_vec())))),
        );
        live.send(begin());
        live.send(log("debaser: rebasing mine\n"));
        let q = Question::ForcePush {
            branches: vec!["mine".into()],
        };
        assert_eq!(asker.ask(&q).unwrap(), Answer::Yes);
        assert!(asker.terminal());
        // The terminal asker wrote the question with Bun's extra space.
        assert_eq!(
            typed.lock().unwrap().stdout_text(),
            "Force-push 1 rebased branch to origin (mine)? [y/N]  "
        );
        live.finish(end());
        let all = shown.lock().unwrap().clone();
        assert!(all.contains(&term::notify(
            "debaser: Force-push 1 rebased branch to origin (mine)? [y/N] (waiting)"
        )));
        let replay = &all[all.rfind("\x1b[H").unwrap()..];
        assert!(
            replay.contains("debaser: rebasing mine\nForce-push 1 rebased branch to origin (mine)? [y/N] \ny\n"),
            "{replay:?}"
        );
    }

    #[test]
    fn an_empty_answer_is_no_and_is_not_kept() {
        let shown = Arc::new(Mutex::new(String::new()));
        let s = shown.clone();
        let live = Live::inline(
            LiveOptions {
                command: crate::live::events::BeginCommand::Build,
                verbose: true,
                color: false,
            },
            InlineIo {
                write: Arc::new(move |t| s.lock().unwrap().push_str(t)),
                rows: 30,
                cols: 100,
                card: None,
                frames: true,
            },
        );
        let (out, _) = Output::capture();
        let asker = LiveAsker::new(
            live.clone(),
            Box::new(TerminalAsker::new(out, Box::new(Cursor::new(b"\n".to_vec())))),
        );
        live.send(begin());
        let q = Question::ForcePush {
            branches: vec!["mine".into()],
        };
        assert_eq!(asker.ask(&q).unwrap(), Answer::No);
        live.finish(end());
        let all = shown.lock().unwrap().clone();
        let replay = &all[all.rfind("\x1b[H").unwrap()..];
        assert!(replay.contains("(mine)? [y/N] \n"), "{replay:?}");
        assert!(!replay.contains("[y/N] \n\n"), "{replay:?}");
    }
}
