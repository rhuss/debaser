//! Draws the live view on a terminal (port of `src/live/screen.ts`): frames
//! redrawn in place below the command line, or (`verbose`) pinned at the top
//! with the log scrolling below them. All output goes through `write`, so the
//! screen can be tested and can run on the drawing thread. Every frame is one
//! synchronized write.

use crate::live::term;
use crate::live::width::width;

/// Rows a pinned frame always leaves for the log below it.
const LOG_ROWS: usize = 5;

const CLEAR_LINE: &str = "\x1b[2K";
const CLEAR_BELOW: &str = "\x1b[0J";

/// `CUP` to the first column of `row` (1-based).
fn at(row: usize) -> String {
    format!("\x1b[{row};1H")
}

/// Rows `w` cells take at `cols` columns: at least one.
fn rows_for(w: usize, cols: usize) -> usize {
    w.div_ceil(cols).max(1)
}

/// The end of the escape sequence that starts at `chars[i]` (an ESC), as 0.1.2's
/// `controls` pattern takes it: a CSI with its final byte, an OSC up to BEL or
/// ST (or the next ESC), or ESC with at most one following character that is
/// neither `[` nor `]`.
fn escape_end(chars: &[char], i: usize) -> usize {
    let n = chars.len();
    if chars.get(i + 1) == Some(&'[') {
        let mut j = i + 2;
        while j < n && ('\x30'..='\x3f').contains(&chars[j]) {
            j += 1;
        }
        while j < n && ('\x20'..='\x2f').contains(&chars[j]) {
            j += 1;
        }
        if j < n && ('\x40'..='\x7e').contains(&chars[j]) {
            return j + 1;
        }
    }
    if chars.get(i + 1) == Some(&']') {
        let mut j = i + 2;
        while j < n && chars[j] != '\x07' && chars[j] != '\x1b' {
            j += 1;
        }
        if j < n && chars[j] == '\x07' {
            return j + 1;
        }
        if j + 1 < n && chars[j] == '\x1b' && chars[j + 1] == '\\' {
            return j + 2;
        }
        return j;
    }
    match chars.get(i + 1) {
        Some('[' | ']') | None => i + 1,
        Some(_) => i + 2,
    }
}

/// Whether a log line keeps an escape sequence: colors and complete OSC 8 links.
fn kept(seq: &str) -> bool {
    if let Some(params) = seq.strip_prefix("\x1b[").and_then(|s| s.strip_suffix('m')) {
        return params.chars().all(|c| c.is_ascii_digit() || c == ';' || c == ':');
    }
    let Some(body) = seq.strip_prefix("\x1b]8;") else {
        return false;
    };
    let body = body.strip_suffix('\x07').or_else(|| body.strip_suffix("\x1b\\"));
    // JavaScript's `.` stops at line terminators.
    body.is_some_and(|b| !b.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
}

/// Control characters other than tab, newline's neighbours aside: what 0.1.2's
/// `[\x00-\x08\x0a-\x1a\x1c-\x1f\x7f-\x9f]` drops.
fn control(c: char) -> bool {
    matches!(c, '\x00'..='\x08' | '\x0a'..='\x1a' | '\x1c'..='\x1f' | '\x7f'..='\u{9f}')
}

/// A log line as it may go on screen: only the text after its last carriage
/// return (what a progress bar leaves), no cursor movement or other control,
/// tabs as spaces, and colors reset at the end. Its rows can then be counted.
fn tidy(line: &str) -> String {
    let text = line.trim_end_matches('\r');
    let last = text.rfind('\r').map_or(text, |at| &text[at + 1..]);
    let chars: Vec<char> = last.chars().collect();
    let mut shown = String::with_capacity(last.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\x1b' {
            let end = escape_end(&chars, i);
            let seq: String = chars[i..end].iter().collect();
            if kept(&seq) {
                shown.push_str(&seq);
            }
            i = end;
            continue;
        }
        if !control(c) {
            shown.push(c);
        }
        i += 1;
    }
    let mut out = String::with_capacity(shown.len());
    for (i, part) in shown.split('\t').enumerate() {
        if i > 0 {
            out.push_str(&" ".repeat(8 - width(&out) % 8));
        }
        out.push_str(part);
    }
    if out.contains("\x1b[") && !(out.ends_with("\x1b[m") || out.ends_with("\x1b[0m")) {
        out.push_str("\x1b[0m");
    }
    out
}

/// Where a [`Screen`] writes and how it learns the terminal's size.
pub struct ScreenIo {
    pub write: Box<dyn FnMut(&str) + Send>,
    pub rows: Box<dyn Fn() -> usize + Send>,
    pub cols: Box<dyn Fn() -> usize + Send>,
}

/// The live view's terminal: inline frames, or a pinned frame over the log.
pub struct Screen {
    io: ScreenIo,
    verbose: bool,
    /// Inline: the width of each line of the frame above the cursor, to move
    /// back over on the next draw.
    shown: Vec<usize>,
    hidden: bool,
    paused: bool,
    done: bool,
    /// Verbose: the old screen was pushed into the scrollback and a frame pinned.
    pinned: bool,
    /// Verbose: the rows the pinned frame takes, and the terminal size it was drawn at.
    top: usize,
    painted: String,
    /// Verbose: the scroll region last set, and the terminal size it was set at
    /// (a resize resets it).
    region: String,
    region_size: String,
    /// Verbose: the row the next log line goes to.
    next: usize,
    /// Verbose: every log line, written to the scrollback at the end.
    logged: Vec<String>,
    /// Verbose: log lines not on screen yet (before the first frame, or while suspended).
    waiting: Vec<String>,
}

impl Screen {
    pub fn new(io: ScreenIo, verbose: bool) -> Screen {
        Screen {
            io,
            verbose,
            shown: Vec::new(),
            hidden: false,
            paused: false,
            done: false,
            pinned: false,
            top: 0,
            painted: String::new(),
            region: String::new(),
            region_size: String::new(),
            next: 1,
            logged: Vec::new(),
            waiting: Vec::new(),
        }
    }

    fn rows(&self) -> usize {
        (self.io.rows)()
    }

    fn cols(&self) -> usize {
        (self.io.cols)()
    }

    fn size(&self) -> String {
        format!("{}x{}", self.rows(), self.cols())
    }

    fn write(&mut self, s: &str) {
        (self.io.write)(s);
    }

    /// Replaces the frame on screen with `lines`, cut to what fits.
    pub fn draw(&mut self, lines: &[String]) {
        if self.paused || self.done {
            return;
        }
        let body = if self.verbose {
            self.pin(lines)
        } else {
            self.inline(lines)
        };
        self.write(&format!("{}{body}{}", term::sync(true), term::sync(false)));
    }

    /// The lines a frame has room for: inline all rows but the cursor's, pinned
    /// all but the rows left for the log. A longer frame is cut from the bottom.
    pub fn room(&self) -> usize {
        self.rows()
            .saturating_sub(if self.verbose { LOG_ROWS } else { 1 })
            .max(1)
    }

    /// Verbose: adds `lines` to the log under the frame. Ignored otherwise.
    pub fn log(&mut self, lines: &[String]) {
        if !self.verbose || self.done {
            return;
        }
        let tidied: Vec<String> = lines.iter().flat_map(|l| l.split('\n')).map(tidy).collect();
        self.logged.extend(tidied.iter().cloned());
        self.waiting.extend(tidied);
        if self.pinned && !self.paused {
            let flushed = self.flush();
            self.write(&format!("{}{flushed}{}", term::sync(true), term::sync(false)));
        }
    }

    /// Verbose: adds `lines` to the log the finish writes to the scrollback,
    /// without writing them now: what went to the terminal some other way, like
    /// a question and its answer. Ignored otherwise.
    pub fn keep(&mut self, lines: &[String]) {
        if !self.verbose || self.done {
            return;
        }
        self.logged.extend(lines.iter().flat_map(|l| l.split('\n')).map(tidy));
    }

    /// Stops drawing and shows the cursor so a question can be asked: inline,
    /// the frame is cleared first (the question names what it is about), so no
    /// stale frame stays in the scrollback; pinned, it stays at the top.
    pub fn suspend(&mut self) {
        if self.paused || self.done {
            return;
        }
        self.paused = true;
        self.hidden = false;
        let clear = if self.verbose { String::new() } else { self.erase() };
        self.shown.clear();
        let park = if self.pinned { at(self.next) } else { String::new() };
        self.write(&format!("{clear}{park}{}", term::cursor(true)));
    }

    /// Draws again after `suspend`, hiding the cursor.
    pub fn resume(&mut self) {
        if !self.paused || self.done {
            return;
        }
        self.paused = false;
        // The question and its answer took rows in the log we can't count:
        // go on from the last row, where the region scrolls.
        if self.pinned {
            self.next = self.rows();
        }
        let hide = self.hide();
        let flushed = if self.pinned { self.flush() } else { String::new() };
        self.write(&format!("{}{hide}{flushed}{}", term::sync(true), term::sync(false)));
    }

    /// Replaces the frame with `card`, which stays in the scrollback, and puts
    /// the terminal back. Verbose writes the whole log above the card first,
    /// since the lines that scrolled in the region never reached the scrollback.
    pub fn finish(&mut self, card: &[String]) {
        if self.done {
            return;
        }
        self.done = true;
        let mut out = term::sync(true).to_string();
        if !self.verbose {
            out.push_str(&self.erase());
        } else {
            // The whole screen scrolls again and the replay starts from the top,
            // so the region reset may home the cursor here.
            if self.pinned {
                out.push_str(&term::scroll_region(1, None));
                out.push_str("\x1b[H");
                out.push_str(CLEAR_BELOW);
            }
            for l in &self.logged {
                out.push_str(l);
                out.push('\n');
            }
        }
        for l in card {
            out.push_str(l);
            out.push('\n');
        }
        out.push_str(&term::restore());
        self.write(&out);
    }

    /// What puts the terminal back from where this screen left it (a pinned
    /// frame also moves the cursor below the log). Not written: the caller
    /// writes it, from whichever thread is still running.
    pub fn restore(&self) -> String {
        let below = if self.pinned && !self.done {
            format!("{}\n", at(self.rows()))
        } else {
            String::new()
        };
        format!("{}{below}", term::restore())
    }

    fn hide(&mut self) -> String {
        if self.hidden {
            return String::new();
        }
        self.hidden = true;
        term::cursor(false).to_string()
    }

    /// Moves up over the frame drawn last and clears from there. A narrower
    /// terminal rewraps (reflows) the old frame's lines: each takes as many rows
    /// as its width needs at the new width, and a wider one keeps one row each.
    fn erase(&mut self) -> String {
        let cols = self.cols().max(1);
        let n: usize = self.shown.iter().map(|w| rows_for(*w, cols)).sum();
        self.shown.clear();
        if n > 0 {
            format!("\x1b[{n}A{CLEAR_BELOW}")
        } else {
            String::new()
        }
    }

    fn inline(&mut self, lines: &[String]) -> String {
        let frame = &lines[..lines.len().min(self.room())];
        let mut out = self.erase();
        out.push_str(&self.hide());
        for l in frame {
            out.push_str(l);
            out.push('\n');
        }
        self.shown = frame.iter().map(|l| width(l)).collect();
        out
    }

    fn pin(&mut self, lines: &[String]) -> String {
        let rows = self.rows();
        let frame = &lines[..lines.len().min(self.room())];
        let size = self.size();
        let mut out = String::new();
        let mut clear = self.top;
        if !self.pinned {
            // Push what was on screen into the scrollback, leaving it blank.
            out.push_str(&"\n".repeat(rows));
            self.pinned = true;
        } else if size != self.painted {
            // A resize rewrapped the frame and the log into rows that can't be known:
            // clear them all, then draw the frame and the end of the log again.
            clear = rows;
            let keep = rows.saturating_sub(frame.len()).max(1);
            self.waiting = self.logged[self.logged.len().saturating_sub(keep)..].to_vec();
            self.next = frame.len() + 1;
        }
        self.painted = size;
        out.push_str(&self.hide());
        for (i, l) in frame.iter().enumerate() {
            out.push_str(&at(i + 1));
            out.push_str(CLEAR_LINE);
            out.push_str(l);
        }
        for row in frame.len() + 1..=clear {
            out.push_str(&at(row));
            out.push_str(CLEAR_LINE);
        }
        self.top = frame.len();
        out.push_str(&self.margins());
        out.push_str(&self.flush());
        out
    }

    /// The scroll region below the frame, when it isn't set as it should be:
    /// the frame's height or the terminal's size changed (a resize resets the
    /// region). Keeps the next log row inside it.
    fn margins(&mut self) -> String {
        let rows = self.rows();
        let size = self.size();
        let region = term::scroll_region(self.top + 1, Some(rows));
        self.next = rows.min(self.next.max(self.top + 1));
        if region == self.region && size == self.region_size {
            return String::new();
        }
        self.region = region.clone();
        self.region_size = size;
        region
    }

    /// Writes the waiting log lines from the next log row. A line at the last
    /// row scrolls the region, so the frame above stays put.
    fn flush(&mut self) -> String {
        if self.waiting.is_empty() {
            return String::new();
        }
        let rows = self.rows();
        let cols = self.cols().max(1);
        // Setting the region moves the cursor home, so it comes first.
        let mut out = self.margins();
        out.push_str(&at(self.next));
        for line in std::mem::take(&mut self.waiting) {
            out.push_str(CLEAR_LINE);
            out.push_str(&line);
            out.push('\n');
            self.next = rows.min(self.next + rows_for(width(&line), cols));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    const ON: &str = "\x1b[?2026h";
    const OFF: &str = "\x1b[?2026l";

    /// A screen writing into `out`, at 24 rows and 80 columns unless told otherwise.
    struct Fake {
        out: Arc<Mutex<Vec<String>>>,
        rows: Arc<AtomicUsize>,
        cols: Arc<AtomicUsize>,
        screen: Screen,
    }

    impl Fake {
        fn new(rows: usize, cols: usize, verbose: bool) -> Fake {
            let out = Arc::new(Mutex::new(Vec::new()));
            let (r, c) = (Arc::new(AtomicUsize::new(rows)), Arc::new(AtomicUsize::new(cols)));
            let (w, rr, cc) = (out.clone(), r.clone(), c.clone());
            let io = ScreenIo {
                write: Box::new(move |s| w.lock().unwrap().push(s.to_string())),
                rows: Box::new(move || rr.load(Ordering::SeqCst)),
                cols: Box::new(move || cc.load(Ordering::SeqCst)),
            };
            Fake {
                out,
                rows: r,
                cols: c,
                screen: Screen::new(io, verbose),
            }
        }

        fn inline() -> Fake {
            Fake::new(24, 80, false)
        }

        fn verbose() -> Fake {
            Fake::new(24, 80, true)
        }

        fn out(&self) -> Vec<String> {
            self.out.lock().unwrap().clone()
        }

        fn last(&self) -> String {
            self.out().last().cloned().unwrap_or_default()
        }

        fn all(&self) -> String {
            self.out().concat()
        }

        fn len(&self) -> usize {
            self.out.lock().unwrap().len()
        }

        fn set_rows(&self, rows: usize) {
            self.rows.store(rows, Ordering::SeqCst);
        }

        fn set_cols(&self, cols: usize) {
            self.cols.store(cols, Ordering::SeqCst);
        }
    }

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn numbered(prefix: &str, n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{prefix}{i}")).collect()
    }

    fn after_on(s: &str) -> &str {
        &s[ON.len()..]
    }

    #[test]
    fn terminal_sequences() {
        assert_eq!(term::sync(true), "\x1b[?2026h");
        assert_eq!(term::sync(false), "\x1b[?2026l");
        assert_eq!(term::cursor(true), "\x1b[?25h");
        assert_eq!(term::cursor(false), "\x1b[?25l");
        assert_eq!(term::tab_progress(term::TabState::On, Some(42.0)), "\x1b]9;4;1;42\x07");
        assert_eq!(
            term::tab_progress(term::TabState::Error, Some(70.0)),
            "\x1b]9;4;2;70\x07"
        );
        assert_eq!(term::tab_progress(term::TabState::Off, None), "\x1b]9;4;0;\x07");
        assert_eq!(
            term::tab_progress(term::TabState::On, Some(140.6)),
            "\x1b]9;4;1;100\x07"
        );
        assert_eq!(term::notify("debaser: built"), "\x1b]9;debaser: built\x07");
        assert_eq!(term::notify("a\x07b\x1bc\nd"), "\x1b]9;abc d\x07");
        assert_eq!(term::scroll_region(6, Some(24)), "\x1b[6;24r");
        assert_eq!(term::scroll_region(1, None), "\x1b[r");
        // The region reset homes the cursor, so it goes between save and restore.
        assert_eq!(term::restore(), "\x1b[?25h\x1b]9;4;0;\x07\x1b7\x1b[r\x1b8\x1b[?2026l");
    }

    #[test]
    fn redraw_replaces_the_previous_frame_in_place() {
        let mut f = Fake::inline();
        f.screen.draw(&lines(&["a", "b"]));
        f.screen.draw(&lines(&["c"]));
        let out = f.out();
        assert_eq!(out.len(), 2);
        for w in &out {
            assert!(w.starts_with(ON) && w.ends_with(OFF));
        }
        assert!(out[0].contains("\x1b[?25l"));
        assert!(out[0].contains("a\nb\n"));
        assert!(!out[0].contains("\x1b[0J"));
        assert!(after_on(&out[1]).starts_with("\x1b[2A"));
        assert!(out[1].contains("\x1b[0J"));
        assert!(out[1].contains("c\n"));
        f.screen.draw(&lines(&["d", "e", "f"]));
        assert!(after_on(&f.out()[2]).starts_with("\x1b[1A"));
    }

    #[test]
    fn a_frame_taller_than_the_terminal_is_cut() {
        let mut f = Fake::inline();
        f.screen.draw(&numbered("line ", 40));
        let all = f.all();
        assert_eq!(all.split('\n').filter(|l| l.contains("line ")).count(), 23);
        assert!(all.contains("line 22\n"));
        assert!(!all.contains("line 23"));
    }

    #[test]
    fn a_narrower_terminal_erases_the_rows_the_old_frame_rewrapped_into() {
        let mut f = Fake::inline();
        f.screen
            .draw(&["x".repeat(70), "\x1b[31my\x1b[0m".to_string(), "z".repeat(80)]);
        f.set_cols(40);
        // 70 cells take 2 rows at 40 columns, the colored y 1, 80 cells 2.
        f.screen.draw(&lines(&["w"]));
        let out = f.out();
        assert!(after_on(&out[1]).starts_with("\x1b[5A\x1b[0J"));
        assert!(out[1].contains("w\n"));
        // At the same width again, it moves up exactly the frame's lines.
        f.screen.draw(&lines(&["v"]));
        assert!(after_on(&f.out()[2]).starts_with("\x1b[1A\x1b[0J"));
    }

    #[test]
    fn a_wider_or_shorter_terminal_erases_one_row_per_line() {
        let mut f = Fake::new(24, 40, false);
        f.screen.draw(&["x".repeat(40), "y".to_string()]);
        f.set_cols(120);
        f.screen.draw(&lines(&["w"]));
        assert!(after_on(&f.out()[1]).starts_with("\x1b[2A\x1b[0J"));
        f.set_rows(10);
        f.screen.draw(&lines(&["v"]));
        assert!(after_on(&f.out()[2]).starts_with("\x1b[1A\x1b[0J"));
    }

    #[test]
    fn a_resized_terminal_repaints_a_pinned_frame_and_the_end_of_its_log() {
        let mut f = Fake::new(12, 80, true);
        f.screen.draw(&lines(&["1", "2"]));
        f.screen.log(&numbered("log ", 20));
        f.screen.draw(&lines(&["1", "2"]));
        // Same size: only the frame's rows are drawn.
        assert!(!f.last().contains("\x1b[12;1H\x1b[2K"));
        f.set_cols(50);
        f.screen.draw(&lines(&["1", "2"]));
        let w = f.last();
        // Every row is cleared, the frame drawn, then the last 10 log lines below it.
        for row in 3..=12 {
            assert!(w.contains(&format!("\x1b[{row};1H\x1b[2K")), "{row}");
        }
        assert!(w.contains("\x1b[1;1H\x1b[2K1"));
        assert!(w.contains("\x1b[3;12r"));
        assert!(w.contains("\x1b[3;1H\x1b[2Klog 10\n"));
        assert!(w.contains("log 19\n"));
        assert!(!w.contains("log 9\n"));
        // The repaint doesn't add to what the finish replays.
        f.screen.finish(&lines(&["done"]));
        assert_eq!(f.last().split("log 19\n").count(), 2);
    }

    #[test]
    fn verbose_pins_the_frame_and_scrolls_the_log_below_it() {
        let mut f = Fake::verbose();
        f.screen.draw(&lines(&["1", "2", "3", "4", "5"]));
        let first = f.out()[0].clone();
        assert!(first.contains(&"\n".repeat(24)));
        assert!(first.starts_with(ON) && first.ends_with(OFF));
        assert!(first.contains("\x1b[1;1H\x1b[2K1"));
        assert!(first.contains("\x1b[5;1H\x1b[2K5"));
        f.screen.log(&lines(&["x"]));
        let text = f.all();
        let region = text.find("\x1b[6;24r").expect("region");
        assert!(text.rfind('x').unwrap() > region);
        assert!(f.last().contains("\x1b[6;1H\x1b[2Kx\n"));
    }

    #[test]
    fn verbose_log_lines_follow_each_other_and_stay_in_the_region() {
        let mut f = Fake::new(10, 80, true);
        f.screen.draw(&lines(&["f1", "f2"]));
        f.screen.log(&lines(&["a", "b"]));
        assert!(f.last().contains("\x1b[3;1H\x1b[2Ka\n"));
        assert!(f.last().contains("b\n"));
        f.screen.log(&["c".repeat(100)]);
        // 100 cells at 80 columns take two rows: a, b, then c from row 5 to 6.
        f.screen.log(&lines(&["d"]));
        assert!(f.last().contains("\x1b[7;1H\x1b[2Kd\n"));
        f.screen.log(&lines(&["e", "f", "g", "h", "i"]));
        f.screen.log(&lines(&["j"]));
        // The log never goes below the last row: the region scrolls instead.
        assert!(f.last().contains("\x1b[10;1H\x1b[2Kj\n"));
    }

    #[test]
    fn verbose_log_lines_lose_control_characters_and_keep_colors() {
        let mut f = Fake::verbose();
        f.screen.draw(&lines(&["f"]));
        f.screen
            .log(&lines(&["a\tb", "50%\r100%", "\x1b[31mred\x1b[0m\x1b[2J\x07"]));
        let w = f.last();
        assert!(w.contains("a       b\n"));
        assert!(w.contains("100%\n"));
        assert!(!w.contains("50%"));
        assert!(w.contains("\x1b[31mred\x1b[0m\n"));
        assert!(!w.contains("\x1b[2J"));
        assert!(!w.contains('\x07'));
    }

    #[test]
    fn a_verbose_frame_leaves_room_for_the_log() {
        let mut f = Fake::verbose();
        f.screen.draw(&numbered("line ", 30));
        let all = f.all();
        assert!(all.contains("line 18"));
        assert!(!all.contains("line 19"));
        assert!(all.contains("\x1b[20;24r"));
    }

    #[test]
    fn a_growing_verbose_frame_moves_the_region_and_the_log_below_it() {
        let mut f = Fake::verbose();
        f.screen.draw(&lines(&["1", "2"]));
        f.screen.log(&lines(&["a"]));
        f.screen.draw(&lines(&["1", "2", "3", "4"]));
        assert!(f.last().contains("\x1b[5;24r"));
        f.screen.log(&lines(&["b"]));
        assert!(f.last().contains("\x1b[5;1H\x1b[2Kb\n"));
    }

    #[test]
    fn log_before_the_first_verbose_draw_shows_once_the_frame_is_pinned() {
        let mut f = Fake::verbose();
        f.screen.log(&lines(&["early"]));
        assert_eq!(f.len(), 0);
        f.screen.draw(&lines(&["f"]));
        assert!(f.all().contains("\x1b[2;1H\x1b[2Kearly\n"));
    }

    #[test]
    fn log_is_ignored_outside_verbose() {
        let mut f = Fake::inline();
        f.screen.draw(&lines(&["a"]));
        f.screen.log(&lines(&["x"]));
        assert_eq!(f.len(), 1);
    }

    #[test]
    fn a_resize_sends_the_scroll_region_again_before_the_next_log_line() {
        let mut f = Fake::verbose();
        f.screen.draw(&lines(&["1", "2"]));
        assert!(f.out()[0].contains("\x1b[3;24r"));
        f.screen.log(&lines(&["a"]));
        assert!(!f.last().contains("\x1b[3;24r"));
        f.set_cols(60);
        f.screen.log(&lines(&["b"]));
        let w = f.last();
        assert!(w.contains("\x1b[3;24r"));
        assert!(w.find("\x1b[3;24r").unwrap() < w.find('b').unwrap());
        f.set_rows(20);
        f.screen.draw(&lines(&["1", "2"]));
        assert!(f.last().contains("\x1b[3;20r"));
        f.screen.log(&lines(&["c"]));
        let region = regex_lite::Regex::new(r"\x1b\[\d+;\d+r").unwrap();
        assert!(!region.is_match(&f.last()));
    }

    #[test]
    fn a_shorter_terminal_keeps_the_next_log_line_on_screen() {
        let mut f = Fake::verbose();
        f.screen.draw(&lines(&["1"]));
        f.screen.log(&numbered("l", 30));
        f.set_rows(12);
        f.screen.log(&lines(&["x"]));
        assert!(f.last().contains("\x1b[2;12r\x1b[12;1H\x1b[2Kx\n"));
    }

    #[test]
    fn kept_lines_come_back_in_the_scrollback_with_the_log() {
        let mut f = Fake::verbose();
        f.screen.draw(&lines(&["frame"]));
        f.screen.log(&lines(&["a"]));
        f.screen.suspend();
        f.screen.resume();
        let n = f.len();
        f.screen.keep(&lines(&["push? y"]));
        assert_eq!(f.len(), n);
        f.screen.log(&lines(&["b"]));
        f.screen.finish(&lines(&["done"]));
        let w = f.last();
        assert!(w.contains("a\npush? y\nb\ndone\n"));
        assert_eq!(w.split("push? y").count(), 2);
    }

    #[test]
    fn keep_is_ignored_inline_where_nothing_is_replayed() {
        let mut f = Fake::inline();
        f.screen.keep(&lines(&["push? y"]));
        f.screen.finish(&lines(&["done"]));
        assert!(!f.all().contains("push? y"));
    }

    #[test]
    fn suspend_clears_the_frame_and_shows_the_cursor_and_resume_hides_it_again() {
        let mut f = Fake::inline();
        f.screen.draw(&lines(&["a", "b"]));
        f.screen.suspend();
        // Inline, the question replaces the frame, so no stale frame stays in the scrollback.
        assert!(f.last().starts_with("\x1b[2A"));
        assert!(f.last().contains("\x1b[?25h"));
        assert!(!f.last().contains("\x1b[?25l"));
        // Nothing is drawn while the question waits for its answer.
        let n = f.len();
        f.screen.draw(&lines(&["c"]));
        assert_eq!(f.len(), n);
        f.screen.resume();
        assert!(f.last().contains("\x1b[?25l"));
        // The next frame goes below the answer.
        f.screen.draw(&lines(&["d"]));
        let up = regex_lite::Regex::new(r"\x1b\[\d+A").unwrap();
        assert!(!up.is_match(&f.last()));
        assert!(f.last().contains("d\n"));
    }

    #[test]
    fn a_verbose_suspend_parks_the_cursor_under_the_log() {
        let mut f = Fake::verbose();
        f.screen.draw(&lines(&["1", "2"]));
        f.screen.log(&lines(&["a"]));
        f.screen.suspend();
        assert!(f.last().contains("\x1b[4;1H"));
        assert!(f.last().contains("\x1b[?25h"));
        f.screen.log(&lines(&["later"]));
        assert!(!f.last().contains("later"));
        f.screen.resume();
        assert!(f.last().contains("later"));
        assert!(f.last().contains("\x1b[?25l"));
    }

    #[test]
    fn finish_leaves_the_card_in_the_scrollback_and_restores_the_terminal() {
        let mut f = Fake::inline();
        f.screen.draw(&lines(&["running"]));
        f.screen.finish(&lines(&["done"]));
        let text = f.all();
        let tail = &text[text.rfind("\x1b[1A").unwrap()..];
        assert!(tail.contains("\x1b[0J"));
        assert!(tail.contains("done\n"));
        assert!(tail.contains("\x1b[?25h"));
        assert!(tail.contains("\x1b]9;4;0;\x07"));
        assert!(tail.contains("\x1b[r"));
        assert!(tail.find("\x1b[?25h").unwrap() > tail.find("done").unwrap());
        assert!(text.ends_with(OFF));
    }

    /// Whether `s` moves the cursor away from where the card ended: cursor up
    /// or position, home, or a region reset not between save and restore.
    fn moves(s: &str) -> bool {
        let movement = regex_lite::Regex::new(r"\x1b\[\d*[ABCDHf]|\x1b\[\d*;\d*[Hf]").unwrap();
        movement.is_match(s) || s.replace("\x1b7\x1b[r\x1b8", "").contains("\x1b[r")
    }

    #[test]
    fn the_cursor_stays_below_the_card_after_finish() {
        for verbose in [false, true] {
            let mut f = Fake::new(24, 80, verbose);
            f.screen.draw(&lines(&["running"]));
            f.screen.log(&lines(&["a"]));
            f.screen.finish(&lines(&["done"]));
            let text = f.all();
            let after = &text[text.rfind("done\n").unwrap() + "done\n".len()..];
            assert_eq!(after, term::restore());
            assert!(!moves(after));
        }
    }

    #[test]
    fn a_verbose_finish_writes_the_whole_log_above_the_card() {
        let mut f = Fake::new(6, 80, true);
        f.screen.draw(&lines(&["frame"]));
        f.screen.log(&numbered("log ", 12));
        f.screen.finish(&lines(&["done"]));
        let w = f.last();
        assert!(w.contains("\x1b[r\x1b[H\x1b[0J"));
        assert!(w.contains(&format!("{}\ndone\n", numbered("log ", 12).join("\n"))));
        assert!(!w.contains("frame"));
        assert!(f.all().ends_with(&term::restore()));
    }

    #[test]
    fn draws_after_finish_write_nothing() {
        let mut f = Fake::inline();
        f.screen.finish(&lines(&["done"]));
        let n = f.len();
        f.screen.draw(&lines(&["again"]));
        f.screen.log(&lines(&["x"]));
        f.screen.resume();
        assert_eq!(f.len(), n);
    }

    #[test]
    fn restore_returns_the_reset_without_writing_it() {
        let mut f = Fake::inline();
        f.screen.draw(&lines(&["a"]));
        let n = f.len();
        assert_eq!(f.screen.restore(), term::restore());
        assert_eq!(f.len(), n);
    }

    #[test]
    fn a_verbose_restore_puts_the_cursor_on_the_last_row() {
        let mut f = Fake::verbose();
        f.screen.draw(&lines(&["a"]));
        assert_eq!(f.screen.restore(), format!("{}\x1b[24;1H\n", term::restore()));
    }

    #[test]
    fn tidy_keeps_colors_and_links_and_drops_everything_else() {
        assert_eq!(tidy("a\tb"), "a       b");
        assert_eq!(tidy("ab\tc\td"), "ab      c       d");
        assert_eq!(tidy("50%\r100%\r\r"), "100%");
        assert_eq!(tidy("\x1b[1;31mred"), "\x1b[1;31mred\x1b[0m");
        assert_eq!(tidy("\x1b[31mred\x1b[m"), "\x1b[31mred\x1b[m");
        assert_eq!(
            tidy("\x1b]8;;https://x\x1b\\link\x1b]8;;\x07"),
            "\x1b]8;;https://x\x1b\\link\x1b]8;;\x07"
        );
        // An OSC without its end, a lone ESC before `[`, cursor moves and C1 controls go.
        assert_eq!(tidy("a\x1b]8;;open"), "a");
        assert_eq!(tidy("a\x1b[\x01b"), "a[b");
        assert_eq!(tidy("\x1b[2Ka\x1b[3Ab\x1bMc\u{85}d\x7f"), "abcd");
        // A window title is not a link, nor is a link with a line break in it.
        assert_eq!(tidy("\x1b]0;title\x07x"), "x");
        assert_eq!(tidy("\x1b]8;;a\nb\x07z"), "z");
        // Tabs stop at every 8th cell, counted in display width.
        assert_eq!(tidy("\x1b[31m日本\tx"), "\x1b[31m日本    x\x1b[0m");
    }

    /// The screen writes what 0.1.x's wrote, byte for byte, for the seeded
    /// random runs of `scripts/gen-render-golden.ts` (draws, log lines, kept
    /// lines, resizes, questions, restores and finishes). The generator was
    /// removed with the TypeScript tree; git history keeps it.
    #[test]
    fn the_screen_writes_what_0_1_x_writes_byte_for_byte() {
        use sha2::{Digest, Sha256};
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/screen-golden.json");
        let runs: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert!(runs.len() >= 100);
        let strings = |v: &serde_json::Value| -> Vec<String> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_string())
                .collect()
        };
        let mut differ = Vec::new();
        for (n, run) in runs.iter().enumerate() {
            let size = |k: &str| run[k].as_u64().unwrap() as usize;
            let mut f = Fake::new(size("rows"), size("cols"), run["verbose"].as_bool().unwrap());
            let mut written: Vec<String> = Vec::new();
            for op in run["ops"].as_array().unwrap() {
                let name = op[0].as_str().unwrap();
                match name {
                    "draw" => f.screen.draw(&strings(&op[1])),
                    "log" => f.screen.log(&strings(&op[1])),
                    "keep" => f.screen.keep(&strings(&op[1])),
                    "finish" => f.screen.finish(&strings(&op[1])),
                    "rows" => f.set_rows(op[1].as_u64().unwrap() as usize),
                    "cols" => f.set_cols(op[1].as_u64().unwrap() as usize),
                    "suspend" => f.screen.suspend(),
                    "resume" => f.screen.resume(),
                    "restore" => {
                        written.extend(f.out.lock().unwrap().drain(..));
                        written.push(format!("<restore {}>", f.screen.restore()));
                    }
                    other => panic!("unknown op {other}"),
                }
            }
            written.extend(f.out.lock().unwrap().drain(..));
            let digest = Sha256::digest(written.join("\u{0}").as_bytes());
            let hash: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
            if run["hash"].as_str() != Some(hash.as_str()) {
                differ.push((n, written));
            }
        }
        let first = differ
            .first()
            .map(|(n, w)| format!("run {n}: {w:?}"))
            .unwrap_or_default();
        assert!(
            differ.is_empty(),
            "{} of {} runs differ: {:?}\n{first}",
            differ.len(),
            runs.len(),
            differ.iter().map(|(n, _)| n).collect::<Vec<_>>()
        );
    }
}
