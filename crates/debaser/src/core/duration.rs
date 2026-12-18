//! Durations for `harness.timeout` (spec 015, FR-016): a bare number is whole
//! seconds, `s`, `m` and `h` are integer units and may be combined (`1h30m`).
//!
//! The patch list keeps the value as written; [`parse`] turns either form into
//! seconds, and [`render`] shows a value in the largest exact unit.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The accepted shapes, as messages spell them.
pub const SHAPES: &str = "900, 90s, 10m or 1h30m";

/// The time limit a harness call has when the patch list sets none: 15 minutes.
pub const DEFAULT_SECONDS: u64 = 900;

/// The longest accepted timeout, in seconds (about 136 years). Anything longer
/// would not survive the conversion to the runner's `Duration` and would turn
/// into no limit at all.
pub const MAX_SECONDS: u64 = u32::MAX as u64;

/// A timeout as the patch list stores it: the text the user wrote, or a whole
/// number of seconds. A value read from the file is written back as read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Timeout {
    /// A duration string such as `15m` or `1h30m`.
    Text(String),
    /// A whole number of seconds, at least 1.
    Seconds(#[cfg_attr(feature = "schema", schemars(range(min = 1)))] u64),
}

/// The seconds a timeout stands for. A text that does not parse (never the
/// case after loading, which validates it) falls back to the default rather
/// than to an instant kill.
pub fn seconds(timeout: &Timeout) -> u64 {
    match timeout {
        Timeout::Text(text) => parse(text).unwrap_or(DEFAULT_SECONDS),
        Timeout::Seconds(seconds) => *seconds,
    }
}

/// The timeout a JSON value stands for, as the loader and `config set` both
/// read it: a duration string, or a whole positive number of seconds. The
/// error is the reason, without the key.
pub fn from_json(value: &Value) -> Result<Timeout, String> {
    let refused = || format!("must be a duration: {SHAPES}");
    match value {
        Value::String(text) => {
            parse(text)?;
            Ok(Timeout::Text(text.clone()))
        }
        Value::Number(n) => match n.as_u64() {
            Some(seconds) if (1..=MAX_SECONDS).contains(&seconds) => Ok(Timeout::Seconds(seconds)),
            // A whole number written with a fraction part (`900.0`) is still whole.
            None => match n.as_f64() {
                Some(x) if x.fract() == 0.0 && x >= 1.0 && x <= MAX_SECONDS as f64 => Ok(Timeout::Seconds(x as u64)),
                _ => Err(refused()),
            },
            Some(_) => Err(refused()),
        },
        _ => Err(refused()),
    }
}

/// Parses a duration into seconds: a bare whole number is seconds, and `s`,
/// `m` and `h` are integer units, also combined. Zero, negatives, fractions,
/// days, other units and values above [`MAX_SECONDS`] are refused with the
/// accepted shapes.
pub fn parse(text: &str) -> Result<u64, String> {
    let refused = || format!("must be a duration: {SHAPES}");
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return Err(refused());
    }
    // A bare number means whole seconds.
    if text.bytes().all(|b| b.is_ascii_digit()) {
        let seconds: u64 = text.parse().map_err(|_| refused())?;
        return if (1..=MAX_SECONDS).contains(&seconds) {
            Ok(seconds)
        } else {
            Err(refused())
        };
    }
    let mut seconds = 0u64;
    let mut units = 0;
    let mut digits = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        let unit = match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            _ => return Err(refused()),
        };
        if digits.is_empty() {
            return Err(refused());
        }
        let value: u64 = digits.parse().map_err(|_| refused())?;
        seconds = value
            .checked_mul(unit)
            .and_then(|part| seconds.checked_add(part))
            .ok_or_else(refused)?;
        digits.clear();
        units += 1;
    }
    if !digits.is_empty() || units == 0 || seconds == 0 || seconds > MAX_SECONDS {
        return Err(refused());
    }
    Ok(seconds)
}

/// Shows `seconds` in the largest exact unit: `15m`, `2h`, `1h30m`, `90s`.
pub fn render(seconds: u64) -> String {
    if seconds > 0 && seconds.is_multiple_of(3600) {
        format!("{}h", seconds / 3600)
    } else if seconds > 0 && seconds.is_multiple_of(60) {
        let (h, m) = (seconds / 3600, (seconds % 3600) / 60);
        if h > 0 { format!("{h}h{m}m") } else { format!("{m}m") }
    } else {
        format!("{seconds}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_number_is_whole_seconds() {
        assert_eq!(parse("900"), Ok(900));
        assert_eq!(parse("1"), Ok(1));
        for bad in ["0", "-5", "+5", "1.5", "1e3", ""] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_units_s_m_and_h_may_be_combined() {
        for (text, seconds) in [
            ("90s", 90),
            ("10m", 600),
            ("15m", 900),
            ("2h", 7200),
            ("1h30m", 5400),
            ("1h30m10s", 5410),
            ("90m", 5400),
        ] {
            assert_eq!(parse(text), Ok(seconds), "{text}");
        }
        for bad in ["0s", "0m", "0h", "1d", "1.5h", "5x", "m", "1h 30m", "1H", " 10m"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_duration_is_shown_in_the_largest_exact_unit() {
        for (seconds, text) in [
            (900, "15m"),
            (7200, "2h"),
            (5400, "1h30m"),
            (90, "90s"),
            (60, "1m"),
            (3600, "1h"),
            (3661, "3661s"),
        ] {
            assert_eq!(render(seconds), text, "{seconds}");
        }
    }

    #[test]
    fn a_timeout_is_written_back_as_it_was_read() {
        assert_eq!(
            serde_json::to_string(&Timeout::Text("1h30m".into())).unwrap(),
            "\"1h30m\""
        );
        assert_eq!(serde_json::to_string(&Timeout::Seconds(900)).unwrap(), "900");
        assert_eq!(
            serde_json::from_str::<Timeout>("\"10m\"").unwrap(),
            Timeout::Text("10m".into())
        );
        assert_eq!(serde_json::from_str::<Timeout>("900").unwrap(), Timeout::Seconds(900));
        assert_eq!(seconds(&Timeout::Text("1h30m".into())), 5400);
    }

    #[test]
    fn a_duration_past_the_runner_limit_is_refused_not_saturated() {
        for bad in ["5000000000000000000h", "99999999999999999999", "4294967296", "1193047h"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(parse("4294967295"), Ok(MAX_SECONDS));
        for bad in [
            serde_json::json!(0),
            serde_json::json!(-1),
            serde_json::json!(1.5),
            serde_json::json!(1e300),
            serde_json::json!(4294967296u64),
            serde_json::json!(true),
        ] {
            assert!(from_json(&bad).is_err(), "{bad}");
        }
        assert_eq!(from_json(&serde_json::json!(900)), Ok(Timeout::Seconds(900)));
        assert_eq!(from_json(&serde_json::json!(5.0)), Ok(Timeout::Seconds(5)));
        assert_eq!(seconds(&Timeout::Text("bogus".into())), DEFAULT_SECONDS);
    }
}
