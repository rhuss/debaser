# Brainstorm: Pin the upstream, and share a patch list to rebuild from

**Date:** 2026-12-17
**Status:** active
**Issue:** https://github.com/rhuss/debaser/issues/20

## Problem Framing

Every `debaser build` starts from the fetched tip of `upstream.remote`/`upstream.branch` (`run/fetch.rs`, refspec `+refs/heads/<branch>:refs/remotes/<remote>/<branch>`). There is no way to say "build on v1.2.3 exactly": a tag cannot take the branch's place, and the workaround is to park a fork branch at the tag's commit and point the upstream config at it. That workaround lives outside the tool and outside the patch list, so nothing reports it, nothing pins it, and nothing shares it.

The patch list itself is private to the checkout: it sits in `<git-common-dir>/debaser/patches.json`, outside the working tree, and no command exports or imports it. Someone who wants the same custom build, on another machine, as a teammate, or as a reader, has no supported way to recreate it. The patch sources are already portable (`owner/repo#123`, `owner/repo:branch`, `add --pin <sha>`), but the upstream repository, the integration branch name, the local recipe override with its `after_build` and validation steps, and the fork that holds the own branches are written down nowhere a receiver can use.

Success: one portable file, hosted anywhere, lets a receiver with only a git clone and read-only fetch access rebuild the same artifact, then evolve the imported list like any other: clear the pin to follow head, re-pin to a newer tag, add and remove patches.

Anti-goals: no source code in the file (it references the upstream repo, it does not carry it); no write access or `gh` login on the receiving side; no lock-in, the import is a starting point, not a snapshot the receiver is stuck with.

## Approaches Considered

### A: Export/import pair (chosen)
`debaser export` writes a portable, schema-versioned description; the file is hosted wherever the sharer likes (gist, repository, blog post). `debaser import <file>` rebuilds the list, cloning the upstream repo when it is not run inside one.
- Pros: smallest; transport-agnostic; no coupling to the publish machinery or the fork topology.
- Cons: freshness is manual, the sharer re-exports after changes; discovery is left to the sharer.

### B: A, plus a refresh on publish (parked)
`build --publish` also keeps a copy of the file at the root of the published branch, next to the build it describes.
- Pros: always fresh; discoverable exactly where the build is.
- Cons: touches the publish machinery of spec 009 and adds a file to a branch that consumers read.

### C: The patch list lives in the repository (dropped)
Move the list into the working tree (say `.debaser/patches.json` on a fork branch) so every clone carries it.
- Pros: git-native sharing, pull requests on the list itself.
- Cons: overturns the design that keeps the list private to the checkout and shared by its worktrees; the largest change for the least gain.

### Workaround today (pin only, no sharing)
Park a fork branch at the tag's commit and point `upstream.remote`/`upstream.branch` at it, or use an upstream maintenance branch.
- Pros: works today with no code.
- Cons: manual, invisible to `status`, and not part of anything shareable.

## Decision

Approach A, delivered as two small features in this order:

1. **Upstream pin.** An optional pin in the upstream config: absent means today's behavior, build on the branch tip and follow ongoing development; present means build on exactly that commit. The pin stores the resolved SHA plus the tag name it came from: the SHA is what builds, the tag rides along for readability and survives a moved tag. *(My proposal, accepted in the discussion.)* `debaser pin <ref>` sets or updates the pin, `debaser pin --clear` returns to following head. *(My proposal for the command shape.)*
2. **Export/import.** The exported file contains, per the discussion: the upstream repository URL (a reference, never the source), the pin or the head-following mode, the integration branch name, the live patches in merge order with their acceptance checks, own branches translated into references against the fork's URL, and the local recipe override (`after_build`, validation steps) inlined. Remote names become URLs. My calls on what stays out: the agent harness config, the build directory path, the publish target, and the retired patches. `debaser import <file>` clones the upstream repository when run outside one (directory named from the repository, overridable) and adopts the current clone when run inside one; `--branch` overrides the integration branch name. It ends with what to run next (`debaser list`, `debaser build`) instead of building itself, and the imported list is a normal patch list the receiver evolves with the usual commands.

Parked for a separate brainstorm: the publish refresh (B), and `import --from <owner/repo[:branch]>` to fetch the description from a GitHub repository instead of a local file.

## Key Requirements

1. **The pin is optional.** Without one, builds, reports and `--json` output behave as today. *(User: start with a pin, keep the option to stick to head.)*
2. **A pinned build is exact.** It merges onto the recorded commit, rebases own branches onto it, and stops with a clear reason when the commit cannot be fetched. `status`, the manifest, the report and the publish message name the pinned base instead of the tip.
3. **The pin evolves.** `debaser pin <ref>` accepts at least a tag and a commit; `debaser pin --clear` returns to the branch tip.
4. **The exported file is self-contained and versioned.** A receiver needs only the file, a git clone of upstream, and read-only fetch access. It carries a schema version so later debaser versions can read old files.
5. **Import never destroys.** A target repository that already holds a patch list is refused, not overwritten.
6. **Import reports the next commands rather than building.** *(User preference: report plus command.)*
7. **No `gh`, no write access on the receiving side.** Patch fetches stay read-only, the way `add someone/project#56` is today; the upstream remote falls back to `origin` of the clone as it already does.
8. **An imported list is a starting point, not a snapshot.** The receiver follows head later, re-pins, reorders, adds and retires patches with the existing commands. *(User: the receiver must be able to evolve based on the import.)*

## Open Questions

- What exactly does `debaser pin <ref>` accept (tag, commit, branch, PR)? What happens when the tag has moved since the export: build the recorded SHA and warn, or stop?
- How does `status` report upstream drift under a pin, where new upstream commits are expected? Does `move --propose`'s merged-upstream lookup change?
- Export format: its own schema beside `schemas/patches-2.json`, or an extension of it? File naming, stdout versus a file argument, and whether list settings such as the rebase mode travel.
- Import edges: a target repository with an existing list, `--into` directory naming, an integration branch name that already exists, own branches whose fork is unreachable.
- Does the receiver need anything beyond a clone and the file? The committed project recipe needs its own `debaser trust` on the receiving side; is that guidance or a flag?
