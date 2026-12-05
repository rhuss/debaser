//! How a command ended (port of `src/cli/outcome.ts`).

use serde_json::Value;

use crate::core::errors::Exit;
use crate::run::stop_view::StopView;

/// How a command ended; `lines` are the summary for stdout. `brief` is what a
/// terminal's card shows of `lines` for a finished run. `json` is printed
/// instead of `lines` with `--json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub code: Exit,
    pub lines: Vec<String>,
    pub brief: Option<Vec<String>>,
    pub handoffs: Option<u32>,
    pub artifact: Option<String>,
    pub json: Option<Value>,
    /// The run's report, for the live view's card.
    pub report: Option<String>,
    /// The run's `result.json`, printed with `--json` (FR-049).
    pub result: Option<Value>,
    /// The stop a run ended at; `lines` are its plain lines (spec 007).
    pub stop: Option<Box<StopView>>,
}

impl Default for Outcome {
    fn default() -> Outcome {
        Outcome {
            code: Exit::Ok,
            lines: Vec::new(),
            brief: None,
            handoffs: None,
            artifact: None,
            json: None,
            report: None,
            result: None,
            stop: None,
        }
    }
}

impl Outcome {
    /// An outcome with only an exit code and lines.
    pub fn new(code: Exit, lines: Vec<String>) -> Outcome {
        Outcome {
            code,
            lines,
            ..Outcome::default()
        }
    }

    /// A stop's outcome: its plain lines, and the view for the live card.
    pub fn stopped(code: Exit, view: StopView) -> Outcome {
        Outcome {
            code,
            lines: view.plain_lines(),
            stop: Some(Box::new(view)),
            ..Outcome::default()
        }
    }
}
