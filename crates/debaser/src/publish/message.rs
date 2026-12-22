//! The publish commit message (FR-015; contracts/commit-message.md): a
//! subject naming upstream and the number of merged patches, a body listing
//! the upstream commit and each merged patch in merge order, and the trailers
//! that let the next run recognize debaser's own publishes (see `marker`).

use crate::publish::marker::{BRANCH, BUILD, UPSTREAM};
use crate::publish::record::BuildRecord;
use crate::run::common::short;

/// A text of several lines on one line.
fn folded(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The message of the publish commit of the build `r`.
pub fn render(r: &BuildRecord) -> String {
    let n = r.patches.len();
    // A pinned build names its tag (spec 014, FR-007), made visible: the tag
    // can come from outside (a shared file).
    let at = match r.upstream.pin.as_ref().and_then(|p| p.tag.clone()) {
        Some(tag) => crate::core::text::visible(&tag),
        None => short(Some(&r.upstream.commit)),
    };
    let mut out = vec![
        format!(
            "debaser: {}@{at} with {n} {}",
            r.upstream.repo,
            if n == 1 { "patch" } else { "patches" }
        ),
        String::new(),
        format!(
            "Upstream: {} {} {}",
            r.upstream.repo, r.upstream.branch, r.upstream.commit
        ),
    ];
    if let Some(pin) = &r.upstream.pin {
        out.push(match &pin.tag {
            // The tag can come from outside (a shared file), so it is written made visible.
            Some(tag) => format!("Pinned: {} {}", crate::core::text::visible(tag), pin.commit),
            None => format!("Pinned: {}", pin.commit),
        });
    }
    out.push(String::new());
    if r.patches.is_empty() {
        out.push("Patches, in merge order: none".into());
    } else {
        out.push("Patches, in merge order:".into());
        for (i, p) in r.patches.iter().enumerate() {
            let spelling = p.spelling();
            let source = if spelling == p.display {
                String::new()
            } else {
                format!("  {spelling}")
            };
            let pinned = if p.pinned { " (pinned)" } else { "" };
            out.push(format!(
                "  {}. {}{source}  {}{pinned}",
                i + 1,
                p.display,
                short(Some(&p.commit))
            ));
            let description = folded(&p.description);
            if !description.is_empty() {
                out.push(format!("     {description}"));
            }
        }
    }
    out.push(String::new());
    out.push(format!("{BUILD}: {}", r.commit));
    out.push(format!("{BRANCH}: {}", folded(&r.branch)));
    out.push(format!("{UPSTREAM}: {}", folded(&r.upstream.repo)));
    out.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::Source;
    use crate::publish::record::{RecordPatch, RecordUpstream, VERSION};

    fn record(patches: Vec<RecordPatch>) -> BuildRecord {
        BuildRecord {
            version: VERSION,
            commit: "1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e".into(),
            branch: "debaser".into(),
            finished_at: "2026-12-10T00:31:12.000Z".into(),
            upstream: RecordUpstream {
                repo: "acme/widget".into(),
                branch: "main".into(),
                commit: "4f2c1a9e0d5b7c3a2f1e9d8c7b6a5f4e3d2c1b0a".into(),
                pin: None,
            },
            patches,
        }
    }

    fn patch(source: Source, display: &str, description: &str, commit: &str, pinned: bool) -> RecordPatch {
        RecordPatch {
            source,
            display: display.into(),
            description: description.into(),
            commit: commit.into(),
            pinned,
        }
    }

    /// Spec 014: a pinned build names its tag in the subject and the pin in the body.
    #[test]
    fn a_pinned_build_names_its_tag_and_pin() {
        let mut r = record(Vec::new());
        r.upstream.pin = Some(crate::core::patchlist::UpstreamPin {
            commit: r.upstream.commit.clone(),
            tag: Some("v1.2.3".into()),
        });
        let text = render(&r);
        assert!(text.starts_with(
            "debaser: acme/widget@v1.2.3 with 0 patches\n\nUpstream: acme/widget main 4f2c1a9e0d5b7c3a2f1e9d8c7b6a5f4e3d2c1b0a\nPinned: v1.2.3 4f2c1a9e0d5b7c3a2f1e9d8c7b6a5f4e3d2c1b0a\n\nPatches"
        ), "{text}");
        r.upstream.pin.as_mut().unwrap().tag = None;
        let text = render(&r);
        assert!(
            text.starts_with("debaser: acme/widget@4f2c1a9 with 0 patches\n"),
            "{text}"
        );
        assert!(
            text.contains("\nPinned: 4f2c1a9e0d5b7c3a2f1e9d8c7b6a5f4e3d2c1b0a\n\n"),
            "{text}"
        );
        r.upstream.pin = None;
        assert!(!render(&r).contains("Pinned:"));
    }

    /// The contract's example, byte for byte: a display that differs from its
    /// spelling (`#12`), a pinned own branch without a description.
    #[test]
    fn the_message_reads_as_the_contracts_example() {
        let r = record(vec![
            patch(
                Source::Pr {
                    repo: "acme/widget".into(),
                    number: 12,
                },
                "#12",
                "podman rewrite support",
                "9a8b7c6d5e4f30211203f4e5d6c7b8a9f0e1d2c3",
                false,
            ),
            patch(
                Source::Branch { name: "my-fix".into() },
                "my-fix",
                "",
                "7e6d5c4b3a29180716f5e4d3c2b1a0f9e8d7c6b5",
                true,
            ),
        ]);
        assert_eq!(
            render(&r),
            "debaser: acme/widget@4f2c1a9 with 2 patches

Upstream: acme/widget main 4f2c1a9e0d5b7c3a2f1e9d8c7b6a5f4e3d2c1b0a

Patches, in merge order:
  1. #12  acme/widget#12  9a8b7c6
     podman rewrite support
  2. my-fix  7e6d5c4 (pinned)

Debaser-Build: 1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e
Debaser-Branch: debaser
Debaser-Upstream: acme/widget
"
        );
    }

    #[test]
    fn one_patch_is_a_patch_and_a_long_description_is_folded_onto_one_line() {
        let r = record(vec![patch(
            Source::ForkBranch {
                repo: Some("other/widget".into()),
                url: None,
                branch: "topic".into(),
            },
            "other/widget:topic",
            "first line\n  second line",
            "abcdef0123456789abcdef0123456789abcdef01",
            false,
        )]);
        let text = render(&r);
        assert!(
            text.starts_with("debaser: acme/widget@4f2c1a9 with 1 patch\n\n"),
            "{text}"
        );
        assert!(
            text.contains("\n  1. other/widget:topic  abcdef0\n     first line second line\n"),
            "{text}"
        );
    }

    #[test]
    fn no_patches_still_name_upstream_and_end_with_the_trailers() {
        let text = render(&record(Vec::new()));
        assert!(
            text.starts_with("debaser: acme/widget@4f2c1a9 with 0 patches\n"),
            "{text}"
        );
        assert!(
            text.contains("\nPatches, in merge order: none\n\nDebaser-Build: "),
            "{text}"
        );
        let last: Vec<&str> = text.trim_end().split("\n\n").last().unwrap().lines().collect();
        assert_eq!(
            last,
            [
                "Debaser-Build: 1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e",
                "Debaser-Branch: debaser",
                "Debaser-Upstream: acme/widget"
            ]
        );
    }
}
