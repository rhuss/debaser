//! The failure parsers by name (port of `src/plugins/parsers/registry.ts`).

use super::FailureParser;
use super::bun_test::BunTest;
use super::cargo_test::CargoTest;
use super::generic::Generic;
use super::tsc::Tsc;

/// Every parser, in 0.1.2's order.
static PARSERS: [&dyn FailureParser; 4] = [&BunTest, &Tsc, &CargoTest, &Generic];

/// The parser named `name`, if there is one.
pub fn get(name: &str) -> Option<&'static dyn FailureParser> {
    PARSERS.iter().copied().find(|p| p.name() == name)
}

/// The parser names: `bun-test`, `tsc`, `cargo-test`, `generic`.
pub fn names() -> Vec<&'static str> {
    PARSERS.iter().map(|p| p.name()).collect()
}

/// The parser for a step: its named one, else the generic log scan.
pub fn for_step(name: Option<&str>) -> &'static dyn FailureParser {
    name.and_then(get).unwrap_or(&Generic)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_without_a_known_parser_gets_the_generic_scan() {
        assert_eq!(for_step(None).name(), "generic");
        assert_eq!(for_step(Some("nope")).name(), "generic");
        assert_eq!(for_step(Some("")).name(), "generic");
        assert_eq!(for_step(Some("tsc")).name(), "tsc");
        assert!(get("nope").is_none());
        assert_eq!(names(), ["bun-test", "tsc", "cargo-test", "generic"]);
    }
}
