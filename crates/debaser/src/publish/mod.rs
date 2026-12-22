//! Publishing a build to an append-only branch (spec 009): after a fully
//! successful run, one publish commit with the build's tree and the parents
//! `<published head>`, `<build>` is pushed without force (FR-009 to FR-017).
//!
//! [`publish`] is the one code path for the end of a build and for `debaser
//! publish` (FR-008): it fetches the published head, compares contents
//! (FR-011), decides whether consent is needed and asks for it (FR-007,
//! FR-012), creates the commit (FR-014, FR-015) and pushes it (FR-016,
//! FR-017). Expected failures are a [`Publication`] outcome; only a question
//! that cannot be answered is an error.

pub mod marker;
pub mod message;
pub mod observed;
pub mod record;
pub mod summary;
pub mod target;

use std::path::Path;

use crate::ask::{Answer, Question};
use crate::core::context::Context;
use crate::core::errors::Result;
use crate::core::patchlist::PublishTarget;
use crate::core::runstate::{Publication, PublishOutcome, Seen};
use crate::git::git::{commit_tree, committer_ident, fetch, first_line, git, rev_parse, tree_of};
use crate::git::refs::{Old, RefUpdate, update_refs};
use crate::git::remotes::{Direction, push_ff, remote_tip, repository_of, resolved_urls};
use crate::live::events::{Stage, StageState};
use crate::publish::observed::Refs;
use crate::publish::record::BuildRecord;
use crate::publish::summary::{ChangeSummary, ForeignSummary, foreign_count};
use crate::run::common::{short, stage};

/// The reason a `not-requested` outcome without a terminal records.
pub const NOT_REQUESTED: &str = "publishing was not requested, and there is no terminal to ask";

/// The published branch on its remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    /// The branch does not exist (yet).
    Absent,
    /// The branch points at this commit, now fetched.
    At(String),
}

/// Where a push to `remote` goes: its one push URL as git resolves it
/// ([`resolved_urls`], which the destination guards read too), or the name
/// itself when it is no configured remote. A remote that pushes to several
/// URLs is refused: a publish could land on some of them only.
fn push_destination(repo: &Path, remote: &str) -> std::result::Result<String, String> {
    match resolved_urls(repo, remote, Direction::Push).as_slice() {
        [one] => Ok(one.clone()),
        many => Err(format!(
            "{remote} pushes to {} URLs; a publish goes to one repository",
            many.len()
        )),
    }
}

/// Whether `refs/remotes/<remote>/<branch>` follows the published branch:
/// `remote` is a configured remote whose fetch URL names the repository it
/// pushes to (`push`), so a plain `git fetch` brings the same branch there.
fn tracks(ctx: &Context, remote: &str, push: &str) -> bool {
    ctx.snapshot().is_ok_and(|s| s.has_remote(remote))
        && resolved_urls(&ctx.repo, remote, Direction::Fetch)
            .first()
            .is_some_and(|fetch| repository_of(fetch) == repository_of(push))
}

/// The remote-tracking ref of the published branch when it follows the
/// repository a push to `at` (the push URL) goes to ([`tracks`]).
fn tracking(ctx: &Context, target: &PublishTarget, at: &str) -> Option<String> {
    tracks(ctx, target.remote(), at).then(|| target.tracking_ref())
}

/// Whether the commits `a` and `b` have the same content (FR-011): false
/// when either is not in the repository.
pub fn same_content(repo: &Path, a: &str, b: &str) -> bool {
    tree_of(repo, a).is_some_and(|tree| tree_of(repo, b) == Some(tree))
}

/// Fetches the published branch's head from where the publish remote pushes
/// to, so the head that is checked is the one the push moves (FR-009), and
/// records what it found for `status` ([`observed`]); a branch that does not
/// exist is [`Head::Absent`]. `Err` with git's text when the remote can't be
/// read.
pub fn fetch_head(ctx: &Context, target: &PublishTarget) -> std::result::Result<Head, String> {
    let from = push_destination(&ctx.repo, target.remote())?;
    fetch_from(ctx, target, &from)
}

/// [`fetch_head`] from `from`, where the publish remote pushes to. The fetch
/// brings only the objects: the refs that record what debaser saw move
/// afterwards, and only from the values they held before it began, so a
/// `status --fetch` (which takes no lock) never replaces the newer record of
/// a publish that pushed meanwhile ([`observed::record`]).
fn fetch_from(ctx: &Context, target: &PublishTarget, from: &str) -> std::result::Result<Head, String> {
    let repo = ctx.repo.as_path();
    let before = Refs::as_now(repo, tracking(ctx, target, from));
    let tip = remote_tip(repo, from, &format!("refs/heads/{}", target.branch))?;
    if tip.is_empty() {
        observed::record(&ctx.dir, repo, target, None, &before);
        return Ok(Head::Absent);
    }
    if let Some(failed) = fetch(repo, from, &format!("refs/heads/{}", target.branch)) {
        return Err(failed);
    }
    // The branch as it is now holds the tip it had, unless it was rewritten in between.
    if rev_parse(repo, &tip).is_none() {
        return Err(format!("{} moved while it was fetched; try again", target.display()));
    }
    observed::record(&ctx.dir, repo, target, Some(&tip), &before);
    Ok(Head::At(tip))
}

/// What `--adopt` consents to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Adopt {
    /// No `--adopt`.
    No,
    /// `build --adopt`: the foreign commits up to the head the start check saw;
    /// commits pushed after it need consent again (FR-012).
    Seen(Seen),
    /// `debaser publish --adopt`: the commits it finds.
    Any,
}

/// How a publish may go ahead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consent {
    /// `--publish` (or `--adopt`, or `debaser publish`): publish without the plain question.
    pub requested: bool,
    pub adopt: Adopt,
    /// Someone can answer a question.
    pub terminal: bool,
}

impl Consent {
    /// Whether `--adopt` covers the published head `head`.
    fn covers(&self, head: &str) -> bool {
        match &self.adopt {
            Adopt::No => false,
            Adopt::Any => true,
            Adopt::Seen(Seen::At { commit }) => commit == head,
            Adopt::Seen(Seen::Absent) => false,
        }
    }
}

/// What a publish needs from whoever runs it.
pub trait Hooks {
    /// Asks `q` (a run pauses its clock meanwhile).
    fn ask(&mut self, q: &Question) -> Result<Answer>;
    /// The publish begins: at once when it was requested, else after a yes
    /// (FR-021). A run starts its publish timing item here.
    fn begin(&mut self) {}
    /// The publish that began has ended.
    fn end(&mut self) {}
}

/// Publishes the build `record` to `target` with the rules of FR-009 to
/// FR-017, asking through `hooks` when it must (the one question of FR-007,
/// with consent when FR-012 needs it). The publish stage shows, and `hooks`
/// hear of it, only once a publish begins: not for a no, nor for an outcome
/// reached before anyone said yes. What happened is the [`Publication`]'s
/// outcome; an error only when `hooks` cannot ask, as for any question.
pub fn publish(
    ctx: &Context,
    record: &BuildRecord,
    target: &PublishTarget,
    consent: &Consent,
    hooks: &mut dyn Hooks,
) -> Result<Publication> {
    let mut p = Publication {
        outcome: PublishOutcome::NotRequested,
        remote: target.remote().to_string(),
        branch: target.branch.clone(),
        build: record.commit.clone(),
        head: None,
        commit: None,
        foreign: 0,
        reason: None,
        no_terminal: false,
    };
    // Without --publish and without a terminal there is no one to ask: nothing is fetched.
    if !consent.requested && !consent.terminal {
        p.reason = Some(NOT_REQUESTED.into());
        p.no_terminal = true;
        return Ok(p);
    }
    let mut publishing = Publishing {
        ctx,
        hooks,
        begun: false,
    };
    if consent.requested {
        publishing.begin();
    }
    decide(ctx, record, target, consent, &mut publishing, &mut p)?;
    if publishing.begun {
        let done = match p.outcome {
            PublishOutcome::Published => format!("published {}", short(p.commit.as_deref())),
            PublishOutcome::Unchanged => "unchanged".into(),
            PublishOutcome::NotRequested => "not published".into(),
            PublishOutcome::Declined => "declined".into(),
            PublishOutcome::Refused => "refused".into(),
            PublishOutcome::Failed => "failed".into(),
        };
        stage(ctx, Stage::Publish, StageState::Done, Some(&done));
        publishing.hooks.end();
    }
    Ok(p)
}

/// The caller's hooks, and whether the publish has begun.
struct Publishing<'a> {
    ctx: &'a Context,
    hooks: &'a mut dyn Hooks,
    begun: bool,
}

impl Publishing<'_> {
    /// The publish begins, once: its stage starts and the hooks hear of it.
    fn begin(&mut self) {
        if !self.begun {
            self.begun = true;
            stage(self.ctx, Stage::Publish, StageState::Start, None);
            self.hooks.begin();
        }
    }

    /// Asks `q`; a yes begins the publish. An error asking is the caller's,
    /// as for any question.
    fn yes_to(&mut self, q: &Question) -> Result<bool> {
        let yes = self.hooks.ask(q)? == Answer::Yes;
        if yes {
            self.begin();
        }
        Ok(yes)
    }
}

/// The decisions and the publish itself, filling in `p`.
fn decide(
    ctx: &Context,
    record: &BuildRecord,
    target: &PublishTarget,
    consent: &Consent,
    publishing: &mut Publishing,
    p: &mut Publication,
) -> Result<()> {
    let repo = ctx.repo.as_path();
    let shown = target.display();
    let build = record.commit.as_str();
    // Where the push goes, resolved once: the head is fetched from there, and recorded as pushed there.
    let fetched =
        push_destination(repo, target.remote()).and_then(|to| fetch_from(ctx, target, &to).map(|head| (head, to)));
    let (head, to) = match fetched {
        Ok(fetched) => fetched,
        Err(e) => {
            let why = format!("cannot fetch {shown}: {}", first_line(&e));
            if consent.requested {
                return fail(p, why);
            }
            // Not asked for: no question about a branch that can't be read (edge case).
            ctx.progress(&format!("warning: {why}; not asking to publish"));
            p.outcome = PublishOutcome::NotRequested;
            p.reason = Some(why);
            return Ok(());
        }
    };
    let list = match ctx.list_of() {
        Ok(list) => list,
        Err(e) => return fail(p, e.to_string()),
    };
    if let Head::At(h) = &head {
        p.head = Some(h.clone());
        // Equal content needs no consent: nothing would be dropped (FR-011 before FR-012).
        // The commits debaser did not publish are still counted for the record.
        if same_content(repo, h, build) {
            p.foreign = foreign_count(repo, h, build, list);
            p.outcome = PublishOutcome::Unchanged;
            return Ok(());
        }
    }
    let question = |consent: bool, lines: Vec<String>| Question::Publish {
        target: shown.clone(),
        build: short(Some(build)),
        consent,
        shown: lines,
    };
    let foreign = match &head {
        Head::At(h) if !marker::is_own_publish(repo, h, list) => {
            Some(ForeignSummary::of(repo, h, build, list).against("the build"))
        }
        _ => None,
    };
    match &foreign {
        // A head this list did not publish: show what would go, then consent decides (FR-012).
        Some(f) => {
            p.foreign = f.count;
            let lines: Vec<String> = f
                .lines(target)
                .into_iter()
                .chain(ChangeSummary::of(repo, &f.head, build).lines(target))
                .collect();
            if consent.covers(&f.head) || !consent.terminal {
                for line in &lines {
                    ctx.progress(line);
                }
                if !consent.covers(&f.head) {
                    p.outcome = PublishOutcome::Refused;
                    p.reason = Some(format!("{shown} has commits debaser did not publish"));
                    return Ok(());
                }
            // One question: it is also the publish question when --publish was not given (FR-007).
            // The lines are part of it, so the live view shows them right above it too.
            } else if !publishing.yes_to(&question(true, lines))? {
                p.outcome = PublishOutcome::Declined;
                p.reason = Some("you declined".into());
                return Ok(());
            }
        }
        None if !consent.requested => {
            if !publishing.yes_to(&question(false, Vec::new()))? {
                p.outcome = PublishOutcome::Declined;
                p.reason = Some("you declined".into());
                return Ok(());
            }
        }
        None => {}
    }
    ctx.progress(&format!("publishing {} to {shown}", short(Some(build))));
    if let Err(e) = committer_ident(repo) {
        return fail(
            p,
            format!(
                "git has no identity to make the publish commit with; set user.name and user.email ({})",
                first_line(&e)
            ),
        );
    }
    let Some(tree) = tree_of(repo, build) else {
        return fail(p, format!("the build {} is not in this repository", short(Some(build))));
    };
    let parents: Vec<&str> = match &head {
        Head::At(h) => vec![h.as_str(), build],
        Head::Absent => vec![build],
    };
    let commit = match commit_tree(repo, &tree, &parents, &message::render(record)) {
        Ok(commit) => commit,
        Err(e) => return fail(p, e),
    };
    let tracking_ref = target.tracking_ref();
    let tracked_before = rev_parse(repo, &tracking_ref);
    if let Err(e) = push_ff(repo, target.remote(), &commit, &target.branch) {
        return fail(p, e);
    }
    // What debaser saw is current without a fetch, so `status` shows the publish.
    let tracked = tracking(ctx, target, &to);
    let follows = tracked.is_some();
    observed::record(&ctx.dir, repo, target, Some(&commit), &Refs::any(tracked));
    // git moves the remote-tracking ref of the remote it pushed to by itself;
    // when the remote fetches from another repository, that ref is the other
    // repository's branch, so it gets back what it held.
    if !follows {
        match &tracked_before {
            Some(before) => {
                update_refs(
                    repo,
                    &[RefUpdate {
                        name: tracking_ref,
                        value: before.clone(),
                        old: Old::Is(commit.clone()),
                    }],
                );
            }
            None => {
                git(repo, &["update-ref", "-d", &tracking_ref, &commit]);
            }
        }
    }
    p.outcome = PublishOutcome::Published;
    p.commit = Some(commit);
    Ok(())
}

/// The publish failed for `why`: an outcome, not an error.
fn fail(p: &mut Publication, why: String) -> Result<()> {
    p.outcome = PublishOutcome::Failed;
    p.reason = Some(why);
    Ok(())
}

impl Publication {
    /// The summary line of the outcome (contracts/cli.md "Summary lines").
    pub fn line(&self) -> String {
        let shown = format!("{}/{}", self.remote, self.branch);
        match self.outcome {
            PublishOutcome::Published => format!(
                "published {} to {shown} as {}",
                short(Some(&self.build)),
                short(self.commit.as_deref())
            ),
            PublishOutcome::Unchanged => format!("{shown} already holds this build; nothing to publish"),
            PublishOutcome::NotRequested if self.no_terminal => {
                "not published: run debaser publish, or build --publish next time".into()
            }
            PublishOutcome::NotRequested => {
                format!("not published: {}", self.reason.as_deref().unwrap_or("unknown reason"))
            }
            PublishOutcome::Declined => "not published: you declined".into(),
            PublishOutcome::Refused => format!(
                "not published: {shown} has commits debaser did not publish; run debaser publish --adopt after checking them"
            ),
            PublishOutcome::Failed => format!(
                "publish to {shown} failed: {}",
                self.reason.as_deref().unwrap_or("unknown reason")
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::Output;
    use crate::core::errors::Error;
    use crate::core::patchlist::{Upstream, create};
    use crate::core::paths::Env;
    use crate::git::git::tests::Repo;
    use crate::publish::record::{RecordUpstream, VERSION};

    /// Hooks that cannot ask, as when the answers' input broke.
    #[derive(Default)]
    struct CannotAsk {
        asked: usize,
        begun: bool,
    }

    impl Hooks for CannotAsk {
        fn ask(&mut self, _: &Question) -> Result<Answer> {
            self.asked += 1;
            Err(Error::msg("cannot read the answer"))
        }

        fn begin(&mut self) {
            self.begun = true;
        }
    }

    /// As the push question's error, a publish question's ends the command: it is no no.
    #[test]
    fn a_question_that_cannot_be_asked_is_an_error_and_not_a_no() {
        let r = Repo::new("publish-ask");
        let bare = r.dir.join(".git/downstream.git");
        let bare = bare.to_str().unwrap();
        r.run(&["init", "-q", "--bare", bare]);
        r.run(&["remote", "add", "downstream", bare]);
        r.write("a.txt", "theirs\n");
        r.run(&["add", "a.txt"]);
        r.run(&["commit", "-q", "-m", "their change"]);
        r.run(&["push", "-q", "downstream", "HEAD:refs/heads/main"]);
        let theirs = r.run(&["rev-parse", "HEAD"]);
        r.write("a.txt", "build\n");
        r.run(&["commit", "-q", "-am", "build"]);
        let mut ctx = Context::new(
            r.dir.clone(),
            r.dir.join(".git/debaser"),
            Env::new(),
            Output::capture().0,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: false,
            }),
        );
        ctx.list = Some(create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        }));
        let record = BuildRecord {
            version: VERSION,
            commit: r.run(&["rev-parse", "HEAD"]),
            branch: "debaser".into(),
            finished_at: "2026-12-11T00:00:00.000Z".into(),
            upstream: RecordUpstream {
                repo: "acme/widget".into(),
                branch: "main".into(),
                commit: theirs.clone(),
                pin: None,
            },
            patches: Vec::new(),
        };
        let target = PublishTarget {
            remote: Some("downstream".into()),
            branch: "main".into(),
        };
        // The consent question (a head debaser did not publish), and the plain one (no branch).
        for branch in ["main", "new"] {
            let target = PublishTarget {
                branch: branch.into(),
                ..target.clone()
            };
            let consent = Consent {
                requested: false,
                adopt: Adopt::No,
                terminal: true,
            };
            let mut hooks = CannotAsk::default();
            let err = publish(&ctx, &record, &target, &consent, &mut hooks).unwrap_err();
            assert_eq!(err.to_string(), "cannot read the answer");
            assert_eq!((hooks.asked, hooks.begun), (1, false));
        }
        assert_eq!(
            r.run(&["ls-remote", bare, "refs/heads/*"]),
            format!("{theirs}\trefs/heads/main")
        );
    }

    fn publication(outcome: PublishOutcome, reason: Option<&str>) -> Publication {
        Publication {
            outcome,
            remote: "downstream".into(),
            branch: "main".into(),
            build: "1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e".into(),
            head: None,
            commit: Some("5e4d3c2b1a0f9e8d7c6b5a4f3e2d1c0b9a8f7e6d".into()),
            foreign: 0,
            reason: reason.map(String::from),
            no_terminal: false,
        }
    }

    #[test]
    fn each_outcome_has_its_summary_line() {
        let line = |o, r| publication(o, r).line();
        assert_eq!(
            line(PublishOutcome::Published, None),
            "published 1b2c3d4 to downstream/main as 5e4d3c2"
        );
        assert_eq!(
            line(PublishOutcome::Unchanged, None),
            "downstream/main already holds this build; nothing to publish"
        );
        let unasked = Publication {
            no_terminal: true,
            ..publication(PublishOutcome::NotRequested, Some(NOT_REQUESTED))
        };
        assert_eq!(
            unasked.line(),
            "not published: run debaser publish, or build --publish next time"
        );
        assert_eq!(
            line(PublishOutcome::NotRequested, Some("cannot fetch downstream/main: gone")),
            "not published: cannot fetch downstream/main: gone"
        );
        assert_eq!(line(PublishOutcome::Declined, None), "not published: you declined");
        assert_eq!(
            line(PublishOutcome::Refused, None),
            "not published: downstream/main has commits debaser did not publish; run debaser publish --adopt after checking them"
        );
        assert_eq!(
            line(PublishOutcome::Failed, Some("! [rejected] (fetch first)")),
            "publish to downstream/main failed: ! [rejected] (fetch first)"
        );
    }

    #[test]
    fn adopt_covers_the_head_the_start_check_saw_or_any_head_for_publish() {
        let consent = |adopt| Consent {
            requested: true,
            adopt,
            terminal: false,
        };
        let seen = Seen::At { commit: "a".into() };
        assert!(consent(Adopt::Seen(seen.clone())).covers("a"));
        assert!(!consent(Adopt::Seen(seen)).covers("b"));
        assert!(!consent(Adopt::Seen(Seen::Absent)).covers("a"));
        assert!(consent(Adopt::Any).covers("b"));
        assert!(!consent(Adopt::No).covers("a"));
    }
}
