//! What a stop shows (spec 007, contracts/stop-layout.md): built once by the
//! stop site, printed as plain lines and drawn as the live view's end card.
//! Both go through [`StopView::rows`], so they show the same blocks in the
//! same order (FR-010).

use crate::live::width::width;

/// A command a stop proposes; never broken across lines (FR-007).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub run: String,
    /// A few words, aligned in a second column.
    pub why: Option<String>,
}

impl Command {
    pub fn new(run: impl Into<String>) -> Command {
        Command {
            run: run.into(),
            why: None,
        }
    }

    pub fn why(run: impl Into<String>, why: impl Into<String>) -> Command {
        Command {
            run: run.into(),
            why: Some(why.into()),
        }
    }

    /// `debaser continue`.
    pub fn resume(why: Option<&str>) -> Command {
        Command {
            run: "debaser continue".into(),
            why: why.map(String::from),
        }
    }
}

/// A way to go on without the harness (FR-005): what to do, then the commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByHand {
    pub text: String,
    pub commands: Vec<Command>,
}

impl ByHand {
    pub fn new(text: impl Into<String>, commands: Vec<Command>) -> ByHand {
        ByHand {
            text: text.into(),
            commands,
        }
    }
}

/// A label and value of the details block (FR-009).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    pub label: String,
    pub value: String,
    /// The number of files in the folder `value` (Handoffs, FR-008).
    pub count: Option<usize>,
}

impl Detail {
    pub fn new(label: &str, value: impl Into<String>) -> Detail {
        Detail {
            label: label.into(),
            value: value.into(),
            count: None,
        }
    }

    /// The value as printed: a folder with its file count.
    pub fn text(&self) -> String {
        match self.count {
            Some(1) => format!("{} (1 file)", self.value),
            Some(n) => format!("{} ({n} files)", self.value),
            None => self.value.clone(),
        }
    }

    /// Whether the value is a path the card links to.
    pub fn is_path(&self) -> bool {
        PATH_LABELS.contains(&self.label.as_str()) && self.value.starts_with('/')
    }
}

/// The detail labels in the order a stop shows them (data-model.md).
pub const LABELS: [&str; 12] = [
    "Conflicts",
    "Step",
    "Checks",
    "Failing",
    "Caused by",
    "Command",
    "Log",
    "Worktree",
    "Build dir",
    "Report",
    "Handoffs",
    "Harness log",
];

const PATH_LABELS: [&str; 6] = ["Log", "Worktree", "Build dir", "Report", "Handoffs", "Harness log"];

/// The try reason a stop's cause stands for, and the short name the card's try
/// rows show instead of it (FR-006).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tried {
    pub reason: String,
    pub short: String,
}

/// What a stop shows (data-model.md "StopView").
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StopView {
    /// What stopped and where, without the harness's words.
    pub headline: String,
    /// The cause in plain words; absent when the headline says it all.
    pub cause: Option<String>,
    /// The harness's last output line, in full (FR-001).
    pub quote: Option<String>,
    /// Commands that fix the cause, ending with `debaser continue`.
    pub fix: Vec<Command>,
    /// Resolving it yourself (FR-005).
    pub by_hand: Option<ByHand>,
    /// Further ways on: an agent prompt, skipping a branch.
    pub alternatives: Vec<ByHand>,
    /// The undo line, `Undo the run: debaser rollback`.
    pub undo: Option<String>,
    pub details: Vec<Detail>,
    /// For the card: the try reason the cause repeats.
    pub tried: Option<Tried>,
}

/// One line of a stop below its headline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Blank,
    /// Prose, indented two spaces; may wrap at spaces in the card.
    Text(String),
    /// The undo line, indented two spaces; it ends in a command, so the card
    /// never breaks it.
    Undo(String),
    /// A command, indented four spaces; `pad` spaces before its explanation.
    Command {
        run: String,
        pad: usize,
        why: Option<String>,
    },
    /// A detail, indented two spaces; `pad` spaces after the label.
    Detail {
        label: String,
        pad: usize,
        detail: Detail,
    },
}

/// The spaces between a command and its explanation.
const COMMAND_GAP: usize = 4;
/// The widest command whose explanation the others line up with.
const ALIGN_UP_TO: usize = 48;
/// The spaces between the longest label and the values.
const LABEL_GAP: usize = 2;

pub const UNDO: &str = "Undo the run: debaser rollback";

impl StopView {
    pub fn new(headline: impl Into<String>) -> StopView {
        StopView {
            headline: headline.into(),
            undo: Some(UNDO.into()),
            ..StopView::default()
        }
    }

    /// The details in the order of [`LABELS`]; unknown labels go last.
    pub fn sort_details(&mut self) {
        self.details
            .sort_by_key(|d| LABELS.iter().position(|l| *l == d.label).unwrap_or(LABELS.len()));
    }

    /// The cause line: the cause, and what the harness said.
    pub fn cause_line(&self) -> Option<String> {
        match (&self.cause, &self.quote) {
            (Some(c), Some(q)) => Some(format!("{c}. It said: {q}")),
            (Some(c), None) => Some(c.clone()),
            (None, Some(q)) => Some(format!("It said: {q}")),
            (None, None) => None,
        }
    }

    /// The lines below the headline, in the contract's order.
    pub fn rows(&self) -> Vec<Row> {
        let mut blocks: Vec<Vec<Row>> = Vec::new();
        let commands = |list: &[Command]| -> Vec<Row> {
            // A long command (a ready-to-run harness call) doesn't push every
            // explanation to the right: it sets no column, its own follows it.
            let longest = list
                .iter()
                .filter(|c| c.why.is_some())
                .map(|c| width(&c.run))
                .filter(|w| *w <= ALIGN_UP_TO)
                .max()
                .unwrap_or(0);
            list.iter()
                .map(|c| Row::Command {
                    run: c.run.clone(),
                    pad: (longest + COMMAND_GAP).saturating_sub(width(&c.run)).max(COMMAND_GAP),
                    why: c.why.clone(),
                })
                .collect()
        };
        if !self.fix.is_empty() {
            let mut block = vec![Row::Text("To fix it:".into())];
            block.extend(commands(&self.fix));
            blocks.push(block);
        }
        for way in self.by_hand.iter().chain(&self.alternatives) {
            let mut block = vec![Row::Text(way.text.clone())];
            block.extend(commands(&way.commands));
            blocks.push(block);
        }
        if let Some(undo) = &self.undo {
            blocks.push(vec![Row::Undo(undo.clone())]);
        }
        if !self.details.is_empty() {
            let longest = self
                .details
                .iter()
                .map(|d| width(&d.label))
                .chain([width("Harness log")])
                .max()
                .unwrap_or(0);
            blocks.push(
                self.details
                    .iter()
                    .map(|d| Row::Detail {
                        label: d.label.clone(),
                        pad: longest + LABEL_GAP - width(&d.label),
                        detail: d.clone(),
                    })
                    .collect(),
            );
        }
        let mut rows: Vec<Row> = self.cause_line().map(Row::Text).into_iter().collect();
        for block in blocks {
            rows.push(Row::Blank);
            rows.extend(block);
        }
        rows
    }

    /// The stop as standard output prints it (contracts/stop-layout.md "Plain
    /// output"); debaser never breaks a line of it.
    pub fn plain_lines(&self) -> Vec<String> {
        let mut lines = vec![format!("debaser stopped: {}", self.headline)];
        lines.extend(self.rows().iter().map(plain_row));
        lines
    }
}

/// A row as plain text.
pub fn plain_row(row: &Row) -> String {
    match row {
        Row::Blank => String::new(),
        Row::Text(text) | Row::Undo(text) => format!("  {text}"),
        Row::Command { run, pad, why } => match why {
            Some(why) => format!("    {run}{}{why}", " ".repeat(*pad)),
            None => format!("    {run}"),
        },
        Row::Detail { label, pad, detail } => format!("  {label}{}{}", " ".repeat(*pad), detail.text()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn detail(label: &str, value: &str) -> Detail {
        Detail::new(label, value)
    }

    fn handoffs(value: &str, n: usize) -> Detail {
        Detail {
            count: Some(n),
            ..detail("Handoffs", value)
        }
    }

    /// The four plain examples of contracts/stop-layout.md, as views.
    pub(crate) fn examples() -> Vec<(StopView, &'static str)> {
        let not_logged_in = StopView {
            cause: Some("claude-private is not logged in".into()),
            quote: Some("Not logged in · Please run /login".into()),
            fix: vec![
                Command::why("claude-private auth status", "check the login in this terminal"),
                Command::why("claude-private", "then /login, if it is not logged in"),
                Command::resume(Some("ask the harness again")),
            ],
            by_hand: Some(ByHand::new(
                "Or resolve the conflicts yourself in the build directory, git add the files, then:",
                vec![Command::resume(None)],
            )),
            details: vec![
                detail("Conflicts", "010-workspace-auto-order: src/runtime.ts, src/server.ts"),
                detail("Build dir", "/Users/…/corgi-debaser"),
                detail("Report", "/Users/…/reports/20261205-120845/report.md"),
                handoffs("/Users/…/reports/20261205-120845/handoffs/", 4),
                detail(
                    "Harness log",
                    "/Users/…/reports/20261205-120845/prompts/02-conflict.log",
                ),
            ],
            tried: Some(Tried {
                reason: "it exited 1: Not logged in · Please run /login".into(),
                short: "not logged in".into(),
            }),
            ..StopView::new("the harness could not resolve the conflict in 010-workspace-auto-order")
        };
        let conflict = StopView {
            by_hand: Some(ByHand::new(
                "Resolve the conflicts in the build directory, git add the files, then:",
                vec![Command::resume(None)],
            )),
            alternatives: vec![ByHand::new(
                "Or let an agent do it:",
                vec![Command::new(
                    "cd <ROOT>/clone-debaser && claude -p 'Follow the instructions in …/fix-conflict.md'",
                )],
            )],
            details: vec![
                detail("Conflicts", "left: a.txt"),
                detail("Build dir", "<ROOT>/clone-debaser"),
                detail("Report", "<DIR>/reports/20261104-100000/report.md"),
                handoffs("<DIR>/reports/20261104-100000/handoffs/", 2),
            ],
            ..StopView::new("merge conflict in left")
        };
        let step = StopView {
            cause: Some("failing: src/a.ts(3,1): error TS2304".into()),
            by_hand: Some(ByHand::new(
                "Fix it in the build directory (or commit the fix), then:",
                vec![Command::resume(None)],
            )),
            alternatives: vec![ByHand::new(
                "Or let an agent do it:",
                vec![Command::new(
                    "cd <ROOT>/clone-debaser && claude \"$(cat <DIR>/reports/20261104-100000/fix-typecheck.md)\"",
                )],
            )],
            details: vec![
                detail("Step", "typecheck"),
                detail("Caused by", "a and b only together"),
                detail("Command", "sh -c …"),
                detail("Log", "<DIR>/reports/20261104-100000/steps/typecheck.log"),
                detail("Build dir", "<ROOT>/clone-debaser"),
                detail("Report", "<DIR>/reports/20261104-100000/report.md"),
                handoffs("<DIR>/reports/20261104-100000/handoffs/", 2),
            ],
            ..StopView::new("typecheck failed")
        };
        let timed_out = StopView {
            cause: Some("the harness timed out after 900s in every attempt".into()),
            fix: vec![
                Command::why("harness.timeout_seconds in <DIR>/patches.json", "raise the time limit"),
                Command::resume(Some("ask the harness again")),
            ],
            by_hand: Some(ByHand::new(
                "Or fix it yourself in the build directory, then:",
                vec![Command::resume(None)],
            )),
            details: vec![detail("Step", "typecheck")],
            tried: Some(Tried {
                reason: "it timed out after 900s".into(),
                short: "timed out".into(),
            }),
            ..StopView::new("the harness could not fix typecheck in 3 attempts")
        };
        vec![
            (
                not_logged_in,
                "debaser stopped: the harness could not resolve the conflict in 010-workspace-auto-order
  claude-private is not logged in. It said: Not logged in · Please run /login

  To fix it:
    claude-private auth status    check the login in this terminal
    claude-private                then /login, if it is not logged in
    debaser continue              ask the harness again

  Or resolve the conflicts yourself in the build directory, git add the files, then:
    debaser continue

  Undo the run: debaser rollback

  Conflicts    010-workspace-auto-order: src/runtime.ts, src/server.ts
  Build dir    /Users/…/corgi-debaser
  Report       /Users/…/reports/20261205-120845/report.md
  Handoffs     /Users/…/reports/20261205-120845/handoffs/ (4 files)
  Harness log  /Users/…/reports/20261205-120845/prompts/02-conflict.log",
            ),
            (
                conflict,
                "debaser stopped: merge conflict in left

  Resolve the conflicts in the build directory, git add the files, then:
    debaser continue

  Or let an agent do it:
    cd <ROOT>/clone-debaser && claude -p 'Follow the instructions in …/fix-conflict.md'

  Undo the run: debaser rollback

  Conflicts    left: a.txt
  Build dir    <ROOT>/clone-debaser
  Report       <DIR>/reports/20261104-100000/report.md
  Handoffs     <DIR>/reports/20261104-100000/handoffs/ (2 files)",
            ),
            (
                step,
                "debaser stopped: typecheck failed
  failing: src/a.ts(3,1): error TS2304

  Fix it in the build directory (or commit the fix), then:
    debaser continue

  Or let an agent do it:
    cd <ROOT>/clone-debaser && claude \"$(cat <DIR>/reports/20261104-100000/fix-typecheck.md)\"

  Undo the run: debaser rollback

  Step         typecheck
  Caused by    a and b only together
  Command      sh -c …
  Log          <DIR>/reports/20261104-100000/steps/typecheck.log
  Build dir    <ROOT>/clone-debaser
  Report       <DIR>/reports/20261104-100000/report.md
  Handoffs     <DIR>/reports/20261104-100000/handoffs/ (2 files)",
            ),
            (
                timed_out,
                "debaser stopped: the harness could not fix typecheck in 3 attempts
  the harness timed out after 900s in every attempt

  To fix it:
    harness.timeout_seconds in <DIR>/patches.json    raise the time limit
    debaser continue                                 ask the harness again

  Or fix it yourself in the build directory, then:
    debaser continue

  Undo the run: debaser rollback

  Step         typecheck",
            ),
        ]
    }

    #[test]
    fn the_contract_examples_print_as_written() {
        for (view, want) in examples() {
            assert_eq!(view.plain_lines().join("\n"), want);
        }
    }

    #[test]
    fn no_stop_prints_the_same_text_twice() {
        for (view, _) in examples() {
            let lines = view.plain_lines();
            let texts: Vec<&str> = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
            for (i, a) in texts.iter().enumerate() {
                // `debaser continue` closes several blocks on purpose.
                if *a == "debaser continue" {
                    continue;
                }
                assert!(!texts[i + 1..].contains(a), "{a:?} twice in {lines:#?}");
            }
            if let Some(quote) = &view.quote {
                assert_eq!(lines.join("\n").matches(quote.as_str()).count(), 1, "{quote}");
            }
            if let Some(cause) = &view.cause {
                assert_eq!(lines.join("\n").matches(cause.as_str()).count(), 1, "{cause}");
                assert!(!view.headline.contains(cause.as_str()));
            }
        }
    }

    #[test]
    fn the_details_line_up_by_display_width() {
        let view = StopView {
            details: vec![detail("Conflicts", "日本語: a.txt"), detail("Build dir", "/w/クローン")],
            ..StopView::new("merge conflict in 日本語")
        };
        let lines = view.plain_lines();
        let at = |prefix: &str| {
            let line = lines.iter().find(|l| l.trim_start().starts_with(prefix)).unwrap();
            let label_end = line.find(prefix).unwrap() + prefix.len();
            label_end + line[label_end..].len() - line[label_end..].trim_start().len()
        };
        assert_eq!(at("Conflicts"), at("Build dir"));
        assert_eq!(at("Conflicts"), 15);
    }

    #[test]
    fn a_long_quote_is_printed_whole_on_one_line() {
        let quote = "x".repeat(300);
        let view = StopView {
            cause: Some("the harness exited 1".into()),
            quote: Some(quote.clone()),
            ..StopView::new("the harness could not fix test")
        };
        let lines = view.plain_lines();
        assert_eq!(lines[1], format!("  the harness exited 1. It said: {quote}"));
        assert!(!lines.join("\n").contains('…'));
    }

    #[test]
    fn a_long_command_sets_no_column_for_the_others() {
        let long = format!("cd /w && agent < /r/{}/fix-conflict.md", "x".repeat(60));
        let view = StopView {
            fix: vec![
                Command::why(long.clone(), "run it by hand to see the whole output"),
                Command::resume(Some("ask the harness again")),
            ],
            ..StopView::new("x")
        };
        let lines = view.plain_lines();
        assert_eq!(
            lines[3],
            format!("    {long}    run it by hand to see the whole output")
        );
        assert_eq!(lines[4], "    debaser continue    ask the harness again");
    }

    #[test]
    fn handoffs_are_one_folder_line_with_a_count() {
        let view = StopView {
            details: vec![handoffs("/r/handoffs/", 4)],
            ..StopView::new("merge conflict in a")
        };
        let lines = view.plain_lines();
        let found: Vec<&String> = lines.iter().filter(|l| l.contains("handoffs")).collect();
        assert_eq!(found.len(), 1);
        assert!(found[0].ends_with("/r/handoffs/ (4 files)"), "{}", found[0]);
        assert_eq!(handoffs("/r/handoffs/", 1).text(), "/r/handoffs/ (1 file)");
    }

    #[test]
    fn details_sort_in_the_contract_order() {
        let mut view = StopView {
            details: vec![
                detail("Report", "r"),
                detail("Harness log", "h"),
                detail("Step", "s"),
                detail("Build dir", "b"),
            ],
            ..StopView::new("x")
        };
        view.sort_details();
        let labels: Vec<&str> = view.details.iter().map(|d| d.label.as_str()).collect();
        assert_eq!(labels, ["Step", "Build dir", "Report", "Harness log"]);
    }
}
