# Contract: command line

## Usage text additions

Inserted as whole lines, so the parity runner can remove them (research R3, R18). After the `build` entry:

```text
  build --publish [--adopt]
                        also publish the build to the patch list's publish
                        target; --adopt replaces what debaser did not publish
```

After the `rollback` entry:

```text
  publish [--adopt] [--json]
                        publish the last build to the publish target
```

## Flags

| Command | Flag | Meaning |
|---|---|---|
| `build` | `--publish` | publish after a fully successful run without asking |
| `build` | `--adopt` | implies `--publish`; consent to replace commits debaser did not publish, as found by the start check |
| `publish` | `--adopt` | consent for the commits it finds |
| `publish` | `--json` | print the publication record |

`--publish` or `--adopt` without a publish target: exit 1, `debaser: --publish needs a publish target in <patches.json path> ("publish": {"remote": ..., "branch": ...})`. `debaser publish` without one gives the same message with the command's name: `debaser: publish needs a publish target in <patches.json path> ("publish": {"remote": ..., "branch": ...})`. `rebase` and `continue` reject both flags as unknown options for that command, as for other options.

`debaser publish` while a run is stopped (or running) refuses as `build` and `rebase` do (exit 1):

```text
debaser: a run is stopped or in progress; resume it with `continue` or undo it with `rollback`
  stopped: while <where the run stopped>, started <span> ago
  report: <report directory>
  next: <the commands that go on from there>
```

`debaser publish` for an integration branch tip that is not the build `refs/debaser/last_build` names, or for a build without a build record (one finished before the target was set): exit 1, `debaser: only a build debaser finished can be published; build again`.

## Questions (terminal only)

```text
Publish <short build> to <remote>/<branch>? [y/N] 
Publish <short build> to <remote>/<branch>, replacing what debaser did not publish? [y/N] 
```

The second form is asked when consent is needed; the foreign commits and the change summary are printed just before it. Without a terminal neither is asked.

## Output lines (plain progress and summaries)

The start check of `build --publish` (and `build --adopt`) prints `debaser: fetching <remote> <branch>` before it fetches the published branch. When that fetch fails (exit 1, nothing changed):

```text
debaser: cannot fetch <remote>/<branch>: <git's reason>
  nothing was changed; check the publish remote, then build again
```

When the published branch moves between debaser reading its tip and fetching it, the fetch fails the same way with debaser's own reason `<remote>/<branch> moved while it was fetched; try again` (in the start check, at the end of a run, and in `status --fetch`).

A publish remote with several push URLs is refused the same way, at any fetch of the published branch; `<git's reason>` then reads `<remote> pushes to <n> URLs; a publish goes to one repository`. At the end of a run that asked for the publish it ends the run as `publish to <remote>/<branch> failed: cannot fetch <remote>/<branch>: <remote> pushes to <n> URLs; a publish goes to one repository`.

Start check refusal (exit 1, nothing changed):

```text
debaser: <remote>/<branch> has 3 commits debaser did not publish:
  a1b2c3d hotfix: bump the base image
  ...
  and 1 more
  add their change as a patch, or run build --adopt to publish over them (it lists what the build changes first)
```

For a branch debaser never published to, the first line reads `debaser: debaser never published to <remote>/<branch>; it has N commits that upstream does not contain:`, or, when there are none, `debaser: debaser never published to <remote>/<branch>; its head <short> is not a debaser publish` followed directly by the hint line (consent is still needed, FR-012).

At the end of a run and in `debaser publish` (the consent question, `--adopt`, and the refusal without a terminal), the commits are counted against the build instead, and the first line of that list reads `debaser never published to <remote>/<branch>; it has N commits that the build does not contain:`.

Change summary (consent question, `--adopt`):

```text
  the build changes <remote>/<branch>: 2 files added, 5 removed, 11 changed
    removed: deploy/old.yaml
    ...
    and 3 more removed
```

The paths come removed first, then changed, then added, up to 20 of each kind; `    and N more <kind>` (`removed`, `changed` or `added`) counts the rest of a kind. The foreign commit list likewise ends with `  and N more` past 20.

Before a publish commit is made, a progress line says `debaser: publishing <short build> to <remote>/<branch>`.

When publishing was not requested and the published branch cannot be fetched for the question (FR-007 edge case), a progress line says why, and no question is asked:

```text
debaser: warning: cannot fetch <remote>/<branch>: <git's reason>; not asking to publish
```

Summary lines at the end of a run (one of):

```text
published <short build> to <remote>/<branch> as <short publish commit>
<remote>/<branch> already holds this build; nothing to publish
not published: run debaser publish, or build --publish next time
not published: <reason>
not published: you declined
not published: <remote>/<branch> has commits debaser did not publish; run debaser publish --adopt after checking them
publish to <remote>/<branch> failed: <git's reason>
```

`not published: <reason>` stands for a run that did not ask for the publish and could not offer it: the published branch could not be fetched before the question (the reason starts with `cannot fetch <remote>/<branch>:`), the recipe names an artifact that was not installed, or the build could not be recorded (`cannot record the build: <reason>`). A run that asked for the publish (`--publish`) and could not install the artifact ends with `publish to <remote>/<branch> failed: the build output was not installed, so the build is not published` instead (FR-005).

The `<git's reason>` of a failed publish is git's own text, or one of debaser's: `git has no identity to make the publish commit with; set user.name and user.email (<git's reason>)`, `the build <short> is not in this repository`, `cannot record the build: <reason>`, or a `cannot fetch <remote>/<branch>: ...` reason as above. A build record that cannot be written is a warning that does not stop the publish: `debaser: warning: cannot record the build for debaser publish: <reason>`.

Rollback addition (only after restoring `-prev`, only with a target), one of:

```text
  the published branch <remote>/<branch> still holds the build it had; run debaser publish to publish this one
  the published branch <remote>/<branch> still holds the build it had; the restored build cannot be published with debaser publish (build again to publish)
  warning: the published branch <remote>/<branch> still holds the build it had, and the restored build could not be recorded for debaser publish
```

The first only when `debaser publish` would take the restored build: it finished with a publish target set, so its build record exists. The second for a restored build without a record (for example one built before the target was set). The third when `refs/debaser/last_build` could not be moved to the restored build.

Rebase phase skip reason:

```text
"<branch>" is the published branch; it is merged as it is
```

The push of rebased branches skips the published branch however it got among them (for example a run stopped before the target was set, then continued), with the push line:

```text
  not pushed <branch>: it is the published branch
```

## `list` and `status` header

A fourth header line, only with a target:

```text
publish <remote>/<branch>
```

`status` adds one line after the header, only with a target:

```text
published <short head> (<age>) · holds the last build
published <short head> (<age>) · differs from the last build · 2 commits debaser did not publish
published: <remote>/<branch> not fetched yet; status --fetch fetches it
published: <remote>/<branch> does not exist yet
published <short head> (not in this repository; status --fetch fetches it)
```

The line reads what debaser last saw of the published branch where the publish remote pushes to (data-model.md "Published record"), not `refs/remotes/<remote>/<branch>`. `does not exist yet` stays after the fetch that found no such branch, until a fetch finds one; `not fetched yet` only when debaser never looked at this target. `not in this repository` names a recorded head whose commit is gone from the repository (its ref was deleted), until a fetch records the head again. `status --fetch` warns `debaser: warning: cannot fetch <remote>/<branch>: <git's reason>` when it cannot fetch it, and shows the last record.

## Exit codes

| Situation | Code |
|---|---|
| published, unchanged, not requested, declined | 0 (or the run's own code) |
| refused (consent needed, none given, no terminal) | 1 |
| fetch, identity, commit or push failed | 1 |
| `debaser publish` while a run is stopped or running, tip not a finished build, no target, destination refused | 1 |
| start check refusal or fetch failure in `build --publish` | 1, nothing changed |
