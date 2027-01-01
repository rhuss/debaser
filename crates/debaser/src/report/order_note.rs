//! Whether the merge order changed since the last successful build (port of
//! `src/report/order-note.ts`; FR-024): recorded conflict resolutions were
//! made for that order.

use crate::core::context::Context;
use crate::core::errors::Result;
use crate::core::paths::Paths;
use crate::plugins::sources::parse::source_key;
use crate::report::report::{last_build_result_where, result_keys};

/// The `source_key`s of the patches the newest successful build merged, in
/// merge order; `None` when no kept report records one.
pub fn last_build_order(ctx: &Context) -> Option<Vec<String>> {
    let result = last_build_result_where(&Paths::new(&ctx.dir).reports(), |r| {
        r.get("outcome").and_then(|o| o.as_str()) == Some("success")
    })?;
    Some(result_keys(&result, "merged"))
}

/// Whether the live patches that the last successful build merged are now in
/// another order; patches added or retired since don't count by themselves.
pub fn order_changed(ctx: &Context) -> Result<bool> {
    let Some(last) = last_build_order(ctx) else {
        return Ok(false);
    };
    let live: Vec<String> = ctx.list_of()?.patches.iter().map(|p| source_key(&p.source)).collect();
    let now = live.iter().filter(|k| last.contains(k));
    let was: Vec<&String> = last.iter().filter(|k| live.contains(k)).collect();
    Ok(now.enumerate().any(|(i, k)| was.get(i) != Some(&k)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::Output;
    use crate::core::patchlist::{Patch, Source, Upstream, create};
    use crate::core::paths::Env;
    use serde_json::json;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn patch(name: &str) -> Patch {
        Patch {
            source: Source::Branch { name: name.into() },
            description: name.into(),
            added: "2026-11-26".into(),
            substitution: None,
            pin: None,
            acceptance: None,
        }
    }

    /// A context whose live list is `names`, with no reports yet.
    fn context(names: &[&str]) -> Context {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "debaser-order-note-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let mut ctx = Context::new(
            dir.clone(),
            dir,
            Env::new(),
            Output::capture().0,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: false,
            }),
        );
        let mut list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        list.patches = names.iter().map(|n| patch(n)).collect();
        ctx.list = Some(list);
        ctx
    }

    /// A run directory's result.json; `states` maps each patch to its state.
    fn report(ctx: &Context, stamp: &str, command: &str, outcome: &str, states: &[(&str, &str)]) {
        let dir = ctx.dir.join("reports").join(stamp);
        std::fs::create_dir_all(&dir).unwrap();
        let patches: Vec<_> = states
            .iter()
            .map(|(name, state)| json!({"source": {"kind": "branch", "name": name}, "display": name, "state": state}))
            .collect();
        let result = json!({"command": command, "outcome": outcome, "patches": patches});
        std::fs::write(
            dir.join("result.json"),
            json!({"version": 2, "result": result}).to_string(),
        )
        .unwrap();
    }

    fn set(ctx: &mut Context, names: &[&str]) {
        ctx.list.as_mut().unwrap().patches = names.iter().map(|n| patch(n)).collect();
    }

    #[test]
    fn the_reference_order_is_the_merged_patches_of_the_newest_successful_build() {
        let ctx = context(&["a", "b", "c"]);
        assert_eq!(last_build_order(&ctx), None);
        assert!(!order_changed(&ctx).unwrap());
        report(
            &ctx,
            "20261101-100000",
            "build",
            "success",
            &[("a", "merged"), ("b", "skipped-merged"), ("c", "merged")],
        );
        assert_eq!(last_build_order(&ctx).unwrap(), ["branch:a", "branch:c"]);
        // A failed or stopped build later on doesn't count; nor does a rebase run.
        report(
            &ctx,
            "20261102-100000",
            "build",
            "stopped",
            &[("c", "merged"), ("a", "not-merged")],
        );
        report(&ctx, "20261103-100000", "rebase", "success", &[]);
        assert_eq!(last_build_order(&ctx).unwrap(), ["branch:a", "branch:c"]);
        // "rebuild" is what versions before the rename wrote.
        report(
            &ctx,
            "20261104-100000",
            "rebuild",
            "success",
            &[("c", "merged"), ("a", "merged"), ("x", "retired")],
        );
        assert_eq!(last_build_order(&ctx).unwrap(), ["branch:c", "branch:a"]);
        let _ = std::fs::remove_dir_all(&ctx.dir);
    }

    #[test]
    fn only_a_changed_order_of_the_patches_that_were_built_gives_the_note() {
        let mut ctx = context(&["a", "b", "c"]);
        report(
            &ctx,
            "20261101-100000",
            "build",
            "success",
            &[("a", "merged"), ("b", "merged"), ("c", "merged")],
        );
        assert!(!order_changed(&ctx).unwrap());
        // Added and retired patches alone change nothing.
        set(&mut ctx, &["a", "new", "c"]);
        assert!(!order_changed(&ctx).unwrap());
        set(&mut ctx, &["new", "a", "b", "c"]);
        assert!(!order_changed(&ctx).unwrap());
        // A swapped pair does.
        set(&mut ctx, &["a", "c", "b"]);
        assert!(order_changed(&ctx).unwrap());
        set(&mut ctx, &["c", "new", "a"]);
        assert!(order_changed(&ctx).unwrap());
        let _ = std::fs::remove_dir_all(&ctx.dir);
    }
}
