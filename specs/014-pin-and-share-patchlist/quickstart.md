# Quickstart: validating pin, export and import

Automated validation runs in the integration test world (`crates/debaser/tests/support/world.rs`): bare repositories `github/acme/widget.git` (upstream) and `github/me/widget.git` (fork), `DEBASER_GITHUB=file://<root>/github`. The scenarios below are what the `pin::` and `share::` integration modules check; they also work by hand against a real repository.

## Prerequisites

- A debaser build from this branch (`cargo build`), git 2.38+.
- A clone with a patch list (`debaser add …`) whose upstream has at least one tag behind its branch tip.

## 1. Pin a tag and build on it (Story 1)

```sh
debaser pin v1.2.3          # prints the tag and the full commit
debaser pin                 # pinned at v1.2.3 (<short>) on upstream/main
debaser build
git merge-base --is-ancestor $(git rev-parse 'v1.2.3^{commit}') debaser && echo base-ok
git rev-list --count 'v1.2.3..upstream/main' ^debaser   # equals the newer-upstream count status shows while no patch brings newer commits along
debaser status              # header names v1.2.3 and counts newer upstream commits
jq .upstream.pin "$(git rev-parse --git-common-dir)/debaser/builds/"*/manifest.json
```

Expected: the build's upstream base is the tagged commit; `status`, the ending line, the manifest and the report name `v1.2.3`; own branches carry only their own commits on top of the tag.

## 2. Clear and re-pin (Story 1)

```sh
debaser pin --clear && debaser build     # base is upstream/main's tip again
debaser pin v1.3.0 && debaser build      # base moves to v1.3.0
debaser pin --clear; debaser pin --clear # second call: "not pinned", exit 0
```

Unpinned `status --json` and `list --json` match their pre-feature output byte for byte (parity suite).

## 3. Failure paths

- `debaser pin main` and `debaser pin '#12'` refuse with the accepted forms.
- Move the upstream tag (`git tag -f v1.2.3 <other>` in the upstream, push): the next build warns that the tag moved and builds the recorded commit.
- Pin a commit, then make it unreachable on the upstream and delete it locally: the build stops before merging and names `debaser pin` and `debaser pin --clear`.

## 4. Export (Story 2)

```sh
debaser export > shared.json
debaser export --output shared.json
```

Check: valid against `schemas/shared-1.json`; own branches appear as `fork-branch` of `me/widget`; no `harness`, `tree`, `publish`, `rebase`, `retired` or credentials; an absolute local path inside the recipe text or a prompt file is the one thing that travels, with a warning that the receiver may need to change it; the local recipe and its prompt files are inlined. An own branch that was never pushed makes the export stop with `debaser push <b>`.

## 5. Import into an empty directory (Story 3)

```sh
mkdir /tmp/receiver && cd /tmp/receiver
debaser import /path/to/shared.json --yes   # clones widget/, writes the list, prints the commands to run next
# follow them; `debaser trust` runs before `build` when import prints it (an untrusted project recipe)
cd widget && debaser list && debaser build  # no gh, no credentials
```

Expected: the receiver's build merges the same patch commits onto the same base as the sharer's (SC-004 with unchanged sources). `debaser pin --clear`, `debaser pin v1.3.0`, `add`, `move`, `remove` all work on the imported list.

## 6. Import refusals

- In a clone that already has a patch list: refused; `patches.json` and `recipe.toml` unchanged.
- `--branch main` (equal to the upstream branch) or an existing local branch: refused.
- In a clone of another repository: refused, naming the file's repository and each remote the clone has.
- Without a terminal and without `--yes`, a file with recipe commands: refused, the commands listed.
- A file with `"version": 2`, an unknown field, a non-GitHub upstream URL or a prompt path with `..`: refused, nothing written.
