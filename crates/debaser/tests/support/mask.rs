//! Masking of recorded output (contracts/parity.md "Masking") and the
//! transforms behind the allowed differences ("Allowed differences").
//!
//! Everything works on bytes: a step may write output that is not UTF-8, and
//! plain output passes it through unchanged.

/// The world's paths for masking step 1. Each path may have several spellings
/// (macOS reaches `/tmp` through `/private/tmp`), and all of them are masked.
#[derive(Clone, Debug, Default)]
pub struct Masks {
    /// (spelling, replacement), longest spelling first, so the debaser
    /// directory (inside the root) wins over the root.
    paths: Vec<(Vec<u8>, &'static [u8])>,
}

impl Masks {
    /// Masks for a world whose root is spelled `roots` and whose debaser
    /// directory is spelled `dirs`.
    pub fn new(roots: &[String], dirs: &[String]) -> Masks {
        let mut paths: Vec<(Vec<u8>, &'static [u8])> = Vec::new();
        for dir in dirs.iter().filter(|d| !d.is_empty()) {
            paths.push((dir.as_bytes().to_vec(), b"<DIR>"));
        }
        for root in roots.iter().filter(|r| !r.is_empty()) {
            paths.push((root.as_bytes().to_vec(), b"<ROOT>"));
        }
        paths.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
        paths.dedup_by(|a, b| a.0 == b.0);
        Masks { paths }
    }
}

/// Masking steps 1 to 4, in the contract's order, applied when a run is
/// recorded. Step 5 (`collapse_carriage_returns`) applies only to terminal
/// output, at comparison time, so recordings keep their bytes.
pub fn mask(input: &[u8], masks: &Masks) -> Vec<u8> {
    let paths = mask_paths(input, masks);
    let pids = mask_pids(&paths);
    let versions = mask_versions(&pids);
    mask_git_versions(&versions)
}

/// Step 1: the root becomes `<ROOT>`, the debaser directory `<DIR>`.
pub fn mask_paths(input: &[u8], masks: &Masks) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    'scan: while i < input.len() {
        for (path, with) in &masks.paths {
            if input[i..].starts_with(path) {
                out.extend_from_slice(with);
                i += path.len();
                continue 'scan;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

fn alnum(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

/// Step 2: `pid <n>` becomes `pid <PID>`.
pub fn mask_pids(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i..].starts_with(b"pid ") && (i == 0 || !alnum(input[i - 1])) {
            let digits = input[i + 4..].iter().take_while(|b| b.is_ascii_digit()).count();
            if digits > 0 {
                out.extend_from_slice(b"pid <PID>");
                i += 4 + digits;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

/// The length of a version `<n>.<n>.<n>` with an optional `-pre` or `+build`
/// suffix at the start of `s`, or 0.
fn version_len(s: &[u8]) -> usize {
    let mut i = 0;
    for part in 0..3 {
        let digits = s[i..].iter().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 {
            return 0;
        }
        i += digits;
        if part < 2 {
            if s.get(i) != Some(&b'.') {
                return 0;
            }
            i += 1;
        }
    }
    if matches!(s.get(i), Some(b'-' | b'+')) {
        let suffix = s[i + 1..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
            .count();
        if suffix > 0 {
            i += 1 + suffix;
        }
    }
    i
}

/// Step 3: the version in `debaser <version>` (`--version`) becomes `<VERSION>`.
pub fn mask_versions(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i..].starts_with(b"debaser ") && (i == 0 || !alnum(input[i - 1])) {
            let len = version_len(&input[i + 8..]);
            if len > 0 {
                out.extend_from_slice(b"debaser <VERSION>");
                i += 8 + len;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

/// The index of the `)` that closes a parenthesis opened just before `s`.
fn closing_paren(s: &[u8]) -> Option<usize> {
    let mut depth = 1;
    for (i, b) in s.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            b'\n' => return None,
            _ => {}
        }
    }
    None
}

/// Step 4: the found git version in `git ... or newer is required (found <v>)`
/// becomes `<GITVERSION>`. The version may carry its own parentheses
/// (`2.39.3 (Apple Git-146)`).
pub fn mask_git_versions(input: &[u8]) -> Vec<u8> {
    const LEAD: &[u8] = b"or newer is required (found ";
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i..].starts_with(LEAD)
            && let Some(close) = closing_paren(&input[i + LEAD.len()..])
        {
            out.extend_from_slice(LEAD);
            out.extend_from_slice(b"<GITVERSION>)");
            i += LEAD.len() + close + 1;
            continue;
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

/// The usage lines the Rust port adds (allowed difference `usage`): the
/// `recipe schema` line, the publish lines of spec 009 (SC-006), the agent
/// help option, and the lines of spec 013 (`--accept-fixes`, `status
/// --verbose`, the end of the live view, `push`), `substitute`, `pin`, `export` and
/// `import` (spec 014), and `config` (spec 015).
pub const ADDED_USAGE_LINES: [&[u8]; 34] = [
    b"  recipe schema         print the JSON Schema of recipe files\n",
    b"  build --publish [--adopt]\n",
    b"                        also publish the build to the patch list's publish\n",
    b"                        target; --adopt replaces what debaser did not publish\n",
    b"  publish [--adopt] [--json]\n",
    b"                        publish the last build to the publish target\n",
    b"  --agent-help          show the agent workflow for adding a PR and rebuilding\n",
    b"  build --accept-fixes  with a push, also push own branches whose checks the\n",
    b"                        agent fixed; their fixes count as accepted\n",
    b"  rebase --accept-fixes\n",
    b"                        the same for rebase --push\n",
    b"  status --verbose      show the hints for each branch\n",
    b"At the end, the live view says what needs you; --verbose prints the details.\n",
    b"  push [--accept-fixes] [<branch>...]\n",
    b"                        push the rebased own branches and the build branch\n",
    b"                        that wait for a push; naming a branch accepts its\n",
    b"                        agent fixes, --accept-fixes accepts them all\n",
    b"  pin [<tag>|<commit>] [--json]\n",
    b"                        build on an upstream tag or commit instead of the\n",
    b"                        branch head; without one, show the pin\n",
    b"  pin --clear           follow the upstream branch head again\n",
    b"  export [--output <file>]\n",
    b"                        write the patch list as one file others can import\n",
    b"  import <file> [--into <dir>] [--branch <name>] [--yes] [--json]\n",
    b"                        create a patch list from an exported file, cloning\n",
    b"                        upstream outside a clone; prints what to run next\n",
    b"  config [<key path>] [--json]\n",
    b"                        show every setting, its value and whether it is a\n",
    b"                        built-in default or set\n",
    b"  config set <key> <value>\n",
    b"                        change one setting; a command is split like a shell\n",
    b"                        command line\n",
    b"  config unset <key>    return one setting to its built-in default\n",
    b"  substitute <pr> <branch> | --clear | --handoff\n",
];

/// The added line `input` starts with, without its line end, if any.
fn added_line_at(input: &[u8]) -> Option<&'static [u8]> {
    ADDED_USAGE_LINES
        .iter()
        .map(|l| &l[..l.len() - 1])
        .find(|line| input.starts_with(line))
}

/// Removes the usage lines the port adds, in plain (`\n`) and terminal
/// (`\r\n`) form; only whole lines.
pub fn drop_usage_line(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if (i == 0 || input[i - 1] == b'\n')
            && let Some(line) = added_line_at(&input[i..])
        {
            let rest = &input[i + line.len()..];
            if rest.starts_with(b"\r\n") {
                i += line.len() + 2;
                continue;
            }
            if rest.starts_with(b"\n") {
                i += line.len() + 1;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

/// Where a stop block starts (spec 007): the stop's first line, and the
/// `continue` that finds the conflict still unresolved.
fn stop_starts_at(line: &[u8]) -> bool {
    const UNMERGED: &[u8] = b" still has unmerged files: ";
    line.starts_with(b"debaser stopped:")
        || (line.starts_with(b"debaser: ") && line.windows(UNMERGED.len()).any(|w| w == UNMERGED))
}

/// The output without its stop block (`stop-layout` scenarios, spec 007): from
/// the line that starts the stop to the end of the stream. A stream without
/// a stop comes back as it is.
pub fn cut_stop_block(input: &[u8]) -> Vec<u8> {
    let mut at = 0;
    while at < input.len() {
        let end = input[at..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(input.len(), |n| at + n);
        // The line alone: a marker later in the stream doesn't make this line the stop.
        if stop_starts_at(&input[at..end]) {
            return input[..at].to_vec();
        }
        at = end + 1;
    }
    input.to_vec()
}

/// What debaser prints first when it attributes a failure, in 0.1.2 and now.
const ATTRIBUTION: &[u8] = b"debaser: working out which patches ";

/// Whether the output shows an attribution, plain or in a terminal's log.
pub fn shows_attribution(input: &[u8]) -> bool {
    let text = &ATTRIBUTION[b"debaser: ".len()..];
    input.windows(text.len()).any(|w| w == text)
}

/// Standard error without its attribution (`attribution` scenarios, spec 016,
/// compared with 0.1.x): from its first line to the stop block, or to the end
/// when there is none. The reruns' step output in between has no prefix, so
/// cutting debaser's own lines would not be enough. A stream without an
/// attribution comes back as it is.
pub fn cut_attribution(input: &[u8]) -> Vec<u8> {
    let mut cutting = false;
    drop_lines(input, |line| {
        cutting = line.starts_with(ATTRIBUTION) || (cutting && !stop_starts_at(line));
        cutting
    })
}

/// Standard output without its `handoff:` lines (`attribution` scenarios
/// compared with 0.1.x, the runs after one that attributed): a failure that is
/// attributed now, and was not before, has a handoff to name.
pub fn drop_handoff_lines(input: &[u8]) -> Vec<u8> {
    drop_lines(input, |line| line.starts_with(b"  handoff: "))
}

/// The output of a plain `move --propose` without the notes spec 010 added
/// (`propose-note` scenarios): the unavailable-states note and the
/// unreadable-PR note, one stdout line each, and the merged-away progress
/// note on stderr, none of which the 0.1.x reference printed. Everything
/// else is compared in full; an output without the notes comes back as it is.
/// A limitation to know when authoring such a scenario: the mask is applied
/// to every run of it, so a `--fetch` run's merged-away note (printed before
/// spec 010 too) is cut as well; `expected-v2/` pins the unmasked output.
pub fn cut_propose_note(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut at = 0;
    while at < input.len() {
        let end = input[at..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(input.len(), |n| at + n);
        let line = String::from_utf8_lossy(&input[at..end]);
        let is_note = (line.starts_with("note: PR states unavailable (")
            && line.ends_with("); a PR squash-merged since the last build may be test-merged"))
            || (line.starts_with("note: PR state unavailable for ") && line.ends_with("; using the last build report"))
            || (line.starts_with("debaser: note: ")
                && line.ends_with("; merging it")
                && line.contains("the PR is merged, but not into the fetched "));
        if !is_note {
            out.extend_from_slice(line.as_bytes());
            if end < input.len() {
                out.push(b'\n');
            }
        }
        at = end + 1;
    }
    out
}

/// The output of `status` without the own-branch block spec 011 added
/// (`own-block` scenarios): the heading line `  own branches:` and every line
/// after it indented by four spaces or more, none of which the 0.1.x
/// reference printed. Everything else is compared in full; an output without
/// the block comes back as it is.
pub fn cut_own_block(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut in_block = false;
    let mut at = 0;
    while at < input.len() {
        let end = input[at..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(input.len(), |n| at + n);
        let line = &input[at..end];
        in_block = line == b"  own branches:" || (in_block && line.starts_with(b"    "));
        if !in_block {
            out.extend_from_slice(line);
            if end < input.len() {
                out.push(b'\n');
            }
        }
        at = end + 1;
    }
    out
}

/// `input` without the lines `drop` picks; every other line as it is.
fn drop_lines(input: &[u8], mut drop: impl FnMut(&[u8]) -> bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut at = 0;
    while at < input.len() {
        let end = input[at..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(input.len(), |n| at + n);
        if !drop(&input[at..end]) {
            out.extend_from_slice(&input[at..(end + 1).min(input.len())]);
        }
        at = end + 1;
    }
    out
}

/// The output without the push commands spec 013 changed (`ending`
/// scenarios, compared with 0.1.x): the `push:` and `retry:` lines of the
/// details, which named `git push` and now name `debaser push`, and the
/// `status` hint `<p> was rebased earlier; push it with: ...`. `expected-v2/`
/// pins the unmasked output.
pub fn cut_push_commands(input: &[u8]) -> Vec<u8> {
    const HINT: &[u8] = b" was rebased earlier; push it with: ";
    drop_lines(input, |line| {
        let text = line.trim_ascii_start();
        text.starts_with(b"push: ") || text.starts_with(b"retry: ") || line.windows(HINT.len()).any(|w| w == HINT)
    })
}

/// `report.md` without the sections spec 013 added (`ending` scenarios,
/// compared with 0.1.x): `## Pushes` and `## Agent fixes to review`, each from
/// its heading to the next heading.
pub fn cut_report_sections(input: &[u8]) -> Vec<u8> {
    let mut in_section = false;
    drop_lines(input, |line| {
        if line.starts_with(b"## ") {
            in_section = line == b"## Pushes" || line == b"## Agent fixes to review";
        }
        in_section
    })
}

/// `report.md` with each Markdown link `[text](url)` turned back into `text`
/// (spec 013 names patches, branches and commits as links; 0.1.x wrote the
/// bare names). Only links to `http`, `https` and `file` URLs are touched.
pub fn unlink_markdown(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'['
            && let Some(close) = input[i + 1..].iter().position(|b| *b == b']' || *b == b'\n')
            && input[i + 1 + close] == b']'
        {
            let text = &input[i + 1..i + 1 + close];
            let rest = &input[i + 2 + close..];
            let linked = [&b"(https://"[..], b"(http://", b"(file://"]
                .iter()
                .any(|scheme| rest.starts_with(scheme));
            if linked
                && let Some(end) = rest.iter().position(|b| *b == b')' || *b == b'\n')
                && rest[end] == b')'
            {
                out.extend_from_slice(text);
                i += 2 + close + end + 1;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

/// Every run of 7 to 40 lowercase hex digits that stands alone becomes
/// `<SHA>` (repository-recipe scenarios, allowed difference `recipe-format`).
/// The end of a CSI sequence counts as a boundary, so a colored id
/// (`\x1b[36m1a2b3c4\x1b[0m`) is masked too.
pub fn mask_hex(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    // The bytes before `i` end a CSI sequence.
    let mut after_csi = false;
    while i < input.len() {
        let hex = |b: &u8| b.is_ascii_digit() || (b'a'..=b'f').contains(b);
        if input[i] == 0x1b && input.get(i + 1) == Some(&b'[') {
            let end = input[i + 2..]
                .iter()
                .position(|b| (0x40..=0x7e).contains(b))
                .map(|p| i + 2 + p + 1);
            if let Some(end) = end {
                out.extend_from_slice(&input[i..end]);
                i = end;
                after_csi = true;
                continue;
            }
        }
        if hex(&input[i]) && (i == 0 || after_csi || !alnum(input[i - 1])) {
            after_csi = false;
            let len = input[i..].iter().take_while(|b| hex(b)).count();
            let after = input.get(i + len).copied();
            if (7..=40).contains(&len) && !after.is_some_and(alnum) {
                out.extend_from_slice(b"<SHA>");
                i += len;
                continue;
            }
            out.extend_from_slice(&input[i..i + len]);
            i += len;
            continue;
        }
        after_csi = false;
        out.push(input[i]);
        i += 1;
    }
    out
}

/// Removes the recipe text a trust question shows: the lines between its
/// header (a line ending in `runs:`) and its question (`Trust it? ...`).
pub fn drop_trust_recipe_text(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let lines: Vec<&[u8]> = input.split_inclusive(|&b| b == b'\n').collect();
    let mut i = 0;
    while i < lines.len() {
        out.extend_from_slice(lines[i]);
        let body = trim_line_end(lines[i]);
        if body.ends_with(b"runs:")
            && let Some(question) = lines[i + 1..].iter().position(|l| visible(l).starts_with(b"Trust it?"))
        {
            i += question + 1;
            continue;
        }
        i += 1;
    }
    out
}

fn trim_line_end(line: &[u8]) -> &[u8] {
    let mut end = line.len();
    while end > 0 && matches!(line[end - 1], b'\n' | b'\r') {
        end -= 1;
    }
    &line[..end]
}

/// A line without leading escape sequences, as a terminal would start it.
fn visible(line: &[u8]) -> &[u8] {
    let mut i = 0;
    while line.get(i) == Some(&0x1b) {
        let rest = &line[i + 1..];
        let len = match rest.first() {
            Some(b'[') => rest[1..].iter().position(|b| (0x40..=0x7e).contains(b)).map(|p| p + 2),
            Some(_) => Some(1),
            None => None,
        };
        match len {
            Some(len) => i += 1 + len,
            None => break,
        }
    }
    &line[i..]
}

/// Step 5, terminal output only: a run of carriage returns becomes one. A
/// second `\r` moves the cursor nowhere, and macOS's pseudo-terminal delivers
/// one extra at a line end of some live-view frames where Linux's does not
/// (both binaries alike), so recordings made on one platform check on the other.
pub fn collapse_carriage_returns(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    for &b in input {
        if !(b == b'\r' && out.last() == Some(&b'\r')) {
            out.push(b);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attribution_is_cut_up_to_the_stop_block_or_the_end() {
        let run = "debaser: running test\nfailed\n";
        let tried =
            "debaser: working out which patches test fails on\ndebaser: running test with a alone\nstep output\n";
        let stop = "debaser stopped: test failed\n  Step  test\n";
        let cut = |text: String| String::from_utf8(cut_attribution(text.as_bytes())).unwrap();
        assert_eq!(cut(format!("{run}{tried}{stop}")), format!("{run}{stop}"));
        assert_eq!(cut(format!("{run}{tried}")), run);
        assert_eq!(cut(format!("{run}{stop}")), format!("{run}{stop}"));
        // Two fixes attributed one after the other.
        assert_eq!(cut(format!("{run}{tried}{tried}")), run);
        assert!(shows_attribution(tried.as_bytes()));
        assert!(shows_attribution(
            b"\x1b[2m  working out which patches the test fix answered"
        ));
        assert!(!shows_attribution(run.as_bytes()));
    }

    #[test]
    fn only_the_lines_that_name_a_handoff_are_dropped() {
        let out = b"  report: <DIR>/report.md\n  handoff: <DIR>/handoffs/bad.md\nhandoff: kept\n";
        assert_eq!(
            drop_handoff_lines(out),
            b"  report: <DIR>/report.md\nhandoff: kept\n".to_vec()
        );
    }

    #[test]
    fn a_plain_stop_is_cut_from_its_first_line_to_the_end() {
        let stdout = b"debaser stopped: test failed\n  build directory: <ROOT>/clone-debaser\n";
        assert_eq!(cut_stop_block(stdout), b"");
        let stderr = b"debaser: running test\nboom\n";
        assert_eq!(cut_stop_block(stderr), stderr);
        let resumed = b"debaser: left still has unmerged files: a.txt\n  build directory: x\n";
        assert_eq!(cut_stop_block(resumed), b"");
        // Progress before 0.1.2's unmerged-files line stays.
        let progress = b"debaser: running test\nboom\ndebaser: left still has unmerged files: a.txt\n";
        assert_eq!(cut_stop_block(progress), b"debaser: running test\nboom\n");
    }

    #[test]
    fn a_json_stop_keeps_the_json_and_cuts_the_block_from_stderr() {
        let stdout = b"{\n  \"ok\": false,\n  \"reason\": \"debaser stopped: test failed\"\n}\n";
        assert_eq!(cut_stop_block(stdout), stdout, "the JSON is compared in full");
        let stderr = b"debaser: running test\ndebaser stopped: test failed\n  log: x\n";
        assert_eq!(cut_stop_block(stderr), b"debaser: running test\n");
    }

    #[test]
    fn the_merged_state_note_line_is_cut_whatever_its_reason() {
        let out = b"note: PR states unavailable (gh failed); a PR squash-merged since the last build may be test-merged\nmerge order proposal (merge conflicts only; checks were not run)\n";
        assert_eq!(
            cut_propose_note(out),
            b"merge order proposal (merge conflicts only; checks were not run)\n"
        );
        let reason = b"note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged\n";
        assert_eq!(cut_propose_note(reason), b"");
        // A note in the middle keeps both sides.
        let mid = b"before\nnote: PR states unavailable (gh: timed out); a PR squash-merged since the last build may be test-merged\nafter\n";
        assert_eq!(cut_propose_note(mid), b"before\nafter\n");
        // The unreadable-PR note and the merged-away progress note are cut too.
        let per_pr = b"note: PR state unavailable for acme/widget#12, acme/widget#15; using the last build report\n";
        assert_eq!(cut_propose_note(per_pr), b"");
        let stderr = b"debaser: note: acme/widget#1: the PR is merged, but not into the fetched main; merging it\n";
        assert_eq!(cut_propose_note(stderr), b"");
    }

    #[test]
    fn push_commands_and_the_pushed_status_hint_are_cut() {
        let old = b"  report: r\n  push: git push --force-with-lease=x origin y\n  retry: git push z\nafter\n";
        let new = b"  report: r\n  push: debaser push mine\n  retry: debaser push mine\nafter\n";
        assert_eq!(cut_push_commands(old), b"  report: r\nafter\n");
        assert_eq!(cut_push_commands(old), cut_push_commands(new));
        let hint = b"mine was rebased earlier; push it with: debaser push mine\nnext\n";
        assert_eq!(cut_push_commands(hint), b"next\n");
        let kept = b"pushed mine to origin\n  pushes: none\n";
        assert_eq!(cut_push_commands(kept), kept);
        assert_eq!(cut_push_commands(b"no end"), b"no end");
    }

    #[test]
    fn the_reports_push_and_fix_sections_are_cut_to_the_next_heading() {
        let new =
            b"# r\n\n- a\n\n## Pushes\n\n- pushed x\n\n## Agent fixes to review\n\n- b\n\n## Merged patches\n\n- m\n";
        assert_eq!(cut_report_sections(new), b"# r\n\n- a\n\n## Merged patches\n\n- m\n");
        let last = b"## Merged patches\n\n- m\n\n## Pushes\n\n- pushed x\n";
        assert_eq!(cut_report_sections(last), b"## Merged patches\n\n- m\n\n");
        let none = b"## Merged patches\n- m\n";
        assert_eq!(cut_report_sections(none), none);
    }

    #[test]
    fn markdown_links_become_their_text_and_other_brackets_stay() {
        assert_eq!(
            unlink_markdown(b"- [acme/widget#1](https://github.com/acme/widget/pull/1) 60822f5 one\n"),
            b"- acme/widget#1 60822f5 one\n"
        );
        assert_eq!(unlink_markdown(b"[a](file:///r/x.log) and [b](http://e/b)"), b"a and b");
        let kept = b"Accept? [y/N] (default) [x](not a url) [open\n](https://e)";
        assert_eq!(unlink_markdown(kept), kept);
    }

    #[test]
    fn the_own_branch_block_is_cut_and_everything_around_it_stays() {
        let out = b"Branches behind upstream: `rebase` updates them.\n  own branches:\n    d: diverged, the next build uses your local copy\n      local only: 1234567 local\n      take origin's copy (drops the local-only commits):\n        git branch -f d 89abcde\n";
        assert_eq!(
            cut_own_block(out),
            b"Branches behind upstream: `rebase` updates them.\n"
        );
        let after = b"  own branches:\n    d: x\nafter\n  report: r\n";
        assert_eq!(cut_own_block(after), b"after\n  report: r\n");
        let none = b"    an indented line\nno newline at the end";
        assert_eq!(cut_own_block(none), none);
        assert_eq!(cut_own_block(b""), b"");
    }

    #[test]
    fn other_note_lines_and_no_note_stay() {
        // Similar lines that are none of spec 010's notes stay.
        let merged_pin =
            b"debaser: note: acme/widget#1: the PR is merged; main doesn't contain the pinned commit, so merging it\n";
        assert_eq!(
            cut_propose_note(merged_pin),
            merged_pin,
            "the pinned variant is --fetch's"
        );
        let out = b"no note here\nno newline at the end";
        assert_eq!(cut_propose_note(out), out);
        assert_eq!(cut_propose_note(b""), b"");
    }

    #[test]
    fn output_without_a_stop_is_unchanged() {
        let out = b"debaser: built\n  report: r.md\nno newline at the end";
        assert_eq!(cut_stop_block(out), out);
        assert_eq!(cut_stop_block(b""), b"");
    }

    #[test]
    fn repeated_carriage_returns_become_one() {
        assert_eq!(
            collapse_carriage_returns(b"a\r\r\n\r\r\r\nb\r\nc\n\r"),
            b"a\r\n\r\nb\r\nc\n\r"
        );
    }

    fn masks() -> Masks {
        Masks::new(
            &["/private/tmp/w1".into(), "/tmp/w1".into()],
            &[
                "/private/tmp/w1/clone/.git/debaser".into(),
                "/tmp/w1/clone/.git/debaser".into(),
            ],
        )
    }

    #[test]
    fn the_debaser_directory_wins_over_the_root() {
        let out = mask_paths(
            b"log: /private/tmp/w1/clone/.git/debaser/reports/x\ntree /tmp/w1/clone-debaser\n",
            &masks(),
        );
        assert_eq!(out, b"log: <DIR>/reports/x\ntree <ROOT>/clone-debaser\n");
    }

    #[test]
    fn lock_holders_lose_their_pid() {
        assert_eq!(
            mask_pids(b"held by build (pid 4242) since"),
            b"held by build (pid <PID>) since"
        );
        assert_eq!(mask_pids(b"rapid 12, pid x"), b"rapid 12, pid x");
    }

    #[test]
    fn the_version_line_loses_its_version() {
        assert_eq!(mask_versions(b"debaser 0.2.0\n"), b"debaser <VERSION>\n");
        assert_eq!(mask_versions(b"debaser 0.1.2-rc.1+abc x"), b"debaser <VERSION> x");
        assert_eq!(mask_versions(b"debaser 2 patches"), b"debaser 2 patches");
    }

    #[test]
    fn the_found_git_version_is_masked() {
        assert_eq!(
            mask_git_versions(b"debaser: git 2.38 or newer is required (found 2.37.1 (Apple Git-1))"),
            b"debaser: git 2.38 or newer is required (found <GITVERSION>)"
        );
        assert_eq!(
            mask_git_versions(b"git 2.38 or newer is required (found 2.37.0)\n"),
            b"git 2.38 or newer is required (found <GITVERSION>)\n"
        );
    }

    #[test]
    fn the_steps_run_in_order() {
        let out = mask(
            b"/tmp/w1/clone/.git/debaser/lock: pid 7, debaser 0.1.2 (found 2.30)\nor newer is required (found 2.30)",
            &masks(),
        );
        assert_eq!(
            out,
            b"<DIR>/lock: pid <PID>, debaser <VERSION> (found 2.30)\nor newer is required (found <GITVERSION>)"
                .to_vec()
        );
    }

    #[test]
    fn bytes_that_are_not_utf8_pass_through() {
        assert_eq!(mask(b"\xff\xfe /tmp/w1 \x80", &masks()), b"\xff\xfe <ROOT> \x80");
    }

    #[test]
    fn the_usage_line_goes_in_both_line_ends() {
        let plain =
            b"  recipe [--json]       x\n  recipe schema         print the JSON Schema of recipe files\n  trust\n";
        assert_eq!(drop_usage_line(plain), b"  recipe [--json]       x\n  trust\n");
        let tty = b"a\r\n  recipe schema         print the JSON Schema of recipe files\r\nb\r\n";
        assert_eq!(drop_usage_line(tty), b"a\r\nb\r\n");
        // The publish lines go too, whole lines only, in both forms.
        let mut with_publish = b"  build [x]\n".to_vec();
        for line in &ADDED_USAGE_LINES[1..4] {
            with_publish.extend_from_slice(line);
        }
        with_publish.extend_from_slice(b"  rollback\n");
        with_publish.extend_from_slice(ADDED_USAGE_LINES[4]);
        with_publish.extend_from_slice(ADDED_USAGE_LINES[5]);
        with_publish.extend_from_slice(b"  status\n");
        assert_eq!(drop_usage_line(&with_publish), b"  build [x]\n  rollback\n  status\n");
        let tty: Vec<u8> = String::from_utf8(with_publish)
            .unwrap()
            .replace('\n', "\r\n")
            .into_bytes();
        assert_eq!(drop_usage_line(&tty), b"  build [x]\r\n  rollback\r\n  status\r\n");
        // Not inside a line, and not without its line end.
        let inside = b"x  publish [--adopt] [--json]\n  publish [--adopt] [--json]";
        assert_eq!(drop_usage_line(inside), inside.to_vec());
    }

    #[test]
    fn hex_ids_of_7_to_40_digits_are_masked() {
        assert_eq!(
            mask_hex(b"at 1a2b3c4 and 0123456789abcdef0123456789abcdef01234567, not abc123 or 1a2b3c4z"),
            b"at <SHA> and <SHA>, not abc123 or 1a2b3c4z"
        );
        assert_eq!(mask_hex(&[b'a'; 41]), vec![b'a'; 41]);
        // A colored id is masked; the escape sequence's own digits are not.
        assert_eq!(
            mask_hex(b"@ \x1b[36mffff879\x1b[0m and \x1b[38;2;125;207;255m1234567x"),
            b"@ \x1b[36m<SHA>\x1b[0m and \x1b[38;2;125;207;255m1234567x"
        );
    }

    #[test]
    fn the_trust_question_loses_the_recipe_text() {
        let text = b"The project's recipe .debaser/recipe.toml at 1234567 is not trusted yet. It runs:\n  sh -c a\n  make\nTrust it? [y/N]  y\nnext\n";
        assert_eq!(
            drop_trust_recipe_text(text),
            b"The project's recipe .debaser/recipe.toml at 1234567 is not trusted yet. It runs:\nTrust it? [y/N]  y\nnext\n"
        );
        let tty = b".debaser/recipe.toml at 1234567 runs:\r\n  make\r\n\x1b[2KTrust it? [y/N] \r\n";
        assert_eq!(
            drop_trust_recipe_text(tty),
            b".debaser/recipe.toml at 1234567 runs:\r\n\x1b[2KTrust it? [y/N] \r\n"
        );
        let unrelated = b"it runs:\nno question follows\n";
        assert_eq!(drop_trust_recipe_text(unrelated), unrelated);
    }
}
