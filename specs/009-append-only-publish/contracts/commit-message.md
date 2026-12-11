# Contract: publish commit message

## Shape

```text
debaser: <upstream repo>@<short upstream commit> with <n> patch[es]

Upstream: <upstream repo> <upstream branch> <full upstream commit>

Patches, in merge order:
  1. <display>  <source spelling>  <short merged commit>
     <description, when the patch has one>
  2. ...

Debaser-Build: <full build commit>
Debaser-Branch: <integration branch>
Debaser-Upstream: <upstream repo>
```

Rules:

- The subject uses `patch` for one and `patches` otherwise; `0 patches` when none were merged.
- Only patches the build merged are listed (skipped patches are not), in merge order, numbered from 1. When the build merged none, the list is the single line `Patches, in merge order: none`, followed by the empty line and the trailer block.
- `<display>` and `<source spelling>` are what `debaser list` shows; when they are equal, the source spelling is omitted.
- A pinned patch gets ` (pinned)` after its commit.
- A description longer than one line is folded onto one line.
- The trailer block is the last paragraph, separated by one empty line, and contains exactly these three trailers in this order. Values never contain line breaks.

## Recognition

A commit counts as published by a patch list when `git interpret-trailers --parse` (or `%(trailers:unfold,only)`) yields `Debaser-Build`, `Debaser-Branch` and `Debaser-Upstream`, `Debaser-Branch` equals the list's `branch`, `Debaser-Upstream` equals the list's `upstream.repo` (case-insensitive), and the commit's tree is the tree of the commit `Debaser-Build` names. That build commit is a full object id and is present in the repository, since a publish commit has it as its second parent (its only parent for a new branch). A commit that copies a publish commit's message onto other content (`git commit -C`, `git cherry-pick -m1`) carries the trailers but not that tree, so it is not a publish; neither is one whose build commit is missing.

## Example

```text
debaser: acme/widget@4f2c1a9 with 2 patches

Upstream: acme/widget main 4f2c1a9e0d5b7c3a2f1e9d8c7b6a5f4e3d2c1b0a

Patches, in merge order:
  1. #12  acme/widget#12  9a8b7c6
     podman rewrite support
  2. my-fix  7e6d5c4 (pinned)

Debaser-Build: 1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e
Debaser-Branch: debaser
Debaser-Upstream: acme/widget
```
