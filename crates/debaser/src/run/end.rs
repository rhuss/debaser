//! Ending a run (port of `src/run/end.ts`).

use std::path::Path;

use crate::cli::outcome::Outcome;
use crate::core::context::{Context, signal};
use crate::core::runstate::RunState;
use crate::live::events::end_from_outcome;
use crate::report::report::result_of;
use crate::run::common::ms;
use crate::timings;

/// Ends a run: the outcome carries the machine-readable result (FR-049), and
/// the live view gets the run's end.
pub fn end_run(ctx: &Context, run: &mut RunState, outcome: Outcome) -> Outcome {
    let has_dir = !run.report_dir.is_empty();
    let report = has_dir.then(|| Path::new(&run.report_dir).join("report.md"));
    let result = if has_dir {
        result_of(Path::new(&run.report_dir))
    } else {
        None
    };
    timings::tick(&mut run.timing, ms());
    signal(
        ctx,
        end_from_outcome(&outcome, report.as_deref(), Some(run.timing.active_ms)),
    );
    Outcome {
        report: report.map(|p| p.display().to_string()),
        result: result.or(outcome.result.clone()),
        ..outcome
    }
}
