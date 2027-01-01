use serde_json::Value;

use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::patchlist::Patch;
use crate::core::paths::Paths;
use crate::git::git::{fetch_remote, is_ancestor, must};
use crate::git::refs;
use crate::git::remotes::{Direction, remote_target, remote_tip, without_credentials};
use crate::plugins::sources::github::branch_path;
use crate::plugins::sources::parse::{display, link};
use crate::rebase::select::origin_push_url;
use crate::report::report::{report_dirs, result_of};
use crate::run::fetch::fetch_patch;

pub(crate) fn render(ctx: &Context, patch: &Patch) -> Result<Vec<String>> {
    let shown = display(&patch.source);
    let Some(copy) = &patch.substitution else {
        return Err(Error::msg(format!("{shown} has no substitute")));
    };
    let list = ctx.list_of()?;
    let upstream = fetch_remote(&ctx.repo, &ctx.upstream_remote()?, &list.upstream.branch)?;
    let planned = fetch_patch(ctx, patch, &upstream, &mut Vec::new())?;
    let candidate = planned
        .commit
        .filter(|_| planned.skip.is_none())
        .ok_or_else(|| Error::msg(format!("{shown} is already included upstream")))?;
    let url = origin_push_url(&ctx.repo)?;
    if without_credentials(&url) != copy.fork {
        return Err(Error::msg(format!(
            "{shown}: origin no longer pushes to the recorded fork"
        )));
    }
    let published = remote_tip(&ctx.repo, &url, &refs::branch(&copy.branch))
        .map_err(|_| Error::msg(format!("cannot verify the published tip of {}", copy.branch)))?;
    if published != candidate {
        return Err(Error::msg(format!(
            "publish {} at {candidate} to the fork before preparing its handoff",
            copy.branch
        )));
    }
    if candidate == copy.original_head && !is_ancestor(&ctx.repo, &upstream, &candidate) {
        return Err(Error::msg(format!(
            "rebase {} onto upstream before preparing its handoff",
            copy.branch
        )));
    }
    let checks = evidence(ctx, &shown, &copy.branch, &copy.original_head, &candidate);
    let old_base = must(&ctx.repo, &["merge-base", &copy.original_upstream, &copy.original_head])?;
    let (base_label, base) = if let Some(base) = &checks.standalone_base {
        ("Rebased onto", base.clone())
    } else {
        (
            "Candidate comparison base",
            must(&ctx.repo, &["merge-base", &upstream, &candidate])?,
        )
    };
    let original_range = format!("{old_base}..{}", copy.original_head);
    let candidate_range = format!("{base}..{candidate}");
    let diff = must(
        &ctx.repo,
        &["range-diff", "--no-color", &original_range, &candidate_range],
    )?;

    let original_link = link(&patch.source).unwrap_or_default();
    let fork = remote_target(ctx.snapshot()?, "origin", Direction::Push);
    let fork_branch = if fork.starts_with("github.com/") {
        format!("[{}](https://{fork}/tree/{})", copy.branch, branch_path(&copy.branch))
    } else {
        copy.branch.clone()
    };
    let mut lines = vec![
        format!("# Rebase candidate for [{shown}]({original_link})"),
        String::new(),
        format!("- Fork branch {fork_branch} at `{candidate}`"),
        format!(
            "- Original PR head `{}` (comparison base `{old_base}`)",
            copy.original_head
        ),
        format!("- {base_label} `{base}`"),
        format!(
            "- Standalone checks {}",
            if checks.standalone_base.is_some() {
                "passed"
            } else {
                "unverified"
            }
        ),
        format!("- Integration checks {}", checks.integration.unwrap_or("unverified")),
    ];
    if patch.acceptance.is_some() {
        lines.push(format!(
            "- Patch acceptance {}",
            checks.acceptance.unwrap_or("unverified")
        ));
    }
    lines.extend([
        String::new(),
        format!("If the comparison looks right, take the published candidate into the existing PR. If rewriting the original head branch, use an explicit `--force-with-lease` on its ref with expected value `{}`.", copy.original_head),
        String::new(),
        "## Commit comparison (git range-diff)".into(),
        String::new(),
    ]);
    lines.extend(diff.lines().map(|line| format!("    {line}")));
    Ok(lines)
}

#[derive(Default)]
struct Evidence {
    standalone_base: Option<String>,
    integration: Option<&'static str>,
    acceptance: Option<&'static str>,
}

fn evidence(ctx: &Context, shown: &str, branch: &str, original: &str, candidate: &str) -> Evidence {
    let reports = Paths::new(&ctx.dir).reports();
    let mut evidence = Evidence::default();
    for report in report_dirs(&reports, "")
        .into_iter()
        .rev()
        .filter_map(|name| result_of(&reports.join(name)))
    {
        let Some(row) = report.get("patches").and_then(Value::as_array).and_then(|rows| {
            rows.iter().find(|row| {
                row["display"] == shown
                    && row["substitution"]["branch"] == branch
                    && row["substitution"]["originalHead"] == original
                    && row["substitution"]["effectiveCommit"] == candidate
            })
        }) else {
            continue;
        };
        if evidence.standalone_base.is_none() && row["checkedRebaseCommit"] == candidate {
            evidence.standalone_base = report["upstream"]["tip"].as_str().map(String::from);
        }
        if report["command"] == "build" && row["state"] == "merged" {
            evidence.integration = evidence.integration.or_else(|| check_word(&row["checks"]));
            evidence.acceptance = evidence.acceptance.or_else(|| check_word(&row["acceptance"]));
        }
    }
    evidence
}

fn check_word(result: &Value) -> Option<&'static str> {
    match result.as_str() {
        Some("pass" | "fixed") => Some("passed"),
        Some("fail") => Some("failed"),
        Some("flaky") => Some("flaky"),
        _ => None,
    }
}
