//! `cargo xtask inventory check` (FR-012, FR-012a, research R20,
//! contracts/parity.md "Inventories").
//!
//! Two Markdown tables record what became of the TypeScript tests of debaser
//! 0.1.x, which the port removed (FR-026): `docs/test-inventory.md` (every
//! `*.test.ts` test, file-qualified) and `docs/behavior-contract.md` (the 141
//! reference scenarios). The check makes sure each row is carried to a Rust test
//! or parity scenario that exists, or dropped with a reason, and that neither
//! table lost rows: both are frozen now that the TypeScript tree is gone.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;

const TEST_INVENTORY: &str = "docs/test-inventory.md";
const BEHAVIOR_CONTRACT: &str = "docs/behavior-contract.md";
/// The reference suite's scenarios: the behavior contract has one row for each.
const CONTRACT_ROWS: usize = 141;
/// The TypeScript tests of 0.1.x: the test inventory has one row for each.
const INVENTORY_ROWS: usize = 537;
const SCENARIOS: &str = "crates/debaser/tests/parity/scenarios";

const USAGE: &str = "usage: cargo xtask inventory check";

pub fn run(args: &[String]) -> Result<(), String> {
    parse(args)?;
    check(&crate::repo_root())
}

/// The only command is `check`, without options.
fn parse(args: &[String]) -> Result<(), String> {
    match args {
        [cmd] if cmd == "check" => Ok(()),
        _ => Err(USAGE.into()),
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    reference: String,
    status: String,
    target: String,
}

/// The data rows of the first Markdown table in `text` (header and separator skipped).
fn parse_table(text: &str) -> Vec<Row> {
    let lines: Vec<&str> = text.lines().collect();
    let mut rows = Vec::new();
    for (k, line) in lines.iter().enumerate() {
        if !line.starts_with('|') || is_separator(line) {
            continue;
        }
        if lines.get(k + 1).is_some_and(|next| is_separator(next)) {
            continue; // the header row
        }
        let cells = split_cells(line);
        rows.push(Row {
            reference: cells.first().cloned().unwrap_or_default(),
            status: cells.get(1).cloned().unwrap_or_default(),
            target: cells.get(2).cloned().unwrap_or_default(),
        });
    }
    rows
}

fn is_separator(line: &str) -> bool {
    line.starts_with('|') && line.contains("---") && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// Splits a table row on `|` that is not escaped as `\|`.
fn split_cells(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut chars = line.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                cell.push('|');
                chars.next();
            }
            '|' => cells.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    // The text before the first `|` and after the last one is not a cell.
    cells.remove(0);
    cells.into_iter().map(|c| c.trim().to_string()).collect()
}

/// What the check knows about the repository.
#[derive(Default)]
struct Known {
    /// Parity scenario ids that have a scenario file.
    scenarios: HashSet<String>,
    /// Test names from `cargo test --workspace -- --list`, the slow tier
    /// included (see [`SLOW_TIER`]).
    rust_tests: HashSet<String>,
}

/// How a carried target resolves.
#[derive(Debug, PartialEq)]
enum Target {
    Found,
    Missing(&'static str),
}

fn resolve(target: &str, known: &Known) -> Target {
    if let Some(id) = target.strip_prefix("parity:") {
        if known.scenarios.contains(id) {
            Target::Found
        } else {
            Target::Missing("parity scenario")
        }
    } else if known.rust_tests.contains(target) {
        Target::Found
    } else {
        Target::Missing("Rust test")
    }
}

fn targets(target: &str) -> impl Iterator<Item = &str> {
    target.split(" + ").map(str::trim).filter(|t| !t.is_empty())
}

/// The problems of one inventory table.
fn check_rows(file: &str, rows: &[Row], known: &Known) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let at = format!("{file}: {}", row.reference);
        if !seen.insert(row.reference.as_str()) {
            problems.push(format!("{at}: listed more than once"));
        }
        match row.status.as_str() {
            "carried" => {
                if row.target.is_empty() {
                    problems.push(format!("{at}: carried without a target"));
                }
                for target in targets(&row.target) {
                    match resolve(target, known) {
                        Target::Found => {}
                        Target::Missing(kind) => problems.push(format!("{at}: no {kind} named {target}")),
                    }
                }
            }
            "dropped" if row.target.is_empty() => problems.push(format!("{at}: dropped without a reason")),
            "dropped" => {}
            "pending" => problems.push(format!("{at}: still pending")),
            other => problems.push(format!("{at}: unknown status \"{other}\" (carried or dropped)")),
        }
    }
    problems
}

/// Each table keeps one row per reference item: the behavior contract one per
/// scenario of the reference suite, the test inventory one per TypeScript test.
fn table_size(file: &str, rows: &[Row]) -> Option<String> {
    let (expected, what) = match file {
        BEHAVIOR_CONTRACT => (CONTRACT_ROWS, "the reference suite has {expected} scenarios"),
        TEST_INVENTORY => (INVENTORY_ROWS, "debaser 0.1.x has {expected} TypeScript tests"),
        _ => return None,
    };
    (rows.len() != expected).then(|| {
        format!(
            "{file}: {} rows, but {}",
            rows.len(),
            what.replace("{expected}", &expected.to_string())
        )
    })
}

fn summary(file: &str, rows: &[Row]) -> String {
    let count = |s: &str| rows.iter().filter(|r| r.status == s).count();
    format!(
        "{file}: {} rows ({} carried, {} dropped)",
        rows.len(),
        count("carried"),
        count("dropped")
    )
}

fn check(root: &Path) -> Result<(), String> {
    let read = |file: &str| fs::read_to_string(root.join(file)).map_err(|e| format!("{file}: {e}"));
    let tables = [
        (TEST_INVENTORY, parse_table(&read(TEST_INVENTORY)?)),
        (BEHAVIOR_CONTRACT, parse_table(&read(BEHAVIOR_CONTRACT)?)),
    ];

    let mut known = Known {
        scenarios: scenario_ids(root),
        ..Known::default()
    };
    // Listing the Rust tests compiles every test target, so only do it when a row needs it.
    let needs_rust = tables.iter().any(|(_, rows)| {
        rows.iter()
            .filter(|r| r.status == "carried")
            .any(|r| targets(&r.target).any(|t| matches!(resolve(t, &known), Target::Missing("Rust test"))))
    });
    if needs_rust {
        known.rust_tests = rust_tests(root)?;
    }

    let mut problems = Vec::new();
    for (file, rows) in &tables {
        problems.extend(check_rows(file, rows, &known));
        problems.extend(table_size(file, rows));
        println!("{}", summary(file, rows));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("{}\n{} problems", problems.join("\n"), problems.len()))
    }
}

fn scenario_ids(root: &Path) -> HashSet<String> {
    let Ok(entries) = fs::read_dir(root.join(SCENARIOS)) else {
        return HashSet::new();
    };
    entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            e.file_name()
                .to_str()
                .and_then(|n| n.strip_suffix(".toml"))
                .map(str::to_string)
        })
        .collect()
}

/// The features that build the slow test tier, whose tests carried rows name
/// as well (integration, signals, upgrade and others).
const SLOW_TIER: &str = "debaser/slow-tests,xtask/slow-tests";

fn rust_tests(root: &Path) -> Result<HashSet<String>, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = Command::new(cargo)
        .args([
            "test",
            "--workspace",
            "--features",
            SLOW_TIER,
            "--quiet",
            "--",
            "--list",
        ])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cargo test -- --list: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo test -- --list failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(parse_test_list(&String::from_utf8_lossy(&output.stdout)))
}

fn parse_test_list(text: &str) -> HashSet<String> {
    text.lines()
        .filter_map(|l| l.strip_suffix(": test"))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(reference: &str, status: &str, target: &str) -> Row {
        Row {
            reference: reference.into(),
            status: status.into(),
            target: target.into(),
        }
    }

    fn known() -> Known {
        Known {
            scenarios: ["conflict-stop".to_string()].into(),
            rust_tests: ["run::stop::tests::conflict_message_names_files".to_string()].into(),
        }
    }

    #[test]
    fn table_rows_skip_the_header_and_unescape_pipes() {
        let text =
            "intro\n\n| Reference | Status | Covered by or reason |\n|---|---|---|\n| a.ts :: x \\| y | pending |  |\n";
        assert_eq!(parse_table(text), [row("a.ts :: x | y", "pending", "")]);
    }

    #[test]
    fn carried_rows_naming_existing_rust_tests_and_scenarios_pass() {
        let rows = [row(
            "a :: x",
            "carried",
            "parity:conflict-stop + run::stop::tests::conflict_message_names_files",
        )];
        assert!(check_rows("f", &rows, &known()).is_empty());
    }

    #[test]
    fn a_carried_row_naming_a_missing_rust_test_fails() {
        let rows = [row("a :: x", "carried", "run::nothing")];
        assert_eq!(
            check_rows("f", &rows, &known()),
            ["f: a :: x: no Rust test named run::nothing"]
        );
    }

    #[test]
    fn a_carried_row_naming_a_missing_scenario_fails() {
        let rows = [row("a :: x", "carried", "parity:nowhere")];
        assert_eq!(
            check_rows("f", &rows, &known()),
            ["f: a :: x: no parity scenario named parity:nowhere"]
        );
    }

    #[test]
    fn a_dropped_row_without_a_reason_fails() {
        let rows = [
            row("a :: x", "dropped", ""),
            row("a :: y", "dropped", "pins the 0.1.x format"),
        ];
        assert_eq!(
            check_rows("f", &rows, &known()),
            ["f: a :: x: dropped without a reason"]
        );
    }

    #[test]
    fn a_pending_row_fails() {
        let rows = [row("a :: x", "pending", "")];
        assert_eq!(check_rows("f", &rows, &known()), ["f: a :: x: still pending"]);
    }

    #[test]
    fn a_carried_row_without_a_target_fails() {
        let rows = [row("a :: x", "carried", "")];
        assert_eq!(
            check_rows("f", &rows, &known()),
            ["f: a :: x: carried without a target"]
        );
    }

    #[test]
    fn check_is_the_only_command_and_takes_no_options() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse(&args(&["check"])), Ok(()));
        for bad in [&[][..], &["init"], &["check", "--allow-pending"], &["check", "x"]] {
            assert_eq!(parse(&args(bad)), Err(USAGE.to_string()), "{bad:?}");
        }
    }

    #[test]
    fn an_unknown_status_fails() {
        let rows = [row("a :: x", "", "")];
        assert_eq!(
            check_rows("f", &rows, &known()),
            ["f: a :: x: unknown status \"\" (carried or dropped)"]
        );
    }

    #[test]
    fn a_reference_listed_twice_fails() {
        let rows = [row("a :: x", "dropped", "r"), row("a :: x", "dropped", "r")];
        assert_eq!(check_rows("f", &rows, &known()), ["f: a :: x: listed more than once"]);
    }

    #[test]
    fn the_behavior_contract_has_one_row_per_reference_scenario() {
        let rows: Vec<Row> = (0..CONTRACT_ROWS)
            .map(|i| row(&format!("scenario {i}"), "dropped", "r"))
            .collect();
        assert_eq!(table_size(BEHAVIOR_CONTRACT, &rows), None);
        assert_eq!(
            table_size(BEHAVIOR_CONTRACT, &rows[1..]),
            Some(format!(
                "docs/behavior-contract.md: 140 rows, but the reference suite has {CONTRACT_ROWS} scenarios"
            ))
        );
    }

    #[test]
    fn the_test_inventory_keeps_one_row_per_typescript_test() {
        let rows: Vec<Row> = (0..INVENTORY_ROWS)
            .map(|i| row(&format!("t.test.ts :: {i}"), "dropped", "r"))
            .collect();
        assert_eq!(table_size(TEST_INVENTORY, &rows), None);
        assert_eq!(
            table_size(TEST_INVENTORY, &rows[2..]),
            Some(format!(
                "docs/test-inventory.md: {} rows, but debaser 0.1.x has {INVENTORY_ROWS} TypeScript tests",
                INVENTORY_ROWS - 2
            ))
        );
    }

    #[test]
    fn the_test_list_keeps_only_test_names() {
        let list = "core::a::tests::one: test\nxtask_bench: bench\n\n2 tests, 0 benchmarks\nsmoke_runs: test\n";
        assert_eq!(
            parse_test_list(list),
            ["core::a::tests::one".to_string(), "smoke_runs".to_string()].into()
        );
    }
}
