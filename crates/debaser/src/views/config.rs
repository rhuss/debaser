//! The configuration header `list` and `status` start with (FR-017; port of
//! `src/views/config.ts`): where the data directory, the patch list, the local
//! recipe and the build directory are, as paths only.

use crate::core::tree::ConfigInfo;

/// `text` dimmed on a terminal (`paint(text, "dim", color)` of `src/live/term.ts`).
fn dim(text: &str, color: bool) -> String {
    crate::live::term::paint(text, Some(crate::live::term::Tone::Dim), color)
}

/// What the `build` line adds about the build directory's state, or `None` when all is well.
fn tree_note(info: &ConfigInfo, branch: &str, branch_exists: bool) -> Option<String> {
    let t = &info.tree;
    if !t.exists {
        return Some(if t.recorded { "missing" } else { "not created yet" }.into());
    }
    let n = t.modified.len();
    let modified = (n > 0).then(|| format!("{n} modified file{}", if n == 1 { "" } else { "s" }));
    if t.in_place {
        return Some(match modified {
            Some(m) => format!("in place, {m}"),
            None => "in place".into(),
        });
    }
    if !t.ours {
        return Some("not a worktree of this repository".into());
    }
    if let Some(b) = t.branch.as_deref().filter(|b| *b != branch) {
        return Some(format!("on {b}, not {branch}"));
    }
    // Detached is debaser's own state until the integration branch exists.
    if t.branch.is_none() && branch_exists {
        return Some(format!("on a detached HEAD, not {branch}"));
    }
    modified
}

/// The three header lines, and a fourth naming the publish target when one is set (FR-003).
pub fn config_header(info: &ConfigInfo, color: bool, branch: &str, branch_exists: bool) -> Vec<String> {
    let local = info
        .local_recipe
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "none".into());
    let note = tree_note(info, branch, branch_exists)
        .map(|n| format!("  {}", dim(&format!("({n})"), color)))
        .unwrap_or_default();
    let mut lines = vec![
        format!("{}  {}", dim("data  ", color), info.dir.display()),
        format!(
            "{}  {}  {}",
            dim("config", color),
            info.patch_list.display(),
            dim(&format!("(local recipe: {local})"), color)
        ),
        format!("{}  {}{note}", dim("build ", color), info.tree.path.display()),
    ];
    if let Some(p) = &info.publish {
        // The value starts in the column the others' do.
        lines.push(format!("{} {}/{}", dim("publish", color), p.remote, p.branch));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tree::BuildDirectory;
    use std::path::PathBuf;

    fn info(tree: BuildDirectory) -> ConfigInfo {
        ConfigInfo {
            dir: "/r/.git/debaser".into(),
            patch_list: "/r/.git/debaser/patches.json".into(),
            local_recipe: None,
            tree,
            publish: None,
        }
    }

    fn tree() -> BuildDirectory {
        BuildDirectory {
            path: PathBuf::from("/r-debaser"),
            recorded: true,
            exists: true,
            ours: true,
            in_place: false,
            branch: Some("debaser".into()),
            modified: Vec::new(),
        }
    }

    #[test]
    fn the_header_names_the_directory_the_patch_list_the_local_recipe_and_the_build_directory() {
        assert_eq!(
            config_header(&info(tree()), false, "debaser", true),
            [
                "data    /r/.git/debaser",
                "config  /r/.git/debaser/patches.json  (local recipe: none)",
                "build   /r-debaser",
            ]
        );
        let mut with_recipe = info(tree());
        with_recipe.local_recipe = Some("/r/.git/debaser/recipe.toml".into());
        assert_eq!(
            config_header(&with_recipe, true, "debaser", true)[1],
            "\x1b[2mconfig\x1b[0m  /r/.git/debaser/patches.json  \x1b[2m(local recipe: /r/.git/debaser/recipe.toml)\x1b[0m"
        );
    }

    #[test]
    fn a_publish_target_adds_a_fourth_line_and_none_leaves_three() {
        use crate::core::tree::PublishInfo;
        let plain = config_header(&info(tree()), false, "debaser", true);
        assert_eq!(plain.len(), 3);
        let mut with = info(tree());
        with.publish = Some(PublishInfo {
            remote: "downstream".into(),
            branch: "main".into(),
        });
        let lines = config_header(&with, false, "debaser", true);
        assert_eq!(&lines[..3], &plain[..]);
        assert_eq!(lines[3], "publish downstream/main");
        // The value lines up with the others'.
        assert_eq!(lines[3].find("downstream"), lines[0].find("/r/"));
        assert_eq!(
            config_header(&with, true, "debaser", true)[3],
            "\x1b[2mpublish\x1b[0m downstream/main"
        );
        let json = serde_json::to_value(info(tree())).unwrap();
        assert!(json.get("publish").is_none());
        assert_eq!(
            serde_json::to_value(&with).unwrap()["publish"],
            serde_json::json!({ "remote": "downstream", "branch": "main" })
        );
    }

    #[test]
    fn the_build_line_notes_what_is_not_as_expected() {
        let note = |change: &dyn Fn(&mut BuildDirectory), exists: bool| {
            let mut t = tree();
            change(&mut t);
            config_header(&info(t), false, "debaser", exists)[2].clone()
        };
        assert_eq!(note(&|t| t.exists = false, true), "build   /r-debaser  (missing)");
        assert_eq!(
            note(
                &|t| {
                    t.exists = false;
                    t.recorded = false
                },
                true
            ),
            "build   /r-debaser  (not created yet)"
        );
        assert_eq!(note(&|t| t.in_place = true, true), "build   /r-debaser  (in place)");
        assert_eq!(
            note(
                &|t| {
                    t.in_place = true;
                    t.modified = vec!["a".into(), "b".into()]
                },
                true
            ),
            "build   /r-debaser  (in place, 2 modified files)"
        );
        assert_eq!(
            note(&|t| t.ours = false, true),
            "build   /r-debaser  (not a worktree of this repository)"
        );
        assert_eq!(
            note(&|t| t.branch = Some("main".into()), true),
            "build   /r-debaser  (on main, not debaser)"
        );
        assert_eq!(
            note(&|t| t.branch = None, true),
            "build   /r-debaser  (on a detached HEAD, not debaser)"
        );
        assert_eq!(note(&|t| t.branch = None, false), "build   /r-debaser");
        assert_eq!(
            note(&|t| t.modified = vec!["a".into()], true),
            "build   /r-debaser  (1 modified file)"
        );
    }
}
