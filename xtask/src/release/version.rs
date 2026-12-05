//! The release's pure rules: what a tag means, what an asset is called,
//! whether a version is a pre-release, and which of two versions is newer.
//! Port of `scripts/release/version.ts`. Workflows and channel jobs call it
//! through `cargo xtask release`, so the rules that can fail silently have
//! tests instead of living in YAML conditionals.

use std::cmp::Ordering;
use std::path::Path;

use sha2::{Digest, Sha256};

/// One published platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub os: &'static str,
    pub arch: &'static str,
}

/// The four published targets, in the order the asset contract lists them.
pub const TARGETS: [Target; 4] = [
    Target {
        os: "linux",
        arch: "amd64",
    },
    Target {
        os: "linux",
        arch: "arm64",
    },
    Target {
        os: "darwin",
        arch: "arm64",
    },
    Target {
        os: "darwin",
        arch: "amd64",
    },
];

/// A string quoted the way `JSON.stringify` quotes it, for error messages.
pub fn quoted(s: &str) -> String {
    serde_json::to_string(s).expect("a string serializes")
}

/// A version split into its parts. Build metadata is checked, then dropped:
/// it has no say in precedence.
struct Parsed<'a> {
    major: &'a str,
    minor: &'a str,
    patch: &'a str,
    pre: Vec<&'a str>,
}

/// A numeric identifier: `0`, or digits without a leading zero.
fn numeric(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'))
}

fn ident_chars(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A pre-release identifier: numeric without a leading zero, or alphanumeric
/// with at least one non-digit.
fn pre_ident(s: &str) -> bool {
    ident_chars(s) && (numeric(s) || !s.bytes().all(|b| b.is_ascii_digit()))
}

/// The semantic-version grammar (semver.org), including pre-release and build
/// metadata. The leading zeros rule is what makes `v01.0.0` a refusal.
fn parse(version: &str) -> Option<Parsed<'_>> {
    let (rest, build) = match version.split_once('+') {
        Some((rest, build)) => (rest, Some(build)),
        None => (version, None),
    };
    if let Some(build) = build
        && !build.split('.').all(ident_chars)
    {
        return None;
    }
    let (core, pre) = match rest.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (rest, None),
    };
    let pre: Vec<&str> = match pre {
        Some(pre) => {
            let ids: Vec<&str> = pre.split('.').collect();
            if !ids.iter().all(|id| pre_ident(id)) {
                return None;
            }
            ids
        }
        None => Vec::new(),
    };
    let mut parts = core.split('.');
    let (Some(major), Some(minor), Some(patch), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    if ![major, minor, patch].iter().all(|p| numeric(p)) {
        return None;
    }
    Some(Parsed {
        major,
        minor,
        patch,
        pre,
    })
}

fn is_version(version: &str) -> bool {
    parse(version).is_some()
}

fn parsed(version: &str) -> Result<Parsed<'_>, String> {
    parse(version).ok_or_else(|| format!("{} is not a semantic version", quoted(version)))
}

/// The version a `v<version>` tag carries, without the leading `v`. Anything
/// else fails: `1.0.0`, `v1.0`, `vv1.0.0` and `v01.0.0` are all refused.
pub fn parse_tag(tag: &str) -> Result<String, String> {
    let Some(version) = tag.strip_prefix('v') else {
        return Err(format!("tag {} is not of the form v<version>", quoted(tag)));
    };
    if !is_version(version) {
        return Err(format!("tag {} does not carry a semantic version", quoted(tag)));
    }
    Ok(version.to_string())
}

/// The release asset name for one target: `debaser-<version>-<os>-<arch>`,
/// never with a leading `v`.
pub fn asset_name(version: &str, target: Target) -> Result<String, String> {
    if !is_version(version) {
        return Err(format!("{} is not a semantic version", quoted(version)));
    }
    Ok(format!("debaser-{version}-{}-{}", target.os, target.arch))
}

/// True when the version carries a semantic-version pre-release suffix. Build
/// metadata is not a pre-release, even when it contains a hyphen.
pub fn is_prerelease(version: &str) -> bool {
    version.split('+').next().unwrap_or("").contains('-')
}

/// Compares two digit strings by value without going through a number, so
/// identifiers past any integer width keep their ordering.
fn compare_numeric(a: &str, b: &str) -> Ordering {
    let strip = |s: &str| {
        let t = s.trim_start_matches('0');
        if t.is_empty() && !s.is_empty() {
            "0".to_string()
        } else {
            t.to_string()
        }
    };
    let (x, y) = (strip(a), strip(b));
    x.len().cmp(&y.len()).then_with(|| x.cmp(&y))
}

/// Semantic-version precedence. Build metadata is ignored.
pub fn compare_versions(a: &str, b: &str) -> Result<Ordering, String> {
    let left = parsed(a)?;
    let right = parsed(b)?;
    for (x, y) in [
        (left.major, right.major),
        (left.minor, right.minor),
        (left.patch, right.patch),
    ] {
        let order = compare_numeric(x, y);
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    // A version without a pre-release suffix outranks one with it (1.0.0 > 1.0.0-rc.1).
    match (left.pre.is_empty(), right.pre.is_empty()) {
        (true, true) => return Ok(Ordering::Equal),
        (true, false) => return Ok(Ordering::Greater),
        (false, true) => return Ok(Ordering::Less),
        (false, false) => {}
    }
    for i in 0..left.pre.len().max(right.pre.len()) {
        let (Some(x), Some(y)) = (left.pre.get(i), right.pre.get(i)) else {
            return Ok(if left.pre.len() <= i {
                Ordering::Less
            } else {
                Ordering::Greater
            });
        };
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        let order = match (digits(x), digits(y)) {
            (true, true) => compare_numeric(x, y),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => x.cmp(y),
        };
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    Ok(Ordering::Equal)
}

/// True only when the tag is well formed and carries exactly the version the
/// tool reports. A malformed tag is a mismatch, not an error.
pub fn version_matches_tag(tag: &str, version: &str) -> bool {
    parse_tag(tag).is_ok_and(|v| v == version)
}

/// One `SHA256SUMS` line in `sha256sum -c` format: the digest, two spaces, the
/// asset name. The digest is checked so a truncated value cannot slip through.
pub fn sums_line(sha256: &str, name: &str) -> Result<String, String> {
    let hex = sha256.trim().to_lowercase();
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("{} is not a SHA-256 digest", quoted(sha256)));
    }
    if name.is_empty() || name.chars().any(char::is_whitespace) {
        return Err(format!("asset name {} must not contain whitespace", quoted(name)));
    }
    Ok(format!("{hex}  {name}"))
}

/// The lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The full `SHA256SUMS` content for the four assets in `dir`, in asset order.
/// Refuses when one is missing, so a release cannot publish an incomplete file.
pub fn sums_for(version: &str, dir: &Path) -> Result<String, String> {
    let mut lines = Vec::new();
    for target in TARGETS {
        let name = asset_name(version, target)?;
        let path = dir.join(&name);
        if !path.exists() {
            return Err(format!("missing asset {name} in {}", dir.display()));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        lines.push(sums_line(&sha256_hex(&bytes), &name)?);
    }
    Ok(format!("{}\n", lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::temp_dir;
    use std::fs;
    use std::process::Command;

    fn err<T: std::fmt::Debug>(r: Result<T, String>) -> String {
        r.expect_err("an error")
    }

    #[test]
    fn a_well_formed_tag_yields_its_version_without_the_leading_v() {
        assert_eq!(parse_tag("v0.1.0").unwrap(), "0.1.0");
        assert_eq!(parse_tag("v1.2.3").unwrap(), "1.2.3");
        assert_eq!(parse_tag("v0.2.0-rc.1").unwrap(), "0.2.0-rc.1");
        assert_eq!(parse_tag("v1.0.0+build.7").unwrap(), "1.0.0+build.7");
    }

    #[test]
    fn a_malformed_tag_is_refused_before_any_build() {
        assert!(err(parse_tag("0.1.0")).contains("v<version>"));
        assert!(err(parse_tag("v0.1")).contains("semantic version"));
        assert!(err(parse_tag("v0.1.0.0")).contains("semantic version"));
        assert!(err(parse_tag("v01.0.0")).contains("semantic version"));
        assert!(err(parse_tag("V1.0.0")).contains("v<version>"));
        assert!(err(parse_tag("release-1.0.0")).contains("v<version>"));
    }

    #[test]
    fn a_tag_with_a_doubled_v_is_refused() {
        assert!(err(parse_tag("vv1.0.0")).contains("semantic version"));
    }

    #[test]
    fn the_four_targets_produce_the_asset_names_in_the_contracts_order() {
        let names: Vec<String> = TARGETS.iter().map(|t| asset_name("0.1.0", *t).unwrap()).collect();
        assert_eq!(
            names,
            [
                "debaser-0.1.0-linux-amd64",
                "debaser-0.1.0-linux-arm64",
                "debaser-0.1.0-darwin-arm64",
                "debaser-0.1.0-darwin-amd64",
            ]
        );
    }

    #[test]
    fn asset_names_never_carry_a_leading_v() {
        let linux = Target {
            os: "linux",
            arch: "amd64",
        };
        assert_eq!(asset_name("0.1.0", linux).unwrap(), "debaser-0.1.0-linux-amd64");
        assert!(err(asset_name("v0.1.0", linux)).contains("semantic version"));
        assert!(err(asset_name("0.1", linux)).contains("semantic version"));
    }

    #[test]
    fn every_target_gets_a_distinct_asset_name() {
        let names: std::collections::HashSet<String> =
            TARGETS.iter().map(|t| asset_name("0.1.0", *t).unwrap()).collect();
        assert_eq!(names.len(), TARGETS.len());
    }

    #[test]
    fn a_checksum_line_is_the_digest_two_spaces_and_the_asset_name() {
        let digest = "a".repeat(64);
        assert_eq!(
            sums_line(&digest, "debaser-0.1.0-linux-amd64").unwrap(),
            format!("{digest}  debaser-0.1.0-linux-amd64")
        );
        assert_eq!(sums_line(&digest, "x").unwrap().split(' ').count(), 3);
    }

    #[test]
    fn a_checksum_line_refuses_a_digest_that_is_not_64_hex_characters() {
        assert!(err(sums_line("abc", "debaser-0.1.0-linux-amd64")).contains("not a SHA-256 digest"));
        assert!(err(sums_line(&"z".repeat(64), "debaser-0.1.0-linux-amd64")).contains("not a SHA-256 digest"));
    }

    #[test]
    fn the_checksum_file_covers_exactly_the_four_assets_in_asset_order() {
        let dir = temp_dir("debaser-sums-");
        // Distinct bytes per asset, so an implementation that hashes one file
        // for every line cannot pass.
        let lines: Vec<String> = TARGETS
            .iter()
            .enumerate()
            .map(|(index, target)| {
                let name = asset_name("0.1.0", *target).unwrap();
                let content = format!("binary {index}\n");
                fs::write(dir.join(&name), &content).unwrap();
                format!("{}  {name}", sha256_hex(content.as_bytes()))
            })
            .collect();
        assert_eq!(sums_for("0.1.0", &dir).unwrap(), format!("{}\n", lines.join("\n")));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_asset_name_with_whitespace_is_refused_in_a_checksum_line() {
        assert!(err(sums_line(&"a".repeat(64), "debaser two")).contains("must not contain whitespace"));
    }

    #[test]
    fn the_generated_checksum_file_is_accepted_by_sha256sum_c() {
        let dir = temp_dir("debaser-sums-");
        for (index, target) in TARGETS.iter().enumerate() {
            fs::write(
                dir.join(asset_name("0.1.0", *target).unwrap()),
                format!("binary {index}\n"),
            )
            .unwrap();
        }
        fs::write(dir.join("SHA256SUMS"), sums_for("0.1.0", &dir).unwrap()).unwrap();
        let check = || {
            let mut command = if cfg!(target_os = "macos") {
                let mut c = Command::new("shasum");
                c.args(["-a", "256", "-c", "SHA256SUMS"]);
                c
            } else {
                let mut c = Command::new("sha256sum");
                c.args(["-c", "SHA256SUMS"]);
                c
            };
            command.current_dir(&dir).output().unwrap().status.success()
        };
        assert!(check());
        // One changed byte must fail the same command, proving it verifies the file.
        fs::write(dir.join(asset_name("0.1.0", TARGETS[0]).unwrap()), "tampered\n").unwrap();
        assert!(!check());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_checksum_file_refuses_to_cover_a_missing_asset() {
        let dir = temp_dir("debaser-sums-");
        fs::write(dir.join("debaser-0.1.0-linux-amd64"), "binary\n").unwrap();
        assert!(err(sums_for("0.1.0", &dir)).contains("missing asset debaser-0.1.0-linux-arm64"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_tag_matches_only_the_package_version_it_carries() {
        assert!(version_matches_tag("v0.1.0", "0.1.0"));
        assert!(!version_matches_tag("v0.1.0", "0.2.0"));
        assert!(version_matches_tag("v0.2.0-rc.1", "0.2.0-rc.1"));
    }

    #[test]
    fn a_version_without_the_v_prefix_is_not_a_tag_and_never_matches() {
        assert!(!version_matches_tag("0.1.0", "0.1.0"));
    }

    #[test]
    fn a_malformed_tag_never_matches_even_when_the_text_contains_the_version() {
        assert!(!version_matches_tag("vv0.1.0", "0.1.0"));
        assert!(!version_matches_tag("v0.1", "0.1"));
    }

    #[test]
    fn a_hyphen_in_the_version_makes_it_a_pre_release_no_hyphen_makes_it_stable() {
        assert!(is_prerelease("0.2.0-rc.1"));
        assert!(is_prerelease("1.0.0-alpha"));
        assert!(!is_prerelease("0.2.0"));
    }

    #[test]
    fn build_metadata_with_a_hyphen_is_not_a_pre_release() {
        assert!(!is_prerelease("1.0.0+build-7"));
        assert!(is_prerelease("1.0.0-rc.1+build.7"));
    }

    #[test]
    fn build_metadata_does_not_change_the_precedence_of_a_version() {
        assert_eq!(compare_versions("1.0.0+b1", "1.0.0+b2").unwrap(), Ordering::Equal);
        assert_eq!(
            compare_versions("1.0.0-rc.1+b1", "1.0.0-rc.1+b2").unwrap(),
            Ordering::Equal
        );
    }

    #[test]
    fn numeric_pre_release_identifiers_sort_numerically_not_as_text() {
        assert_eq!(compare_versions("1.0.0-rc.2", "1.0.0-rc.10").unwrap(), Ordering::Less);
        assert_eq!(
            compare_versions("1.0.0-rc.10", "1.0.0-rc.2").unwrap(),
            Ordering::Greater
        );
    }

    #[test]
    fn versions_compare_correctly_past_the_range_a_double_can_represent_exactly() {
        assert_eq!(
            compare_versions("9007199254740993.0.0", "9007199254740992.0.0").unwrap(),
            Ordering::Greater
        );
        assert_eq!(
            compare_versions("9007199254740992.0.0", "9007199254740993.0.0").unwrap(),
            Ordering::Less
        );
        assert_eq!(
            compare_versions("1.0.0-rc.9007199254740993", "1.0.0-rc.9007199254740992").unwrap(),
            Ordering::Greater
        );
    }

    #[test]
    fn versions_sort_by_major_then_minor_then_patch_numerically() {
        assert_eq!(compare_versions("0.1.0", "0.2.0").unwrap(), Ordering::Less);
        assert_eq!(compare_versions("0.2.0", "0.10.0").unwrap(), Ordering::Less);
        assert_eq!(compare_versions("0.10.0", "0.2.0").unwrap(), Ordering::Greater);
        assert_eq!(compare_versions("1.0.0", "0.10.0").unwrap(), Ordering::Greater);
        assert_eq!(compare_versions("0.1.0", "0.1.0").unwrap(), Ordering::Equal);
    }

    #[test]
    fn a_pre_release_sorts_before_its_release_but_after_the_previous_version() {
        assert_eq!(compare_versions("0.2.0-rc.1", "0.2.0").unwrap(), Ordering::Less);
        assert_eq!(compare_versions("0.1.0", "0.2.0-rc.1").unwrap(), Ordering::Less);
        assert_eq!(compare_versions("0.2.0-rc.1", "0.2.0-rc.2").unwrap(), Ordering::Less);
        assert_eq!(
            compare_versions("1.0.0-alpha", "1.0.0-alpha.1").unwrap(),
            Ordering::Less
        );
        assert_eq!(compare_versions("1.0.0-alpha.1", "1.0.0-beta").unwrap(), Ordering::Less);
    }

    #[test]
    fn a_malformed_version_is_refused_by_the_comparison_instead_of_sorting_silently() {
        assert!(err(compare_versions("0.1", "0.1.0")).contains("semantic version"));
    }
}
