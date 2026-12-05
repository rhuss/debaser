//! Where a stopped run is, and the refusal to start or reorder while one is
//! (port of `src/run/where.ts`).

use crate::core::clock;
use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::runstate::{Phase, RunState, load_run};
use crate::core::text::js_round;
use crate::timings::Command;

/// Where a stopped run is, and the commands that go on from there.
pub fn where_stopped(run: &RunState) -> (String, String) {
    let rebase_stop = match &run.phase {
        Phase::Rebase { stop, .. } => stop.as_deref(),
        _ => None,
    };
    let rebasing = run.command == Command::Rebase;
    let place = if rebasing {
        format!(
            "rebasing {}{}",
            rebase_stop.map(|s| s.target.branch.as_str()).unwrap_or("own branches"),
            rebase_stop.map(|s| format!(" in {}", s.worktree)).unwrap_or_default()
        )
    } else {
        match &run.phase {
            Phase::Merge { cursor } => match run.plan.get(*cursor) {
                Some(at) => format!("merging {} ({} of {})", at.display, cursor + 1, run.plan.len()),
                None => "merging patches".into(),
            },
            // 0.1.2's build kept the merge phase while it rebased own branches.
            Phase::Rebase { .. } => "merging patches".into(),
            Phase::Verify { step, .. } => format!("verifying ({})", step.as_deref().unwrap_or("the first step")),
            Phase::Accept { .. } => "running acceptance checks".into(),
            Phase::Rollback => "rolling back and restoring dependencies".into(),
            Phase::Report => "writing the report".into(),
        }
    };
    let next = if rebasing {
        if rebase_stop.is_some() {
            "debaser continue, debaser continue --skip-branch, or debaser rollback"
        } else {
            "debaser continue, or debaser rollback"
        }
    } else if run.phase == Phase::Rollback {
        "debaser continue (finishes the rollback)"
    } else if run.stop.as_ref().is_some_and(|s| s.code == 4) {
        "debaser rollback, then build once upstream is fixed"
    } else {
        "debaser continue, or debaser rollback"
    };
    (place, next.to_string())
}

/// The refusal to start while `run` is stopped or in progress.
pub fn in_progress(run: &RunState) -> Error {
    let (place, next) = where_stopped(run);
    let ago = clock::parse_iso(&run.started_at)
        .map(|since| format!(", started {} ago", span(clock::now_ms() as i64 - since)))
        .unwrap_or_default();
    let mut lines = vec![format!("  stopped: while {place}{ago}")];
    if !run.report_dir.is_empty() {
        lines.push(format!("  report: {}", run.report_dir));
    }
    lines.push(format!("  next: {next}"));
    Error::explained(
        "a run is stopped or in progress; resume it with `continue` or undo it with `rollback`",
        lines,
    )
    .with_headline("a run is stopped or in progress")
}

/// Refuses to change the merge order while a run is stopped (spec 003,
/// FR-022): `continue` resumes against the patches that run planned.
pub fn refuse_while_running(ctx: &Context) -> Result<()> {
    match load_run(&ctx.dir)? {
        Some(run) => Err(in_progress(&run)),
        None => Ok(()),
    }
}

/// `2h 05m`, `12m` or `40s`.
pub fn span(ms: i64) -> String {
    let t = js_round(ms as f64 / 1000.0).max(0);
    let (h, m) = (t / 3600, (t % 3600) / 60);
    if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{t}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_reads_in_hours_minutes_or_seconds() {
        assert_eq!(span(-5), "0s");
        assert_eq!(span(40_400), "40s");
        assert_eq!(span(12 * 60_000 + 29_000), "12m");
        assert_eq!(span(2 * 3_600_000 + 5 * 60_000), "2h 05m");
    }
}
