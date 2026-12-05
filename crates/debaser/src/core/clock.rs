//! Every time debaser reads, wall clock and monotonic alike, so the test hooks
//! (FR-011a) can make recordings deterministic (port of `src/core/clock.ts`).
//!
//! With `DEBASER_TEST_CLOCK=<epoch-ms>` both clocks read `start + step × events`,
//! where `events` counts the run events sent so far and `step` is
//! `DEBASER_TEST_CLOCK_STEP` (default 1000 ms): the clock moves per event, not
//! per read. Unset, they read the real clocks. The variables are read on every call.

use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static STARTED: OnceLock<Instant> = OnceLock::new();

/// The run events counted so far.
#[cfg(not(test))]
mod events {
    use std::sync::atomic::{AtomicU64, Ordering};

    static EVENTS: AtomicU64 = AtomicU64::new(0);

    pub fn get() -> u64 {
        EVENTS.load(Ordering::SeqCst)
    }
    pub fn add() {
        EVENTS.fetch_add(1, Ordering::SeqCst);
    }
    pub fn reset() {
        EVENTS.store(0, Ordering::SeqCst);
    }
}

/// Unit tests run in parallel, each on a thread of its own: a test counts only
/// its own events, so one that reads the hook's clock is not moved by the
/// events other tests send meanwhile.
#[cfg(test)]
mod events {
    use std::cell::Cell;

    thread_local! {
        static EVENTS: Cell<u64> = const { Cell::new(0) };
    }

    pub fn get() -> u64 {
        EVENTS.with(Cell::get)
    }
    pub fn add() {
        EVENTS.with(|e| e.set(e.get() + 1));
    }
    pub fn reset() {
        EVENTS.with(|e| e.set(0));
    }
}

/// Parses like JavaScript's `Number(text)` for the forms the hook uses:
/// surrounding whitespace is ignored, an empty string is 0, junk is NaN.
fn js_number(text: &str) -> f64 {
    let t = text.trim();
    if t.is_empty() {
        return 0.0;
    }
    match t.parse::<f64>() {
        // Rust also accepts "inf" and "nan", JavaScript only "Infinity".
        Ok(v)
            if t.chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')) =>
        {
            v
        }
        Ok(v) if t.trim_start_matches(['+', '-']) == "Infinity" => v,
        _ => f64::NAN,
    }
}

/// The test clock's reading in milliseconds, or `None` when the hook is unset.
pub fn test_clock() -> Option<f64> {
    // `Number(env || NaN)`: unset and empty both mean "no hook".
    let start = match std::env::var("DEBASER_TEST_CLOCK") {
        Ok(v) if !v.is_empty() => js_number(&v),
        _ => return None,
    };
    if !start.is_finite() {
        return None;
    }
    let step = match std::env::var("DEBASER_TEST_CLOCK_STEP") {
        Ok(v) if !v.is_empty() => js_number(&v),
        _ => 1000.0,
    };
    let step = if step.is_finite() { step } else { 1000.0 };
    Some(start + step * events::get() as f64)
}

/// The wall clock in milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    match test_clock() {
        Some(t) => t.max(0.0) as u64,
        None => SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
    }
}

/// The wall clock as `YYYY-MM-DDTHH:MM:SS.mmmZ`, as JavaScript's `toISOString`.
pub fn now_iso() -> String {
    iso(now_ms())
}

/// A monotonic reading in milliseconds, for durations.
pub fn monotonic_ms() -> u64 {
    match test_clock() {
        Some(t) => t.max(0.0) as u64,
        None => STARTED.get_or_init(Instant::now).elapsed().as_millis() as u64,
    }
}

/// Counts a run event: the test clock moves one step.
pub fn count_event() {
    events::add();
}

/// Test hook: forgets the events counted so far.
pub fn reset_events() {
    events::reset();
}

/// `DEBASER_TEST_FRAMES=events`: the live view draws once per event and at
/// the end, with no timer ticks and no throttle.
pub fn event_frames() -> bool {
    std::env::var("DEBASER_TEST_FRAMES").is_ok_and(|v| v == "events")
}

/// Epoch milliseconds as `YYYY-MM-DDTHH:MM:SS.mmmZ` (UTC).
pub fn iso(ms: u64) -> String {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60,
        ms % 1000
    )
}

/// `Date.parse` for the times debaser writes (`YYYY-MM-DDTHH:MM:SS.mmmZ`, the
/// fraction optional): epoch milliseconds, or `None` for anything else.
pub fn parse_iso(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let part = text.get(from..from + len)?;
        part.bytes().all(|c| c.is_ascii_digit()).then(|| part.parse().ok())?
    };
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (h, mi, s) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    let ms = match &text[19..] {
        "Z" => 0,
        rest if rest.len() == 5 && rest.starts_with('.') && rest.ends_with('Z') => num(20, 3)?,
        _ => return None,
    };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 59 {
        return None;
    }
    Some((days_from_civil(y, mo as u32, d as u32) * 86_400 + h * 3600 + mi * 60 + s) * 1000 + ms)
}

/// The day count since 1970-01-01 of a proleptic Gregorian date (Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The proleptic Gregorian date of a day count since 1970-01-01
/// (Howard Hinnant's `civil_from_days`).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Serializes tests that set the clock variables (the environment is process-wide).
    pub(crate) static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn parse_iso_reads_back_what_iso_writes() {
        for ms in [
            0,
            951_782_400_000,
            1_709_164_799_999,
            1_793_786_400_000,
            4_107_542_400_000,
        ] {
            assert_eq!(parse_iso(&iso(ms)), Some(ms as i64));
        }
        assert_eq!(parse_iso("2026-11-04T10:00:00Z"), Some(1_793_786_400_000));
        assert_eq!(parse_iso("yesterday"), None);
        assert_eq!(parse_iso("2026-13-04T10:00:00Z"), None);
    }

    #[test]
    fn iso_formats_epoch_milliseconds_as_utc() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_700_000_000_123), "2023-11-14T22:13:20.123Z");
        // Leap days: 2000 is a leap year (divisible by 400), 2100 is not.
        assert_eq!(iso(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(iso(4_107_456_000_000), "2100-02-28T00:00:00.000Z");
        assert_eq!(iso(4_107_542_400_000), "2100-03-01T00:00:00.000Z");
        assert_eq!(iso(1_709_164_799_999), "2024-02-28T23:59:59.999Z");
        assert_eq!(iso(1_709_164_800_000), "2024-02-29T00:00:00.000Z");
        assert_eq!(iso(253_402_300_799_999), "9999-12-31T23:59:59.999Z");
    }

    /// Runs `f` with the hook variables set as given and the event count at
    /// zero, holding [`ENV_LOCK`]; restores both afterwards.
    pub(crate) fn with_hook(clock: Option<&str>, step: Option<&str>, f: impl FnOnce()) {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let set = |name: &str, value: Option<&str>| match value {
            // SAFETY: ENV_LOCK serializes every test that touches these variables.
            Some(v) => unsafe { std::env::set_var(name, v) },
            None => unsafe { std::env::remove_var(name) },
        };
        set("DEBASER_TEST_CLOCK", clock);
        set("DEBASER_TEST_CLOCK_STEP", step);
        reset_events();
        f();
        set("DEBASER_TEST_CLOCK", None);
        set("DEBASER_TEST_CLOCK_STEP", None);
        reset_events();
    }

    fn real_ms() -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
    }

    #[test]
    fn without_the_hook_the_wall_clock_is_the_real_time() {
        with_hook(None, None, || {
            let before = real_ms();
            let read = now_ms();
            assert!(before <= read && read <= real_ms());
        });
    }

    #[test]
    fn without_the_hook_the_monotonic_clock_is_the_time_since_start() {
        with_hook(None, None, || {
            let first = monotonic_ms();
            std::thread::sleep(std::time::Duration::from_millis(20));
            let second = monotonic_ms();
            assert!(second >= first + 20, "{first} then {second}");
            assert!(second < 3_600_000, "measured from the first reading, not the epoch");
        });
    }

    #[test]
    fn without_the_hook_events_dont_move_the_clock() {
        with_hook(None, None, || {
            count_event();
            let before = real_ms();
            assert!(now_ms() >= before && now_ms() < before + 1000);
        });
    }

    #[test]
    fn the_hook_starts_both_clocks_at_its_epoch() {
        with_hook(Some("1793786400000"), None, || {
            assert_eq!(now_iso(), "2026-11-04T10:00:00.000Z");
            assert_eq!(monotonic_ms(), 1_793_786_400_000);
        });
    }

    #[test]
    fn the_hooks_clock_stands_still_between_events() {
        with_hook(Some("1793786400000"), None, || {
            count_event();
            let first = (now_ms(), monotonic_ms());
            assert_eq!((now_ms(), monotonic_ms()), first);
            assert_eq!((now_ms(), monotonic_ms()), first);
        });
    }

    #[test]
    fn the_hooks_clock_moves_a_second_per_event() {
        with_hook(Some("1793786400000"), None, || {
            count_event();
            count_event();
            assert_eq!(now_ms(), 1_793_786_402_000);
            assert_eq!(monotonic_ms(), 1_793_786_402_000);
        });
    }

    #[test]
    fn the_step_comes_from_debaser_test_clock_step() {
        with_hook(Some("1000"), Some("250"), || {
            count_event();
            count_event();
            assert_eq!(monotonic_ms(), 1500);
        });
    }

    #[test]
    fn unreadable_hook_values_fall_back_as_javascripts_number_does() {
        with_hook(Some("1000"), Some("junk"), || {
            count_event();
            assert_eq!(now_ms(), 2000, "an unreadable step is 1000");
        });
        with_hook(Some("soon"), None, || {
            assert!(test_clock().is_none(), "an unreadable start turns the hook off")
        });
        with_hook(Some(""), None, || {
            assert!(test_clock().is_none(), "an empty start is no hook")
        });
    }
}
