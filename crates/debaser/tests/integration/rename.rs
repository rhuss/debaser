//! Port of `tests/integration/rename.test.ts`. The two tests that read files a
//! 0.1.x version wrote with the old command name (`"kind": "rebuild"` in
//! `run.json`, `"command": "rebuild"` in `result.json`) are dropped: the v2
//! formats have no such alias (data-model.md "Run state").

use crate::common::*;

#[test]
fn the_old_rebuild_command_is_gone() {
    let mut w = world();
    configure(&w, &[], Extra::default());
    let old = run(&mut w, &["rebuild"]);
    assert_eq!(old.code, 1);
    assert!(old.all().contains("unknown command rebuild"), "{}", old.all());
}
