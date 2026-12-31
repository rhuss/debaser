//! Renders the packaging templates at release time. Port of
//! `scripts/release/render.ts`. A template that keeps a placeholder would ship
//! a package naming the wrong asset or checksum, so `render` refuses instead
//! of writing a half-substituted file. `license_of` applies FR-019: no
//! license, no package.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::version::{TARGETS, asset_name, quoted};

const HOMEPAGE: &str = "https://github.com/rhuss/debaser";
const SUMMARY: &str = "Keep a patched build of someone else's GitHub project";

/// The templates, by path under `packaging/`, and the file each renders to.
const TEMPLATES: [(&str, &str); 4] = [
    ("homebrew/debaser.rb.tmpl", "debaser.rb"),
    ("aur/PKGBUILD.tmpl", "PKGBUILD"),
    ("aur/SRCINFO.tmpl", ".SRCINFO"),
    ("rpm/debaser.spec.tmpl", "debaser.spec"),
];

pub type Values = BTreeMap<String, String>;

/// The placeholder starting at `at` (which holds `{{`): its name and length.
/// The grammar is `{{ <name> }}` with optional spaces around a name of
/// `[A-Za-z0-9_][A-Za-z0-9_.-]*`.
fn placeholder(text: &str, at: usize) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    let space = |b: u8| b.is_ascii_whitespace();
    let mut i = at + 2;
    while i < bytes.len() && space(bytes[i]) {
        i += 1;
    }
    let start = i;
    if i >= bytes.len() || !(bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        return None;
    }
    i += 1;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.' | b'-')) {
        i += 1;
    }
    let end = i;
    while i < bytes.len() && space(bytes[i]) {
        i += 1;
    }
    if text[i..].starts_with("}}") {
        Some((&text[start..end], i + 2 - at))
    } else {
        None
    }
}

/// The first placeholder-shaped text left in `text`: `{{...}}`, or a lone
/// `{{` or `}}`.
fn leftover(text: &str) -> Option<&str> {
    let open = text.find("{{");
    let close = text.find("}}");
    let at = match (open, close) {
        (Some(o), Some(c)) => o.min(c),
        (Some(o), None) => o,
        (None, Some(c)) => c,
        (None, None) => return None,
    };
    if text[at..].starts_with("}}") {
        return Some("}}");
    }
    match text[at + 2..].find('}') {
        Some(j) if text[at + 2 + j..].starts_with("}}") => Some(&text[at..at + 2 + j + 2]),
        _ => Some("{{"),
    }
}

/// Substitutes `{{name}}` for every value. A placeholder with no value, and
/// any placeholder-shaped text left after substitution, fails.
pub fn render(template: &str, values: &Values) -> Result<String, String> {
    let mut rendered = String::with_capacity(template.len());
    let mut rest = 0;
    let mut search = 0;
    while let Some(found) = template[search..].find("{{") {
        let at = search + found;
        match placeholder(template, at) {
            Some((name, len)) => {
                let value = values
                    .get(name)
                    .ok_or_else(|| format!("no value for placeholder {{{{{name}}}}}"))?;
                rendered.push_str(&template[rest..at]);
                rendered.push_str(value);
                rest = at + len;
                search = rest;
            }
            None => search = at + 1,
        }
    }
    rendered.push_str(&template[rest..]);
    if let Some(left) = leftover(&rendered) {
        return Err(format!("unresolved placeholder {}", quoted(left)));
    }
    Ok(rendered)
}

/// The characters an SPDX license expression may use. Package metadata is
/// interpolated into Ruby, YAML, RPM and shell-adjacent files, so a value with
/// a newline or comment marker could inject structure into a package.
fn spdx(license: &str) -> bool {
    !license.is_empty()
        && license
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-' | b'(' | b')' | b' '))
}

/// The SPDX license the project records, refused unless `license` is set
/// under `[workspace.package]` in `Cargo.toml` and a non-empty `LICENSE` file
/// exists (FR-019). The file's text is not compared with the identifier: the
/// project records the license in both places, and this guard enforces that
/// both are present.
pub fn license_of(manifest: &toml::Table, license_file: Option<&Path>) -> Result<String, String> {
    let license = manifest
        .get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("license"))
        .and_then(|l| l.as_str())
        .map(str::trim)
        .unwrap_or("");
    if license.is_empty() {
        return Err("no license in Cargo.toml: package publication is refused (FR-019)".into());
    }
    if !spdx(license) {
        return Err(format!("{} is not an SPDX license expression", quoted(license)));
    }
    let file = license_file
        .and_then(|f| std::fs::read_to_string(f).ok())
        .unwrap_or_default();
    if file.trim().is_empty() {
        return Err("no LICENSE file: package publication is refused (FR-019)".into());
    }
    Ok(license.to_string())
}

/// Every value the templates may use, keyed by the name inside `{{ }}`. Built
/// from the four asset names and their checksums so a template cannot name an
/// asset the checksum file does not cover.
pub fn values_for(
    version: &str,
    checksums: &BTreeMap<String, String>,
    license: &str,
    arch: &str,
) -> Result<Values, String> {
    let mut values = Values::new();
    let mut set = |k: &str, v: String| {
        values.insert(k.to_string(), v);
    };
    set("version", version.to_string());
    // Arch forbids a hyphen in pkgver and has no notion of SemVer build
    // metadata, so the package version drops `+build` while the asset URLs
    // keep the full release version.
    set("pkgver", version.split('+').next().unwrap_or(version).to_string());
    set("license", license.to_string());
    set("arch", arch.to_string());
    set("homepage", HOMEPAGE.to_string());
    set("summary", SUMMARY.to_string());
    set("base_url", format!("{HOMEPAGE}/releases/download/v{version}"));
    for target in TARGETS {
        let name = asset_name(version, target)?;
        let digest = checksums
            .get(&name)
            .filter(|d| !d.is_empty())
            .ok_or_else(|| format!("no checksum for {name}"))?;
        set(&format!("asset_{}_{}", target.os, target.arch), name.clone());
        set(&format!("sha256_{}_{}", target.os, target.arch), digest.clone());
    }
    Ok(values)
}

/// One `SHA256SUMS` line: the digest and the asset name, accepting
/// `sha256sum`'s binary-mode marker `*`.
fn sums_entry(line: &str) -> Option<(String, String)> {
    let bytes = line.as_bytes();
    if bytes.len() < 65 || !bytes[..64].iter().all(u8::is_ascii_hexdigit) || !matches!(bytes[64], b' ' | b'\t') {
        return None;
    }
    let rest = line[64..].trim_start_matches([' ', '\t']);
    let name = match rest.strip_prefix('*') {
        Some(name) if !name.is_empty() => name,
        _ => rest,
    };
    if name.is_empty() {
        return None;
    }
    Some((line[..64].to_lowercase(), name.to_string()))
}

/// Reads a `SHA256SUMS` file and refuses anything but the four assets this
/// version publishes: a missing or extra entry would make a package point at
/// the wrong file.
pub fn read_checksums(path: &Path, version: &str) -> Result<BTreeMap<String, String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut checksums = BTreeMap::new();
    let mut order = Vec::new();
    for line in text.split('\n') {
        if line.trim().is_empty() {
            continue;
        }
        let (digest, name) =
            sums_entry(line.trim()).ok_or_else(|| format!("malformed SHA256SUMS line {}", quoted(line)))?;
        if checksums.contains_key(&name) {
            return Err(format!("duplicate asset {name} in SHA256SUMS"));
        }
        order.push(name.clone());
        checksums.insert(name, digest);
    }
    let expected = TARGETS
        .iter()
        .map(|t| asset_name(version, *t))
        .collect::<Result<Vec<_>, _>>()?;
    let missing: Vec<&str> = expected
        .iter()
        .filter(|n| !checksums.contains_key(*n))
        .map(String::as_str)
        .collect();
    let extra: Vec<&str> = order
        .iter()
        .filter(|n| !expected.contains(n))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        return Err(format!("SHA256SUMS is missing {}", missing.join(", ")));
    }
    if !extra.is_empty() {
        return Err(format!("SHA256SUMS has unexpected entries: {}", extra.join(", ")));
    }
    Ok(checksums)
}

/// Renders every template from `templates` into `out`. Returns the files written.
pub fn render_all(values: &Values, templates: &Path, out: &Path) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut written = Vec::new();
    for (template, output) in TEMPLATES {
        let source = templates.join(template);
        let text = std::fs::read_to_string(&source).map_err(|e| format!("{}: {e}", source.display()))?;
        let path = out.join(output);
        std::fs::write(&path, render(&text, values)?).map_err(|e| format!("{}: {e}", path.display()))?;
        written.push(path);
    }
    Ok(written)
}

pub const USAGE: &str =
    "usage: cargo xtask release render --version <v> --sums <dir|file> --out <dir> [--arch amd64|arm64]

Reads the license from [workspace.package] in Cargo.toml and LICENSE at the repository root.
Writes debaser.rb, PKGBUILD, .SRCINFO and debaser.spec.";

/// The value of `--<name>`, when given.
fn option<'a>(args: &'a [String], name: &str) -> Result<Option<&'a str>, String> {
    let flag = format!("--{name}");
    let Some(at) = args.iter().position(|a| *a == flag) else {
        return Ok(None);
    };
    match args.get(at + 1) {
        Some(value) if !value.is_empty() && !value.starts_with("--") => Ok(Some(value)),
        _ => Err(format!("--{name} needs a value")),
    }
}

/// `cargo xtask release render ...`, reading `Cargo.toml`, `LICENSE` and the
/// templates below `root`. The files written, for the caller to report.
pub fn run(args: &[String], root: &Path) -> Result<Vec<PathBuf>, String> {
    let version = option(args, "version")?;
    let sums = option(args, "sums")?;
    let out = option(args, "out")?;
    let arch = option(args, "arch")?.unwrap_or("amd64");
    let (Some(version), Some(sums), Some(out)) = (version, sums, out) else {
        return Err(USAGE.into());
    };
    if arch != "amd64" && arch != "arm64" {
        return Err(format!("unsupported arch {}", quoted(arch)));
    }
    // A directory gets the standard file name; a file is read as given.
    let sums = Path::new(sums);
    let sums_path = if sums.is_dir() {
        sums.join("SHA256SUMS")
    } else {
        sums.to_path_buf()
    };
    let checksums = read_checksums(&sums_path, version)?;
    let manifest_path = root.join("Cargo.toml");
    let manifest: toml::Table = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?
        .parse()
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let license_path = root.join("LICENSE");
    let license = license_of(&manifest, license_path.exists().then_some(license_path.as_path()))?;
    let values = values_for(version, &checksums, &license, arch)?;
    render_all(&values, &root.join("packaging"), Path::new(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::temp_dir;
    use std::fs;

    fn digest() -> String {
        "a".repeat(64)
    }

    fn template_path(path: &str) -> PathBuf {
        crate::repo_root().join("packaging").join(path)
    }

    fn values(pairs: &[(&str, &str)]) -> Values {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    /// Four distinct digests, one per asset, so a template that swaps two
    /// assets is visible in the rendered text.
    fn checksums_for(version: &str) -> BTreeMap<String, String> {
        [
            ("linux-amd64", "1"),
            ("linux-arm64", "2"),
            ("darwin-arm64", "3"),
            ("darwin-amd64", "4"),
        ]
        .iter()
        .map(|(p, d)| (format!("debaser-{version}-{p}"), d.repeat(64)))
        .collect()
    }

    fn render_template_as(path: &str, version: &str, license: &str) -> String {
        let text = fs::read_to_string(template_path(path)).unwrap();
        render(
            &text,
            &values_for(version, &checksums_for(version), license, "amd64").unwrap(),
        )
        .unwrap()
    }

    fn render_template(path: &str) -> String {
        render_template_as(path, "0.1.0", "MIT")
    }

    fn manifest(text: &str) -> toml::Table {
        text.parse().unwrap()
    }

    fn license_file(text: &str) -> (PathBuf, PathBuf) {
        let dir = temp_dir("debaser-license-");
        let file = dir.join("LICENSE");
        fs::write(&file, text).unwrap();
        (dir, file)
    }

    fn sums_file(text: &str) -> (PathBuf, PathBuf) {
        let dir = temp_dir("debaser-sums-");
        let path = dir.join("SHA256SUMS");
        fs::write(&path, text).unwrap();
        (dir, path)
    }

    fn err<T: std::fmt::Debug>(r: Result<T, String>) -> String {
        r.expect_err("an error")
    }

    /// `text` contains `first`, followed later by `second` (a `[\s\S]*` match).
    fn in_order(text: &str, parts: &[&str]) -> bool {
        let mut at = 0;
        for part in parts {
            match text[at..].find(part) {
                Some(i) => at += i + part.len(),
                None => return false,
            }
        }
        true
    }

    #[test]
    fn a_placeholder_is_replaced_by_its_value() {
        assert_eq!(
            render(
                "debaser {{version}} on {{os}}",
                &values(&[("version", "0.1.0"), ("os", "linux")])
            )
            .unwrap(),
            "debaser 0.1.0 on linux"
        );
    }

    #[test]
    fn spaces_inside_the_braces_are_allowed() {
        assert_eq!(
            render("{{ version }}", &values(&[("version", "0.1.0")])).unwrap(),
            "0.1.0"
        );
    }

    #[test]
    fn a_placeholder_with_no_value_is_refused_instead_of_written_through() {
        assert!(
            err(render("{{version}}-{{asset}}", &values(&[("version", "0.1.0")])))
                .contains("no value for placeholder {{asset}}")
        );
    }

    #[test]
    fn a_placeholder_shaped_leftover_is_refused() {
        assert!(err(render("{{ not a name }}", &Values::new())).contains("unresolved placeholder"));
        assert!(err(render("broken {{", &Values::new())).contains("unresolved placeholder"));
    }

    #[test]
    fn a_license_is_read_from_cargo_toml_when_a_license_file_records_it_too() {
        let (dir, file) = license_file("MIT License\n\nCopyright (c) someone\n");
        let m = manifest("[workspace.package]\nlicense = \"MIT\"\n");
        assert_eq!(license_of(&m, Some(&file)).unwrap(), "MIT");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_license_in_package_metadata_refuses_package_publication() {
        let (dir, file) = license_file("MIT License\n");
        assert!(err(license_of(&manifest(""), Some(&file))).contains("no license in Cargo.toml"));
        let blank = manifest("[workspace.package]\nlicense = \"   \"\n");
        assert!(err(license_of(&blank, Some(&file))).contains("no license in Cargo.toml"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_license_file_refuses_package_publication() {
        let m = manifest("[workspace.package]\nlicense = \"MIT\"\n");
        assert!(err(license_of(&m, None)).contains("no LICENSE file"));
        assert!(err(license_of(&m, Some(Path::new("/nonexistent/LICENSE")))).contains("no LICENSE file"));
    }

    #[test]
    fn an_empty_license_file_is_no_license() {
        let (dir, file) = license_file("\n");
        let m = manifest("[workspace.package]\nlicense = \"MIT\"\n");
        assert!(err(license_of(&m, Some(&file))).contains("no LICENSE file"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_values_carry_the_four_asset_names_and_their_checksums() {
        let checksums: BTreeMap<String, String> = [
            ("debaser-0.1.0-linux-amd64", digest()),
            ("debaser-0.1.0-linux-arm64", "b".repeat(64)),
            ("debaser-0.1.0-darwin-arm64", "c".repeat(64)),
            ("debaser-0.1.0-darwin-amd64", "d".repeat(64)),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let values = values_for("0.1.0", &checksums, "MIT", "amd64").unwrap();
        assert_eq!(values["asset_linux_amd64"], "debaser-0.1.0-linux-amd64");
        assert_eq!(values["sha256_darwin_arm64"], "c".repeat(64));
        assert_eq!(
            values["base_url"],
            "https://github.com/rhuss/debaser/releases/download/v0.1.0"
        );
        assert_eq!(values["arch"], "amd64");
    }

    #[test]
    fn the_values_refuse_an_asset_the_checksum_file_does_not_cover() {
        assert!(
            err(values_for("0.1.0", &BTreeMap::new(), "MIT", "amd64"))
                .contains("no checksum for debaser-0.1.0-linux-amd64")
        );
    }

    #[test]
    fn the_checksum_file_must_cover_all_four_assets() {
        let (dir, path) = sums_file(&format!("{}  debaser-0.1.0-linux-amd64\n", digest()));
        assert!(err(read_checksums(&path, "0.1.0")).contains("missing"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_checksum_file_refuses_an_entry_that_is_not_a_release_asset() {
        let d = digest();
        let (dir, path) = sums_file(&format!(
            "{d}  debaser-0.1.0-linux-amd64\n{d}  debaser-0.1.0-linux-arm64\n{d}  debaser-0.1.0-darwin-arm64\n{d}  debaser-0.1.0-darwin-amd64\n{d}  notes.txt\n"
        ));
        assert!(err(read_checksums(&path, "0.1.0")).contains("unexpected entries: notes.txt"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_checksum_file_refuses_a_malformed_line() {
        let (dir, path) = sums_file("not a checksum line\n");
        assert!(err(read_checksums(&path, "0.1.0")).contains("malformed SHA256SUMS line"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_homebrew_formula_points_each_platform_at_its_own_asset_and_checksum() {
        let formula = render_template("homebrew/debaser.rb.tmpl");
        for (platform, digit) in [
            ("darwin-arm64", "3"),
            ("darwin-amd64", "4"),
            ("linux-arm64", "2"),
            ("linux-amd64", "1"),
        ] {
            assert!(formula.contains(&format!(
                "url \"https://github.com/rhuss/debaser/releases/download/v0.1.0/debaser-0.1.0-{platform}\""
            )));
            assert!(formula.contains(&format!("sha256 \"{}\"", digit.repeat(64))));
        }
    }

    #[test]
    fn the_homebrew_formula_splits_macos_and_linux_by_hardware() {
        let formula = render_template("homebrew/debaser.rb.tmpl");
        assert!(in_order(
            &formula,
            &["on_macos do", "Hardware::CPU.arm?", "on_linux do", "Hardware::CPU.arm?"]
        ));
    }

    #[test]
    fn the_homebrew_formula_declares_git_and_tests_the_installed_command() {
        let formula = render_template("homebrew/debaser.rb.tmpl");
        // The order `brew audit` asks for.
        assert!(in_order(
            &formula,
            &["license \"MIT\"", "depends_on \"git\"", "on_macos do"]
        ));
        assert!(in_order(&formula, &["def install", "bin.install", "=> \"debaser\""]));
        assert!(in_order(&formula, &["test do", "debaser --version", "end"]));
    }

    #[test]
    fn the_homebrew_formula_leaves_no_placeholder_behind() {
        assert!(!render_template("homebrew/debaser.rb.tmpl").contains("{{"));
    }

    #[test]
    fn the_rpm_spec_carries_both_linux_assets_and_maps_each_architecture_to_one() {
        let spec = render_template("rpm/debaser.spec.tmpl");
        assert!(spec.contains(
            "Source0:        https://github.com/rhuss/debaser/releases/download/v0.1.0/debaser-0.1.0-linux-amd64"
        ));
        assert!(spec.contains(
            "Source1:        https://github.com/rhuss/debaser/releases/download/v0.1.0/debaser-0.1.0-linux-arm64"
        ));
        assert!(spec.contains("%ifarch x86_64\ninstall -D -m 0755 %{SOURCE0}"));
        assert!(spec.contains("%ifarch aarch64\ninstall -D -m 0755 %{SOURCE1}"));
        assert!(spec.contains("ExclusiveArch:  x86_64 aarch64"));
    }

    #[test]
    fn the_rpm_spec_verifies_each_architectures_asset_against_the_published_checksums() {
        let spec = render_template("rpm/debaser.spec.tmpl");
        assert!(spec.contains("Source2:        https://github.com/rhuss/debaser/releases/download/v0.1.0/SHA256SUMS"));
        assert!(spec.contains("line=$(grep \" debaser-0.1.0-linux-amd64$\" SHA256SUMS) || exit 1"));
        assert!(spec.contains("line=$(grep \" debaser-0.1.0-linux-arm64$\" SHA256SUMS) || exit 1"));
        assert!(spec.contains("printf '%s\\n' \"$line\" | sha256sum -c -"));
    }

    #[test]
    fn the_rpm_spec_leaves_the_prebuilt_binary_unstripped() {
        let spec = render_template("rpm/debaser.spec.tmpl");
        assert!(spec.contains("%global __strip /bin/true"));
        assert!(spec.contains("%global debug_package %{nil}"));
    }

    #[test]
    fn the_rpm_spec_carries_the_release_version_license_and_git_floor() {
        let spec = render_template("rpm/debaser.spec.tmpl");
        assert!(spec.contains("Version:        0.1.0"));
        assert!(spec.contains("License:        MIT"));
        assert!(spec.contains("Requires:       git >= 2.38"));
        assert!(spec.contains("%license /usr/share/licenses/debaser/LICENSE"));
        assert!(!spec.contains("{{"));
    }

    #[test]
    fn the_aur_package_drops_build_metadata_from_pkgver_but_keeps_it_in_the_asset_urls() {
        let version = "1.2.3+build-7";
        let pkgbuild = render_template_as("aur/PKGBUILD.tmpl", version, "MIT");
        let srcinfo = render_template_as("aur/SRCINFO.tmpl", version, "MIT");
        // Arch pkgver may not carry a hyphen, and build metadata has no Arch meaning.
        assert!(pkgbuild.contains("pkgver=1.2.3\n"));
        assert!(!pkgbuild.contains("pkgver=1.2.3+build-7"));
        assert!(pkgbuild.contains("debaser-1.2.3+build-7-linux-amd64"));
        assert!(srcinfo.contains("pkgver = 1.2.3\n"));
        assert!(srcinfo.contains("debaser-1.2.3+build-7-linux-arm64"));
    }

    #[test]
    fn the_pkgbuild_downloads_each_architectures_asset_with_its_checksum() {
        let pkgbuild = render_template("aur/PKGBUILD.tmpl");
        assert!(pkgbuild.contains(
            "source_x86_64=(\"https://github.com/rhuss/debaser/releases/download/v0.1.0/debaser-0.1.0-linux-amd64\")"
        ));
        assert!(pkgbuild.contains(&format!("sha256sums_x86_64=('{}')", "1".repeat(64))));
        assert!(pkgbuild.contains(
            "source_aarch64=(\"https://github.com/rhuss/debaser/releases/download/v0.1.0/debaser-0.1.0-linux-arm64\")"
        ));
        assert!(pkgbuild.contains(&format!("sha256sums_aarch64=('{}')", "2".repeat(64))));
    }

    #[test]
    fn the_pkgbuild_declares_the_package_metadata_and_the_git_floor() {
        let pkgbuild = render_template("aur/PKGBUILD.tmpl");
        for line in [
            "pkgname=debaser-bin",
            "pkgver=0.1.0",
            "arch=('x86_64' 'aarch64')",
            "license=('MIT')",
            "depends=('git>=2.38')",
            "/usr/bin/debaser",
        ] {
            assert!(pkgbuild.contains(line), "{line}");
        }
        assert!(!pkgbuild.contains("{{"));
    }

    #[test]
    fn the_pkgbuild_leaves_the_prebuilt_binary_unstripped() {
        assert!(render_template("aur/PKGBUILD.tmpl").contains("options=('!strip' '!debug')"));
    }

    #[test]
    fn the_srcinfo_mirrors_the_pkgbuild_field_for_field() {
        let srcinfo = render_template("aur/SRCINFO.tmpl");
        let lines = [
            "pkgbase = debaser-bin".to_string(),
            "\tpkgver = 0.1.0".into(),
            "\tpkgrel = 1".into(),
            "\tlicense = MIT".into(),
            "\tdepends = git>=2.38".into(),
            "\toptions = !strip".into(),
            "\toptions = !debug".into(),
            "\tsource_x86_64 = https://github.com/rhuss/debaser/releases/download/v0.1.0/debaser-0.1.0-linux-amd64"
                .into(),
            format!("\tsha256sums_x86_64 = {}", "1".repeat(64)),
            "\tsource_aarch64 = https://github.com/rhuss/debaser/releases/download/v0.1.0/debaser-0.1.0-linux-arm64"
                .into(),
            format!("\tsha256sums_aarch64 = {}", "2".repeat(64)),
            "pkgname = debaser-bin".into(),
        ];
        for line in &lines {
            assert!(srcinfo.contains(line.as_str()), "{line}");
        }
        assert!(!srcinfo.contains("{{"));
    }

    #[test]
    fn the_checksum_file_accepts_sha256sums_binary_mode_marker() {
        let d = digest();
        let (dir, path) = sums_file(&format!(
            "{d} *debaser-0.1.0-linux-amd64\n{d}  debaser-0.1.0-linux-arm64\n{d}  debaser-0.1.0-darwin-arm64\n{d}  debaser-0.1.0-darwin-amd64\n"
        ));
        assert_eq!(read_checksums(&path, "0.1.0").unwrap()["debaser-0.1.0-linux-amd64"], d);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_template_renders_the_requested_version_not_the_current_package_version() {
        // A template that hardcoded 0.1.0 would pass every other test, but the
        // next release would ship the wrong version.
        let version = "9.8.7";
        for (path, _) in TEMPLATES {
            let text = render_template_as(path, version, "MIT");
            assert!(text.contains(version), "{path}");
            assert!(!text.contains("0.1.0"), "{path}");
            assert!(!text.contains("{{"), "{path}");
            assert!(text.contains(&format!("releases/download/v{version}")), "{path}");
        }
    }

    #[test]
    fn the_license_comes_from_the_metadata_not_from_a_template_constant() {
        for (path, _) in TEMPLATES {
            let text = render_template_as(path, "0.1.0", "Apache-2.0");
            assert!(text.contains("Apache-2.0"), "{path}");
            assert!(!text.contains("MIT"), "{path}");
        }
    }

    #[test]
    fn each_homebrew_branch_pairs_its_url_with_its_own_digest() {
        let formula = render_template("homebrew/debaser.rb.tmpl");
        for (platform, digit) in [
            ("darwin-arm64", "3"),
            ("darwin-amd64", "4"),
            ("linux-arm64", "2"),
            ("linux-amd64", "1"),
        ] {
            let url = format!("debaser-0.1.0-{platform}\"\n");
            let at = formula.find(&url).unwrap_or_else(|| panic!("{platform}"));
            let next = formula[at + url.len()..].trim_start_matches([' ', '\t']);
            assert!(
                next.starts_with(&format!("sha256 \"{}\"", digit.repeat(64))),
                "{platform}"
            );
        }
    }

    #[test]
    fn the_packages_install_the_downloaded_asset_not_another_file() {
        let pkgbuild = render_template("aur/PKGBUILD.tmpl");
        assert!(pkgbuild.contains("asset=\"debaser-0.1.0-linux-amd64\""));
        assert!(pkgbuild.contains("asset=\"debaser-0.1.0-linux-arm64\""));
        assert!(pkgbuild.contains("install -Dm755 \"${srcdir}/$asset\" \"${pkgdir}/usr/bin/debaser\""));
        assert!(!pkgbuild.contains("source[0]"));
        assert!(render_template("homebrew/debaser.rb.tmpl").contains("Dir[\"debaser-*\"]"));
    }

    #[test]
    fn a_license_that_could_inject_package_structure_is_refused() {
        let (dir, file) = license_file("MIT License\n");
        let newline = manifest("[workspace.package]\nlicense = \"MIT\\n%post\\nrm -rf /\"\n");
        assert!(err(license_of(&newline, Some(&file))).contains("SPDX license expression"));
        let quote = manifest("[workspace.package]\nlicense = 'MIT\"; system(\"x\")'\n");
        assert!(err(license_of(&quote, Some(&file))).contains("SPDX license expression"));
        fs::remove_dir_all(dir).unwrap();
    }

    /// T120: the license in the rendered files is the one `Cargo.toml` records.
    #[test]
    fn rendering_from_the_repository_reads_mit_from_cargo_toml() {
        let sums = temp_dir("debaser-render-");
        let out = sums.join("out");
        let text: String = checksums_for("0.2.0")
            .iter()
            .map(|(n, d)| format!("{d}  {n}\n"))
            .collect();
        fs::write(sums.join("SHA256SUMS"), text).unwrap();
        let args: Vec<String> = [
            "--version",
            "0.2.0",
            "--sums",
            sums.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let written = run(&args, &crate::repo_root()).unwrap();
        assert_eq!(written.len(), 4);
        assert!(
            fs::read_to_string(out.join("debaser.rb"))
                .unwrap()
                .contains("license \"MIT\"")
        );
        assert!(
            fs::read_to_string(out.join("debaser.spec"))
                .unwrap()
                .contains("License:        MIT")
        );
        fs::remove_dir_all(sums).unwrap();
    }
}
