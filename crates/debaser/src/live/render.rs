//! The live view of a run as lines of text (port of `src/live/render.ts`):
//! pure functions of its state, so the renderer only decides when to draw.
//! Every line fits the width it is given: the frame wraps long text a few
//! lines deep and cuts the rest with `…`, a card wraps the lines the plain
//! output prints.
//!
//! Times are milliseconds. Arithmetic that 0.1.2 did on JavaScript numbers
//! (the timeline's stretches and cells) is done on `f64` with `js_round`, so
//! cells land where 0.1.2 put them.

use std::collections::BTreeMap;

use unicode_segmentation::UnicodeSegmentation;

use crate::core::paths::file_url;
use crate::core::text::{clean, js_round, js_space, js_trim, js_trim_start, pad_end_utf16};
use crate::live::events::{RetryWhy, Stage};
use crate::live::state::{ItemStatus, ItemView, LiveState, StageStatus, StageView};
use crate::live::term::{self, Tone};
use crate::live::width::width as text_width;
use crate::report::report::tokens;
use crate::run::ending::{Ending, Severity};
use crate::run::stop_view::{Row, StopView};
use crate::timings::HistoryRun;

/// A piece of a line: its plain text and how it is drawn.
#[derive(Debug, Clone, Default, PartialEq)]
struct Seg {
    text: String,
    tone: Option<Tone>,
    hex: Option<String>,
    /// A gradient over the piece, from and to.
    grad: Option<(&'static str, &'static str)>,
    dim: bool,
    /// Bold on top of a color (`hex`), as the short ending's header is.
    bold: bool,
    url: Option<String>,
}

type Line = Vec<Seg>;

impl Seg {
    fn new(text: impl Into<String>) -> Seg {
        Seg {
            text: text.into(),
            ..Seg::default()
        }
    }

    fn hex(mut self, hex: impl Into<String>) -> Seg {
        self.hex = Some(hex.into());
        self
    }

    fn dim(mut self) -> Seg {
        self.dim = true;
        self
    }

    fn dim_if(mut self, dim: bool) -> Seg {
        self.dim = dim;
        self
    }

    fn bold(mut self) -> Seg {
        self.bold = true;
        self
    }

    fn tone(mut self, tone: Tone) -> Seg {
        self.tone = Some(tone);
        self
    }

    fn url(mut self, url: Option<String>) -> Seg {
        self.url = url;
        self
    }

    /// The same look with other text (`{ ...seg, text }`), without copying
    /// this piece's text (`wrap` calls it once per grapheme of a long line).
    fn with_text(&self, text: impl Into<String>) -> Seg {
        Seg {
            text: text.into(),
            tone: self.tone,
            hex: self.hex.clone(),
            grad: self.grad,
            dim: self.dim,
            bold: self.bold,
            url: self.url.clone(),
        }
    }
}

const VIOLET: &str = "#bb9af7";
pub const AMBER: &str = "#e0af68";
pub const RED: &str = "#f7768e";
pub const GREEN: &str = "#9ece6a";
const GRAY: &str = "#565f89";
/// The band under an active item: `#292e42`.
const BAND: &str = "\x1b[48;2;41;46;66m";
const RESET: &str = "\x1b[0m";

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// A braille spinner: one glyph per 80 ms.
pub fn spinner(now_ms: f64) -> &'static str {
    let now = if now_ms.is_finite() { now_ms } else { 0.0 };
    let at = (now / 80.0).floor() % 10.0;
    SPINNER[((at + 10.0) % 10.0) as usize]
}

const TURNING: [&str; 4] = ["◐", "◓", "◑", "◒"];

fn turn(now_ms: f64) -> &'static str {
    let now = if now_ms.is_finite() { now_ms } else { 0.0 };
    TURNING[((now / 200.0).floor().abs() % 4.0) as usize]
}

const EIGHTHS: [&str; 7] = ["▏", "▎", "▍", "▌", "▋", "▊", "▉"];

fn width_of(line: &[Seg]) -> usize {
    line.iter().map(|s| text_width(&s.text)).sum()
}

fn finite(ms: f64) -> f64 {
    if ms.is_finite() { ms } else { 0.0 }
}

/// `m:ss`, or `h:mm:ss` from an hour.
pub fn clock(ms: f64) -> String {
    let t = (finite(ms) / 1000.0).floor().max(0.0) as u64;
    let (h, m, s) = (t / 3600, (t % 3600) / 60, t % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// `5m 18s`, `42s` or `1h 05m`, for the time left.
fn span(ms: f64) -> String {
    let t = js_round(finite(ms) / 1000.0).max(0) as u64;
    let (h, m) = (t / 3600, (t % 3600) / 60);
    if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m {}s", t % 60)
    } else {
        format!("{t}s")
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn cleaned(line: &[Seg]) -> Line {
    line.iter().map(|s| s.with_text(clean(&s.text))).collect()
}

/// A line debaser wrote with `term::paint` and `term::link` (names on a
/// terminal, spec 013) as pieces: their SGR codes and OSC 8 links become
/// tones and URLs, and every other escape is dropped, so widths count only
/// what shows (research R11).
fn styled(line: &str) -> Line {
    let mut out: Line = Vec::new();
    let mut look = Seg::default();
    let mut text = String::new();
    let flush = |text: &mut String, look: &Seg, out: &mut Line| {
        if !text.is_empty() {
            out.push(look.with_text(std::mem::take(text)));
        }
    };
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        if c != '\x1b' {
            text.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let after = &rest[1..];
        if let Some(csi) = after.strip_prefix('[') {
            // Parameters and intermediates up to the final byte.
            let end = csi.find(|c: char| ('@'..='~').contains(&c)).unwrap_or(csi.len());
            let (params, final_byte) = (&csi[..end], csi[end..].chars().next());
            if final_byte == Some('m') {
                flush(&mut text, &look, &mut out);
                for p in params.split(';') {
                    match p {
                        "" | "0" => {
                            look.tone = None;
                            look.bold = false;
                            look.dim = false;
                        }
                        "1" => look.bold = true,
                        "2" => look.dim = true,
                        "22" => {
                            look.bold = false;
                            look.dim = false;
                        }
                        "31" => look.tone = Some(Tone::Red),
                        "32" => look.tone = Some(Tone::Green),
                        "33" => look.tone = Some(Tone::Yellow),
                        "34" => look.tone = Some(Tone::Blue),
                        "35" => look.tone = Some(Tone::Magenta),
                        "36" => look.tone = Some(Tone::Cyan),
                        "39" => look.tone = None,
                        // Underline: a link draws its own.
                        _ => {}
                    }
                }
            }
            rest = &csi[(end + final_byte.map_or(0, char::len_utf8)).min(csi.len())..];
        } else if let Some(osc) = after.strip_prefix(']') {
            let (body, len) = match (osc.find("\x1b\\"), osc.find('\x07')) {
                (Some(st), Some(bel)) if bel < st => (&osc[..bel], bel + 1),
                (Some(st), _) => (&osc[..st], st + 2),
                (None, Some(bel)) => (&osc[..bel], bel + 1),
                (None, None) => (osc, osc.len()),
            };
            if let Some(link) = body.strip_prefix("8;") {
                flush(&mut text, &look, &mut out);
                let url = link.split_once(';').map_or("", |(_, url)| url);
                // Only the pages debaser links (web and report files); a target from
                // anywhere else, or with a control character in it, is dropped.
                look.url = term::safe_url(url).then(|| url.to_string());
            }
            rest = &osc[len..];
        } else {
            // Any other escape: with the character after it, and one more
            // after a character set's designator (`ESC ( B`).
            let mut chars = after.chars();
            let first = chars.next();
            let mut skip = first.map_or(0, char::len_utf8);
            if first.is_some_and(|c| "()*+-./".contains(c)) {
                skip += chars.next().map_or(0, char::len_utf8);
            }
            rest = &after[skip..];
        }
    }
    flush(&mut text, &look, &mut out);
    out
}

/// The line cut to `room` cells, ending in `…` when cut.
fn cut(line: &[Seg], room: i64) -> Line {
    let parts = cleaned(line);
    if room <= 0 {
        return Vec::new();
    }
    if width_of(&parts) as i64 <= room {
        return parts;
    }
    let mut out = Vec::new();
    let mut used = 0i64;
    for seg in parts {
        let w = text_width(&seg.text) as i64;
        if used + w <= room - 1 {
            used += w;
            out.push(seg);
            continue;
        }
        let mut text = String::new();
        for g in seg.text.graphemes(true) {
            if used + text_width(&format!("{text}{g}")) as i64 > room - 1 {
                break;
            }
            text.push_str(g);
        }
        out.push(seg.with_text(format!("{text}…")));
        break;
    }
    out
}

/// The line in as many lines of `room` cells as it takes (`rest` cells from
/// the second), broken after a space or a slash where there is one, the later
/// lines indented.
fn wrap(line: &[Seg], room: i64, indent: i64, rest: i64) -> Vec<Line> {
    wrap_at(line, room, indent, rest, true)
}

/// [`wrap`] for prose next to paths (spec 007): broken after a space only,
/// never inside a path.
fn wrap_prose(line: &[Seg], room: i64, indent: i64, rest: i64) -> Vec<Line> {
    wrap_at(line, room, indent, rest, false)
}

fn wrap_at(line: &[Seg], room: i64, indent: i64, rest: i64, slash: bool) -> Vec<Line> {
    let parts = cleaned(line);
    if room <= 0 {
        return Vec::new();
    }
    if width_of(&parts) as i64 <= room {
        return vec![parts];
    }
    let lead = indent.min((room - 2).max(0));
    let chars: Vec<(usize, &str, i64)> = parts
        .iter()
        .enumerate()
        .flat_map(|(at, seg)| seg.text.graphemes(true).map(move |g| (at, g, text_width(g) as i64)))
        .collect();
    let mut lines: Vec<Line> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let start = if lines.is_empty() { 0 } else { lead };
        let limit = if lines.is_empty() { room } else { rest.max(1) };
        let mut used = start;
        let mut end = i;
        let mut space: Option<usize> = None;
        // Prose doesn't break in the indentation it starts with (spec 007).
        let mut text = slash;
        while end < chars.len() && used + chars[end].2 <= limit {
            // After a slash only inside a path, not after the one that starts it.
            let g = chars[end].1;
            if end > i && text && (g == " " || (slash && g == "/" && chars[end - 1].1 != " ")) {
                space = Some(end);
            }
            text |= g != " ";
            used += chars[end].2;
            end += 1;
        }
        // A character wider than the room can't be shown at all.
        if end == i {
            i += 1;
            continue;
        }
        if end < chars.len()
            && let Some(space) = space.filter(|&s| s > i)
        {
            end = space + 1;
        } else if !slash && end < chars.len() && chars[end].1 != " " {
            // Prose never breaks inside a word: a word wider than the room runs on
            // to its end, for the terminal to soft-wrap (spec 007).
            while end < chars.len() && chars[end].1 != " " {
                end += 1;
            }
        }
        let mut taken: Line = chars[i..end]
            .iter()
            .map(|(at, g, _)| parts[*at].with_text(*g))
            .collect();
        while taken.last().is_some_and(|s| s.text == " ") {
            taken.pop();
        }
        let mut out = Vec::new();
        if start > 0 {
            out.push(Seg::new(" ".repeat(start as usize)));
        }
        out.extend(taken);
        lines.push(merged(out));
        i = end;
        while i < chars.len() && chars[i].1 == " " {
            i += 1;
        }
    }
    lines
}

fn same_look(a: &Seg, b: &Seg) -> bool {
    a.tone == b.tone && a.hex == b.hex && a.grad == b.grad && a.dim == b.dim && a.bold == b.bold && a.url == b.url
}

/// The line with neighbors that look the same joined.
fn merged(line: Line) -> Line {
    let mut out: Line = Vec::new();
    for seg in line {
        match out.last_mut() {
            Some(prev) if same_look(prev, &seg) => prev.text.push_str(&seg.text),
            _ => out.push(seg),
        }
    }
    out
}

fn paint_seg(seg: &Seg, color: bool) -> String {
    let text = &seg.text;
    if !color || text.is_empty() {
        return text.clone();
    }
    let mut out = if let Some((from, to)) = seg.grad {
        term::gradient(text, from, to, true)
    } else if let Some(hex) = &seg.hex {
        term::rgb(text, hex, true)
    } else {
        term::paint(text, seg.tone, true)
    };
    if seg.dim {
        out = term::paint(&out, Some(Tone::Dim), true);
    }
    if seg.bold {
        out = term::paint(&out, Some(Tone::Bold), true);
    }
    term::link(&out, seg.url.as_deref(), true)
}

/// The line as text: cut to the width, colored, and on a band when `band`.
fn draw(line: &[Seg], width: usize, color: bool, band: bool) -> String {
    let text: String = cut(line, width as i64).iter().map(|s| paint_seg(s, color)).collect();
    if !color || !band || text.is_empty() {
        return text;
    }
    format!("{BAND}{}{RESET}", text.replace(RESET, &format!("{RESET}{BAND}")))
}

fn drawn(lines: &[Line], color: bool) -> Vec<String> {
    lines
        .iter()
        .map(|line| line.iter().map(|s| paint_seg(s, color)).collect())
        .collect()
}

/// The line with `right` at `edge`, the left cut to make room.
fn spread(left: Line, right: Line, edge: i64) -> Line {
    let rw = width_of(&right) as i64;
    if rw == 0 {
        return left;
    }
    let mut l = cut(&left, (edge - rw - 2).max(0));
    let gap = (edge - width_of(&l) as i64 - rw).max(2) as usize;
    l.push(Seg::new(" ".repeat(gap)));
    l.extend(right);
    l
}

fn harness_name(s: &LiveState) -> &'static str {
    s.harness_kind.map_or("harness", |k| k.as_str())
}

fn elapsed(s: &LiveState, now_ms: f64) -> f64 {
    s.clock.active_ms as f64 + s.clock.since_ms.map_or(0.0, |since| (now_ms - since as f64).max(0.0))
}

fn stage_ms(st: &StageView, now_ms: f64) -> f64 {
    st.ms as f64 + st.started_ms.map_or(0.0, |at| (now_ms - at as f64).max(0.0))
}

/// The stage a timing key belongs to: `merge:a` to merge, `step:test` to
/// verify, `accept:a` to accept.
fn stage_of_key(key: &str) -> Option<Stage> {
    let head = key.split(':').next().unwrap_or("");
    match head {
        "step" => Some(Stage::Verify),
        "fetch" => Some(Stage::Fetch),
        "rebase" => Some(Stage::Rebase),
        "merge" => Some(Stage::Merge),
        "accept" => Some(Stage::Accept),
        "after-build" => Some(Stage::AfterBuild),
        "push" => Some(Stage::Push),
        "publish" => Some(Stage::Publish),
        "attribute" => Some(Stage::Attribute),
        _ => None,
    }
}

fn color_of(stage: Stage, at: f64) -> String {
    match term::stage_gradient(stage) {
        Some((from, to)) => term::mix(from, to, at),
        None => term::stage_color(stage).to_string(),
    }
}

fn stage_look(stage: Stage) -> Seg {
    match term::stage_gradient(stage) {
        Some(g) => Seg {
            grad: Some(g),
            ..Seg::default()
        },
        None => Seg::default().hex(term::stage_color(stage)),
    }
}

/// Per stage, the time the last run took.
fn last_stages(last: Option<&HistoryRun>) -> BTreeMap<Stage, f64> {
    let mut out = BTreeMap::new();
    for (key, ms) in last.map(|l| &l.items).into_iter().flatten() {
        if let Some(stage) = stage_of_key(key) {
            *out.entry(stage).or_insert(0.0) += *ms as f64;
        }
    }
    out
}

/// The timing key prefix of a stage's items.
fn item_key(stage: Stage) -> Option<&'static str> {
    match stage {
        Stage::Rebase => Some("rebase:"),
        Stage::Merge => Some("merge:"),
        Stage::Verify => Some("step:"),
        Stage::Accept => Some("accept:"),
        _ => None,
    }
}

/// Each stage's stretch of the timeline: its time so far and what is left of it.
struct Stretch {
    stage: Stage,
    done_ms: f64,
    left_ms: f64,
}

struct Stretches {
    all: Vec<Stretch>,
    total: Option<f64>,
    elapsed: f64,
}

fn items_of(s: &LiveState, stage: Stage) -> &[ItemView] {
    s.items.get(&stage).map_or(&[], Vec::as_slice)
}

fn stretches(s: &LiveState, now_ms: f64) -> Stretches {
    let time = elapsed(s, now_ms);
    let total = s.estimate.total_ms;
    let last = s.estimate.last.as_ref();
    let last_ms = last_stages(last);
    // What is left of a stage, by the last run: a running stage with items by
    // the items it has not finished, so a stage running late still has some left.
    let weight = |st: &StageView, done_ms: f64| -> f64 {
        let prefix = item_key(st.name);
        let items = items_of(s, st.name);
        if st.state == StageStatus::Done {
            return 0.0;
        }
        let (Some(prefix), Some(last)) = (prefix, last) else {
            return (last_ms.get(&st.name).copied().unwrap_or(0.0) - done_ms).max(0.0);
        };
        if st.state == StageStatus::Pending || items.is_empty() {
            return (last_ms.get(&st.name).copied().unwrap_or(0.0) - done_ms).max(0.0);
        }
        let known: Vec<f64> = last
            .items
            .iter()
            .filter(|(k, _)| k.starts_with(prefix))
            .map(|(_, v)| *v as f64)
            .collect();
        let typical = if known.is_empty() {
            0.0
        } else {
            known.iter().sum::<f64>() / known.len() as f64
        };
        items
            .iter()
            .filter(|it| matches!(it.state, ItemStatus::Pending | ItemStatus::Running))
            .fold(0.0, |n, it| {
                n + last
                    .items
                    .get(&format!("{prefix}{}", it.id))
                    .map_or(typical, |v| *v as f64)
            })
    };
    let mut all: Vec<(Stretch, f64, bool)> = s
        .stages
        .iter()
        .map(|st| {
            let done_ms = if st.state == StageStatus::Pending {
                0.0
            } else {
                stage_ms(st, now_ms)
            };
            (
                Stretch {
                    stage: st.name,
                    done_ms,
                    left_ms: 0.0,
                },
                weight(st, done_ms),
                st.state != StageStatus::Done,
            )
        })
        .collect();
    let left = total.map_or(0.0, |t| (t - time).max(0.0));
    let weights = all.iter().fold(0.0, |n, (_, w, _)| n + w);
    if weights > 0.0 {
        for (x, w, _) in &mut all {
            x.left_ms = (left * *w) / weights;
        }
    } else if let Some((x, _, _)) = all.iter_mut().find(|(_, _, open)| *open) {
        x.left_ms = left;
    }
    Stretches {
        all: all.into_iter().map(|(x, _, _)| x).collect(),
        total,
        elapsed: time,
    }
}

const STAGE_ORDER: [Stage; 9] = [
    Stage::Fetch,
    Stage::Rebase,
    Stage::Merge,
    Stage::Verify,
    Stage::Accept,
    Stage::AfterBuild,
    Stage::Push,
    Stage::Publish,
    Stage::Attribute,
];

fn bar_cells(width: i64, rights: i64) -> i64 {
    4.max((width - 22).min(width - 8 - rights))
}

/// The timeline's three lines: the run so far (`now`), the last run under it,
/// and the stage names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timeline {
    pub now: String,
    pub last: Option<String>,
    pub legend: String,
}

/// The timeline at `now_ms` (by default the time this invocation started counting).
pub fn timeline(s: &LiveState, width: usize, color: bool, now_ms: Option<u64>) -> Timeline {
    let now_ms = now_ms.or(s.clock.since_ms).unwrap_or(0) as f64;
    let Stretches {
        all,
        total,
        elapsed: time,
    } = stretches(s, now_ms);
    let done = all.iter().fold(0.0, |n, x| n + x.done_ms);
    let planned = all.iter().fold(0.0, |n, x| n + x.done_ms + x.left_ms);
    let scale = total.unwrap_or(0.0).max(time).max(done).max(planned);
    let now_right: Line = match total {
        None => vec![Seg::new(clock(time))],
        Some(total) => vec![
            Seg::new(format!("{} / ", clock(time))),
            Seg::new(format!("~{}", clock(total.max(time)))).dim(),
        ],
    };
    let last = s.estimate.last.as_ref();
    let mut last_right: Line = Vec::new();
    if let Some(ahead) = s.estimate.ahead_ms {
        last_right.push(if ahead >= 0.0 {
            Seg::new(format!("▲ {} ahead", clock(ahead))).hex(GREEN)
        } else {
            Seg::new(format!("▼ {} behind", clock(-ahead))).hex(AMBER)
        });
    }
    if let Some(total) = total {
        if !last_right.is_empty() {
            last_right.push(Seg::new(" · ").dim());
        }
        last_right.push(Seg::new(format!("~{} left", span((total - time).max(0.0)))).dim());
    }
    let rights = width_of(&now_right).max(if last.is_some() { width_of(&last_right) } else { 0 });
    let cells = bar_cells(width as i64, rights as i64);
    let unit = if scale > 0.0 { scale / cells as f64 } else { 0.0 };
    let mut starts: Vec<f64> = Vec::new();
    let mut at = 0.0;
    for x in &all {
        starts.push(at);
        at += x.done_ms + x.left_ms;
    }
    // The stage at a point of the timeline, and how far into it the point is.
    let stage_at = |ms: f64| -> (Option<Stage>, f64) {
        for (i, x) in all.iter().enumerate() {
            let length = x.done_ms + x.left_ms;
            if ms < starts[i] + length || i == all.len() - 1 {
                let into = if length > 0.0 {
                    ((ms - starts[i]) / length).min(1.0)
                } else {
                    0.0
                };
                return (Some(x.stage), into);
            }
        }
        (None, 0.0)
    };
    let cursor = if unit > 0.0 { done / unit } else { 0.0 };
    let mut bar: Line = Vec::new();
    for c in 0..cells {
        let (stage, into) = if unit > 0.0 {
            stage_at((c as f64 + 0.5) * unit)
        } else {
            (None, 0.0)
        };
        let hex = stage.map_or_else(|| GRAY.to_string(), |st| color_of(st, into));
        let fill = (cursor - c as f64).clamp(0.0, 1.0);
        let part = js_round(fill * 8.0);
        bar.push(if part >= 8 {
            Seg::new("█").hex(hex)
        } else if part > 0 {
            Seg::new(EIGHTHS[(part - 1) as usize]).hex(hex)
        } else {
            Seg::new("░").hex(hex).dim()
        });
    }
    let mut now_line = vec![Seg::new(" now  ").dim()];
    now_line.extend(bar);
    now_line.push(Seg::new("  "));
    now_line.extend(now_right);
    let now = draw(&now_line, width, color, false);
    let last_line = last.map(|last| {
        let last_ms = last_stages(Some(last));
        let mut last_bar: Line = Vec::new();
        let mut from = 0.0;
        for stage in STAGE_ORDER {
            let length = last_ms.get(&stage).copied().unwrap_or(0.0);
            if length == 0.0 || length.is_nan() {
                continue;
            }
            let first = if unit > 0.0 { js_round(from / unit) } else { 0 };
            let end = if unit > 0.0 {
                js_round((from + length) / unit)
            } else {
                0
            };
            for c in first..end.min(cells) {
                let into = (c - first) as f64 / 1.max(end - first) as f64;
                last_bar.push(Seg::new("▔").hex(color_of(stage, into)).dim());
            }
            from += length;
        }
        let pad = cells - width_of(&last_bar) as i64;
        let mut line = vec![Seg::new(" last ").dim()];
        line.extend(last_bar);
        line.push(Seg::new(" ".repeat(pad.max(0) as usize + 2)));
        line.extend(last_right.clone());
        draw(&line, width, color, false)
    });
    // Each stage's name under where it starts, a space apart. Names that would
    // run past the edge (short stages at the end) move left instead of being cut.
    let len = |i: usize| all[i].stage.as_str().len() as i64;
    let at6: Vec<i64> = starts
        .iter()
        .map(|start| 6 + if unit > 0.0 { js_round(start / unit) } else { 0 })
        .collect();
    let mut pos: Vec<i64> = Vec::new();
    for i in 0..all.len() {
        pos.push(if i > 0 {
            at6[i].max(pos[i - 1] + len(i - 1) + 1)
        } else {
            at6[i]
        });
    }
    for i in (0..all.len()).rev() {
        let limit = if i == all.len() - 1 {
            width as i64
        } else {
            pos[i + 1] - 1
        } - len(i);
        pos[i] = pos[i].min(limit).max(0);
    }
    for i in 1..all.len() {
        pos[i] = pos[i].max(pos[i - 1] + len(i - 1) + 1);
    }
    let mut legend: Line = Vec::new();
    let mut col = 0i64;
    for (i, x) in all.iter().enumerate() {
        legend.push(Seg::new(" ".repeat((pos[i] - col).max(0) as usize)));
        legend.push(stage_look(x.stage).with_text(x.stage.as_str()).dim());
        col = pos[i] + len(i);
    }
    Timeline {
        now,
        last: last_line,
        legend: draw(&legend, width, color, false),
    }
}

/// A finished stage's summary; in the rebase stage's, older copies are dim
/// and divergences amber, as on the end card (spec 011, FR-018).
fn summary_line(stage: Stage, text: &str) -> Line {
    if stage != Stage::Rebase {
        return vec![Seg::new(text)];
    }
    let mut line: Line = Vec::new();
    for (i, part) in text.split(" · ").enumerate() {
        if i > 0 {
            line.push(Seg::new(" · "));
        }
        let seg = Seg::new(part);
        line.push(if part.ends_with(" older copy") || part.ends_with(" older copies") {
            seg.dim()
        } else if part.ends_with(" diverged") {
            seg.hex(AMBER)
        } else {
            seg
        });
    }
    line
}

/// What a finished item's line says after its name; `rebase_run`: the run
/// builds nothing, so a row says what a build uses (spec 011).
fn outcome(it: &ItemView, rebase_run: bool) -> Line {
    let tok: Line = it
        .tokens
        .map(|t| vec![Seg::new(format!(" · {} tok", tokens(t.input + t.output))).dim()])
        .unwrap_or_default();
    let tries: Line = if it.tries.len() > 1 {
        vec![Seg::new(format!(" · {} tries", it.tries.len())).dim()]
    } else {
        Vec::new()
    };
    let detail = match it.detail.as_deref() {
        Some(d) if !d.is_empty() => format!(": {d}"),
        _ => String::new(),
    };
    let files: Line = if it.files.is_empty() {
        Vec::new()
    } else {
        vec![Seg::new(format!(" {}", plural(it.files.len(), "file", "files")))]
    };
    let with = |mut line: Line, rest: &[&Line]| {
        for r in rest {
            line.extend((*r).iter().cloned());
        }
        line
    };
    let agent = |what: &str| {
        with(
            vec![Seg::new("✦").hex(VIOLET), Seg::new(format!(" {what}"))],
            &[&files, &tries, &tok],
        )
    };
    match it.outcome.as_deref() {
        Some(o @ ("merged" | "passed")) => with(vec![Seg::new(o)], &[&tok]),
        // A branch moved to origin's copy before its rebase says so (spec 008).
        Some("rebased") => with(vec![Seg::new(format!("rebased{detail}"))], &[&tok]),
        // An acceptance check's results.
        Some("pass") => with(vec![Seg::new("passed")], &[&tok]),
        Some("none") => vec![Seg::new("no acceptance check").dim()],
        Some("fail") => with(vec![Seg::new(format!("failed{detail}")).hex(RED)], &[&tries, &tok]),
        Some("replayed") => vec![Seg::new("replayed (rerere)")],
        Some("agent-resolved") => agent("agent-resolved"),
        Some("fixed") => agent("fixed by the agent"),
        Some("user-resolved") => vec![Seg::new("resolved by you")],
        Some("skipped-merged") => vec![Seg::new("skipped: merged upstream").dim()],
        Some("already-contained") => vec![Seg::new("skipped: already contained").dim()],
        Some("left-alone") => vec![Seg::new(format!("left alone{detail}")).dim()],
        // What the build uses, never a path or a command (spec 011, FR-009 to FR-012).
        Some("older-copy") => {
            let uses = if rebase_run { "builds use" } else { "building" };
            vec![Seg::new(format!("older copy, {uses} origin's{detail}")).dim()]
        }
        Some("diverged") => {
            let uses = if rebase_run { "builds use" } else { "building" };
            // From 100 on without "commits", so the row of a rebase run still
            // fits next to a branch name of 30 characters in 100 columns (FR-012).
            let count = match it.detail.as_deref().and_then(|d| d.parse::<usize>().ok()) {
                Some(1) => " (1 local-only commit)".to_string(),
                Some(n) if n > 99 => format!(" ({n} local-only)"),
                Some(n) => format!(" ({n} local-only commits)"),
                None => String::new(),
            };
            vec![Seg::new(format!("diverged, {uses} your local copy{count}")).hex(AMBER)]
        }
        Some("not-rebased") => vec![Seg::new(format!("not rebased, kept as it was{detail}")).hex(AMBER)],
        Some("flaky") => vec![Seg::new("passed on retry: may be flaky").hex(AMBER)],
        Some(o @ ("stopped" | "failed")) => with(vec![Seg::new(format!("{o}{detail}")).hex(RED)], &[&tries, &tok]),
        other => with(
            vec![
                Seg::new(format!("{}{detail}", other.unwrap_or(it.state.as_str())))
                    .dim_if(it.state == ItemStatus::Skipped),
            ],
            &[&tok],
        ),
    }
}

/// A running item's line after its name: the harness call, or its clock.
fn active_item(s: &LiveState, stage: Stage, it: &ItemView, now_ms: f64) -> Line {
    let rejected = it
        .tries
        .iter()
        .rev()
        .find(|t| !t.ok)
        .and_then(|t| t.reason.clone())
        .or_else(|| it.retries.last().map(|r| r.detail.clone()))
        .filter(|r| !r.is_empty());
    let why: Line = rejected
        .map(|r| vec![Seg::new(format!(" · ↻ {r}")).hex(AMBER)])
        .unwrap_or_default();
    let mut line = if let Some(h) = &it.harness {
        let what = match stage {
            Stage::Verify => format!("fixing {}", it.id),
            Stage::Accept => "fixing its acceptance check".to_string(),
            _ if h.files.is_empty() => "resolving the conflict".to_string(),
            _ => format!("resolving {}", h.files.join(", ")),
        };
        vec![
            Seg::new("✦").hex(VIOLET),
            Seg::new(format!(
                " {} {what} · try {}/{} · {}",
                harness_name(s),
                h.attempt,
                h.limit,
                clock(now_ms - h.started_ms as f64)
            )),
        ]
    } else {
        let text = it.started_ms.map_or(String::new(), |at| clock(now_ms - at as f64));
        vec![Seg::new(text).dim()]
    };
    line.extend(why);
    line
}

fn item_mark(stage: Stage, it: &ItemView, now_ms: f64) -> Seg {
    if it.harness.is_some() {
        return Seg::new(spinner(now_ms)).hex(color_of(stage, 0.0));
    }
    match it.state {
        ItemStatus::Running => Seg::new(spinner(now_ms)).hex(color_of(stage, 0.0)),
        ItemStatus::Done => Seg::new("✓").hex(GREEN),
        ItemStatus::Skipped => Seg::new("↷").dim(),
        ItemStatus::Failed => Seg::new("✗").hex(RED),
        ItemStatus::Pending => Seg::new("·").dim(),
    }
}

fn finished_item(it: &ItemView) -> bool {
    matches!(it.state, ItemStatus::Done | ItemStatus::Skipped | ItemStatus::Failed)
}

/// The items to show of a running stage's items, `heights` lines each, in
/// `rows` lines: all that fit, else a window around the running one with a
/// line for those before and after it. The running item always shows.
fn window_of(items: &[ItemView], heights: &[usize], rows: i64) -> (usize, usize) {
    let n = items.len();
    let lines = |from: usize, to: usize| -> i64 {
        heights[from..to].iter().sum::<usize>() as i64 + i64::from(from > 0) + i64::from(to < n)
    };
    if lines(0, n) <= rows {
        return (0, n);
    }
    let active = items
        .iter()
        .position(|it| it.state == ItemStatus::Running)
        .or_else(|| items.iter().position(|it| it.state == ItemStatus::Pending))
        .unwrap_or(n.saturating_sub(1));
    // Grow around the running item, one after it, then one before, while it fits.
    let (mut from, mut to) = (active, active + 1);
    let mut grew = true;
    while grew {
        grew = false;
        if to < n && lines(from, to + 1) <= rows {
            to += 1;
            grew = true;
        }
        if from > 0 && lines(from - 1, to) <= rows {
            from -= 1;
            grew = true;
        }
    }
    (from, to)
}

/// Lines a stage's list or an item's text may wrap to in the frame.
const WRAP_ROWS: usize = 3;

/// `line` in lines of `room` cells (`rest` from the second), at most `max`,
/// the last cut with `…` when there is more.
fn wrap_up_to(line: &[Seg], room: i64, rest: i64, max: usize) -> Vec<Line> {
    let mut lines = wrap(line, room.max(1), 0, rest.max(1));
    if lines.len() <= max {
        return lines;
    }
    let mut last = lines[max - 1].clone();
    let limit = (if max > 1 { rest } else { room }).max(1);
    let more = Seg {
        text: "…".into(),
        url: None,
        ..last.last().cloned().unwrap_or_default()
    };
    let fits = (width_of(&last) as i64) < limit;
    last.push(more);
    lines.truncate(max - 1);
    lines.push(if fits { last } else { cut(&last, limit) });
    lines
}

/// `parts` joined by ` · ` in lines of `room` cells (`rest` from the second),
/// broken between parts, at most `WRAP_ROWS`: the last ends in `+N more` when
/// there is more.
fn list_lines(parts: &[&str], room: i64, rest: i64) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut shown = 0;
    for part in parts {
        let fits = lines.last().is_some_and(|last| {
            let at = lines.len() - 1;
            (text_width(last) + 3 + text_width(part)) as i64 <= if at > 0 { rest } else { room }
        });
        if fits {
            let last = lines.last_mut().unwrap();
            last.push_str(" · ");
            last.push_str(part);
        } else if lines.len() < WRAP_ROWS {
            lines.push(part.to_string());
        } else {
            break;
        }
        shown += 1;
    }
    if shown < parts.len()
        && let Some(at) = lines.len().checked_sub(1)
    {
        // Make room for the count on the last line, giving up its last parts.
        let limit = if at > 0 { rest } else { room };
        let mut left = parts.len() - shown;
        while text_width(&format!("{} · +{left} more", lines[at])) as i64 > limit && lines[at].contains(" · ") {
            let cut_at = lines[at].rfind(" · ").unwrap_or(0);
            lines[at].truncate(cut_at);
            left += 1;
        }
        lines[at].push_str(&format!(" · +{left} more"));
    }
    lines
}

/// One line for items left out of the window: `✓ 4 done`, `· 3 pending`.
fn folded(items: &[ItemView]) -> Line {
    let marks = [
        (ItemStatus::Done, Seg::new("✓").hex(GREEN)),
        (ItemStatus::Skipped, Seg::new("↷").dim()),
        (ItemStatus::Failed, Seg::new("✗").hex(RED)),
        (ItemStatus::Pending, Seg::new("·").dim()),
    ];
    let mut line = vec![Seg::new("     ")];
    for (state, mark) in marks {
        let n = items.iter().filter(|it| it.state == state).count();
        if n > 0 {
            line.push(Seg::new(if line.len() > 1 { "  " } else { "" }));
            line.push(mark);
            line.push(Seg::new(format!(" {n} {}", state.as_str())).dim_if(state == ItemStatus::Pending));
        }
    }
    line
}

/// Each stage's lines in the checklist: its mark, name and summary, list or
/// progress, a long summary or list wrapped under itself.
fn stage_heads(s: &LiveState, width: usize, now_ms: f64, color: bool, attribute_summary: bool) -> Vec<Vec<String>> {
    let edge = width.min(72) as i64;
    let name_col = s.stages.iter().map(|st| st.name.as_str().len()).max().unwrap_or(0) + 3;
    let body_col = 3 + name_col;
    let plan = stretches(s, now_ms).all;
    s.stages
        .iter()
        .map(|st| {
            let items = items_of(s, st.name);
            let failed = items.iter().any(|it| it.state == ItemStatus::Failed);
            let mark = if failed {
                Seg::new("✗").hex(RED)
            } else {
                match st.state {
                    StageStatus::Done => Seg::new("✓").hex(GREEN),
                    StageStatus::Running => Seg::new(turn(now_ms)).hex(color_of(st.name, 0.0)),
                    StageStatus::Pending => Seg::new("·").dim(),
                }
            };
            let name = stage_look(st.name)
                .with_text(pad_end_utf16(st.name.as_str(), name_col))
                .dim_if(st.state == StageStatus::Pending);
            let mut body: Vec<Line>;
            let mut right: Line = Vec::new();
            if st.state == StageStatus::Running {
                let mut bar: Line = Vec::new();
                if items.is_empty() {
                    bar.push(Seg::new(spinner(now_ms)).hex(color_of(st.name, 0.0)));
                } else {
                    let finished = items.iter().filter(|it| finished_item(it)).count();
                    // The running item's place; for parallel fetches running at
                    // once (FR-014), how many finished. Other stages keep 0.1.2's
                    // place even when several items run (a `continue` replays
                    // steps that way).
                    let running = items.iter().filter(|it| it.state == ItemStatus::Running).count();
                    let active = items
                        .iter()
                        .position(|it| it.state == ItemStatus::Running)
                        .filter(|_| st.name != Stage::Fetch || running < 2);
                    let filled = js_round(finished as f64 / items.len() as f64 * 16.0);
                    for c in 0..16 {
                        bar.push(if c < filled {
                            Seg::new("█").hex(color_of(st.name, c as f64 / 15.0))
                        } else {
                            Seg::new("░").dim()
                        });
                    }
                    bar.push(Seg::new(format!(
                        " {}/{}",
                        active.map_or(finished, |a| a + 1),
                        items.len()
                    )));
                }
                body = vec![bar];
                if attribute_summary
                    && st.name == Stage::Attribute
                    && let Some(summary) = st.summary.as_deref()
                {
                    body.push(vec![Seg::new(summary.to_string()).dim()]);
                }
                right = vec![Seg::new(clock(stage_ms(st, now_ms))).dim()];
            } else {
                if st.state == StageStatus::Done {
                    right = vec![Seg::new(clock(st.ms as f64)).dim()];
                } else {
                    let left = plan.iter().find(|x| x.stage == st.name).map_or(0.0, |x| x.left_ms);
                    if left > 0.0 {
                        right = vec![Seg::new(format!("~{}", clock(left))).dim()];
                    }
                }
                // A long summary or list wraps under itself: its first line clear of
                // the time on the right, the others as wide as the terminal.
                let room = if right.is_empty() {
                    width as i64
                } else {
                    edge - width_of(&right) as i64 - 2
                } - body_col as i64;
                let rest = width as i64 - body_col as i64;
                body = if st.state == StageStatus::Done {
                    wrap_up_to(
                        &summary_line(st.name, st.summary.as_deref().unwrap_or_default()),
                        room,
                        rest,
                        WRAP_ROWS,
                    )
                } else {
                    let ids: Vec<&str> = items.iter().map(|it| it.id.as_str()).collect();
                    list_lines(&ids, room, rest)
                        .into_iter()
                        .map(|text| vec![Seg::new(text).dim()])
                        .collect()
                };
                if body.is_empty() {
                    body = vec![Vec::new()];
                }
            }
            let mut head = vec![Seg::new(" "), mark, Seg::new(" "), name];
            head.extend(body[0].iter().cloned());
            let mut out = vec![draw(&spread(head, right, edge), width, color, false)];
            for line in &body[1..] {
                let mut l = vec![Seg::new(" ".repeat(body_col))];
                l.extend(line.iter().cloned());
                out.push(draw(&l, width, color, false));
            }
            out
        })
        .collect()
}

/// The checklist: each stage's `heads`, the running stage's items under it, in
/// at most `item_rows` lines. An item's text wraps under itself.
fn checklist(
    s: &LiveState,
    width: usize,
    now_ms: f64,
    color: bool,
    item_rows: i64,
    heads: &[Vec<String>],
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for (i, st) in s.stages.iter().enumerate() {
        lines.extend(heads[i].iter().cloned());
        if st.state != StageStatus::Running {
            continue;
        }
        let items = items_of(s, st.name);
        let id_col = (items.iter().map(|it| text_width(&it.id)).max().unwrap_or(0) + 3)
            .min(8.max((width as f64 * 0.4).floor() as usize));
        let rest_col = 7 + id_col;
        let item_lines: Vec<Vec<String>> = items
            .iter()
            .map(|it| {
                let id = cut(&[Seg::new(it.id.clone())], id_col as i64 - 1)
                    .first()
                    .map(|s| s.text.clone())
                    .unwrap_or_default();
                // An item with a harness call running is active even after it ended:
                // a failed acceptance check gets its fix after its end.
                let band = it.state == ItemStatus::Running || it.harness.is_some();
                let mut id_seg = Seg::new(id.clone())
                    .url(s.links.get(&it.id).cloned())
                    .dim_if(it.state == ItemStatus::Pending);
                // Its kind's color, as `list` shows it (spec 013, FR-020).
                if let Some(tone) = s.tones.get(&it.id) {
                    id_seg = id_seg.tone(*tone);
                }
                if band {
                    id_seg = id_seg.bold();
                }
                let id_width = text_width(&id);
                let lead = vec![
                    Seg::new("     "),
                    item_mark(st.name, it, now_ms),
                    Seg::new(" "),
                    id_seg,
                    Seg::new(" ".repeat(1.max(id_col.saturating_sub(id_width)))),
                ];
                if it.state == ItemStatus::Pending {
                    return vec![draw(&lead[..4], width, color, false)];
                }
                let text = if band {
                    active_item(s, st.name, it, now_ms)
                } else {
                    outcome(it, s.rebase_run)
                };
                let room = width as i64 - rest_col as i64;
                let rest = wrap_up_to(&text, room, room, WRAP_ROWS);
                let mut first = lead;
                first.extend(rest.first().cloned().unwrap_or_default());
                let mut out = vec![draw(&first, width, color, band)];
                for line in rest.iter().skip(1) {
                    let mut l = vec![Seg::new(" ".repeat(rest_col))];
                    l.extend(line.iter().cloned());
                    out.push(draw(&l, width, color, band));
                }
                out
            })
            .collect();
        let heights: Vec<usize> = item_lines.iter().map(Vec::len).collect();
        let (from, to) = window_of(items, &heights, item_rows);
        let folds = i64::from(from > 0) + i64::from(to < items.len());
        let mut shown: Vec<Vec<String>> = item_lines[from..to].to_vec();
        // A window of the running item alone that is still too tall loses that item's last lines.
        if shown.len() == 1 {
            let keep = (item_rows - folds).max(1) as usize;
            shown[0].truncate(keep);
        }
        // With not even room for the item and its fold lines, the item outranks
        // the folds, so the frame keeps fitting and the footer still shows.
        let skip_folds = item_rows < shown.iter().map(Vec::len).sum::<usize>() as i64 + folds;
        if from > 0 && !skip_folds {
            lines.push(draw(&folded(&items[..from]), width, color, false));
        }
        for l in shown {
            let keep = if skip_folds { item_rows.max(1) as usize } else { l.len() };
            lines.extend(l.into_iter().take(keep));
        }
        if to < items.len() && !skip_folds {
            lines.push(draw(&folded(&items[to..]), width, color, false));
        }
    }
    lines
}

fn why_words(why: RetryWhy) -> &'static str {
    match why {
        RetryWhy::Flaky => "flaky",
        RetryWhy::Harness => "rejected",
        RetryWhy::Upstream => "on plain upstream",
    }
}

/// The footer: harness calls and tokens, retries.
fn footer(s: &LiveState, width: usize, color: bool) -> Vec<String> {
    let h = &s.harness;
    let mut calls: Line = if h.calls > 0 {
        let mut c = vec![Seg::new(plural(h.calls as usize, "call", "calls"))];
        if h.running > 0 {
            c.push(Seg::new(format!(" · {} running", h.running)));
        }
        c
    } else {
        vec![Seg::new("no calls yet").dim()]
    };
    let ended = h.calls.saturating_sub(h.running);
    if s.harness_kind.is_some() && ended > 0 {
        let known = ended > h.unknown;
        let unknown = if h.unknown > 0 { "+?" } else { "" };
        calls.push(Seg::new(if known {
            format!(
                " · {}{unknown} tokens (in {} / out {})",
                tokens(h.input + h.output),
                tokens(h.input),
                tokens(h.output)
            )
        } else {
            " · ? tokens".to_string()
        }));
    }
    let retries: Line = if s.retries > 0 {
        let mut r = vec![Seg::new(s.retries.to_string()).hex(AMBER)];
        for why in [RetryWhy::Flaky, RetryWhy::Harness, RetryWhy::Upstream] {
            let n = s.retries_by.get(why);
            if n > 0 {
                r.push(Seg::new(format!(" · {n} {}", why_words(why))).dim());
            }
        }
        r
    } else {
        vec![Seg::new("none yet").dim()]
    };
    let mut harness = vec![Seg::new(" "), Seg::new("✦").hex(VIOLET), Seg::new(" harness  ")];
    harness.extend(calls);
    let mut retried = vec![Seg::new(" "), Seg::new("↻").hex(AMBER), Seg::new(" retries  ")];
    retried.extend(retries);
    vec![draw(&harness, width, color, false), draw(&retried, width, color, false)]
}

fn title_seg() -> Seg {
    Seg {
        text: "debaser".into(),
        grad: Some(term::TITLE_GRADIENT),
        ..Seg::default()
    }
}

/// The header: command, branch, upstream and its new commits.
fn header(s: &LiveState, width: usize, color: bool) -> String {
    let mut line = vec![title_seg()];
    if let Some(command) = s.command {
        line.push(Seg::new(format!(" {}", command.as_str())).tone(Tone::Bold));
    }
    if !s.branch.is_empty() {
        line.push(Seg::new(" · ").dim());
        line.push(Seg::new(s.branch.clone()));
    }
    if !s.upstream.name.is_empty() {
        line.push(Seg::new(" · ").dim());
        line.push(Seg::new(format!("{} @ ", s.upstream.name)));
        let tip: String = s.upstream.tip.chars().take(7).collect();
        line.push(Seg::new(tip).tone(Tone::Cyan));
        if s.upstream.new_commits > 0 {
            line.push(Seg::new(format!(" (+{})", s.upstream.new_commits)).dim());
        }
    }
    draw(&line, width, color, false)
}

/// How a [`frame`] is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameOpts {
    pub width: usize,
    pub now_ms: u64,
    pub color: bool,
    pub verbose: bool,
    /// At most this many lines; `None` for no limit.
    pub rows: Option<usize>,
}

/// The live region while the run goes on, in at most `rows` lines when given.
/// Header, timeline, running stages and footer stay visible; completed stage
/// heads fold before the blank lines, activity and running items give way.
pub fn frame(s: &LiveState, o: &FrameOpts) -> Vec<String> {
    let width = o.width;
    let now_ms = o.now_ms as f64;
    let color = o.color;
    let t = timeline(s, width, color, Some(o.now_ms));
    let mut times = vec![t.now];
    times.extend(t.last);
    times.push(t.legend);
    // The activity takes up to two lines, the second under the first.
    let activity: Vec<String> = match s.activity.as_deref() {
        Some(a) if !o.verbose && !a.is_empty() => {
            let room = width as i64 - 3;
            wrap_up_to(&[Seg::new(a).dim()], room, room, 2)
                .into_iter()
                .enumerate()
                .map(|(i, line)| {
                    let mut l = vec![Seg::new(if i > 0 { "   " } else { " ▏ " }).dim()];
                    l.extend(line);
                    draw(&l, width, color, false)
                })
                .collect()
        }
        _ => Vec::new(),
    };
    // JavaScript's `Infinity` without a limit.
    let rows: i64 = o.rows.map_or(i64::MAX / 4, |r| r.max(1) as i64);
    let items: usize = s
        .stages
        .iter()
        .filter(|st| st.state == StageStatus::Running)
        .map(|st| items_of(s, st.name).len())
        .sum();
    let static_rows = (1 + times.len() + 2) as i64;
    let required_item_rows = if items > 0 { 1 } else { 0 };
    let mut hidden: Vec<bool> = vec![false; s.stages.len()];
    let mut heads = stage_heads(s, width, now_ms, color, false);
    let mut stage_rows = heads.iter().map(Vec::len).sum::<usize>() as i64;
    let has_attribute = s.stages.iter().any(|stage| stage.name == Stage::Attribute);
    while has_attribute && static_rows + stage_rows + required_item_rows > rows {
        let Some((index, _)) = s
            .stages
            .iter()
            .enumerate()
            .find(|(index, stage)| stage.state == StageStatus::Done && !heads[*index].is_empty())
        else {
            break;
        };
        hidden[index] = true;
        stage_rows -= heads[index].len() as i64;
        heads[index].clear();
    }
    let base_fixed = static_rows + stage_rows;
    let show_attribute_summary = base_fixed + 1 + required_item_rows <= rows;
    if show_attribute_summary {
        heads = stage_heads(s, width, now_ms, color, true);
        for (index, is_hidden) in hidden.iter().enumerate() {
            if *is_hidden {
                heads[index].clear();
            }
        }
    }
    let fixed = (1 + times.len() + heads.iter().map(Vec::len).sum::<usize>() + 2) as i64;
    // The items want at least a line before, the running one and one after.
    let fits = |extra: i64| fixed + extra + items.min(3) as i64 <= rows;
    let gaps = fits(3 + activity.len() as i64);
    let shown_activity = if fits(if gaps { 3 } else { 0 } + activity.len() as i64) {
        activity
    } else {
        Vec::new()
    };
    let gap: Vec<String> = if gaps { vec![String::new()] } else { Vec::new() };
    let item_rows = (rows - fixed - gap.len() as i64 * 3 - shown_activity.len() as i64).max(1);
    let mut out = vec![header(s, width, color)];
    out.extend(gap.iter().cloned());
    out.extend(times);
    out.extend(gap.iter().cloned());
    out.extend(checklist(s, width, now_ms, color, item_rows, &heads));
    out.extend(gap.iter().cloned());
    out.extend(footer(s, width, color));
    out.extend(shown_activity);
    out
}

/// A stage's time from its state alone: a stage still running when the run
/// ended counts up to its last item's end.
fn stage_time(s: &LiveState, st: &StageView) -> f64 {
    let Some(started) = st.started_ms else {
        return st.ms as f64;
    };
    let items = items_of(s, st.name);
    let replayed: u64 = items
        .iter()
        .filter(|it| it.started_ms.is_none())
        .filter_map(|it| it.ms)
        .sum();
    let last_end = items
        .iter()
        .filter_map(|it| Some(it.started_ms? + it.ms?))
        .fold(started, u64::max);
    (st.ms + replayed + (last_end - started)) as f64
}

const OUTCOME_GROUPS: [(&str, &[&str], &str); 5] = [
    ("merged", &["merged"], "#9ece6a"),
    ("replayed", &["replayed"], "#7dcfff"),
    ("agent-resolved", &["agent-resolved"], VIOLET),
    ("user-resolved", &["user-resolved"], "#7aa2f7"),
    ("skipped", &["skipped-merged", "already-contained"], GRAY),
];

/// A rebase stage's outcomes in the card's branch line, worst news last; an
/// older copy that was not moved is no warning, a divergence is (spec 011).
const BRANCH_OUTCOMES: [(&str, &str, &str); 6] = [
    ("rebased", "rebased", GREEN),
    ("current", "current", GRAY),
    ("older copies", "older-copy", GRAY),
    ("not rebased", "not-rebased", RED),
    ("left alone", "left-alone", AMBER),
    ("diverged", "diverged", AMBER),
];

fn report_url(path: &str) -> Option<String> {
    path.starts_with('/').then(|| file_url(path))
}

/// A details line whose text is a command (`  push: debaser push <b>`,
/// `  retry: ...`) or a command of a block (indented 8, nothing else is):
/// one line the terminal may soft-wrap, never broken by debaser (spec 011,
/// FR-013; spec 013, FR-008).
fn is_command_line(line: &str) -> bool {
    (line.starts_with("        ") && !line[8..].starts_with(' '))
        || line.starts_with("  push: ")
        || line.starts_with("  retry: ")
}

/// The short ending after the card's counts (spec 013, contracts/cli.md
/// "The short ending"): what needs the user, bold under a header in the color
/// of its most severe item, each command on one unwrapped line; what was done
/// for them, dim; and where the details are.
fn ending_lines(ending: &Ending, report: Option<&str>, width: usize, color: bool) -> Vec<String> {
    let room = width as i64;
    let mut out: Vec<String> = Vec::new();
    if let Some(worst) = ending.worst() {
        let (mark, hex) = match worst {
            Severity::Failure => ("✗", RED),
            Severity::Look => ("!", AMBER),
        };
        out.extend(drawn(
            &wrap(
                &[Seg::new(" "), Seg::new(format!("{mark} needs you")).hex(hex).bold()],
                room,
                3,
                room,
            ),
            color,
        ));
        for need in &ending.needs {
            let (mark, hex) = match need.severity {
                Severity::Failure => ("✗", RED),
                Severity::Look => ("!", AMBER),
            };
            let mut line = vec![Seg::new("   "), Seg::new(mark).hex(hex), Seg::new(" ")];
            line.extend(styled(&need.text));
            out.extend(drawn(&wrap(&line, room, 5, room), color));
            for l in &need.lines {
                let mut line = vec![Seg::new("       ")];
                if let Some(label) = &l.label {
                    line.extend(styled(label));
                    line.push(Seg::new(": "));
                }
                line.push(Seg::new(l.command.clone()));
                out.extend(drawn(&[cleaned(&line)], color));
            }
        }
    }
    if !ending.done.is_empty() {
        out.extend(drawn(
            &wrap(
                &[Seg::new(" "), Seg::new("✓").hex(GREEN), Seg::new(" done for you").dim()],
                room,
                3,
                room,
            ),
            color,
        ));
        for done in &ending.done {
            let mut line = vec![Seg::new("   ")];
            line.extend(styled(done).into_iter().map(Seg::dim));
            out.extend(drawn(&wrap(&line, room, 3, room), color));
        }
    }
    let report = Some(ending.report.as_str()).filter(|r| !r.is_empty()).or(report);
    let mut details = vec![Seg::new(" details   ").dim()];
    if let Some(report) = report {
        details.push(Seg::new(report).url(report_url(report)));
    }
    if ending.handoffs > 0 {
        details.push(
            Seg::new(format!(
                "  · {}",
                plural(ending.handoffs as usize, "handoff", "handoffs")
            ))
            .dim(),
        );
    }
    details.push(Seg::new("  · or run with --verbose").dim());
    out.extend(drawn(&wrap(&details, room, 4, room), color));
    out
}

/// The card that replaces the live region when the run ends; nothing before that.
pub fn card(s: &LiveState, width: usize, color: bool) -> Vec<String> {
    let Some(e) = &s.ended else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let plain_lines = |out: &mut Vec<String>, line: Line, indent: i64| {
        out.extend(drawn(&wrap(&line, width as i64, indent, width as i64), color));
    };
    let stop = e.stop.as_deref();
    // A run that ends ends in its short ending (spec 013); a stop keeps its layout.
    let ending = e.ending.as_ref().filter(|_| stop.is_none());
    // In a stop's card, paths in the item and try rows are never broken either (FR-007).
    let item_lines = |out: &mut Vec<String>, line: Line, indent: i64| {
        let wrapped = match stop {
            Some(_) => wrap_prose(&line, width as i64, indent, width as i64),
            None => wrap(&line, width as i64, indent, width as i64),
        };
        out.extend(drawn(&wrapped, color));
    };
    let failed: Vec<(&StageView, &ItemView)> = s
        .stages
        .iter()
        .flat_map(|st| {
            items_of(s, st.name)
                .iter()
                .filter(|it| it.state == ItemStatus::Failed)
                .map(move |it| (st, it))
        })
        .collect();
    let total: f64 = s.stages.iter().fold(0.0, |n, st| n + stage_time(s, st));
    if !e.ok && !failed.is_empty() {
        let (st, it) = failed[0];
        let items = items_of(s, st.name);
        let at = if items.len() > 1 {
            let index = items.iter().position(|i| std::ptr::eq(i, it)).unwrap_or(0);
            format!(" {}/{}", index + 1, items.len())
        } else {
            String::new()
        };
        let headline = e
            .headline
            .strip_prefix("stopped: ")
            .or_else(|| e.headline.strip_prefix("stopped "))
            .unwrap_or(&e.headline);
        let head = vec![
            Seg::new("✗").hex(RED),
            Seg::new(format!(" stopped after {} at {}{at}: ", clock(total), st.name.as_str())).tone(Tone::Bold),
            Seg::new(headline),
        ];
        match stop {
            Some(_) => out.extend(drawn(&wrap_prose(&head, width as i64, 4, width as i64), color)),
            None => plain_lines(&mut out, head, 4),
        }
        for (_, f) in &failed {
            let mut parts: Vec<String> = Vec::new();
            if !f.files.is_empty() {
                parts.push(f.files.join(", "));
            }
            if !f.tries.is_empty() {
                parts.push(plural(f.tries.len(), "try", "tries"));
            }
            if let Some(t) = f.tokens {
                parts.push(format!("{} tok", tokens(t.input + t.output)));
            }
            if f.tries.is_empty()
                && let Some(d) = f.detail.as_deref().filter(|d| !d.is_empty())
                && !stop.is_some_and(|v| repeats_stop(v, d))
            {
                parts.push(d.to_string());
            }
            item_lines(
                &mut out,
                vec![
                    Seg::new(" "),
                    Seg::new(f.id.clone()).url(s.links.get(&f.id).cloned()).tone(Tone::Bold),
                    Seg::new(if parts.is_empty() {
                        String::new()
                    } else {
                        format!("  {}", parts.join(" · "))
                    }),
                ],
                4,
            );
            for t in &f.tries {
                // A try that failed the way the stop's cause says shows only its short name (FR-006).
                let tried = stop.and_then(|v| v.tried.as_ref());
                let reason = match t.reason.as_deref() {
                    Some(r) if tried.is_some_and(|tr| tr.reason == r) => {
                        format!(" {}", tried.map_or("", |tr| tr.short.as_str()))
                    }
                    Some(r) if !r.is_empty() => format!(" {r}"),
                    _ => String::new(),
                };
                item_lines(
                    &mut out,
                    vec![
                        Seg::new(format!("   try {} ", t.attempt)),
                        if t.ok {
                            Seg::new("✓").hex(GREEN)
                        } else {
                            Seg::new("✗").hex(RED)
                        },
                        Seg::new(reason),
                    ],
                    9,
                );
            }
        }
    } else {
        let partial = e.ok && problems(s);
        // Like with like: both runs' active times. The stage clocks hold harness
        // calls that history's merge items leave out.
        let last = s.estimate.last.as_ref().or(s.base.last.as_ref());
        let active = e.active_ms.filter(|ms| *ms > 0);
        let took = active.map_or(total, |ms| ms as f64);
        let mut compare: Line = Vec::new();
        if e.ok
            && let Some(active) = active
            && let Some(last_ms) = last.map(|l| l.active_ms).filter(|ms| *ms > 0)
        {
            let d = last_ms as f64 - active as f64;
            compare.push(if d >= 0.0 {
                Seg::new(format!("  ▲ {} faster", clock(d))).hex(GREEN)
            } else {
                Seg::new(format!("  ▼ {} slower", clock(-d))).hex(AMBER)
            });
        }
        let mut head = vec![
            if partial {
                Seg::new("◐").hex(AMBER)
            } else if e.ok {
                Seg::new("✓").hex(GREEN)
            } else {
                Seg::new("✗").hex(RED)
            },
            Seg::new(format!(
                " {}{}",
                e.headline,
                if partial { ", with problems" } else { "" }
            ))
            .tone(Tone::Bold),
            Seg::new(format!(" in {}", clock(took))),
        ];
        head.extend(compare);
        plain_lines(&mut out, head, 4);
        let ran: Vec<&StageView> = s.stages.iter().filter(|st| st.state != StageStatus::Pending).collect();
        let room = width.min(80) as i64 - 1 - 2 * ran.len() as i64;
        if total > 0.0 && room > 0 {
            let mut bar = vec![Seg::new(" ")];
            for st in &ran {
                let cells = js_round(stage_time(s, st) / total * room as f64).max(1);
                bar.push(Seg::new("▕").dim());
                for c in 0..cells {
                    bar.push(Seg::new("█").hex(color_of(st.name, c as f64 / (cells - 1).max(1) as f64)));
                }
                bar.push(Seg::new("▏").dim());
            }
            out.push(draw(&bar, width, color, false));
        }
        if !ran.is_empty() {
            let mut times = vec![Seg::new(" ")];
            for (i, st) in ran.iter().enumerate() {
                if i > 0 {
                    times.push(Seg::new(" · ").dim());
                }
                times.push(stage_look(st.name).with_text(st.name.as_str()));
                times.push(Seg::new(format!(" {}", clock(stage_time(s, st)))));
            }
            out.push(draw(&times, width, color, false));
        }
        let merged = items_of(s, Stage::Merge);
        let groups: Vec<(&str, &str, usize)> = OUTCOME_GROUPS
            .iter()
            .map(|(label, outcomes, hex)| {
                let n = merged
                    .iter()
                    .filter(|it| it.outcome.as_deref().is_some_and(|o| outcomes.contains(&o)))
                    .count();
                (*label, *hex, n)
            })
            .filter(|g| g.2 > 0)
            .collect();
        let branches = items_of(s, Stage::Rebase);
        let branch_groups: Vec<(&str, &str, usize)> = BRANCH_OUTCOMES
            .iter()
            .map(|(label, outcome, hex)| {
                let n = branches
                    .iter()
                    .filter(|it| it.outcome.as_deref() == Some(*outcome))
                    .count();
                (*label, *hex, n)
            })
            .filter(|g| g.2 > 0)
            .collect();
        let group_line = |lead: &str, groups: &[(&str, &str, usize)]| {
            let mut line = vec![Seg::new(lead)];
            for (i, (label, hex, n)) in groups.iter().enumerate() {
                line.push(Seg::new(if i > 0 { "  " } else { "" }));
                line.push(Seg::new("■".repeat((*n).min(10))).hex(*hex));
                let label = if *n == 1 && *label == "older copies" {
                    "older copy"
                } else {
                    label
                };
                line.push(Seg::new(format!(" {n} {label}")));
            }
            draw(&line, width, color, false)
        };
        if !branch_groups.is_empty() {
            out.push(group_line(" branches  ", &branch_groups));
        }
        if !groups.is_empty() {
            out.push(group_line(" patches   ", &groups));
        }
        let used: Vec<&ItemView> = s
            .stages
            .iter()
            .flat_map(|st| items_of(s, st.name).iter().filter(|it| it.tokens.is_some()))
            .collect();
        let sum = s.harness.input + s.harness.output;
        if s.harness_kind.is_some() && (sum != 0.0 || !used.is_empty()) {
            let mut line = vec![
                Seg::new(" "),
                Seg::new("✦").hex(VIOLET),
                Seg::new(format!(" tokens  {}", tokens(sum))),
            ];
            for (i, it) in used.iter().enumerate() {
                let t = it.tokens.unwrap_or_default();
                line.push(Seg::new(if i > 0 { " · " } else { "  " }).dim_if(i > 0));
                line.push(Seg::new(it.id.clone()).url(s.links.get(&it.id).cloned()));
                line.push(Seg::new(format!(" {}", tokens(t.input + t.output))));
            }
            out.push(draw(&line, width, color, false));
        }
        for st in &s.stages {
            for it in items_of(s, st.name) {
                // A short ending counts the flaky checks (spec 013, FR-007).
                for r in it
                    .retries
                    .iter()
                    .filter(|r| ending.is_none() || r.why != RetryWhy::Flaky)
                {
                    // A verify item is its step; any other (a branch, a patch) names what the retry was for.
                    let who = if st.name == Stage::Verify {
                        String::new()
                    } else {
                        format!("{}: ", it.id)
                    };
                    let text = match r.why {
                        RetryWhy::Flaky => format!(
                            "{who}{}{}",
                            r.detail,
                            if it.state == ItemStatus::Done {
                                ", passed on retry: may be flaky"
                            } else {
                                ""
                            }
                        ),
                        RetryWhy::Harness => format!("{}: a try was rejected, {}", it.id, r.detail),
                        RetryWhy::Upstream => format!("{}, tried on plain upstream", r.detail),
                    };
                    out.push(draw(
                        &[
                            Seg::new(" "),
                            Seg::new("↻").hex(AMBER),
                            Seg::new(format!(" retried {text}")),
                        ],
                        width,
                        color,
                        false,
                    ));
                }
            }
        }
    }
    if let Some(ending) = ending {
        out.extend(ending_lines(ending, e.report.as_deref(), width, color));
        return out;
    }
    let shown: &[String] = match stop {
        // Lines ahead of the stop's own (warnings) come first, as they would in plain output.
        Some(v) => &e.lines[..e.lines.len().saturating_sub(v.plain_lines().len() - 1)],
        None => &e.lines,
    };
    for line in shown {
        // Names keep their color and link (spec 013, research R11).
        if is_command_line(line) {
            out.extend(drawn(&[cleaned(&styled(line))], color));
        } else {
            plain_lines(&mut out, styled(line), 4);
        }
    }
    if let Some(v) = stop {
        out.extend(stop_card_lines(v, width, color));
    }
    let names_report = |report: &str| {
        shown.iter().any(|line| line.contains(report))
            || stop.is_some_and(|v| v.details.iter().any(|d| d.value.contains(report)))
    };
    if let Some(report) = e.report.as_deref().filter(|r| !r.is_empty())
        && !names_report(report)
    {
        let handoffs = match e.handoffs {
            Some(n) if n > 0 => format!("  · {}", plural(n as usize, "handoff", "handoffs")),
            _ => String::new(),
        };
        plain_lines(
            &mut out,
            vec![
                Seg::new(" report    ").dim(),
                Seg::new(report).url(report_url(report)),
                Seg::new(handoffs).dim(),
            ],
            4,
        );
    }
    out
}

/// Whether an item's detail says again what the stop says.
fn repeats_stop(view: &StopView, detail: &str) -> bool {
    view.headline.contains(detail)
        || detail.contains(&view.headline)
        || view
            .cause
            .as_deref()
            .is_some_and(|c| detail.contains(c) || c.contains(detail))
}

/// A stop's lines below its headline in the end card (contracts/stop-layout.md
/// "End card"): the plain layout's rows, labels dim and paths linked. Prose
/// wraps at spaces; a command or path is one line the terminal may soft-wrap,
/// never broken by debaser (FR-007).
pub fn stop_card_lines(view: &StopView, width: usize, color: bool) -> Vec<String> {
    let room = width as i64;
    let mut out = Vec::new();
    for row in view.rows() {
        match row {
            Row::Blank => out.push(String::new()),
            Row::Text(text) => out.extend(drawn(
                &wrap_prose(&[Seg::new(format!("  {text}"))], room, 4, room),
                color,
            )),
            // It ends in a command: one line, like the commands.
            Row::Undo(text) => out.extend(drawn(&[cleaned(&[Seg::new(format!("  {text}"))])], color)),
            Row::Command { run, pad, why } => {
                let mut line = vec![Seg::new(format!("    {run}"))];
                if let Some(why) = why {
                    line.push(Seg::new(format!("{}{why}", " ".repeat(pad))));
                }
                out.extend(drawn(&[cleaned(&line)], color));
            }
            Row::Detail { label, pad, detail } => {
                let url = detail.is_path().then(|| file_url(&detail.value));
                let count = detail.text()[detail.value.len()..].to_string();
                let line = vec![
                    Seg::new("  "),
                    Seg::new(label).dim(),
                    Seg::new(" ".repeat(pad)),
                    Seg::new(detail.value.clone()).url(url),
                    Seg::new(count),
                ];
                out.extend(drawn(&[cleaned(&line)], color));
            }
        }
    }
    out
}

/// Whether a run that ended well left work undone: an own branch that couldn't
/// be rebased, or, when rebasing was the whole run, one it left alone or that
/// diverged; an older copy that was not moved never is (spec 011, FR-018).
pub fn problems(s: &LiveState) -> bool {
    let outcomes: Vec<Option<&str>> = items_of(s, Stage::Rebase)
        .iter()
        .map(|it| it.outcome.as_deref())
        .collect();
    outcomes.contains(&Some("not-rebased"))
        || (s.rebase_run && (outcomes.contains(&Some("left-alone")) || outcomes.contains(&Some("diverged"))))
}

const DETAIL_LABELS: [&str; 8] = ["report", "handoff", "push", "note", "warning", "log", "stopped", "next"];

/// A detail line of an outcome (`  report: path`) as its label and text:
/// 0.1.2's `/^\s*(report|…|next)\s*:\s(.*)$/`.
fn detail_line(line: &str) -> Option<(&'static str, &str)> {
    let rest = js_trim_start(line);
    let label = DETAIL_LABELS.iter().find(|l| rest.starts_with(**l))?;
    let after = js_trim_start(&rest[label.len()..]);
    let after = after.strip_prefix(':')?;
    let mut chars = after.chars();
    let space = chars.next().filter(|c| js_space(*c))?;
    let text = &after[space.len_utf8()..];
    // `.` stops at line terminators, and `$` needs the end of the line.
    if text.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    Some((label, text))
}

/// An outcome without a run to show (an error, a refusal, a rollback).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutcomeEnd<'a> {
    pub ok: bool,
    pub headline: &'a str,
    pub lines: &'a [String],
    pub report: Option<&'a str>,
}

/// How an [`outcome_card`] is drawn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutcomeOpts<'a> {
    pub width: usize,
    pub color: bool,
    pub command: Option<&'a str>,
    pub took_ms: Option<u64>,
}

/// An outcome without a run to show (an error, a refusal, a rollback) as a
/// card: a ✓ or ✗ headline, then its lines with their labels lined up.
pub fn outcome_card(e: &OutcomeEnd, o: &OutcomeOpts) -> Vec<String> {
    let width = o.width as i64;
    let mut details: Vec<(Option<&str>, String)> = e
        .lines
        .iter()
        .map(|line| match detail_line(line) {
            Some((label, text)) => (Some(label), text.to_string()),
            None => (None, js_trim(line).to_string()),
        })
        .collect();
    if let Some(report) = e.report.filter(|r| !r.is_empty())
        && !e.lines.iter().any(|line| line.contains(report))
    {
        details.push((Some("report"), report.to_string()));
    }
    let label_col = details.iter().map(|(l, _)| l.map_or(0, str::len)).max().unwrap_or(0);
    let mut head = vec![
        if e.ok {
            Seg::new("✓").hex(GREEN)
        } else {
            Seg::new("✗").hex(RED)
        },
        Seg::new(" "),
    ];
    if !e.ok
        && let Some(command) = o.command.filter(|c| !c.is_empty())
    {
        head.push(title_seg());
        head.push(Seg::new(format!(" {command}: ")).tone(Tone::Bold));
    }
    head.push(Seg::new(e.headline).tone(Tone::Bold));
    if let Some(took) = o.took_ms.filter(|t| *t > 0) {
        head.push(Seg::new(format!(" in {}", clock(took as f64))));
    }
    let mut out = drawn(&wrap(&head, width, 2, width), o.color);
    for (label, text) in details {
        if text.is_empty() {
            continue;
        }
        let (line, indent) = match label {
            Some(label) => {
                let padded = pad_end_utf16(label, label_col);
                let url = if matches!(label, "report" | "handoff" | "log") {
                    report_url(&text)
                } else {
                    None
                };
                let mut line = vec![
                    Seg::new("   "),
                    if label == "warning" {
                        Seg::new(padded).hex(AMBER)
                    } else {
                        Seg::new(padded).dim()
                    },
                    Seg::new("  "),
                ];
                match url {
                    Some(url) => line.push(Seg::new(text).url(Some(url))),
                    // Names keep their color and link (spec 013, research R11).
                    None => line.extend(styled(&text)),
                }
                (line, 5 + label_col as i64)
            }
            None => {
                let mut line = vec![Seg::new("   ")];
                line.extend(styled(&text));
                (line, 3)
            }
        };
        out.extend(drawn(&wrap(&line, width, indent, width), o.color));
    }
    out
}

/// A task's state in a short command's checklist (the one `Context::task` reports).
pub use crate::core::context::TaskState;

/// A task of a short command (rollback) and how it went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskLine {
    pub id: String,
    pub state: TaskState,
    pub detail: String,
    pub started_ms: u64,
    pub ms: Option<u64>,
    /// How far a running task is: `done` of `total` steps.
    pub meter: Option<(usize, usize)>,
}

fn task_color(id: &str) -> String {
    match id {
        "undo" | "upstream" => term::stage_color(Stage::Rebase),
        "artifact" => term::stage_color(Stage::AfterBuild),
        "install" | "verify" => term::stage_color(Stage::Verify),
        "github" | "fetch" => term::stage_color(Stage::Fetch),
        "pairs" => term::stage_color(Stage::Merge),
        _ => VIOLET,
    }
    .to_string()
}

/// Cells in a running task's meter.
const METER_CELLS: usize = 16;

/// A running task's meter: a bar in the task's color, filled in eighths, then `done/total`.
fn meter_segs(done: usize, total: usize, hex: &str) -> Vec<Seg> {
    let fill = if total == 0 {
        0.0
    } else {
        (done.min(total) as f64 / total as f64) * METER_CELLS as f64
    };
    let mut segs: Vec<Seg> = (0..METER_CELLS)
        .map(|c| {
            let part = js_round((fill - c as f64).clamp(0.0, 1.0) * 8.0);
            if part >= 8 {
                Seg::new("█").hex(hex.to_string())
            } else if part > 0 {
                Seg::new(EIGHTHS[(part - 1) as usize]).hex(hex.to_string())
            } else {
                Seg::new("░").hex(hex.to_string()).dim()
            }
        })
        .collect();
    segs.push(Seg::new(format!(" {done}/{total}")));
    segs.push(Seg::new("  "));
    segs
}

/// A short command's checklist: its title, then a line per task with its mark,
/// name, what it did and its time; the running one spins.
pub fn task_frame(
    command: &str,
    branch: Option<&str>,
    tasks: &[TaskLine],
    width: usize,
    now_ms: u64,
    color: bool,
) -> Vec<String> {
    let edge = width.min(72) as i64;
    let name_col = tasks.iter().map(|x| text_width(&x.id)).max().unwrap_or(0) + 3;
    let body_col = 3 + name_col;
    let mut head = vec![title_seg(), Seg::new(format!(" {command}")).tone(Tone::Bold)];
    if let Some(branch) = branch.filter(|b| !b.is_empty()) {
        head.push(Seg::new(" · ").dim());
        head.push(Seg::new(branch));
    }
    let mut lines = vec![draw(&head, width, color, false)];
    for x in tasks {
        let hex = task_color(&x.id);
        let mark = match x.state {
            TaskState::Running => Seg::new(spinner(now_ms as f64)).hex(hex.clone()),
            TaskState::Done => Seg::new("✓").hex(GREEN),
            TaskState::Failed => Seg::new("✗").hex(RED),
            TaskState::Skipped => Seg::new("↷").dim(),
        };
        let name = Seg::new(pad_end_utf16(&x.id, name_col))
            .hex(hex.clone())
            .dim_if(x.state == TaskState::Skipped);
        let took =
            x.ms.map_or((now_ms as f64 - x.started_ms as f64).max(0.0), |ms| ms as f64);
        let right = vec![Seg::new(clock(took)).dim()];
        let mut look = match (x.state, x.meter) {
            (TaskState::Running, Some((done, total))) => meter_segs(done, total, &hex),
            _ => Vec::new(),
        };
        look.push(match x.state {
            TaskState::Failed => Seg::new(x.detail.clone()).hex(RED),
            TaskState::Running | TaskState::Skipped => Seg::new(x.detail.clone()).dim(),
            TaskState::Done => Seg::new(x.detail.clone()),
        });
        let body = wrap_up_to(
            &look,
            edge - width_of(&right) as i64 - 2 - body_col as i64,
            width as i64 - body_col as i64,
            WRAP_ROWS,
        );
        let mut first = vec![Seg::new(" "), mark, Seg::new(" "), name];
        first.extend(body.first().cloned().unwrap_or_default());
        lines.push(draw(&spread(first, right, edge), width, color, false));
        for line in body.iter().skip(1) {
            let mut l = vec![Seg::new(" ".repeat(body_col))];
            l.extend(line.iter().cloned());
            lines.push(draw(&l, width, color, false));
        }
    }
    lines
}

/// The line that ends a build that installed its artifact: that it is done,
/// and where the artifact is (a link). Amber when the run still ended badly (a
/// refused push); nothing without an artifact.
pub fn done_line(ok: bool, artifact: Option<&str>, width: usize, color: bool) -> Vec<String> {
    let Some(artifact) = artifact.filter(|a| !a.is_empty()) else {
        return Vec::new();
    };
    drawn(
        &wrap(
            &[
                if ok {
                    Seg::new("✓").hex(GREEN)
                } else {
                    Seg::new("◐").hex(AMBER)
                },
                Seg::new(" build done").tone(Tone::Bold),
                Seg::new(" · artifact ").dim(),
                Seg::new(artifact).url(report_url(artifact)),
            ],
            width as i64,
            2,
            width as i64,
        ),
        color,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::events::{
        AttributePhase, BeginCommand, HarnessState, ItemState, Links, RunEvent, StageState, Upstream,
    };
    use crate::live::state::{apply, initial, rebase_item, rebase_summary};
    use crate::plugins::harness::{HarnessKind, Usage};
    use crate::timings::{Command, Estimate, HistoryRun};
    use regex_lite::Regex;

    fn s(n: u64) -> u64 {
        n * 1000
    }

    const PATCHES: [&str; 8] = [
        "own-tooling-patch",
        "001-voice-dictation",
        "005-voice-transcripts",
        "fix-jump-to-blocked",
        "acme/gizmo#128",
        "acme/gizmo#93",
        "acme/gizmo#129",
        "acme/gizmo#151",
    ];
    const STEPS: [&str; 4] = ["install", "typecheck", "test", "build"];

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn last() -> HistoryRun {
        let mut items: BTreeMap<String, u64> = [
            ("fetch", s(7)),
            ("rebase:a", s(60)),
            ("rebase:b", s(60)),
            ("step:install", s(20)),
            ("step:typecheck", s(40)),
            ("step:test", s(200)),
            ("step:build", s(84)),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
        for p in PATCHES {
            items.insert(format!("merge:{p}"), s(15));
        }
        HistoryRun {
            command: Command::Build,
            finished_at: "2026-11-10T10:00:00.000Z".into(),
            partial: false,
            active_ms: s(591),
            items,
            harness_ms: vec![s(40)],
        }
    }

    fn estimate() -> Estimate {
        Estimate {
            total_ms: Some(s(570) as f64),
            left_ms: Some(s(318) as f64),
            ahead_ms: Some(s(21) as f64),
            last: Some(last()),
        }
    }

    fn none() -> Estimate {
        Estimate::default()
    }

    /// The `begin` event of the tests, with what a test changes.
    #[derive(Clone)]
    struct B {
        command: BeginCommand,
        stages: Vec<Stage>,
        items: Vec<(Stage, Vec<String>)>,
        estimate: Estimate,
    }

    impl Default for B {
        fn default() -> B {
            B {
                command: BeginCommand::Build,
                stages: vec![Stage::Fetch, Stage::Rebase, Stage::Merge, Stage::Verify],
                items: vec![(Stage::Merge, strings(&PATCHES)), (Stage::Verify, strings(&STEPS))],
                estimate: estimate(),
            }
        }
    }

    impl B {
        fn ev(&self) -> RunEvent {
            let links: Links = [(
                "acme/gizmo#93".to_string(),
                "https://github.com/acme/gizmo/pull/93".to_string(),
            )]
            .into();
            RunEvent::Begin {
                command: self.command,
                rebase_run: self.command == BeginCommand::Rebase,
                branch: "integration".into(),
                upstream: Upstream {
                    name: "upstream/main".into(),
                    tip: "170454d".into(),
                    new_commits: 7,
                },
                stages: self.stages.clone(),
                items: self.items.iter().cloned().collect(),
                estimate: self.estimate.clone(),
                links,
                tones: BTreeMap::new(),
                harness: Some(HarnessKind::Claude),
                harness_median_ms: None,
                elapsed_ms: 0,
            }
        }
    }

    fn begin() -> RunEvent {
        B::default().ev()
    }

    fn play(events: Vec<(RunEvent, u64)>) -> LiveState {
        play_from(initial(), events)
    }

    fn play_from(from: LiveState, events: Vec<(RunEvent, u64)>) -> LiveState {
        events.into_iter().fold(from, |state, (e, at)| apply(&state, &e, at))
    }

    /// A harness call's event, with what a test changes.
    #[derive(Default)]
    struct H {
        stage: Option<Stage>,
        attempt: Option<u32>,
        files: Option<Vec<String>>,
        usage: Option<Usage>,
        ok: Option<bool>,
        reason: Option<&'static str>,
        text: Option<&'static str>,
    }

    fn harness(state: HarnessState, id: &str, h: H) -> RunEvent {
        RunEvent::Harness {
            state,
            stage: h.stage.unwrap_or(Stage::Merge),
            id: id.into(),
            attempt: h.attempt.unwrap_or(1),
            limit: 3,
            files: h.files,
            text: h.text.map(String::from),
            usage: h.usage,
            ok: h.ok,
            reason: h.reason.map(String::from),
        }
    }

    fn usage(input: f64, output: f64) -> Option<Usage> {
        Some(Usage { input, output })
    }

    fn ev_item(
        stage: Stage,
        id: &str,
        state: ItemState,
        outcome: Option<&str>,
        detail: Option<&str>,
        ms: Option<u64>,
    ) -> RunEvent {
        RunEvent::Item {
            stage,
            id: id.into(),
            state,
            outcome: outcome.map(String::from),
            detail: detail.map(String::from),
            ms,
        }
    }

    fn item(id: &str, state: ItemState) -> RunEvent {
        ev_item(Stage::Merge, id, state, None, None, None)
    }

    fn item_out(id: &str, state: ItemState, outcome: &str) -> RunEvent {
        ev_item(Stage::Merge, id, state, Some(outcome), None, None)
    }

    fn stage(name: Stage, state: StageState) -> RunEvent {
        stage_with(name, state, None, None)
    }

    fn stage_with(name: Stage, state: StageState, summary: Option<&str>, ms: Option<u64>) -> RunEvent {
        RunEvent::Stage {
            stage: name,
            state,
            summary: summary.map(String::from),
            upstream: None,
            ms,
            links: None,
            tones: None,
        }
    }

    fn retry(stage: Stage, id: &str, why: RetryWhy, detail: &str) -> RunEvent {
        RunEvent::Retry {
            stage,
            id: id.into(),
            why,
            detail: detail.into(),
        }
    }

    fn end(
        ok: bool,
        code: i32,
        headline: &str,
        lines: &[&str],
        report: Option<&str>,
        active_ms: Option<u64>,
    ) -> RunEvent {
        RunEvent::End {
            ok,
            code,
            headline: headline.into(),
            lines: strings(lines),
            report: report.map(String::from),
            active_ms,
            ending: None,
            handoffs: None,
            artifact: None,
            stop: None,
        }
    }

    use HarnessState::{End as HEnd, Start as HStart};
    use ItemState::{Done, Failed, Start};
    use StageState::{Done as SDone, Start as SStart};

    /// The run in the spec's running sketch, at 4:12.
    fn running(b: B) -> LiveState {
        play(vec![
            (b.ev(), 0),
            (stage(Stage::Fetch, SStart), 0),
            (
                stage_with(Stage::Fetch, SDone, Some("7 upstream commits, 8 patches"), None),
                s(6),
            ),
            (stage(Stage::Rebase, SStart), s(6)),
            (
                stage_with(
                    Stage::Rebase,
                    SDone,
                    Some("2 rebased · 6 in worktrees, left alone"),
                    None,
                ),
                s(118),
            ),
            (stage(Stage::Merge, SStart), s(118)),
            (item("own-tooling-patch", Start), s(118)),
            (item_out("own-tooling-patch", Done, "merged"), s(125)),
            (item("001-voice-dictation", Start), s(125)),
            (item_out("001-voice-dictation", Done, "replayed"), s(130)),
            (item("005-voice-transcripts", Start), s(130)),
            (
                harness(
                    HStart,
                    "005-voice-transcripts",
                    H {
                        files: Some(strings(&["a.ts", "b.ts"])),
                        ..H::default()
                    },
                ),
                s(132),
            ),
            (
                harness(
                    HEnd,
                    "005-voice-transcripts",
                    H {
                        ok: Some(true),
                        usage: usage(51000.0, 7400.0),
                        ..H::default()
                    },
                ),
                s(180),
            ),
            (item_out("005-voice-transcripts", Done, "agent-resolved"), s(185)),
            (item("fix-jump-to-blocked", Start), s(185)),
            (item_out("fix-jump-to-blocked", Done, "replayed"), s(190)),
            (item("acme/gizmo#128", Start), s(190)),
            (item_out("acme/gizmo#128", Done, "merged"), s(200)),
            (item("acme/gizmo#93", Start), s(200)),
            (
                harness(
                    HStart,
                    "acme/gizmo#93",
                    H {
                        files: Some(strings(&["src/controller.ts"])),
                        ..H::default()
                    },
                ),
                s(214),
            ),
            (
                harness(
                    HarnessState::Activity,
                    "acme/gizmo#93",
                    H {
                        text: Some("claude: reading src/controller.ts; keeping both import blocks"),
                        ..H::default()
                    },
                ),
                s(240),
            ),
        ])
    }

    const NOW: u64 = 252_000;

    fn frame_of(
        state: &LiveState,
        width: usize,
        now_ms: u64,
        color: bool,
        verbose: bool,
        rows: Option<usize>,
    ) -> Vec<String> {
        frame(
            state,
            &FrameOpts {
                width,
                now_ms,
                color,
                verbose,
                rows,
            },
        )
    }

    fn plain(text: &str) -> String {
        let sgr = Regex::new("\x1b\\[[0-9;]*m").unwrap();
        let osc = Regex::new("\x1b\\]8;;[^\x1b]*\x1b\\\\").unwrap();
        osc.replace_all(&sgr.replace_all(text, ""), "").into_owned()
    }

    fn has(lines: &[String], f: impl Fn(&str) -> bool) -> bool {
        lines.iter().any(|l| f(l))
    }

    #[test]
    fn the_running_frame_shows_header_timeline_stages_and_footer() {
        let lines = frame_of(&running(B::default()), 100, NOW, false, false, None);
        assert!(lines.contains(&"debaser build · integration · upstream/main @ 170454d (+7)".to_string()));
        assert!(
            has(&lines, |l| l.starts_with(" now ") && l.ends_with("4:12 / ~9:30")),
            "{lines:#?}"
        );
        assert!(has(&lines, |l| l.starts_with(" last ")
            && l.contains("▲ 0:21 ahead · ~5m 18s left")));
        assert!(has(&lines, |l| l.starts_with(" ✓ fetch")
            && l.contains("7 upstream commits, 8 patches")));
        assert!(has(&lines, |l| l.contains("merge") && l.contains("6/8")));
        assert!(has(&lines, |l| l
            .contains("✦ claude resolving src/controller.ts · try 1/3 · 0:38")));
        assert!(has(&lines, |l| l.contains("005-voice-transcripts")
            && l.contains("✦ agent-resolved 2 files · 58.4k tok")));
        assert!(lines.contains(&" ✦ harness  2 calls · 1 running · 58.4k tokens (in 51.0k / out 7.4k)".to_string()));
        assert!(lines.contains(&" ↻ retries  none yet".to_string()));
        assert!(has(&lines, |l| l.starts_with(" ▏ ")
            && l.contains("keeping both import blocks")));
    }

    #[test]
    fn without_history_the_timeline_shows_elapsed_only() {
        let state = running(B {
            estimate: none(),
            ..B::default()
        });
        let lines = frame_of(&state, 100, NOW, false, false, None);
        assert!(has(&lines, |l| l.starts_with(" now ") && l.ends_with(" 4:12")));
        assert!(!has(&lines, |l| l.starts_with(" last ")));
        assert_eq!(timeline(&state, 100, false, None).last, None);
    }

    #[test]
    fn frame_lines_never_exceed_the_width() {
        let states = [
            initial(),
            running(B::default()),
            running(B {
                estimate: none(),
                ..B::default()
            }),
            stopped(),
            finished(),
        ];
        for state in &states {
            for width in [1, 10, 30, 40, 60, 100, 200] {
                for color in [false, true] {
                    for line in frame_of(state, width, NOW, color, false, None) {
                        assert!(text_width(&line) <= width, "{width}: {line:?}");
                    }
                    for line in card(state, width, color) {
                        assert!(text_width(&line) <= width, "{width}: {line:?}");
                    }
                    let t = timeline(state, width, color, None);
                    for line in [t.now, t.last.unwrap_or_default(), t.legend] {
                        assert!(text_width(&line) <= width, "{width}: {line:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn verbose_leaves_out_the_activity_line() {
        let lines = frame_of(&running(B::default()), 100, NOW, false, true, None);
        assert!(!has(&lines, |l| l.starts_with(" ▏")));
    }

    const END_LINES: [&str; 5] = [
        "  merged own-tooling-patch 1a2b3c4 the tool",
        "  agent resolved the conflict in 005-voice-transcripts",
        "  warning: test failed once and passed when run again; it may be flaky (steps/test-flaky-1.log)",
        "  report: .debaser/reports/20261111-104849/report.md",
        "  push it: git push origin integration",
    ];

    fn finished() -> LiveState {
        let done = |id: &str, outcome: &str| ev_item(Stage::Merge, id, Done, Some(outcome), None, Some(s(10)));
        play(vec![
            (begin(), 0),
            (stage(Stage::Fetch, SStart), 0),
            (
                stage_with(Stage::Fetch, SDone, Some("7 upstream commits, 8 patches"), Some(s(6))),
                s(6),
            ),
            (stage(Stage::Rebase, SStart), s(6)),
            (stage_with(Stage::Rebase, SDone, None, Some(s(112))), s(118)),
            (stage(Stage::Merge, SStart), s(118)),
            (done("own-tooling-patch", "merged"), 0),
            (done("001-voice-dictation", "replayed"), 0),
            (
                harness(
                    HStart,
                    "005-voice-transcripts",
                    H {
                        files: Some(strings(&["src/a.ts", "src/b.ts"])),
                        ..H::default()
                    },
                ),
                0,
            ),
            (
                harness(
                    HEnd,
                    "005-voice-transcripts",
                    H {
                        ok: Some(true),
                        usage: usage(36000.0, 5200.0),
                        ..H::default()
                    },
                ),
                0,
            ),
            (done("005-voice-transcripts", "agent-resolved"), 0),
            (done("fix-jump-to-blocked", "replayed"), 0),
            (done("acme/gizmo#128", "merged"), 0),
            (harness(HStart, "acme/gizmo#93", H::default()), 0),
            (
                harness(
                    HEnd,
                    "acme/gizmo#93",
                    H {
                        ok: Some(true),
                        usage: usage(50000.0, 6400.0),
                        ..H::default()
                    },
                ),
                0,
            ),
            (done("acme/gizmo#93", "agent-resolved"), 0),
            (done("acme/gizmo#129", "merged"), 0),
            (done("acme/gizmo#151", "replayed"), 0),
            (stage_with(Stage::Merge, SDone, None, Some(s(118))), s(236)),
            (stage(Stage::Verify, SStart), s(236)),
            (
                retry(Stage::Verify, "test", RetryWhy::Flaky, "test failed once"),
                s(300),
            ),
            (ev_item(Stage::Verify, "test", Done, Some("flaky"), None, None), s(400)),
            (stage_with(Stage::Verify, SDone, None, Some(s(312))), s(548)),
            (
                end(
                    true,
                    0,
                    "built dist/app with 8 patches",
                    &END_LINES,
                    Some(".debaser/reports/20261111-104849/report.md"),
                    Some(s(548)),
                ),
                s(548),
            ),
        ])
    }

    #[test]
    fn the_finished_card_leads_with_the_result_and_keeps_every_outcome_line() {
        let lines = card(&finished(), 100, false);
        assert_eq!(lines[0], "✓ built dist/app with 8 patches in 9:08  ▲ 0:43 faster");
        assert!(has(&lines, |l| l
            .contains("fetch 0:06 · rebase 1:52 · merge 1:58 · verify 5:12")));
        assert!(lines.contains(&" ✦ tokens  97.6k  005-voice-transcripts 41.2k · acme/gizmo#93 56.4k".to_string()));
        for line in END_LINES {
            assert!(lines.contains(&line.to_string()), "{line}");
        }
    }

    /// The finished card's first line, with the last run and the end changed.
    fn first(
        last_active: Option<u64>,
        last_items: Option<BTreeMap<String, u64>>,
        end: impl FnOnce(&mut crate::live::state::Ended),
    ) -> String {
        let mut state = finished();
        let mut l = self::last();
        if let Some(ms) = last_active {
            l.active_ms = ms;
        }
        if let Some(items) = last_items {
            l.items = items;
        }
        state.estimate.last = Some(l);
        end(state.ended.as_mut().unwrap());
        card(&state, 100, false)[0].clone()
    }

    #[test]
    fn faster_or_slower_compares_the_active_times_of_both_runs() {
        assert!(first(Some(s(600)), None, |_| {}).ends_with("in 9:08  ▲ 0:52 faster"));
        assert!(first(Some(s(500)), None, |_| {}).ends_with("in 9:08  ▼ 0:48 slower"));
        // History's merge items leave out their harness calls, the stage clocks don't:
        // only the active times compare like with like.
        let items = Some([("merge:a".to_string(), s(200))].into());
        assert!(first(Some(s(560)), items, |_| {}).ends_with("in 9:08  ▲ 0:12 faster"));
        assert!(first(Some(s(560)), None, |e| e.active_ms = Some(s(550))).ends_with("in 9:10  ▲ 0:10 faster"));
    }

    #[test]
    fn no_comparison_without_both_active_times_or_after_a_failure() {
        // Without its own active time, the card shows the stage times' sum.
        assert_eq!(
            first(None, None, |e| e.active_ms = None),
            "✓ built dist/app with 8 patches in 9:08"
        );
        assert_eq!(
            first(None, None, |e| e.active_ms = Some(0)),
            "✓ built dist/app with 8 patches in 9:08"
        );
        assert_eq!(first(Some(0), None, |_| {}), "✓ built dist/app with 8 patches in 9:08");
        assert_eq!(
            first(None, None, |e| {
                e.ok = false;
                e.code = 1;
            }),
            "✗ built dist/app with 8 patches in 9:08"
        );
        let mut state = finished();
        state.estimate.last = None;
        state.base.last = None;
        assert_eq!(card(&state, 100, false)[0], "✓ built dist/app with 8 patches in 9:08");
    }

    const STOP_LINES: [&str; 5] = [
        "  files: src/controller.ts",
        "  report: .debaser/reports/20261111-104849/report.md",
        "  resolve the conflicts yourself, `git add` the files, then continue",
        "  continue: scripts/debaser continue",
        "  undo the run: scripts/debaser rollback",
    ];

    fn stopped() -> LiveState {
        let what = "the harness could not resolve the conflict in acme/gizmo#93 in 3 attempts";
        // Up to the patch before, as in the running sketch.
        let before = play(vec![
            (begin(), 0),
            (stage_with(Stage::Fetch, SDone, None, Some(s(6))), 0),
            (stage_with(Stage::Rebase, SDone, None, Some(s(112))), 0),
        ]);
        let mut merging = vec![(stage(Stage::Merge, SStart), 0)];
        for id in &PATCHES[..5] {
            merging.push((item(id, Start), s(100)));
            merging.push((item_out(id, Done, "merged"), s(110)));
        }
        let before = play_from(before, merging);
        let call = |attempt: u32, reason: &'static str, input: f64, output: f64| H {
            attempt: Some(attempt),
            ok: Some(false),
            reason: Some(reason),
            usage: usage(input, output),
            ..H::default()
        };
        play_from(
            before,
            vec![
                (item("acme/gizmo#93", Start), s(300)),
                (
                    harness(
                        HStart,
                        "acme/gizmo#93",
                        H {
                            files: Some(strings(&["src/controller.ts"])),
                            ..H::default()
                        },
                    ),
                    s(301),
                ),
                (
                    harness(
                        HEnd,
                        "acme/gizmo#93",
                        call(1, "conflict markers remain in src/controller.ts", 30000.0, 4000.0),
                    ),
                    s(320),
                ),
                (
                    harness(
                        HStart,
                        "acme/gizmo#93",
                        H {
                            attempt: Some(2),
                            ..H::default()
                        },
                    ),
                    s(321),
                ),
                (
                    harness(
                        HEnd,
                        "acme/gizmo#93",
                        call(
                            2,
                            "it changed files outside the conflict: src/render.ts",
                            35000.0,
                            4500.0,
                        ),
                    ),
                    s(340),
                ),
                (
                    harness(
                        HStart,
                        "acme/gizmo#93",
                        H {
                            attempt: Some(3),
                            ..H::default()
                        },
                    ),
                    s(341),
                ),
                (
                    harness(HEnd, "acme/gizmo#93", call(3, "timed out after 900s", 35000.0, 4400.0)),
                    s(360),
                ),
                (
                    ev_item(Stage::Merge, "acme/gizmo#93", Failed, Some("stopped"), Some(what), None),
                    s(362),
                ),
                (
                    end(
                        false,
                        5,
                        &format!("stopped: {what}"),
                        &STOP_LINES,
                        Some(".debaser/reports/20261111-104849/report.md"),
                        None,
                    ),
                    s(362),
                ),
            ],
        )
    }

    #[test]
    fn the_stop_card_lists_each_failed_try_and_the_next_steps() {
        let lines = card(&stopped(), 100, false);
        assert!(lines[0].starts_with("✗ stopped after "));
        assert!(
            lines[0].contains(" at merge 6/8: the harness could not resolve the conflict"),
            "{}",
            lines[0]
        );
        assert!(lines.contains(&" acme/gizmo#93  src/controller.ts · 3 tries · 112.9k tok".to_string()));
        let tries: Vec<&str> = lines
            .iter()
            .filter(|l| js_trim_start(l).starts_with("try "))
            .map(|l| js_trim(l))
            .collect();
        assert_eq!(
            tries,
            [
                "try 1 ✗ conflict markers remain in src/controller.ts",
                "try 2 ✗ it changed files outside the conflict: src/render.ts",
                "try 3 ✗ timed out after 900s",
            ]
        );
        for line in STOP_LINES {
            assert!(lines.contains(&line.to_string()), "{line}");
        }
    }

    /// A merge stopped at `p` after a try per reason in `tries`, ending in `view`.
    fn stopped_at(view: &StopView, tries: &[&'static str]) -> LiveState {
        let mut events = vec![(begin(), 0), (stage(Stage::Merge, SStart), 0), (item("p", Start), s(1))];
        for (n, reason) in tries.iter().enumerate() {
            let attempt = Some(n as u32 + 1);
            events.push((
                harness(
                    HStart,
                    "p",
                    H {
                        attempt,
                        ..H::default()
                    },
                ),
                s(2),
            ));
            let end = H {
                attempt,
                ok: Some(false),
                reason: Some(reason),
                ..H::default()
            };
            events.push((harness(HEnd, "p", end), s(3)));
        }
        let headline = view.headline.clone();
        events.push((
            ev_item(Stage::Merge, "p", Failed, Some("stopped"), Some(&headline), None),
            s(4),
        ));
        let lines = view.plain_lines();
        events.push((
            RunEvent::End {
                ok: false,
                code: 5,
                headline: format!("stopped: {headline}"),
                lines: lines[1..].to_vec(),
                report: None,
                active_ms: None,
                ending: None,
                handoffs: None,
                artifact: None,
                stop: Some(Box::new(view.clone())),
            },
            s(4),
        ));
        play(events)
    }

    fn view_of(n: usize) -> StopView {
        crate::run::stop_view::tests::examples().swap_remove(n).0
    }

    #[test]
    fn the_card_shows_the_stop_as_plain_output_does() {
        for (view, _) in crate::run::stop_view::tests::examples() {
            let lines = card(&stopped_at(&view, &[]), 200, false);
            let plain = view.plain_lines();
            assert!(lines[0].starts_with("✗ stopped after "), "{}", lines[0]);
            assert!(
                lines[0].ends_with(&format!(" at merge 9/9: {}", view.headline)),
                "{}",
                lines[0]
            );
            assert_eq!(lines[2..], plain[1..], "{lines:#?}");
            let colored: Vec<String> = card(&stopped_at(&view, &[]), 200, true)
                .iter()
                .map(|l| plain_text(l))
                .collect();
            assert_eq!(colored, lines);
        }
    }

    fn plain_text(text: &str) -> String {
        plain(text)
    }

    #[test]
    fn commands_and_paths_are_never_broken_in_the_card() {
        let view = view_of(0);
        for width in [60, 100, 200] {
            let lines = card(&stopped_at(&view, &[]), width, false);
            for c in &view.fix {
                assert!(lines.iter().any(|l| l.contains(&c.run)), "{} at {width}", c.run);
            }
            for d in view.details.iter().filter(|d| d.is_path()) {
                assert!(lines.iter().any(|l| l.contains(&d.value)), "{} at {width}", d.value);
            }
            // Prose wraps at spaces, never after a slash.
            for line in lines.iter().filter(|l| !l.starts_with("    ") && !l.contains("  /")) {
                assert!(!line.ends_with('/'), "{line:?} at {width}");
            }
        }
        let link = card(&stopped_at(&view, &[]), 60, true).join("\n");
        assert!(link.contains("\x1b]8;;file:///Users/"), "paths are linked");
    }

    #[test]
    fn a_cause_that_starts_with_a_long_word_starts_on_its_own_line() {
        let cmd = format!("/{}/harness", "w".repeat(70));
        let view = StopView {
            cause: Some(format!("{cmd} is not logged in")),
            quote: Some("Not logged in".into()),
            ..StopView::new("the harness could not resolve the conflict in p")
        };
        let lines = card(&stopped_at(&view, &[]), 60, false);
        assert_eq!(lines[3], format!("  {cmd}"), "{lines:#?}");
        assert_eq!(lines[4], "    is not logged in. It said: Not logged in");
    }

    #[test]
    fn every_command_of_every_stop_is_one_line_at_any_width() {
        for (view, _) in crate::run::stop_view::tests::examples() {
            let runs: Vec<&String> = view
                .fix
                .iter()
                .chain(view.by_hand.iter().chain(&view.alternatives).flat_map(|w| &w.commands))
                .map(|c| &c.run)
                .collect();
            for width in [20, 60, 100, 200] {
                let lines = card(&stopped_at(&view, &[]), width, false);
                for run in &runs {
                    assert!(lines.iter().any(|l| l.contains(run.as_str())), "{run} at {width}");
                }
                assert!(
                    lines.contains(&"  Undo the run: debaser rollback".to_string()),
                    "at {width}"
                );
            }
        }
        let rebase = StopView {
            undo: Some("End the rebase run: debaser rollback".into()),
            ..StopView::new("rebase conflict in p")
        };
        let lines = card(&stopped_at(&rebase, &[]), 33, false);
        assert!(
            lines.contains(&"  End the rebase run: debaser rollback".to_string()),
            "{lines:#?}"
        );
    }

    #[test]
    fn warnings_come_first_and_the_stop_shows_once() {
        let view = view_of(1);
        let mut state = stopped_at(&view, &[]);
        let ended = state.ended.as_mut().unwrap();
        ended.lines.insert(0, "  warning: harness x is not executable".into());
        let lines = card(&state, 200, false);
        let warning = lines.iter().position(|l| l.contains("warning: harness x")).unwrap();
        let first = lines.iter().position(|l| l.contains("Resolve the conflicts")).unwrap();
        assert!(warning < first, "{lines:#?}");
        for row in view.plain_lines().iter().skip(1).filter(|l| !l.trim().is_empty()) {
            // Each row once (example 1 has one `debaser continue`).
            assert_eq!(lines.iter().filter(|l| *l == row).count(), 1, "{row:?} in {lines:#?}");
        }
    }

    #[test]
    fn a_long_quote_is_shown_whole_in_the_card() {
        let quote = "q".repeat(300);
        let view = StopView {
            cause: Some("the harness exited 1".into()),
            quote: Some(quote.clone()),
            ..StopView::new("the harness could not fix test")
        };
        let lines = card(&stopped_at(&view, &[]), 60, false);
        assert!(lines.iter().any(|l| l.contains(&quote)), "{lines:#?}");
        assert!(!lines.join("\n").contains('…'));
    }

    #[test]
    fn a_try_that_failed_as_the_cause_says_shows_its_short_name() {
        let view = view_of(0);
        let reason = "it exited 1: Not logged in · Please run /login";
        let lines = card(
            &stopped_at(&view, &["conflict markers remain in a.txt", reason]),
            100,
            false,
        );
        let tries: Vec<&str> = lines
            .iter()
            .filter(|l| js_trim_start(l).starts_with("try "))
            .map(|l| js_trim(l))
            .collect();
        assert_eq!(
            tries,
            ["try 1 ✗ conflict markers remain in a.txt", "try 2 ✗ not logged in"]
        );
        // The harness's words are on the cause line only.
        assert_eq!(lines.iter().filter(|l| l.contains("Please run /login")).count(), 1);
        for (reason, short) in [
            ("it exited 127: agent: not found", "command not found"),
            ("it timed out after 900s", "timed out"),
            ("it exited 2: boom", "failed"),
        ] {
            let f = crate::harness::failure::from_reason(reason);
            assert_eq!(f.short(), short);
        }
    }

    #[test]
    fn the_failed_item_does_not_repeat_the_stop() {
        let view = StopView {
            cause: Some("conflict markers remain in a.txt".into()),
            ..StopView::new("the interrupted harness resolution of p was rejected")
        };
        let lines = card(&stopped_at(&view, &[]), 100, false);
        assert_eq!(lines[1], " p");
        assert_eq!(lines.iter().filter(|l| l.contains("was rejected")).count(), 1);
    }

    #[test]
    fn long_outcome_lines_on_a_card_are_wrapped_not_cut() {
        let long = format!("  handoff: {}/handoff.md", "x".repeat(70));
        let state = apply(&finished(), &end(true, 0, "built", &[&long], None, None), 0);
        let lines = card(&state, 40, false);
        assert!(lines.join("").replace(' ', "").contains(&long.replace(' ', "")));
    }

    #[test]
    fn color_adds_escape_codes_but_not_width() {
        for state in [
            running(B::default()),
            running(B {
                estimate: none(),
                ..B::default()
            }),
        ] {
            for verbose in [false, true] {
                let colored: Vec<String> = frame_of(&state, 100, NOW, true, verbose, None)
                    .iter()
                    .map(|l| plain(l))
                    .collect();
                assert_eq!(colored, frame_of(&state, 100, NOW, false, verbose, None));
            }
        }
        for state in [finished(), stopped()] {
            let colored: Vec<String> = card(&state, 100, true).iter().map(|l| plain(l)).collect();
            assert_eq!(colored, card(&state, 100, false));
        }
        let colored = frame_of(&running(B::default()), 100, NOW, true, false, None).join("\n");
        assert!(colored.contains("\x1b[38;2;"));
        assert!(colored.contains("\x1b]8;;https://github.com/acme/gizmo/pull/93\x1b\\"));
    }

    #[test]
    fn the_spinner_turns_every_80_ms() {
        assert_eq!(spinner(0.0), spinner(79.0));
        assert_ne!(spinner(80.0), spinner(0.0));
        assert_eq!(spinner(800.0), spinner(0.0));
        assert_eq!(text_width(spinner(-5.0)), 1);
        assert_eq!(text_width(spinner(f64::NAN)), 1);
    }

    #[test]
    fn gradient_and_rgb_color_each_grapheme_and_leave_the_text() {
        assert_eq!(term::rgb("ab", "#7dcfff", false), "ab");
        assert_eq!(term::rgb("ab", "#7dcfff", true), "\x1b[38;2;125;207;255mab\x1b[0m");
        let g = term::gradient("abc", "#000000", "#ffffff", true);
        assert_eq!(plain(&g), "abc");
        assert!(g.contains("\x1b[38;2;0;0;0ma"));
        assert!(g.contains("\x1b[38;2;255;255;255mc"));
        assert_eq!(term::paint("x", Some(Tone::Cyan), true), "\x1b[36mx\x1b[0m");
    }

    #[test]
    fn the_headers_title_is_the_same_gradient_list_and_status_use() {
        let lines = frame_of(&running(B::default()), 100, NOW, true, false, None);
        let title = format!("{}\x1b[1m build", term::title(true));
        assert!(has(&lines, |l| l.contains(&title)));
        assert!(term::title(true).starts_with("\x1b[38;2;125;207;255md"));
        assert!(term::title(true).contains("\x1b[38;2;187;154;247mr\x1b[0m"));
        assert_eq!(term::title(false), "debaser");
    }

    fn many() -> Vec<String> {
        let mut m = strings(&PATCHES);
        m.extend(strings(&["extra-1", "extra-2", "extra-3", "extra-4"]));
        m
    }

    /// A build of 12 patches, merging the one at `at` with a harness call on its second try, a retry behind it.
    fn crowded(at: usize) -> LiveState {
        let many = many();
        let id = many[at].clone();
        let mut events = vec![
            (
                B {
                    items: vec![(Stage::Merge, many.clone()), (Stage::Verify, strings(&STEPS))],
                    ..B::default()
                }
                .ev(),
                0,
            ),
            (stage(Stage::Fetch, SStart), 0),
            (
                stage_with(Stage::Fetch, SDone, Some("7 upstream commits, 12 patches"), None),
                s(6),
            ),
            (stage(Stage::Rebase, SStart), s(6)),
            (stage_with(Stage::Rebase, SDone, Some("2 rebased"), None), s(20)),
            (stage(Stage::Merge, SStart), s(20)),
        ];
        for (i, done) in many[..at].iter().enumerate() {
            let i = i as u64;
            events.push((item(done, Start), s(20 + i * 5)));
            events.push((item_out(done, Done, "merged"), s(25 + i * 5)));
        }
        events.extend([
            (item(&id, Start), s(100)),
            (
                harness(
                    HStart,
                    &id,
                    H {
                        files: Some(strings(&["src/a.ts"])),
                        ..H::default()
                    },
                ),
                s(101),
            ),
            (
                harness(
                    HEnd,
                    &id,
                    H {
                        ok: Some(false),
                        reason: Some("conflict markers remain"),
                        usage: usage(1000.0, 100.0),
                        ..H::default()
                    },
                ),
                s(120),
            ),
            (
                retry(Stage::Merge, &id, RetryWhy::Harness, "conflict markers remain"),
                s(120),
            ),
            (
                harness(
                    HStart,
                    &id,
                    H {
                        attempt: Some(2),
                        files: Some(strings(&["src/a.ts"])),
                        ..H::default()
                    },
                ),
                s(121),
            ),
            (
                harness(
                    HarnessState::Activity,
                    &id,
                    H {
                        attempt: Some(2),
                        text: Some("claude: reading"),
                        ..H::default()
                    },
                ),
                s(130),
            ),
        ]);
        play(events)
    }

    #[test]
    fn a_frame_taller_than_its_rows_keeps_header_timeline_footer_and_the_running_item() {
        let many = many();
        let done = Regex::new(r"^ {5}✓ \d+ done$").unwrap();
        let pending = Regex::new(r"^ {5}· \d+ pending$").unwrap();
        let count = Regex::new(r"^ {5}[✓·] (\d+) (?:done|pending)$").unwrap();
        // 24 rows: inline draws 23, a pinned --verbose view 19.
        for (rows, verbose) in [(23, false), (19, true)] {
            for at in [0, 5, 11] {
                let lines = frame_of(&crowded(at), 100, s(140), false, verbose, Some(rows));
                let w = format!("{rows} rows, item {at}");
                assert!(lines.len() <= rows, "{w}");
                assert!(lines[0].starts_with("debaser build"), "{w}");
                assert!(has(&lines, |l| l.starts_with(" now ")), "{w}");
                assert!(has(&lines, |l| l.starts_with(" last ")), "{w}");
                assert!(has(&lines, |l| js_trim_start(l).starts_with("fetch")), "{w}");
                assert!(
                    has(&lines, |l| l.contains(&many[at])
                        && l.contains("✦ claude resolving src/a.ts · try 2/3")),
                    "{w}"
                );
                assert!(has(&lines, |l| l.starts_with(" ✦ harness  2 calls · 1 running")), "{w}");
                assert!(has(&lines, |l| l.starts_with(" ↻ retries  1")), "{w}");
                if at > 0 {
                    assert!(has(&lines, |l| done.is_match(l)), "{w}");
                }
                if at < 11 {
                    assert!(has(&lines, |l| pending.is_match(l)), "{w}");
                }
                // Folded or shown, every patch is counted once.
                let shown = many
                    .iter()
                    .filter(|p| {
                        has(&lines, |l| {
                            l.contains(&format!(" {p} ")) || l.ends_with(&format!(" {p}"))
                        })
                    })
                    .count();
                let folded: usize = lines
                    .iter()
                    .filter_map(|l| count.captures(l))
                    .map(|m| m[1].parse::<usize>().unwrap())
                    .sum();
                assert_eq!(shown + folded, many.len(), "{w}");
            }
        }
    }

    #[test]
    fn a_frame_that_fits_its_rows_is_drawn_whole() {
        let state = running(B::default());
        assert_eq!(
            frame_of(&state, 100, NOW, false, false, Some(40)),
            frame_of(&state, 100, NOW, false, false, None)
        );
    }

    #[test]
    fn the_cards_report_link_is_a_file_url_spaces_and_all() {
        let state = apply(
            &finished(),
            &end(true, 0, "built", &[], Some("/tmp/my builds/report.md"), None),
            0,
        );
        let lines = card(&state, 100, true);
        assert!(
            lines
                .join("\n")
                .contains("\x1b]8;;file:///tmp/my%20builds/report.md\x1b\\")
        );
    }

    const LONG_DETAIL: &str = "checked out in /Users/someone/Development/context-engineering/gizmo/.claude/worktrees/004-workspace-section-tint";

    /// A merge with a long detail on its first patch and the second running.
    fn wordy() -> LiveState {
        play(vec![
            (begin(), 0),
            (stage(Stage::Fetch, SStart), 0),
            (
                stage_with(Stage::Fetch, SDone, Some("7 upstream commits, 8 patches"), None),
                s(6),
            ),
            (stage(Stage::Merge, SStart), s(6)),
            (item(PATCHES[0], Start), s(6)),
            (
                ev_item(
                    Stage::Merge,
                    PATCHES[0],
                    Done,
                    Some("left-alone"),
                    Some(LONG_DETAIL),
                    None,
                ),
                s(7),
            ),
            (item(PATCHES[1], Start), s(7)),
            (
                RunEvent::Log {
                    text: format!("(pass) {}[1166.59ms]\n", "a long test name ".repeat(8)),
                },
                s(8),
            ),
        ])
    }

    #[test]
    fn a_long_item_text_wraps_under_itself_instead_of_being_cut() {
        let ends_in_slash = Regex::new(r"\w/$").unwrap();
        for width in [80, 100, 160] {
            let lines = frame_of(&wordy(), width, s(20), false, false, None);
            let at = lines.iter().position(|l| l.contains("left alone:")).unwrap();
            let byte = lines[at].find("left alone:").unwrap();
            let col = lines[at][..byte].encode_utf16().count();
            let mut parts = vec![lines[at][byte..].to_string()];
            for l in &lines[at + 1..] {
                let lead = l.len() - l.trim_start_matches(' ').len();
                if lead > 0 && lead < l.len() && lead == col {
                    parts.push(js_trim(l).to_string());
                }
            }
            let text = parts.join(" ").replace("/ ", "/");
            assert_eq!(text, format!("left alone: {LONG_DETAIL}"), "{width}");
            // Paths break after a slash, never inside a name.
            assert_eq!(
                has(&lines, |l| ends_in_slash.is_match(l) || l.ends_with(" in")),
                width < 120,
                "{width}"
            );
        }
    }

    #[test]
    fn a_pending_stages_list_wraps_between_its_parts() {
        let tail = Regex::new(r"\s+~\d+:\d+$").unwrap();
        let head = Regex::new(r"^ · verify\s+").unwrap();
        for width in [72, 100, 160] {
            let lines = frame_of(&running(B::default()), width, NOW, false, false, None);
            let at = lines.iter().position(|l| l.starts_with(" · verify")).unwrap();
            let list = head.replace(&tail.replace(&lines[at], ""), "").into_owned();
            assert_eq!(list, STEPS.join(" · "), "{width}");
            // Where the text fits its wrap limits, nothing is cut.
            let wordy = frame_of(&wordy(), width, s(20), false, false, None);
            if width >= 100 {
                let cut: Vec<&String> = wordy.iter().filter(|l| l.contains('…')).collect();
                assert!(cut.is_empty(), "{width}: {cut:?}");
            }
        }
        // Too many for three lines: the last says how many are left.
        let many = many();
        let begun = play(vec![(
            B {
                items: vec![(Stage::Merge, many.clone()), (Stage::Verify, strings(&STEPS))],
                ..B::default()
            }
            .ev(),
            0,
        )]);
        let narrow = frame_of(&begun, 50, 0, false, false, None);
        let merge = narrow.iter().position(|l| l.starts_with(" · merge")).unwrap();
        let shown = narrow[merge..merge + 3].join(" ");
        let more = Regex::new(r"\+(\d+) more").unwrap();
        let left: usize = more.captures(&shown).expect(&shown)[1].parse().unwrap();
        assert_eq!(
            many.iter().filter(|p| shown.contains(p.as_str())).count() + left,
            many.len()
        );
        assert!(narrow[merge + 3].starts_with(" · verify"));
    }

    #[test]
    fn the_timeline_names_every_stage_whole() {
        let stages = vec![
            Stage::Fetch,
            Stage::Rebase,
            Stage::Merge,
            Stage::Verify,
            Stage::AfterBuild,
        ];
        for width in [40, 60, 100, 160, 200] {
            let legend = timeline(
                &running(B {
                    stages: stages.clone(),
                    ..B::default()
                }),
                width,
                false,
                None,
            )
            .legend;
            let words: Vec<&str> = legend.split_whitespace().collect();
            for name in ["fetch", "rebase", "merge", "verify", "after-build"] {
                assert!(words.contains(&name), "{width}: {legend}");
            }
            assert!(text_width(&legend) <= width);
        }
    }

    #[test]
    fn wrapped_items_still_fit_the_frames_rows() {
        for rows in [14, 16, 19, 23] {
            for width in [50, 80] {
                let lines = frame_of(&wordy(), width, s(20), false, false, Some(rows));
                assert!(lines.len() <= rows, "{rows} {width}");
                assert!(has(&lines, |l| l.contains(PATCHES[1])), "{rows} {width}");
                assert!(has(&lines, |l| l.starts_with(" ↻ retries")), "{rows} {width}");
            }
        }
    }

    fn rebase_result(branch: &str, rebased: bool) -> crate::core::runstate::RebaseResult {
        serde_json::from_value(serde_json::json!({
            "patch": branch,
            "branch": branch,
            "from": "1234567890",
            "to": if rebased { Some("abcdef0123") } else { None },
            "lease": "",
            "outcome": if rebased { "rebased" } else { "failed" },
            "reason": if rebased { None } else { Some("test fails on the rebased branch") },
        }))
        .unwrap()
    }

    fn branches(results: &[crate::core::runstate::RebaseResult]) -> LiveState {
        play(vec![
            (
                B {
                    stages: vec![Stage::Fetch, Stage::Rebase, Stage::Merge],
                    items: vec![(Stage::Rebase, strings(&["a", "b"])), (Stage::Merge, strings(&PATCHES))],
                    ..B::default()
                }
                .ev(),
                0,
            ),
            (stage(Stage::Fetch, SStart), 0),
            (stage(Stage::Fetch, SDone), s(1)),
            (stage(Stage::Rebase, SStart), s(1)),
            (ev_item(Stage::Rebase, "a", Start, None, None, None), s(1)),
            (rebase_item(&results[0], None), s(2)),
            (ev_item(Stage::Rebase, "b", Start, None, None, None), s(2)),
            (rebase_item(&results[1], None), s(3)),
        ])
    }

    #[test]
    fn a_branch_that_couldnt_be_rebased_is_kept_not_failed() {
        let results = [
            rebase_result("a", true),
            rebase_result("b", false),
            rebase_result("c", false),
        ];
        assert_eq!(rebase_summary(&results), "1 rebased · 2 kept as they were");
        assert_eq!(rebase_summary(&results[..2]), "1 rebased · 1 kept as it was");
        let state = branches(&results);
        let lines = frame_of(&state, 120, s(4), false, false, None);
        assert!(has(&lines, |l| l.contains(" b ")
            && l.contains("not rebased, kept as it was: test fails")));
        // Nothing failed: the stage keeps running, not red.
        assert!(!has(&lines, |l| l.contains('✗')));
    }

    #[test]
    fn an_outcome_card_lines_up_its_labels_and_wraps_under_them() {
        let lines = strings(&[
            "  stopped: while verifying (typecheck)",
            "  report: /tmp/my builds/r",
            "  a line without a label",
        ]);
        let shown = outcome_card(
            &OutcomeEnd {
                ok: false,
                headline: "a run is stopped or in progress",
                lines: &lines,
                report: None,
            },
            &OutcomeOpts {
                width: 60,
                color: false,
                command: Some("build"),
                took_ms: None,
            },
        );
        assert_eq!(
            shown,
            [
                "✗ debaser build: a run is stopped or in progress",
                "   stopped  while verifying (typecheck)",
                "   report   /tmp/my builds/r",
                "   a line without a label",
            ]
        );
        assert_eq!(
            outcome_card(
                &OutcomeEnd {
                    ok: true,
                    headline: "rolled back",
                    lines: &[],
                    report: None,
                },
                &OutcomeOpts {
                    width: 60,
                    took_ms: Some(s(3)),
                    ..OutcomeOpts::default()
                },
            ),
            ["✓ rolled back in 0:03"]
        );
        let report = strings(&["  report: /tmp/my builds/r"]);
        let linked = outcome_card(
            &OutcomeEnd {
                ok: true,
                headline: "x",
                lines: &report,
                report: None,
            },
            &OutcomeOpts {
                width: 60,
                color: true,
                ..OutcomeOpts::default()
            },
        )
        .join("\n");
        assert!(linked.contains("\x1b]8;;file:///tmp/my%20builds/r\x1b\\"));
        let headline = "a long headline ".repeat(5);
        let dirs = [format!("  report: /{}", "dir/".repeat(20))];
        for width in [1, 10, 30, 60] {
            for line in outcome_card(
                &OutcomeEnd {
                    ok: false,
                    headline: &headline,
                    lines: &dirs,
                    report: None,
                },
                &OutcomeOpts {
                    width,
                    color: true,
                    command: Some("rollback"),
                    took_ms: None,
                },
            ) {
                assert!(text_width(&line) <= width, "{width}: {line:?}");
            }
        }
    }

    #[test]
    fn a_task_frame_shows_each_task_with_its_mark_what_it_did_and_its_time() {
        let task = |id: &str, state: TaskState, detail: &str, started_ms: u64, ms: Option<u64>| TaskLine {
            id: id.into(),
            state,
            detail: detail.into(),
            started_ms,
            ms,
            meter: None,
        };
        let tasks = [
            task("undo", TaskState::Done, "integration back at 3b35a04", 0, Some(100)),
            task("artifact", TaskState::Skipped, "no saved artifact", 100, Some(0)),
            task("install", TaskState::Running, "restoring dependencies", 100, None),
        ];
        let lines = task_frame("rollback", Some("integration"), &tasks, 80, s(2), false);
        assert_eq!(lines[0], "debaser rollback · integration");
        assert!(
            Regex::new(r"^ ✓ undo {7}integration back at 3b35a04 +0:00$")
                .unwrap()
                .is_match(&lines[1])
        );
        assert!(
            Regex::new(r"^ ↷ artifact {3}no saved artifact +0:00$")
                .unwrap()
                .is_match(&lines[2])
        );
        let running = format!(r"^ {} install {{4}}restoring dependencies +0:01$", spinner(s(2) as f64));
        assert!(Regex::new(&running).unwrap().is_match(&lines[3]), "{}", lines[3]);
        for width in [1, 10, 40] {
            for line in task_frame("rollback", None, &tasks, width, 0, true) {
                assert!(text_width(&line) <= width, "{width}: {line:?}");
            }
        }
    }

    /// A `rebase` run: two branches rebased, one that couldn't be, one left alone.
    fn rebase_run(failed: bool, left_alone: bool) -> LiveState {
        let branch = |id: &str, outcome: &str, state: ItemState| {
            ev_item(Stage::Rebase, id, state, Some(outcome), None, Some(s(30)))
        };
        let mut events = vec![
            (
                B {
                    command: BeginCommand::Rebase,
                    stages: vec![Stage::Fetch, Stage::Rebase],
                    items: vec![],
                    ..B::default()
                }
                .ev(),
                0,
            ),
            (stage(Stage::Fetch, SStart), 0),
            (stage_with(Stage::Fetch, SDone, None, Some(s(5))), s(5)),
            (stage(Stage::Rebase, SStart), s(5)),
            (branch("fix-jump-to-blocked", "rebased", Done), 0),
            (
                retry(
                    Stage::Rebase,
                    "fix-jump-to-blocked",
                    RetryWhy::Flaky,
                    "test failed once",
                ),
                s(30),
            ),
            (branch("sidebar-teammates", "rebased", Done), 0),
        ];
        if failed {
            events.push((branch("001-voice-dictation", "not-rebased", ItemState::Skipped), 0));
        }
        if left_alone {
            events.push((branch("acme/gizmo#93", "left-alone", ItemState::Skipped), 0));
        }
        events.push((stage_with(Stage::Rebase, SDone, None, Some(s(120))), s(125)));
        events.push((
            end(true, 0, "rebased own branches onto upstream c29ecae", &[], None, None),
            s(125),
        ));
        play(events)
    }

    #[test]
    fn a_rebase_that_left_branches_undone_ends_amber_with_what_happened_to_each_branch() {
        let lines = card(&rebase_run(true, true), 100, false);
        assert!(
            lines[0].starts_with("◐ rebased own branches onto upstream c29ecae, with problems in 2:05"),
            "{}",
            lines[0]
        );
        assert!(lines.contains(&" branches  ■■ 2 rebased  ■ 1 not rebased  ■ 1 left alone".to_string()));
        // A retry names the branch it was for.
        assert!(
            lines.contains(
                &" ↻ retried fix-jump-to-blocked: test failed once, passed on retry: may be flaky".to_string()
            )
        );
        assert!(
            card(&rebase_run(false, false), 100, false)[0]
                .starts_with("✓ rebased own branches onto upstream c29ecae in")
        );
        // A branch left alone is a problem only when rebasing was the whole run:
        // a rebase kind, even one that finished through `continue`.
        assert!(problems(&rebase_run(false, true)));
        let mut continued = rebase_run(false, true);
        continued.command = Some(BeginCommand::Continue);
        assert!(problems(&continued));
        let mut build = rebase_run(false, true);
        build.command = Some(BeginCommand::Build);
        build.rebase_run = false;
        assert!(!problems(&build));
        let mut failed = rebase_run(true, false);
        failed.command = Some(BeginCommand::Build);
        failed.rebase_run = false;
        assert!(problems(&failed));
    }

    fn brief() -> LiveState {
        let detail = |id: &str, outcome: &str, text: &str| {
            ev_item(
                Stage::Rebase,
                id,
                ItemState::Skipped,
                Some(outcome),
                Some(text),
                Some(s(30)),
            )
        };
        play(vec![
            (
                B {
                    command: BeginCommand::Rebase,
                    stages: vec![Stage::Fetch, Stage::Rebase],
                    items: vec![],
                    ..B::default()
                }
                .ev(),
                0,
            ),
            (stage(Stage::Rebase, SStart), 0),
            (
                ev_item(
                    Stage::Rebase,
                    "sidebar-teammates",
                    Done,
                    Some("rebased"),
                    None,
                    Some(s(30)),
                ),
                0,
            ),
            (
                detail(
                    "001-voice-dictation",
                    "not-rebased",
                    "test fails on the rebased branch: 2 tests fail",
                ),
                0,
            ),
            (detail("acme/gizmo#93", "left-alone", "checked out in /w/004"), 0),
            (stage_with(Stage::Rebase, SDone, None, Some(s(60))), s(60)),
            (
                RunEvent::End {
                    ok: true,
                    code: 0,
                    headline: "rebased own branches onto upstream c29ecae".into(),
                    lines: strings(&[
                        "  rebased sidebar-teammates: 4e220cd to 4e14fa0 (clean); pushed",
                        "  handoff: /r/handoffs/001.md",
                    ]),
                    ending: Some(Ending {
                        needs: vec![
                            need(
                                Severity::Failure,
                                "001-voice-dictation was not rebased: test fails on the rebased branch: 2 tests fail",
                                &[],
                            ),
                            need(
                                Severity::Look,
                                "acme/gizmo#93 was left alone: checked out in /w/004",
                                &[],
                            ),
                            need(
                                Severity::Look,
                                "1 branch has agent fixes to review and was not pushed; the details say how to reject them",
                                &[
                                    (Some("sidebar-teammates"), "git show abc1234"),
                                    (Some("accept and push"), "debaser push sidebar-teammates"),
                                ],
                            ),
                        ],
                        done: strings(&["1 branch pushed to origin"]),
                        report: "/r/report.md".into(),
                        handoffs: 2,
                    }),
                    handoffs: Some(2),
                    report: Some("/r/report.md".into()),
                    active_ms: None,
                    artifact: None,
                    stop: None,
                },
                s(60),
            ),
        ])
    }

    /// An item of the short ending, as a test writes it.
    fn need(severity: Severity, text: &str, lines: &[(Option<&str>, &str)]) -> crate::run::ending::Need {
        crate::run::ending::Need {
            severity,
            text: text.into(),
            lines: lines
                .iter()
                .map(|(label, command)| crate::run::ending::NeedLine {
                    label: label.map(String::from),
                    command: command.to_string(),
                })
                .collect(),
        }
    }

    /// Spec 013: the short ending lists what needs a look as items, and its
    /// last line points at the report and `--verbose`.
    #[test]
    fn a_finished_runs_card_with_a_brief_lists_what_needs_a_look_and_points_at_the_report() {
        let state = brief();
        let lines = card(&state, 100, false);
        assert!(lines.contains(
            &"   ✗ 001-voice-dictation was not rebased: test fails on the rebased branch: 2 tests fail".to_string()
        ));
        assert!(lines.contains(&"   ! acme/gizmo#93 was left alone: checked out in /w/004".to_string()));
        assert!(lines.contains(&"       sidebar-teammates: git show abc1234".to_string()));
        assert!(lines.contains(&"   1 branch pushed to origin".to_string()));
        assert_eq!(
            lines.last().unwrap(),
            " details   /r/report.md  · 2 handoffs  · or run with --verbose"
        );
        // The full lines are for plain output and the report.
        assert!(!has(&lines, |l| l.contains("4e220cd to 4e14fa0")));
        assert!(!has(&lines, |l| l.contains("/r/handoffs/001.md")));
    }

    #[test]
    fn a_frame_with_very_few_rows_keeps_the_footer_the_fold_lines_give_way_first() {
        for (rows, verbose) in [(15, true), (13, true), (12, false), (11, false)] {
            let lines = frame_of(&crowded(5), 80, s(140), false, verbose, Some(rows));
            let w = format!("{rows} rows, verbose {verbose}, {} lines", lines.len());
            assert!(lines.len() <= rows, "{w}");
            assert!(has(&lines, |l| l.starts_with(" ✦ harness")), "{w}");
            assert!(has(&lines, |l| l.starts_with(" ↻ retries")), "{w}");
        }
    }

    fn accepting() -> LiveState {
        let checks = strings(&["acme/gizmo#93", "fix-jump-to-blocked", "own-tooling-patch"]);
        let accept =
            |id: &str, state: ItemState, outcome: Option<&str>| ev_item(Stage::Accept, id, state, outcome, None, None);
        play(vec![
            (
                B {
                    stages: vec![
                        Stage::Fetch,
                        Stage::Merge,
                        Stage::Verify,
                        Stage::Accept,
                        Stage::AfterBuild,
                    ],
                    items: vec![
                        (Stage::Merge, strings(&PATCHES)),
                        (Stage::Verify, strings(&STEPS)),
                        (Stage::Accept, checks),
                    ],
                    ..B::default()
                }
                .ev(),
                0,
            ),
            (stage(Stage::Fetch, SStart), 0),
            (stage(Stage::Fetch, SDone), s(1)),
            (stage(Stage::Merge, SStart), s(1)),
            (stage(Stage::Merge, SDone), s(2)),
            (stage(Stage::Verify, SStart), s(2)),
            (stage(Stage::Verify, SDone), s(3)),
            (stage(Stage::Accept, SStart), s(3)),
            (accept("acme/gizmo#93", Start, None), s(3)),
            (accept("acme/gizmo#93", Done, Some("pass")), s(4)),
            (accept("fix-jump-to-blocked", Start, None), s(4)),
            (accept("fix-jump-to-blocked", Failed, Some("fail")), s(5)),
            (
                harness(
                    HStart,
                    "fix-jump-to-blocked",
                    H {
                        stage: Some(Stage::Accept),
                        ..H::default()
                    },
                ),
                s(5),
            ),
        ])
    }

    #[test]
    fn the_accept_stage_lists_its_checks_by_patch_with_their_results_and_a_running_fix() {
        let st = accepting();
        let lines = frame_of(&st, 100, s(7), false, false, None);
        // Two of three checks ended; the third waits for the fix.
        let head = Regex::new(r"^ \S accept\s+[█░]+ 2/3").unwrap();
        assert!(has(&lines, |l| head.is_match(l)), "{lines:#?}");
        let find = |text: &str| lines.iter().find(|l| l.contains(text)).unwrap().clone();
        assert!(
            Regex::new(r"✓ acme/gizmo#93\s+passed$")
                .unwrap()
                .is_match(&find("acme/gizmo#93"))
        );
        assert!(find("fix-jump-to-blocked").contains("✦ claude fixing its acceptance check · try 1/3 · 0:02"));
        assert!(find("own-tooling-patch").ends_with("· own-tooling-patch"));
        // The timeline names the accept stage between verify and after-build.
        let legend = timeline(&st, 100, false, Some(s(7))).legend;
        assert!(legend.find("verify") < legend.find("accept"));
        assert!(legend.find("accept") < legend.find("after-build"));
    }

    #[test]
    fn a_finished_card_names_a_flaky_acceptance_check_by_its_patch() {
        let st = play(vec![
            (
                B {
                    stages: vec![Stage::Fetch, Stage::Accept],
                    items: vec![(Stage::Accept, strings(&["p"]))],
                    ..B::default()
                }
                .ev(),
                0,
            ),
            (stage(Stage::Accept, SStart), 0),
            (ev_item(Stage::Accept, "p", Start, None, None, None), 0),
            (retry(Stage::Accept, "p", RetryWhy::Flaky, "failed once"), s(1)),
            (ev_item(Stage::Accept, "p", Done, Some("flaky"), None, None), s(2)),
            (stage(Stage::Accept, SDone), s(2)),
            (end(true, 0, "built", &[], None, None), s(2)),
        ]);
        assert!(
            card(&st, 100, false).contains(&" ↻ retried p: failed once, passed on retry: may be flaky".to_string())
        );
    }

    /// One case's hash, as `scripts/gen-render-golden.ts` takes it.
    fn hash(lines: &[String]) -> String {
        use sha2::{Digest, Sha256};
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let digest = Sha256::digest(text.as_bytes());
        digest[..8].iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Every case of `scripts/gen-render-golden.ts`, in its words.
    fn cases() -> Vec<(String, Vec<String>)> {
        let mut out = Vec::new();
        let results = [rebase_result("a", true), rebase_result("b", false)];
        let states: Vec<(&str, LiveState, u64)> = vec![
            ("initial", initial(), 0),
            ("running", running(B::default()), s(252)),
            (
                "running-none",
                running(B {
                    estimate: none(),
                    ..B::default()
                }),
                s(252),
            ),
            ("stopped", stopped(), s(362)),
            ("finished", finished(), s(548)),
            ("crowded-0", crowded(0), s(140)),
            ("crowded-5", crowded(5), s(140)),
            ("crowded-11", crowded(11), s(140)),
            ("wordy", wordy(), s(20)),
            ("branches", branches(&results), s(4)),
            ("rebase-run", rebase_run(true, true), s(125)),
            ("brief", brief(), s(60)),
            ("accepting", accepting(), s(7)),
        ];
        for (name, state, now_ms) in &states {
            for width in [1, 30, 60, 100, 140] {
                for color in [false, true] {
                    for verbose in [false, true] {
                        for rows in [None, Some(11), Some(19)] {
                            let key = format!(
                                "frame/{name}/{width}/{color}/{verbose}/{}",
                                rows.map_or("-".to_string(), |r: usize| r.to_string())
                            );
                            out.push((key, frame_of(state, width, *now_ms, color, verbose, rows)));
                        }
                    }
                }
            }
            for width in [1, 30, 60, 100] {
                for color in [false, true] {
                    out.push((format!("card/{name}/{width}/{color}"), card(state, width, color)));
                    let t = timeline(state, width, color, Some(*now_ms));
                    out.push((
                        format!("timeline/{name}/{width}/{color}"),
                        vec![t.now, t.last.unwrap_or_else(|| "<none>".into()), t.legend],
                    ));
                }
            }
        }
        let stopped_lines = strings(&[
            "  stopped: while verifying (typecheck)",
            "  report: /tmp/my builds/r",
            "  a line without a label",
        ]);
        let headline = "a long headline ".repeat(5);
        let label_lines = vec![
            format!("  report: /{}", "dir/".repeat(20)),
            "  warning: the artifact was not saved".into(),
            "  log: /tmp/x/rollback-install.log".into(),
            "next: debaser build".into(),
            "\tnote:\tkept".into(),
            "  handoff : /h/one.md".into(),
            String::new(),
        ];
        let outcomes: [(&str, OutcomeEnd, Option<&str>, Option<u64>); 3] = [
            (
                "stopped",
                OutcomeEnd {
                    ok: false,
                    headline: "a run is stopped or in progress",
                    lines: &stopped_lines,
                    report: None,
                },
                Some("build"),
                None,
            ),
            (
                "rolled-back",
                OutcomeEnd {
                    ok: true,
                    headline: "rolled back",
                    lines: &[],
                    report: None,
                },
                None,
                Some(s(3)),
            ),
            (
                "labels",
                OutcomeEnd {
                    ok: false,
                    headline: &headline,
                    lines: &label_lines,
                    report: Some("/r/report.md"),
                },
                Some("rollback"),
                Some(s(65)),
            ),
        ];
        for (name, e, command, took_ms) in &outcomes {
            for width in [1, 10, 30, 60, 100] {
                for color in [false, true] {
                    let o = OutcomeOpts {
                        width,
                        color,
                        command: *command,
                        took_ms: *took_ms,
                    };
                    out.push((format!("outcome/{name}/{width}/{color}"), outcome_card(e, &o)));
                }
            }
        }
        let task = |id: &str, state: TaskState, detail: String, started_ms: u64, ms: Option<u64>| TaskLine {
            id: id.into(),
            state,
            detail,
            started_ms,
            ms,
            meter: None,
        };
        let tasks = [
            task(
                "undo",
                TaskState::Done,
                "integration back at 3b35a04".into(),
                0,
                Some(100),
            ),
            task("artifact", TaskState::Skipped, "no saved artifact".into(), 100, Some(0)),
            task(
                "install",
                TaskState::Running,
                "restoring dependencies ".repeat(6),
                100,
                None,
            ),
            task("after", TaskState::Failed, "exit 1".into(), 100, Some(2500)),
        ];
        for width in [1, 10, 40, 80, 120] {
            for color in [false, true] {
                out.push((
                    format!("tasks/{width}/{color}"),
                    task_frame("rollback", Some("integration"), &tasks, width, s(2), color),
                ));
                for ok in [false, true] {
                    out.push((
                        format!("done/{ok}/{width}/{color}"),
                        done_line(ok, Some("/tmp/my builds/widget [1].tar.gz"), width, color),
                    ));
                }
            }
        }
        out
    }

    /// The renderer draws what 0.1.x draws, byte for byte, over the matrix of
    /// `scripts/gen-render-golden.ts` (its hashes of 0.1.x's lines), which was
    /// removed with the TypeScript tree; git history keeps it. A case that
    /// differs prints its lines. Spec 013 changed the `card/brief/*` cases on
    /// purpose: a finished run's card ends in its short ending, whose hashes
    /// were taken from this renderer.
    #[test]
    fn the_renderer_draws_what_0_1_x_draws_byte_for_byte() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/render-golden.json");
        let golden: BTreeMap<String, String> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let cases = cases();
        assert_eq!(cases.len(), golden.len(), "the case lists differ");
        let differ: Vec<&(String, Vec<String>)> = cases
            .iter()
            .filter(|(name, lines)| golden.get(name) != Some(&hash(lines)))
            .collect();
        let shown: Vec<String> = differ
            .iter()
            .take(3)
            .map(|(name, lines)| format!("{name}:\n{}", serde_json::to_string_pretty(lines).unwrap()))
            .collect();
        let names: Vec<&str> = differ.iter().map(|(n, _)| n.as_str()).collect();
        assert!(
            differ.is_empty(),
            "{} of {} cases differ: {names:?}\n{}",
            differ.len(),
            cases.len(),
            shown.join("\n")
        );
    }

    /// Parallel fetches (FR-014): every running fetch item shows with its own
    /// spinner and clock, finished ones in between keep their place in the
    /// patch list, and the count says how many finished.
    #[test]
    fn several_fetches_running_at_once_each_show_with_their_own_spinner() {
        let fetch =
            |id: &str, state: ItemState, outcome: Option<&str>| ev_item(Stage::Fetch, id, state, outcome, None, None);
        let st = play(vec![
            (begin(), 0),
            (stage(Stage::Fetch, SStart), 0),
            (fetch("acme/widget#1", Start, None), s(1)),
            (fetch("other/widget:topic", Start, None), s(1)),
            (fetch("third/widget:topic", Start, None), s(2)),
            (fetch("other/widget:topic", Done, Some("fetched")), s(3)),
        ]);
        let lines: Vec<String> = frame_of(&st, 80, s(4), false, false, None)
            .iter()
            .map(|l| plain(l))
            .collect();
        let items: Vec<&str> = lines
            .iter()
            .filter(|l| l.starts_with("     ") && l.contains("widget"))
            .map(String::as_str)
            .collect();
        let spinner = spinner(s(4) as f64);
        assert_eq!(
            items,
            [
                format!("     {spinner} acme/widget#1        0:03"),
                "     ✓ other/widget:topic   fetched".to_string(),
                format!("     {spinner} third/widget:topic   0:02"),
            ],
            "{lines:#?}"
        );
        assert!(has(&lines, |l| l.contains(" 1/3 ")), "{lines:#?}");
        // One running item keeps 0.1.2's count: its place in the list.
        let one = play_from(st, vec![(fetch("acme/widget#1", Done, Some("fetched")), s(5))]);
        let lines: Vec<String> = frame_of(&one, 80, s(5), false, false, None)
            .iter()
            .map(|l| plain(l))
            .collect();
        assert!(has(&lines, |l| l.contains(" 3/3 ")), "{lines:#?}");
        // Other stages keep 0.1.2's place with several running (a `continue` replays steps so).
        let steps = play(vec![
            (begin(), 0),
            (stage(Stage::Verify, SStart), 0),
            (ev_item(Stage::Verify, "install", Start, None, None, None), s(1)),
            (ev_item(Stage::Verify, "typecheck", Start, None, None, None), s(1)),
            (ev_item(Stage::Verify, "test", Start, None, None, None), s(2)),
            (ev_item(Stage::Verify, "test", Done, None, None, None), s(3)),
        ]);
        let lines: Vec<String> = frame_of(&steps, 80, s(4), false, false, None)
            .iter()
            .map(|l| plain(l))
            .collect();
        assert!(
            has(&lines, |l| l.contains(" verify ") && l.contains(" 1/4 ")),
            "{lines:#?}"
        );
    }

    /// Spec 008: a rebased branch's row shows its detail, a move to origin's copy.
    #[test]
    fn a_rebased_row_shows_its_detail_after_the_outcome() {
        let it = |detail: Option<&str>| ItemView {
            id: "two".into(),
            state: ItemStatus::Done,
            outcome: Some("rebased".into()),
            detail: detail.map(String::from),
            started_ms: None,
            ms: None,
            tokens: None,
            tries: Vec::new(),
            files: Vec::new(),
            retries: Vec::new(),
            harness: None,
        };
        let text = |l: Line| l.iter().map(|s| s.text.as_str()).collect::<String>();
        assert_eq!(
            text(outcome(&it(Some("took origin's copy (1111111 to 2222222)")), false)),
            "rebased: took origin's copy (1111111 to 2222222)"
        );
        assert_eq!(text(outcome(&it(None), false)), "rebased");
    }

    // --- spec 011: rows that say what the build uses --------------------------

    fn held_or_diverged(outcome: &str, detail: Option<&str>) -> ItemView {
        ItemView {
            id: "b".into(),
            state: ItemStatus::Skipped,
            outcome: Some(outcome.into()),
            detail: detail.map(String::from),
            started_ms: None,
            ms: None,
            tokens: None,
            tries: Vec::new(),
            files: Vec::new(),
            retries: Vec::new(),
            harness: None,
        }
    }

    #[test]
    fn an_older_copy_row_is_dim_and_a_divergence_row_amber_saying_what_the_build_uses() {
        let shown = |o: &str, d: Option<&str>, rebase_run: bool| {
            let line = outcome(&held_or_diverged(o, d), rebase_run);
            let text: String = line.iter().map(|s| s.text.as_str()).collect();
            (text, line[0].dim, line[0].hex.clone())
        };
        let dim = |t: &str| (t.to_string(), true, None);
        let amber = |t: &str| (t.to_string(), false, Some(AMBER.to_string()));
        assert_eq!(shown("older-copy", None, false), dim("older copy, building origin's"));
        assert_eq!(
            shown("older-copy", Some("uncommitted changes"), false),
            dim("older copy, building origin's: uncommitted changes")
        );
        assert_eq!(
            shown("older-copy", Some("worktree is rebasing it"), true),
            dim("older copy, builds use origin's: worktree is rebasing it")
        );
        assert_eq!(
            shown("diverged", Some("1"), false),
            amber("diverged, building your local copy (1 local-only commit)")
        );
        assert_eq!(
            shown("diverged", Some("2"), true),
            amber("diverged, builds use your local copy (2 local-only commits)")
        );
        assert_eq!(
            shown("diverged", None, false),
            amber("diverged, building your local copy")
        );
        assert_eq!(
            shown("diverged", None, true),
            amber("diverged, builds use your local copy")
        );
        // Shorter from 100 on, so the row still fits.
        assert_eq!(
            shown("diverged", Some("123"), true),
            amber("diverged, builds use your local copy (123 local-only)")
        );
    }

    /// The rebase stage's summary: older copies dim, divergences amber, the
    /// rest as before; other stages' summaries stay one plain segment.
    #[test]
    fn the_rebase_summary_shows_older_copies_dim_and_divergences_amber() {
        let line = summary_line(Stage::Rebase, "1 rebased · 2 older copies · 1 diverged · 1 left alone");
        let parts: Vec<(&str, bool, Option<String>)> = line
            .iter()
            .filter(|s| s.text != " · ")
            .map(|s| (s.text.as_str(), s.dim, s.hex.clone()))
            .collect();
        assert_eq!(
            parts,
            [
                ("1 rebased", false, None),
                ("2 older copies", true, None),
                ("1 diverged", false, Some(AMBER.to_string())),
                ("1 left alone", false, None),
            ]
        );
        assert!(summary_line(Stage::Rebase, "1 older copy")[0].dim);
        let fetch = summary_line(Stage::Fetch, "3 fetched · 1 diverged");
        assert_eq!((fetch.len(), fetch[0].dim, fetch[0].hex.clone()), (1, false, None));
    }

    /// A build's (or a rebase run's) rebase stage, running, with every kind
    /// of held or diverged row on a branch with a name of 30 characters.
    fn held_rows(rebase_run: bool) -> (LiveState, Vec<(String, String)>) {
        let (older, diverged) = if rebase_run {
            (
                "older copy, builds use origin's",
                "diverged, builds use your local copy",
            )
        } else {
            ("older copy, building origin's", "diverged, building your local copy")
        };
        let rows = [
            ("older-copy", None, older.to_string()),
            (
                "older-copy",
                Some("uncommitted changes"),
                format!("{older}: uncommitted changes"),
            ),
            (
                "older-copy",
                Some("worktree is bisecting it"),
                format!("{older}: worktree is bisecting it"),
            ),
            (
                "older-copy",
                Some("taking origin's copy failed"),
                format!("{older}: taking origin's copy failed"),
            ),
            ("diverged", Some("12"), format!("{diverged} (12 local-only commits)")),
            ("diverged", Some("1234"), format!("{diverged} (1234 local-only)")),
        ];
        let ids: Vec<String> = (0..rows.len()).map(|i| format!("{i}{}", "x".repeat(29))).collect();
        let mut events = vec![
            (
                B {
                    command: if rebase_run {
                        BeginCommand::Rebase
                    } else {
                        BeginCommand::Build
                    },
                    stages: vec![Stage::Fetch, Stage::Rebase, Stage::Merge],
                    items: vec![(Stage::Rebase, ids.clone())],
                    ..B::default()
                }
                .ev(),
                0,
            ),
            (stage(Stage::Fetch, SStart), 0),
            (stage(Stage::Fetch, SDone), s(1)),
            (stage(Stage::Rebase, SStart), s(1)),
        ];
        let mut want = Vec::new();
        for (id, (o, d, text)) in ids.iter().zip(rows) {
            events.push((ev_item(Stage::Rebase, id, ItemState::Skipped, Some(o), d, None), s(2)));
            want.push((id.clone(), text));
        }
        (play(events), want)
    }

    /// FR-012: next to a branch name of 30 characters, every such row of a
    /// build or a rebase run fits one line of a 100-column view.
    #[test]
    fn at_100_columns_each_held_or_diverged_row_takes_one_line() {
        for rebase_run in [false, true] {
            let (state, want) = held_rows(rebase_run);
            let lines: Vec<String> = frame_of(&state, 100, s(3), false, false, None)
                .iter()
                .map(|l| plain(l))
                .collect();
            for (id, text) in &want {
                let at = lines
                    .iter()
                    .position(|l| l.contains(id.as_str()))
                    .unwrap_or_else(|| panic!("{id}: {lines:#?}"));
                assert!(lines[at].trim_end().ends_with(text.as_str()), "{lines:#?}");
                // The next line is another branch's, not the rest of this one.
                assert!(
                    lines.get(at + 1).is_none_or(|n| !n.starts_with(&" ".repeat(20))),
                    "{lines:#?}"
                );
            }
        }
    }

    /// A finished `rebase` run (or a build) with an older copy and a divergence.
    fn held_run(rebase_run: bool) -> LiveState {
        let branch = |id: &str, outcome: &str, detail: Option<&str>| {
            ev_item(Stage::Rebase, id, ItemState::Skipped, Some(outcome), detail, Some(s(1)))
        };
        let mut st = play(vec![
            (
                B {
                    command: if rebase_run {
                        BeginCommand::Rebase
                    } else {
                        BeginCommand::Build
                    },
                    stages: vec![Stage::Fetch, Stage::Rebase],
                    items: vec![],
                    ..B::default()
                }
                .ev(),
                0,
            ),
            (stage(Stage::Rebase, SStart), 0),
            (
                ev_item(
                    Stage::Rebase,
                    "sidebar-teammates",
                    Done,
                    Some("rebased"),
                    None,
                    Some(s(1)),
                ),
                0,
            ),
            (branch("fix-jump-to-blocked", "older-copy", None), 0),
            (branch("room", "older-copy", Some("uncommitted changes")), 0),
            (branch("004-tint", "diverged", Some("2")), 0),
            (stage_with(Stage::Rebase, SDone, None, Some(s(60))), s(60)),
            (
                RunEvent::End {
                    ok: true,
                    code: 0,
                    headline: "rebased own branches onto upstream c29ecae".into(),
                    lines: Vec::new(),
                    ending: Some(Ending {
                        needs: vec![need(
                            Severity::Look,
                            "1 branch diverged from origin; builds use your local copy, and the details give the two ways out",
                            &[],
                        )],
                        done: strings(&["2 older copies left in their worktrees; builds use origin's copy"]),
                        report: "/r/report.md".into(),
                        handoffs: 0,
                    }),
                    handoffs: None,
                    report: Some("/r/report.md".into()),
                    active_ms: None,
                    artifact: None,
                    stop: None,
                },
                s(60),
            ),
        ]);
        st.rebase_run = rebase_run;
        st
    }

    /// FR-013: the end card prints the block's command lines whole, each
    /// once, at any width; label lines wrap as any line does.
    #[test]
    fn the_card_prints_each_command_of_the_block_whole_and_once_at_any_width() {
        let take = format!(
            "git -C /home/me/src/corgi/.claude/worktrees/004-workspace-section-tint reset --keep {}",
            "e".repeat(7)
        );
        let keep = "git push --force-with-lease=refs/heads/004-workspace-section-tint:ecbc00a origin 004-workspace-section-tint:refs/heads/004-workspace-section-tint";
        let block = vec![
            "  own branches:".to_string(),
            "    fix-jump-to-blocked: older copy, the build used origin's copy".into(),
            "      update the worktree, or build with --in-worktree once it has no uncommitted changes:".into(),
            format!("        {take}"),
            "      keep the local commits (replaces origin's):".into(),
            format!("        {keep}"),
        ];
        let state = play(vec![
            (
                B {
                    stages: vec![Stage::Fetch, Stage::Rebase],
                    items: vec![],
                    ..B::default()
                }
                .ev(),
                0,
            ),
            (stage(Stage::Rebase, SStart), 0),
            (stage_with(Stage::Rebase, SDone, None, Some(s(1))), s(1)),
            (
                RunEvent::End {
                    ok: true,
                    code: 0,
                    headline: "built dist/widget".into(),
                    lines: block.clone(),
                    ending: None,
                    handoffs: None,
                    report: Some("/r/report.md".into()),
                    active_ms: None,
                    artifact: None,
                    stop: None,
                },
                s(1),
            ),
        ]);
        for width in [60, 100, 160] {
            let lines = card(&state, width, false);
            for command in [take.as_str(), keep] {
                let whole = format!("        {command}");
                assert_eq!(lines.iter().filter(|l| **l == whole).count(), 1, "{width}: {lines:#?}");
                assert_eq!(
                    lines.iter().filter(|l| l.contains("git ")).count(),
                    2,
                    "{width}: {lines:#?}"
                );
            }
            for line in lines.iter().filter(|l| !l.starts_with("        git ")) {
                assert!(text_width(line) <= width, "{width}: {line:?}");
            }
            assert!(
                has(&lines, |l| l.contains("update the worktree, or build with")),
                "{width}: {lines:#?}"
            );
            assert_eq!(lines.last().unwrap(), " report    /r/report.md");
        }
    }

    #[test]
    fn older_copies_are_counted_dim_and_never_a_problem_a_divergence_is_one_in_a_rebase_run() {
        let lines = card(&held_run(true), 100, false);
        assert!(
            lines.contains(&" branches  ■ 1 rebased  ■■ 2 older copies  ■ 1 diverged".to_string()),
            "{lines:#?}"
        );
        assert!(problems(&held_run(true)));
        assert!(!problems(&held_run(false)));
        // The short ending counts the divergence as an item and the older copies as done (spec 013).
        assert!(
            has(&lines, |l| l.starts_with(
                "   ! 1 branch diverged from origin; builds use your local copy"
            )),
            "{lines:#?}"
        );
        assert!(lines.contains(&"   2 older copies left in their worktrees; builds use origin's copy".to_string()));
        assert!(!has(&lines, |l| l.contains("↷ fix-jump-to-blocked") || l.contains("↷ room")));
        // An older copy alone is no problem, also in a rebase run.
        let mut only_older = held_run(true);
        for it in only_older.items.get_mut(&Stage::Rebase).unwrap() {
            if it.outcome.as_deref() == Some("diverged") {
                it.outcome = Some("older-copy".into());
            }
        }
        assert!(!problems(&only_older));
        assert!(
            card(&held_run(false), 100, false)
                .contains(&" branches  ■ 1 rebased  ■■ 2 older copies  ■ 1 diverged".to_string())
        );
    }

    /// Spec 013, research R11: `term::paint` and `term::link` become tones and
    /// URLs; any other escape is dropped.
    #[test]
    fn styled_turns_debasers_own_escapes_into_pieces_and_drops_the_rest() {
        let painted = term::paint("mine", Some(Tone::Blue), true);
        assert_eq!(
            styled(&format!("push of {painted} refused")),
            [
                Seg::new("push of "),
                Seg::new("mine").tone(Tone::Blue),
                Seg::new(" refused")
            ]
        );
        let linked = term::link("#12", Some("https://github.com/acme/widget/pull/12"), true);
        assert_eq!(
            styled(&format!("a {linked} b")),
            [
                Seg::new("a "),
                Seg::new("#12").url(Some("https://github.com/acme/widget/pull/12".into())),
                Seg::new(" b")
            ]
        );
        let both = term::paint(&term::link("x", Some("https://e/x"), true), Some(Tone::Cyan), true);
        assert_eq!(
            styled(&both),
            [Seg::new("x").tone(Tone::Cyan).url(Some("https://e/x".into()))]
        );
        let bold = term::paint("b", Some(Tone::Bold), true);
        assert_eq!(styled(&bold), [Seg::new("b").bold()]);
        // A child's cursor moves, its title and a lone escape are dropped.
        assert_eq!(styled("a\x1b[2Kb\x1b]0;title\x07c\x1b(Bd"), [Seg::new("abcd")]);
        assert_eq!(styled("plain"), [Seg::new("plain")]);
        assert_eq!(styled(""), Vec::<Seg>::new());
        // A target debaser never draws, or one with a control character in
        // it, keeps the text and drops the link.
        assert_eq!(styled("\x1b]8;;javascript:x\x1b\\a\x1b]8;;\x1b\\"), [Seg::new("a")]);
        assert_eq!(styled("\x1b]8;;https://e/\x01x\x07a\x1b]8;;\x07"), [Seg::new("a")]);
        assert_eq!(term::link("x", Some("https://e/\x1bx"), true), "x");
        assert_eq!(term::link("x", Some("javascript:x"), true), "x");
    }

    /// Spec 013, FR-018: an outcome card (a rollback's) keeps a name's
    /// color and link and measures only its text; without colors it holds
    /// no escape code.
    #[test]
    fn an_outcome_card_draws_names_with_their_color_and_link() {
        let name = term::paint(
            &term::link("mine", Some("https://github.com/me/w/tree/mine"), true),
            Some(Tone::Blue),
            true,
        );
        let lines = vec![
            format!("  {name}: rebased earlier, push pending"),
            "  push: debaser push mine".to_string(),
        ];
        let card = |color: bool| {
            outcome_card(
                &OutcomeEnd {
                    ok: true,
                    headline: "ended the rebase run",
                    lines: &lines,
                    report: None,
                },
                &OutcomeOpts {
                    width: 40,
                    color,
                    command: None,
                    took_ms: None,
                },
            )
        };
        let colored = card(true).join("\n");
        assert!(
            colored.contains("\x1b]8;;https://github.com/me/w/tree/mine"),
            "{colored:?}"
        );
        let plain = card(false);
        assert!(plain.iter().all(|l| !l.contains('\x1b')), "{plain:?}");
        assert_eq!(plain[1], "   mine: rebased earlier, push pending");
        assert!(plain.iter().all(|l| text_width(l) <= 40), "{plain:?}");
    }

    /// A row's id has its kind's color; a `--verbose` card keeps a name's
    /// link and measures only what shows.
    #[test]
    fn a_rows_id_has_its_kinds_color_and_a_verbose_card_keeps_links() {
        let mut st = running(B::default());
        st.tones.insert("own-tooling-patch".into(), Tone::Blue);
        let lines = frame_of(&st, 100, s(252), true, false, None);
        assert!(has(&lines, |l| l.contains("\x1b[34mown-tooling-patch")), "{lines:#?}");
        // Without a tone the row is as it was.
        let plain_rows = frame_of(&running(B::default()), 100, s(252), true, false, None);
        assert!(!has(&plain_rows, |l| l.contains("\x1b[34mown-tooling-patch")));
        let linked = term::paint(
            &term::link(
                "fix-jump-to-blocked",
                Some("https://github.com/me/widget/tree/fix-jump-to-blocked"),
                true,
            ),
            Some(Tone::Blue),
            true,
        );
        let line = format!(
            "  push of {linked} refused: {} (/r/rebase/fix-push.log)",
            "x ".repeat(20)
        );
        let state = ended_with(None, &[&line], false);
        let lines = card(&state, 60, true);
        assert!(
            has(&lines, |l| l.contains(
                "\x1b]8;;https://github.com/me/widget/tree/fix-jump-to-blocked"
            )),
            "{lines:#?}"
        );
        for l in &card(&state, 60, false) {
            assert!(text_width(l) <= 60, "{l:?}");
            assert!(!l.contains('\x1b'), "{l:?}");
        }
    }

    /// The corgi run's short ending (spec 013, contracts/cli.md "Example").
    fn corgi_ending() -> Ending {
        use crate::run::ending::{Need, NeedLine};
        let label = |l: &str, c: &str| NeedLine {
            label: Some(l.into()),
            command: c.into(),
        };
        Ending {
            needs: vec![
                Need {
                    severity: Severity::Failure,
                    text: "8 pushes to origin failed: fatal: Could not read from remote repository.".into(),
                    lines: vec![NeedLine {
                        label: None,
                        command: "debaser push".into(),
                    }],
                },
                Need {
                    severity: Severity::Look,
                    text:
                        "2 branches have agent fixes to review and were not pushed; the details say how to reject them"
                            .into(),
                    lines: vec![
                        label("fix-jump-to-blocked", "git show 1a2b3c4"),
                        label("status-indicator-room", "git show 5d6e7f8"),
                        label(
                            "accept and push",
                            "debaser push fix-jump-to-blocked status-indicator-room",
                        ),
                    ],
                },
            ],
            done: vec!["8 older copies moved to origin's copy".into()],
            report: "/r/report.md".into(),
            handoffs: 0,
        }
    }

    /// A finished build that ends in `ending`, or in its `lines` without one;
    /// a flaky retry and a rejected harness try on a rebased branch, and a
    /// branch that could not be rebased.
    fn ended_with(ending: Option<Ending>, lines: &[&str], retries: bool) -> LiveState {
        let mut events = vec![
            (
                B {
                    stages: vec![Stage::Fetch, Stage::Rebase],
                    items: vec![],
                    ..B::default()
                }
                .ev(),
                0,
            ),
            (stage(Stage::Rebase, SStart), 0),
            (
                ev_item(
                    Stage::Rebase,
                    "fix-jump-to-blocked",
                    Done,
                    Some("rebased"),
                    None,
                    Some(s(30)),
                ),
                0,
            ),
            (
                ev_item(
                    Stage::Rebase,
                    "001-voice-dictation",
                    ItemState::Skipped,
                    Some("not-rebased"),
                    Some("test fails on the rebased branch"),
                    Some(s(30)),
                ),
                0,
            ),
        ];
        if retries {
            events.push((
                retry(
                    Stage::Rebase,
                    "fix-jump-to-blocked",
                    RetryWhy::Flaky,
                    "test failed once",
                ),
                0,
            ));
            events.push((
                retry(
                    Stage::Rebase,
                    "fix-jump-to-blocked",
                    RetryWhy::Harness,
                    "its fix broke lint",
                ),
                0,
            ));
        }
        events.push((stage_with(Stage::Rebase, SDone, None, Some(s(60))), s(60)));
        events.push((
            RunEvent::End {
                ok: false,
                code: 1,
                headline: "built integration on upstream 170454d with 0 patches".into(),
                lines: strings(lines),
                report: Some("/r/report.md".into()),
                active_ms: None,
                ending,
                handoffs: None,
                artifact: None,
                stop: None,
            },
            s(60),
        ));
        play(events)
    }

    /// The card's lines after its counts.
    fn after_counts(lines: &[String]) -> Vec<String> {
        let at = lines
            .iter()
            .position(|l| l.starts_with(" branches  "))
            .unwrap_or_else(|| panic!("{lines:#?}"));
        lines[at + 1..].to_vec()
    }

    /// Spec 013, FR-003, SC-001: after the counts, the short ending of the
    /// corgi run in ten lines: the header, each item with its commands, what
    /// was done, and where the details are.
    #[test]
    fn a_finished_runs_card_ends_in_its_short_ending_after_the_counts() {
        let lines = card(
            &ended_with(Some(corgi_ending()), &["  report: /r/report.md"], false),
            100,
            false,
        );
        assert_eq!(
            after_counts(&lines),
            [
                " ✗ needs you",
                "   ✗ 8 pushes to origin failed: fatal: Could not read from remote repository.",
                "       debaser push",
                "   ! 2 branches have agent fixes to review and were not pushed; the details say how to reject them",
                "       fix-jump-to-blocked: git show 1a2b3c4",
                "       status-indicator-room: git show 5d6e7f8",
                "       accept and push: debaser push fix-jump-to-blocked status-indicator-room",
                " ✓ done for you",
                "   8 older copies moved to origin's copy",
                " details   /r/report.md  · or run with --verbose",
            ]
        );
        // Ten lines, as the contract's example; at 80 columns the item text wraps under itself.
        assert_eq!(after_counts(&lines).len(), 10);
        let narrow = after_counts(&card(&ended_with(Some(corgi_ending()), &[], false), 80, false));
        assert!(narrow.contains(&"     how to reject them".to_string()), "{narrow:#?}");
        // Handoffs are named on the details line.
        let mut with_handoffs = corgi_ending();
        with_handoffs.handoffs = 2;
        let lines = card(&ended_with(Some(with_handoffs), &[], false), 100, false);
        assert_eq!(
            lines.last().unwrap(),
            " details   /r/report.md  · 2 handoffs  · or run with --verbose"
        );
    }

    /// FR-004: the header is bold, red with a failure among the items and
    /// amber with only things to look at; markers in their colors.
    #[test]
    fn the_needs_you_header_takes_the_color_of_its_most_severe_item() {
        let red = "\x1b[38;2;247;118;142m";
        let amber = "\x1b[38;2;224;175;104m";
        let lines = card(&ended_with(Some(corgi_ending()), &[], false), 100, true);
        let header = lines.iter().find(|l| l.contains("needs you")).unwrap();
        assert!(header.contains(red) && header.contains("\x1b[1m"), "{header:?}");
        assert!(header.contains("✗ needs you"), "{header:?}");
        assert!(has(&lines, |l| l.contains(&format!("{amber}!"))), "{lines:#?}");
        let done = lines.iter().find(|l| l.contains("done for you")).unwrap();
        assert!(
            done.contains("\x1b[38;2;158;206;106m✓") && done.contains("\x1b[2m"),
            "{done:?}"
        );
        let mut looks = corgi_ending();
        looks.needs.remove(0);
        let lines = card(&ended_with(Some(looks), &[], false), 100, true);
        let header = lines.iter().find(|l| l.contains("needs you")).unwrap();
        assert!(header.contains(amber) && header.contains("! needs you"), "{header:?}");
        // Nothing to do: no header, the done section and the details line.
        let mut calm = corgi_ending();
        calm.needs.clear();
        let lines = after_counts(&card(&ended_with(Some(calm), &[], false), 100, false));
        assert_eq!(
            lines,
            [
                " ✓ done for you",
                "   8 older copies moved to origin's copy",
                " details   /r/report.md  · or run with --verbose",
            ]
        );
    }

    /// FR-008, edge case "a narrow terminal": item text wraps, each command
    /// line is drawn whole and once at 60, 100 and 160 columns.
    #[test]
    fn the_short_ending_draws_each_command_whole_at_any_width() {
        let commands = [
            "       debaser push",
            "       fix-jump-to-blocked: git show 1a2b3c4",
            "       status-indicator-room: git show 5d6e7f8",
            "       accept and push: debaser push fix-jump-to-blocked status-indicator-room",
        ];
        for width in [60, 100, 160] {
            let lines = card(&ended_with(Some(corgi_ending()), &[], false), width, false);
            for command in commands {
                assert_eq!(lines.iter().filter(|l| *l == command).count(), 1, "{width}: {lines:#?}");
            }
            for line in lines.iter().filter(|l| !commands.contains(&l.as_str())) {
                assert!(text_width(line) <= width, "{width}: {line:?}");
            }
        }
    }

    /// FR-007: with a short ending the card lists no branch that needs a look
    /// (an item does) and no flaky retry (a done line counts it); a rejected
    /// harness try keeps its line.
    #[test]
    fn a_short_ending_replaces_the_cards_own_list_and_its_flaky_lines() {
        let lines = card(&ended_with(Some(corgi_ending()), &[], true), 100, false);
        assert!(!has(&lines, |l| l.contains("may be flaky")), "{lines:#?}");
        assert!(!has(&lines, |l| l.starts_with(" ✗ 001-voice-dictation")), "{lines:#?}");
        assert!(
            has(&lines, |l| l
                == " ↻ retried fix-jump-to-blocked: a try was rejected, its fix broke lint"),
            "{lines:#?}"
        );
        // Without one (`--verbose`), the card is today's: its flaky line and the details.
        let lines = card(
            &ended_with(
                None,
                &[
                    "  rebased fix-jump-to-blocked: a to b (clean)",
                    "  report: /r/report.md",
                ],
                true,
            ),
            100,
            false,
        );
        assert!(has(&lines, |l| l.contains("may be flaky")), "{lines:#?}");
        assert!(
            has(&lines, |l| l == "  rebased fix-jump-to-blocked: a to b (clean)"),
            "{lines:#?}"
        );
        assert!(
            !has(&lines, |l| l.contains("needs you") || l.starts_with(" details ")),
            "{lines:#?}"
        );
    }

    /// FR-008: in the details a `push:` or `retry:` command is drawn whole,
    /// as the block's commands are, also with a long branch name at 60 columns.
    #[test]
    fn the_details_draw_push_and_retry_commands_whole() {
        let long = "a-branch-name-that-is-exactly-fifty-characters-lon";
        assert_eq!(long.len(), 50);
        let retry = format!("  retry: debaser push {long}");
        let push = format!("  push: debaser push {long}");
        let refused = format!(
            "  push of {long} refused: ! [remote rejected] {long} -> {long} (pre-receive hook declined) (/r/rebase/x-push.log)"
        );
        let lines = card(
            &ended_with(None, &[&refused, &retry, &push, "  report: /r/report.md"], false),
            60,
            false,
        );
        assert_eq!(lines.iter().filter(|l| **l == retry).count(), 1, "{lines:#?}");
        assert_eq!(lines.iter().filter(|l| **l == push).count(), 1, "{lines:#?}");
        // The refusal itself wraps as any line does.
        assert!(
            lines
                .iter()
                .filter(|l| l.contains("refused"))
                .all(|l| text_width(l) <= 60)
        );
    }

    #[test]
    fn a_running_attribute_stage_shows_the_phase_and_the_patch() {
        let state = running(B::default());
        let state = apply(&state, &stage(Stage::Attribute, StageState::Start), NOW);
        let state = apply(
            &state,
            &RunEvent::AttributeProgress {
                step: "test".into(),
                phase: Some(AttributePhase::Search),
                patch: Some("#231".into()),
                other: None,
                index: Some(2),
                total: Some(5),
            },
            NOW + s(1),
        );
        let lines: Vec<String> = frame_of(&state, 100, NOW + s(2), false, false, None)
            .iter()
            .map(|line| plain(line))
            .collect();
        assert!(
            lines.iter().any(|line| line.contains("attribute"))
                && lines.iter().any(|line| line.contains("test: merge 2 of 5 · #231")),
            "{lines:#?}"
        );

        let mut crowded = running(B {
            stages: vec![
                Stage::Fetch,
                Stage::Rebase,
                Stage::Merge,
                Stage::Verify,
                Stage::Accept,
                Stage::AfterBuild,
            ],
            ..B::default()
        });
        for completed in [
            Stage::Fetch,
            Stage::Rebase,
            Stage::Merge,
            Stage::Verify,
            Stage::Accept,
            Stage::AfterBuild,
        ] {
            crowded = apply(&crowded, &stage(completed, StageState::Done), NOW);
        }
        let crowded = apply(&crowded, &stage(Stage::Attribute, StageState::Start), NOW);
        let crowded = apply(
            &crowded,
            &RunEvent::AttributeProgress {
                step: "test".into(),
                phase: Some(AttributePhase::Search),
                patch: Some("#231".into()),
                other: None,
                index: Some(1),
                total: Some(5),
            },
            NOW + s(1),
        );
        let limited = frame_of(&crowded, 100, NOW + s(2), false, false, Some(13));
        assert!(limited.len() <= 13, "{limited:#?}");

        let busy = running(B {
            stages: vec![
                Stage::Fetch,
                Stage::Rebase,
                Stage::Merge,
                Stage::Verify,
                Stage::Accept,
                Stage::AfterBuild,
            ],
            ..B::default()
        });
        let busy = apply(&busy, &stage(Stage::Attribute, StageState::Start), NOW);
        let busy = apply(
            &busy,
            &RunEvent::AttributeProgress {
                step: "test".into(),
                phase: Some(AttributePhase::Search),
                patch: Some("#231".into()),
                other: None,
                index: Some(1),
                total: Some(5),
            },
            NOW + s(1),
        );
        let busy_limited = frame_of(&busy, 100, NOW + s(2), false, false, Some(14));
        assert!(
            busy_limited.len() <= 14 && has(&busy_limited, |line| line.contains("attribute")),
            "{busy_limited:#?}"
        );

        let mut crowded = running(B {
            stages: vec![
                Stage::Fetch,
                Stage::Rebase,
                Stage::Merge,
                Stage::Verify,
                Stage::Accept,
                Stage::AfterBuild,
            ],
            ..B::default()
        });
        for completed in [
            Stage::Fetch,
            Stage::Rebase,
            Stage::Merge,
            Stage::Verify,
            Stage::Accept,
            Stage::AfterBuild,
        ] {
            crowded = apply(&crowded, &stage(completed, StageState::Done), NOW);
        }
        let crowded = apply(&crowded, &stage(Stage::Attribute, StageState::Start), NOW);
        let crowded = apply(
            &crowded,
            &RunEvent::AttributeProgress {
                step: "test".into(),
                phase: Some(AttributePhase::Search),
                patch: Some("#231".into()),
                other: None,
                index: Some(1),
                total: Some(5),
            },
            NOW + s(1),
        );
        let limited = frame_of(&crowded, 100, NOW + s(2), false, false, Some(13));
        assert!(limited.len() <= 13, "{limited:#?}");
    }
}
