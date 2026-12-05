//! The adapter for any other command (port of `src/plugins/harness/plain.ts`).

use super::json::{LineBuffer, js_trim, js_trim_end};
use super::{Feed, HarnessAdapter, HarnessKind, StreamParser, Usage};

/// Any command: its output lines pass through, tokens are unknown.
pub static PLAIN: HarnessAdapter = HarnessAdapter::new(HarnessKind::Plain, args, parser);

fn args(command: &[String]) -> Vec<String> {
    command.to_vec()
}

fn parser() -> Box<dyn StreamParser> {
    Box::<Plain>::default()
}

/// The plain parser: complete lines without trailing whitespace, blank ones dropped.
#[derive(Debug, Default)]
struct Plain {
    lines: LineBuffer,
}

/// One line as `split` keeps it: one trailing "\r" off, then `trimEnd`; `None` when blank.
fn keep(line: &str) -> Option<String> {
    let l = js_trim_end(line.strip_suffix('\r').unwrap_or(line));
    (!js_trim(l).is_empty()).then(|| l.to_string())
}

impl StreamParser for Plain {
    fn feed(&mut self, chunk: &[u8]) -> Feed {
        Feed {
            text: self.lines.push(chunk).iter().filter_map(|l| keep(l)).collect(),
            activity: Vec::new(),
        }
    }

    fn flush(&mut self) -> Feed {
        Feed {
            text: keep(&self.lines.rest()).into_iter().collect(),
            activity: Vec::new(),
        }
    }

    fn usage(&self) -> Option<Usage> {
        None
    }

    fn failed(&self) -> Option<&str> {
        None
    }
}
