//! Terminal output for debaser's views (port of `src/live/term.ts`): colors,
//! hyperlinks, aligned tables, and the escape sequences the live view draws
//! with (synchronized output, cursor, tab progress, notifications, scroll
//! region, restore). Colors and links are only written to a terminal
//! (`color`); piped output stays plain.

use unicode_segmentation::UnicodeSegmentation;

use crate::core::text::{js_round, js_trim_end};
use crate::live::events::Stage;
use crate::live::width::{fit, width};

const RESET: &str = "\x1b[0m";

/// A color or style for a piece of text; `None` in a [`Cell`] means plain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Bold,
    Dim,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
}

impl Tone {
    fn sgr(self) -> &'static str {
        match self {
            Tone::Bold => "\x1b[1m",
            Tone::Dim => "\x1b[2m",
            Tone::Red => "\x1b[31m",
            Tone::Green => "\x1b[32m",
            Tone::Yellow => "\x1b[33m",
            Tone::Blue => "\x1b[34m",
            Tone::Magenta => "\x1b[35m",
            Tone::Cyan => "\x1b[36m",
        }
    }
}

/// One table cell: its plain text, a color, and a link target.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    pub tone: Option<Tone>,
    pub url: Option<String>,
}

impl Cell {
    pub fn plain(text: impl Into<String>) -> Cell {
        Cell {
            text: text.into(),
            ..Cell::default()
        }
    }

    pub fn toned(text: impl Into<String>, tone: Option<Tone>) -> Cell {
        Cell {
            text: text.into(),
            tone,
            url: None,
        }
    }
}

/// `text` in `tone` on a terminal.
pub fn paint(text: &str, tone: Option<Tone>, color: bool) -> String {
    match tone {
        Some(t) if color => format!("{}{text}{RESET}", t.sgr()),
        _ => text.to_string(),
    }
}

/// `#rrggbb` as its three channels; anything else is gray.
fn channels(hex: &str) -> [u8; 3] {
    let h = hex.strip_prefix('#').unwrap_or(hex);
    let parse = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    if h.len() == 6
        && h.chars().all(|c| c.is_ascii_hexdigit())
        && let (Some(r), Some(g), Some(b)) = (parse(0), parse(2), parse(4))
    {
        return [r, g, b];
    }
    [128, 128, 128]
}

/// The color `t` of the way from `from` to `to` (0 to 1), as `#rrggbb`.
pub fn mix(from: &str, to: &str, t: f64) -> String {
    let (a, b) = (channels(from), channels(to));
    let at = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    let mut out = String::from("#");
    for i in 0..3 {
        let v = f64::from(a[i]);
        let n = js_round(v + (f64::from(b[i]) - v) * at);
        out.push_str(&format!("{n:02x}"));
    }
    out
}

/// `text` in a 24-bit color.
pub fn rgb(text: &str, hex: &str, color: bool) -> String {
    if !color || text.is_empty() {
        return text.to_string();
    }
    let [r, g, b] = channels(hex);
    format!("\x1b[38;2;{r};{g};{b}m{text}{RESET}")
}

/// `text` with its color going from `from` to `to`, one step per grapheme.
pub fn gradient(text: &str, from: &str, to: &str, color: bool) -> String {
    if !color || text.is_empty() {
        return text.to_string();
    }
    let parts: Vec<&str> = text.graphemes(true).collect();
    let steps = parts.len().saturating_sub(1).max(1) as f64;
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        let [r, g, b] = channels(&mix(from, to, i as f64 / steps));
        out.push_str(&format!("\x1b[38;2;{r};{g};{b}m{part}"));
    }
    out.push_str(RESET);
    out
}

/// The colors the tool's name goes through in every view's title: the live
/// view, `list` and `status`.
pub const TITLE_GRADIENT: (&str, &str) = ("#7dcfff", "#bb9af7");

/// debaser's name as the views' titles show it.
pub fn title(color: bool) -> String {
    gradient("debaser", TITLE_GRADIENT.0, TITLE_GRADIENT.1, color)
}

/// Each stage's color in the live view; merge goes on to [`stage_gradient`]'s end.
pub fn stage_color(stage: Stage) -> &'static str {
    match stage {
        Stage::Fetch => "#7dcfff",
        Stage::Rebase => "#7aa2f7",
        Stage::Merge => "#9ece6a",
        Stage::Verify => "#e0af68",
        Stage::Accept => "#ff9e64",
        Stage::AfterBuild => "#73daca",
        Stage::Push => "#7dcfff",
        Stage::Publish => "#9d7cd8",
        Stage::Attribute => "#bb9af7",
    }
}

/// The stages drawn as a gradient: merge goes from green to violet.
pub fn stage_gradient(stage: Stage) -> Option<(&'static str, &'static str)> {
    match stage {
        Stage::Merge => Some(("#9ece6a", "#bb9af7")),
        _ => None,
    }
}

/// `text` without control characters: what git, a check or a remote says
/// reaches a terminal as text, never as escape codes (spec 013).
pub fn printable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

/// A link target debaser draws: a web or file page without a control
/// character, which would end the link early (spec 013, FR-018).
pub fn safe_url(url: &str) -> bool {
    ["https://", "http://", "file://"].iter().any(|s| url.starts_with(s)) && !url.chars().any(char::is_control)
}

/// `text` as an OSC 8 hyperlink, underlined so it looks like one; a reset
/// inside the text keeps the underline. Plain off a terminal or without a URL.
pub fn link(text: &str, url: Option<&str>, on: bool) -> String {
    match url {
        // Any other target: the text alone.
        Some(url) if on && safe_url(url) => {
            let underlined = format!("\x1b[4m{}\x1b[24m", text.replace(RESET, &format!("{RESET}\x1b[4m")));
            format!("\x1b]8;;{url}\x1b\\{underlined}\x1b]8;;\x1b\\")
        }
        _ => text.to_string(),
    }
}

/// How narrow the last column may get before it stops being cut to fit.
const MIN_LAST: usize = 12;

/// How a [`table`] is drawn.
#[derive(Debug, Clone, Copy)]
pub struct TableOpts {
    pub color: bool,
    /// The terminal's width: the last column is cut with `…` to fit.
    pub columns: Option<u16>,
    /// Spaces after each column but the last (0.1.2's default is 3).
    pub gap: usize,
}

impl TableOpts {
    pub fn new(color: bool) -> TableOpts {
        TableOpts {
            color,
            columns: None,
            gap: 3,
        }
    }
}

/// Aligned rows under a dim header. Widths come from the plain text, so colors
/// and links never shift a column.
pub fn table(header: &[&str], rows: &[Vec<Cell>], o: TableOpts) -> Vec<String> {
    let mut all: Vec<Vec<Cell>> = vec![header.iter().map(|h| Cell::toned(*h, Some(Tone::Dim))).collect()];
    all.extend(rows.iter().cloned());
    let widths: Vec<usize> = (0..header.len().saturating_sub(1))
        .map(|i| {
            all.iter()
                .map(|row| row.get(i).map(|c| width(&c.text)).unwrap_or(0))
                .max()
                .unwrap_or(0)
                + o.gap
        })
        .collect();
    // JavaScript's `Infinity` when no width is known.
    let room = o
        .columns
        .map(|c| MIN_LAST.max((c as usize).saturating_sub(widths.iter().sum())));
    let show = |c: &Cell, cells: Option<usize>| {
        let text = match (cells, room) {
            (None, Some(room)) => fit(&c.text, room),
            _ => c.text.clone(),
        };
        let mut s = paint(&link(&text, c.url.as_deref(), o.color), c.tone, o.color);
        if let Some(cells) = cells {
            s.push_str(&" ".repeat(cells.saturating_sub(width(&text))));
        }
        s
    };
    all.iter()
        .map(|row| {
            let line: String = row
                .iter()
                .enumerate()
                .map(|(i, c)| show(c, widths.get(i).copied()))
                .collect();
            js_trim_end(&line).to_string()
        })
        .collect()
}

/// Synchronized output (DEC mode 2026): the terminal shows what comes between
/// on and off at once, so a redrawn frame never flickers.
pub fn sync(on: bool) -> &'static str {
    if on { "\x1b[?2026h" } else { "\x1b[?2026l" }
}

/// Shows or hides the cursor.
pub fn cursor(show: bool) -> &'static str {
    if show { "\x1b[?25h" } else { "\x1b[?25l" }
}

/// The state [`tab_progress`] shows in the tab or dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabState {
    On,
    Error,
    Off,
}

/// Progress in the tab or dock (OSC 9;4): `On` with a percent, `Error` for a
/// stop, `Off` to clear it. A percent that is not finite is left out.
pub fn tab_progress(state: TabState, percent: Option<f64>) -> String {
    if state == TabState::Off {
        return "\x1b]9;4;0;\x07".to_string();
    }
    let n = match percent {
        Some(p) if p.is_finite() => js_round(p.clamp(0.0, 100.0)).to_string(),
        _ => String::new(),
    };
    format!("\x1b]9;4;{};{n}\x07", if state == TabState::On { 1 } else { 2 })
}

/// A desktop notification (OSC 9). Control characters would end the sequence
/// early, so they are dropped and line breaks become spaces.
pub fn notify(body: &str) -> String {
    let mut text = String::with_capacity(body.len());
    let mut in_break = false;
    for c in body.chars() {
        if c == '\r' || c == '\n' {
            if !in_break {
                text.push(' ');
            }
            in_break = true;
            continue;
        }
        in_break = false;
        if (c as u32) < 0x20 || c == '\x7f' {
            continue;
        }
        text.push(c);
    }
    format!("\x1b]9;{text}\x07")
}

/// Limits scrolling to rows `top` to `bottom` (1-based); `bottom` `None` resets
/// it to the whole screen. Terminals move the cursor home after either.
pub fn scroll_region(top: usize, bottom: Option<usize>) -> String {
    match bottom {
        None => "\x1b[r".to_string(),
        Some(bottom) => format!("\x1b[{top};{bottom}r"),
    }
}

/// Puts the terminal back as the live view found it: cursor shown, tab
/// progress cleared, whole-screen scrolling, synchronized output ended. The
/// region reset sits between cursor save and restore, since it moves the
/// cursor home and the shell prompt would come up over the output.
pub fn restore() -> String {
    format!(
        "{}{}\x1b7{}\x1b8{}",
        cursor(true),
        tab_progress(TabState::Off, None),
        scroll_region(1, None),
        sync(false)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_escape_helpers_write_0_1_2_s_bytes() {
        assert_eq!(sync(true), "\x1b[?2026h");
        assert_eq!(sync(false), "\x1b[?2026l");
        assert_eq!(cursor(false), "\x1b[?25l");
        assert_eq!(cursor(true), "\x1b[?25h");
        assert_eq!(tab_progress(TabState::Off, Some(50.0)), "\x1b]9;4;0;\x07");
        assert_eq!(tab_progress(TabState::On, Some(42.5)), "\x1b]9;4;1;43\x07");
        assert_eq!(tab_progress(TabState::On, Some(140.0)), "\x1b]9;4;1;100\x07");
        assert_eq!(tab_progress(TabState::Error, None), "\x1b]9;4;2;\x07");
        assert_eq!(tab_progress(TabState::Error, Some(f64::NAN)), "\x1b]9;4;2;\x07");
        assert_eq!(scroll_region(2, Some(24)), "\x1b[2;24r");
        assert_eq!(scroll_region(1, None), "\x1b[r");
        assert_eq!(restore(), "\x1b[?25h\x1b]9;4;0;\x07\x1b7\x1b[r\x1b8\x1b[?2026l");
        assert_eq!(
            notify("debaser: build\r\n\nfinished\x07\x1b[0m in 2m\x7f"),
            "\x1b]9;debaser: build finished[0m in 2m\x07"
        );
        assert_eq!(stage_color(Stage::AfterBuild), "#73daca");
        assert_eq!(stage_color(Stage::Publish), "#9d7cd8");
        assert_eq!(stage_gradient(Stage::Merge), Some(("#9ece6a", "#bb9af7")));
        assert_eq!(stage_gradient(Stage::Verify), None);
    }

    #[test]
    fn a_link_is_underlined_so_it_looks_like_one_through_any_reset_inside_it_and_plain_off_a_terminal() {
        assert_eq!(
            link("acme/gizmo#5", Some("https://github.com/acme/gizmo/pull/5"), true),
            "\x1b]8;;https://github.com/acme/gizmo/pull/5\x1b\\\x1b[4macme/gizmo#5\x1b[24m\x1b]8;;\x1b\\"
        );
        let painted = format!("{}b", paint("a", Some(Tone::Red), true));
        assert!(link(&painted, Some("https://x"), true).contains("\x1b[0m\x1b[4mb\x1b[24m"));
        assert_eq!(
            link("acme/gizmo#5", Some("https://github.com/acme/gizmo/pull/5"), false),
            "acme/gizmo#5"
        );
        assert_eq!(link("plain", None, true), "plain");
    }

    #[test]
    fn the_title_goes_through_the_gradient_on_a_terminal_only() {
        assert_eq!(title(false), "debaser");
        let t = title(true);
        assert!(t.starts_with("\x1b[38;2;125;207;255md"), "{t:?}");
        assert!(t.ends_with("\x1b[38;2;187;154;247mr\x1b[0m"), "{t:?}");
        assert_eq!(mix("#000000", "#ffffff", 0.5), "#808080");
    }

    #[test]
    fn a_table_aligns_on_the_plain_text_and_cuts_only_the_last_column() {
        let rows = vec![
            vec![Cell::toned("1", Some(Tone::Dim)), Cell::plain("a long description")],
            vec![Cell::toned("10", Some(Tone::Dim)), Cell::plain("b")],
        ];
        let o = TableOpts {
            color: false,
            columns: None,
            gap: 2,
        };
        assert_eq!(
            table(&["#", "TEXT"], &rows, o),
            ["#   TEXT", "1   a long description", "10  b"]
        );
        let narrow = TableOpts { columns: Some(10), ..o };
        // The last column keeps at least 12 cells, however narrow the terminal.
        assert_eq!(table(&["#", "TEXT"], &rows, narrow)[1], "1   a long desc…");
        let colored = table(&["#", "TEXT"], &rows, TableOpts { color: true, ..o });
        assert_eq!(colored[2], "\x1b[2m10\x1b[0m  b");
    }
}
