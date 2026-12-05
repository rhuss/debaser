//! Working-tree snapshots, to tell later what someone else changed (port of
//! `src/git/snapshot.ts`).

use std::collections::BTreeMap;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::git::git::git;

/// Each changed or untracked path with its status and content hash.
pub type Snapshot = BTreeMap<String, String>;

pub fn snapshot(cwd: &Path) -> Snapshot {
    let text = git(cwd, &["status", "--porcelain", "-z", "--untracked-files=all"]).stdout_text();
    let entries: Vec<&str> = text.split('\0').collect();
    let mut out = Snapshot::new();
    let mut i = 0;
    while i < entries.len() {
        let entry = entries[i];
        i += 1;
        if entry.encode_utf16().count() < 4 {
            continue;
        }
        let xy = entry.get(..2).unwrap_or("");
        let path = entry.get(3..).unwrap_or("");
        // A rename's original path follows as its own entry.
        if xy.starts_with(['R', 'C']) {
            i += 1;
        }
        out.insert(path.to_string(), format!("{xy}:{}", content_hash(&cwd.join(path))));
    }
    out
}

/// The first 16 hex digits of a file's SHA-256, `other` for anything that is
/// not a file, `missing` when it can't be read (data-model.md "Snapshot").
fn content_hash(path: &Path) -> String {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => match std::fs::read(path) {
            Ok(bytes) => Sha256::digest(&bytes)
                .iter()
                .take(8)
                .map(|b| format!("{b:02x}"))
                .collect(),
            Err(_) => "missing".into(),
        },
        Ok(_) => "other".into(),
        Err(_) => "missing".into(),
    }
}

/// Paths whose state differs from `before`, leaving out those under `exclude`
/// (repo-relative), sorted as JavaScript sorts strings.
pub fn changed_since(cwd: &Path, before: &Snapshot, exclude: &[String]) -> Vec<String> {
    let after = snapshot(cwd);
    let mut paths: Vec<String> = before
        .keys()
        .chain(after.keys())
        .filter(|p| before.get(*p) != after.get(*p))
        .filter(|p| {
            !exclude
                .iter()
                .any(|x| !x.is_empty() && (*p == x || p.starts_with(&format!("{x}/"))))
        })
        .cloned()
        .collect();
    paths.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    paths.dedup();
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;

    #[test]
    fn a_snapshot_tells_what_changed_since_leaving_out_excluded_paths() {
        let r = Repo::new("snap");
        r.write("a.txt", "a\n");
        r.write("b.txt", "b\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        r.write("a.txt", "dirty\n");
        let before = snapshot(&r.dir);
        let hash: String = Sha256::digest(b"dirty\n")
            .iter()
            .take(8)
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(before.get("a.txt"), Some(&format!(" M:{hash}")));
        assert_eq!(hash.len(), 16);
        std::fs::create_dir_all(r.dir.join("out")).unwrap();
        r.write("out/x", "x");
        r.write("new.txt", "n");
        r.write("a.txt", "dirtier\n");
        std::fs::remove_file(r.dir.join("b.txt")).unwrap();
        assert_eq!(
            changed_since(&r.dir, &before, &["out".to_string()]),
            vec!["a.txt", "b.txt", "new.txt"]
        );
        assert_eq!(snapshot(&r.dir).get("b.txt").map(String::as_str), Some(" D:missing"));
    }
}
