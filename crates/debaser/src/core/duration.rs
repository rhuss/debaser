//! Durations for `harness.timeout` (spec 015, FR-016): a bare number is whole
//! seconds, `s`, `m` and `h` are integer units and may be combined (`1h30m`).
//!
//! The patch list keeps the value as written; [`parse`] turns either form into
//! seconds, and [`render`] shows a value in the largest exact unit.

use serde::{Deserialize, Serialize, Serializer};

/// The accepted shapes, as messages spell them.
pub const SHAPES: &str = "900, 90s, 10m or 1h30m";

/// A timeout as the patch list stores it: the text the user wrote, or a whole
/// number of seconds. A value read from the file is written back as read.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Timeout {
    /// A duration string such as `15m` or `1h30m`.
    Text(String),
    /// A whole number of seconds.
    Seconds(f64),
}

impl Serialize for Timeout {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Timeout::Text(text) => s.serialize_str(text),
            // A whole number stays a whole number in the file (`900`, not `900.0`).
            Timeout::Seconds(seconds) if seconds.fract() == 0.0 && *seconds >= 0.0 => {
                s.serialize_u64(*seconds as u64)
            }
            Timeout::Seconds(seconds) => s.serialize_f64(*seconds),
        }
    }
}

/// The seconds a timeout stands for.
pub fn seconds(timeout: &Timeout) -> f64 {
    match timeout {
        Timeout::Text(text) => parse(text).unwrap_or(0.0),
        Timeout::Seconds(seconds) => *seconds,
    }
}

/// Parses a duration into seconds: a bare whole number is seconds, and `s`,
/// `m` and `h` are integer units, also combined. Zero, negatives, fractions,
/// days and other units are refused with the accepted shapes.
pub fn parse(text: &str) -> Result<f64, String> {
    let refused = || format!("must be a duration: {SHAPES}");
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return Err(refused());
    }
    // A bare number means whole seconds.
    if text.bytes().all(|b| b.is_ascii_digit()) {
        let seconds: u64 = text.parse().map_err(|_| refused())?;
        return if seconds > 0 {
            Ok(seconds as f64)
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
        seconds = seconds.saturating_add(value.saturating_mul(unit));
        digits.clear();
        units += 1;
    }
    if !digits.is_empty() || units == 0 || seconds == 0 {
        return Err(refused());
    }
    Ok(seconds as f64)
}

/// Shows `seconds` in the largest exact unit: `15m`, `2h`, `1h30m`, `90s`.
pub fn render(seconds: f64) -> String {
    let whole = seconds.fract() == 0.0 && seconds >= 0.0;
    if !whole {
        return format!("{}s", crate::core::json::js_number_string(seconds));
    }
    let s = seconds as u64;
    if s % 3600 == 0 {
        format!("{}h", s / 3600)
    } else if s % 60 == 0 {
        let (h, m) = (s / 3600, (s % 3600) / 60);
        if h > 0 {
            format!("{h}h{m}m")
        } else {
            format!("{m}m")
        }
    } else {
        format!("{s}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_number_is_whole_seconds() {
        assert_eq!(parse("900"), Ok(900.0));
        assert_eq!(parse("1"), Ok(1.0));
        for bad in ["0", "-5", "+5", "1.5", "1e3", ""] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_units_s_m_and_h_may_be_combined() {
        for (text, seconds) in [
            ("90s", 90.0),
            ("10m", 600.0),
            ("15m", 900.0),
            ("2h", 7200.0),
            ("1h30m", 5400.0),
            ("1h30m10s", 5410.0),
            ("90m", 5400.0),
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
            (900.0, "15m"),
            (7200.0, "2h"),
            (5400.0, "1h30m"),
            (90.0, "90s"),
            (60.0, "1m"),
            (3600.0, "1h"),
            (3661.0, "3661s"),
        ] {
            assert_eq!(render(seconds), text, "{seconds}");
        }
    }

    #[test]
    fn a_timeout_is_written_back_as_it_was_read() {
        assert_eq!(serde_json::to_string(&Timeout::Text("1h30m".into())).unwrap(), "\"1h30m\"");
        assert_eq!(serde_json::to_string(&Timeout::Seconds(900.0)).unwrap(), "900");
        assert_eq!(
            serde_json::from_str::<Timeout>("\"10m\"").unwrap(),
            Timeout::Text("10m".into())
        );
        assert_eq!(serde_json::from_str::<Timeout>("900").unwrap(), Timeout::Seconds(900.0));
        assert_eq!(seconds(&Timeout::Text("1h30m".into())), 5400.0);
    }
}
