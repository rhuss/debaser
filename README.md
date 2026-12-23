# debaser

debaser keeps a patched build of someone else's GitHub project: upstream plus
your ordered list of patches (upstream PRs, PRs and branches from other forks,
and your own branches). Each `debaser build` fetches everything, rebases your
own branches, merges the patches in order, runs the project's checks and each
patch's acceptance check, and installs a runnable artifact. The previous build
stays as a fallback.

When a merge conflicts or a check fails, debaser can hand the problem to an AI
agent (claude, codex, pi, opencode or any command). It checks the agent's
result itself, and every agent change lands as its own commit (a resolved
conflict while rebasing an own branch becomes part of that replayed commit,
without a commit of its own). When the agent
can't fix it, or there is none, the run stops with a clear reason, a log, a
ready-to-run prompt, and `continue` and `rollback` to go on.

## Install

debaser ships as a single binary for macOS and Linux, on `amd64` and `arm64`.
It needs no language runtime.

Supported platforms: Linux x86_64 (`linux-amd64`), Linux arm64
(`linux-arm64`), macOS Apple silicon (`darwin-arm64`), macOS Intel
(`darwin-amd64`). Windows and other architectures are not supported.

### Homebrew

macOS (Apple silicon and Intel) and Linux (amd64 and arm64):

```bash
brew install rhuss/tap/debaser
```

The tap serves stable releases only, and `brew upgrade` follows the next one.

### Release binary

Download the asset for your platform from the release, verify it against the
published checksums, and put it on your `PATH`:

```bash
set -e
version=0.1.0
os=linux        # or darwin
arch=amd64      # or arm64
base="https://github.com/rhuss/debaser/releases/download/v$version"

curl -fsSLO "$base/debaser-$version-$os-$arch"
curl -fsSLO "$base/SHA256SUMS"
line=$(grep " debaser-$version-$os-$arch" SHA256SUMS) || { echo "no checksum for this asset" >&2; exit 1; }
if command -v sha256sum >/dev/null; then verify=(sha256sum -c -); else verify=(shasum -a 256 -c -); fi
printf '%s\n' "$line" | "${verify[@]}"
mkdir -p ~/.local/bin
install -m 0755 "debaser-$version-$os-$arch" ~/.local/bin/debaser
export PATH="$HOME/.local/bin:$PATH"
debaser --version
```

The `export` affects only this shell. Add `~/.local/bin` to your shell configuration to keep `debaser` on your `PATH`.

A pre-release is published under the same asset names at its own tag URL
(`releases/download/v0.2.0-rc.1/...`).

### Fedora (COPR)

Linux amd64 and arm64:

```bash
sudo dnf copr enable rhuss/debaser
sudo dnf install debaser
```

The package installs the release binary; it does not build from source.

### Arch Linux (AUR)

Linux amd64 and arm64:

```bash
yay -S debaser-bin        # or another AUR helper
```

`debaser-bin` repackages the release binary and verifies its published checksum.
It needs the distribution's package build tools, not a language runtime.

### mise

mise installs an exact version, stable or pre-release, straight from the release
assets. Add the tool to `mise.toml`:

```toml
[tools."http:debaser"]
version = "0.1.0"
url = 'https://github.com/rhuss/debaser/releases/download/v{{ version }}/debaser-{{ version }}-{{ os(macos="darwin") }}-{{ arch(x64="amd64") }}'
bin = "debaser"
```

Then run `mise install`. The URL is single-quoted because it contains double
quotes; `os(macos="darwin")` and `arch(x64="amd64")` map mise's values onto the
asset names. mise installs pre-releases by exact version and is not a stable
channel.

### From source

With [rustup](https://rustup.rs), which installs the Rust version that
`rust-toolchain.toml` pins (1.93.0) on the first build:

```bash
cargo build --release --locked   # writes target/release/debaser, a single self-contained binary
cp target/release/debaser ~/.local/bin/
```

At run time debaser needs only `git` (2.38 or newer). PRs are fetched and
merged with git; an authenticated `gh` is optional and adds the PR state and
title, merged-PR detection, and the ownership check that lets own PRs be
rebased. Agent CLIs are optional.

## Upgrading from 0.1.x

debaser 0.2.0 keeps its state in new file formats and doesn't read the files that 0.1.x left behind. When a command finds a 0.1.x file in debaser's directory, it stops with exit code 1 before changing anything and prints the commands for a fresh start. To upgrade:

1. With debaser 0.1.x, finish (`debaser continue`) or roll back (`debaser rollback`) any stopped run.
2. Save your patch list for reference: `debaser list --json > patches-0.1.json`.
3. Upgrade debaser.
4. Move the old directory aside as debaser's message shows, and add your patches again with `debaser add`.
5. Rewrite any recipe (`<dir>/recipe.toml`, `.debaser/recipe.toml` in your repository) in the new format. `debaser recipe schema` prints the format.
6. Recipe steps that read `DEBASER_MANIFEST` must read the v2 manifest (see the [guide](https://ro14nd.de/debaser/)).

The message for a 0.1.x directory looks like this:

```text
debaser: /home/me/widget/.git/debaser holds state from debaser 0.1.x (patches.json has version 1), which this version does not read
  finish or roll back any stopped run with debaser 0.1.x before upgrading
  to start afresh, move the old directory aside and add your patches again:
    mv /home/me/widget/.git/debaser /home/me/widget/.git/debaser.0.1
    debaser add <source>
  then copy your local recipe back and rewrite it in the current recipe format (debaser recipe schema):
    cp /home/me/widget/.git/debaser.0.1/recipe.toml /home/me/widget/.git/debaser/recipe.toml
```

The last two lines show up only when the old directory holds a local recipe. debaser leaves the old directory alone and doesn't import a 0.1.x patch list. Going back to 0.1.x is safe: 0.1.x refuses the new files with its own "newer than this debaser understands" message before it touches them.

## Quick start

In a clone of the project, with `upstream` pointing at the original
repository and `origin` at your fork:

```bash
debaser add 1234                      # an upstream PR; the first add creates the patch list
debaser add someone/project#56        # a PR on another repository
debaser add someone/project:topic     # a branch of another repository
debaser add my-branch "My change"     # your own branch, with a description
debaser build                       # build it
debaser status                        # what needs attention, without changing anything
debaser pin v1.2.3                    # build on a release instead of the branch head
debaser export --output build.json    # share the list; `debaser import build.json` rebuilds it
```

## Patch list

The patch list is yours alone. It lives in `debaser/patches.json` inside the
checkout's shared git directory (`git rev-parse --git-common-dir`), outside the
working tree and shared by all worktrees of the checkout. `--dir <path>` or
`DEBASER_DIR` moves it (the option wins).

Sources can be written as a PR number (`123` or `#123`), `owner/repo#12`, a PR
URL, `owner/repo:branch`, a tree URL, `<git url>#branch=<name>`, or a local
branch name. `add --pin <sha>` merges a patch at exactly that commit and never
rebases it. `remove <source> --reason <text>` retires a patch by source;
`remove --index <n> --reason <text>` retires the patch at position n, as
`list` numbers it. A bare number given to `remove` still names a PR, and
when no such PR is in the list debaser hints at `--index`. `list` shows the
live ones and counts the retired ones, which `list --verbose` (or
`--retired`) lists.

The order of the list is the merge order. `add <source> --after <patch>` (or
`--before <patch>`) inserts a new patch at that place instead of the end, and
`move <patch> --after <patch>` (or `--before`) moves one. A patch is named by
its position in `list` (`3`) or by its source (`#12` is PR 12, as in `add`).
Plain `move` on a terminal asks which patch to move and where, and saves the
new order when you are done. `move --propose` test-merges the patches in memory,
without touching any checkout or ref, and suggests an order with fewer
conflicts: a patch goes after the patch it only merges cleanly on, and your own
branches go after the patches they clash with. It shows each move with its
reason and the conflicts no order avoids, and asks before it saves the order.
It uses the commits of the last fetch; add `--fetch` to fetch first, or `--yes`
to apply without asking. Without `--fetch`, it also asks `gh` for the state of
every unpinned PR on the upstream repository, so it leaves out the patches that were
merged there since the last build the same way `--fetch` does; when it could
not ask (no `gh`, not logged in, offline, or one unreadable PR), it falls back
to the last build report and says so in a one-line note before the proposal.
Reordering never resolves conflicts: the next `build`
does that. While a run is stopped, finish it with `continue` or `rollback`
before you reorder. After a reorder, `build` notes that recorded conflict
resolutions may not apply to the new order.

The list also holds the integration branch name (default `debaser`, with
`debaser-prev` as the previous build), the rebase mode (`all`, `conflicting`
or `off`), the harness settings, the build directory (`tree`), optional
per-patch acceptance checks, and an optional publish target (`publish`, see
[Publishing to an append-only branch](#publishing-to-an-append-only-branch)).

`pin <tag|commit>` makes every build start from that upstream commit instead
of the branch tip: patches merge onto it, own branches are rebased onto it with
only their own commits (a branch with several merge bases with upstream is cut
at git's own pick, and the rebase warns that a newer upstream commit may have
come along), and status, reports, the manifest and the publish message name it.
`pin` shows the pin, and `pin --clear` follows the branch head again. The pin
lives in `upstream.pin` of `patches.json`.

`export` writes the list as one portable file (`schemas/shared-1.json`): the
upstream URL and pin, the integration branch, the live patches with own
branches as branches of your public fork (push them first), and the local
recipe with its prompt files; never credentials, the harness, the publish
target or retired patches. An absolute local path inside the recipe text or a
prompt file travels as it is, with a warning that the receiver may need to
change it. `import <file>` turns such a file into a
patch list: outside a clone it clones upstream, inside a clone of the same
upstream it adopts it. It asks before importing the commands the file brings
(`--yes` without a terminal), never builds, and prints what to run next.

## Build directory

`build`, `continue` and `rollback` never touch the checkout you start them
from, unless that checkout is the build directory itself. They work in the
build directory: a linked worktree of the project that
holds the integration branch. By default it sits next to the main checkout as
`../<checkout name>-debaser` (for `~/src/corgi` that is `~/src/corgi-debaser`).
The first build creates it and records it as `"tree": "../corgi-debaser"` in
`patches.json`. You can keep editing, switching branches or running a dev
server in your own checkout while a build runs, and you can start debaser from
any worktree of the project.

The build output and the installed artifact (the recipe's `artifact.path`
and `artifact.install_to`) live in the build directory too, unless the recipe
gives an absolute path. Stops name the build directory: resolve a conflict or
fix a step there, then run `debaser continue` from wherever you are.

- Set `tree` yourself to put the directory elsewhere (absolute, or relative to
  the main checkout). debaser keeps the value as written.
- Set `"tree": "."` to build in place, in the main checkout itself, as a CI job
  with a single checkout needs. The checkout must then be clean.
- debaser refuses to build when the build directory has modified tracked files,
  sits on another branch, is not a worktree of this repository, or when the
  integration branch is checked out in another worktree (including your main
  checkout, which older debaser versions left on it: `git switch main` there
  first). Untracked files never block.
- A build directory you deleted is created again by the next build. debaser
  never deletes it; remove it with `git worktree remove ../corgi-debaser`.

`debaser list` and `debaser status` start with where everything is:

```text
data    /…/corgi/.git/debaser
config  /…/corgi/.git/debaser/patches.json  (local recipe: none)
build   /…/corgi-debaser
```

## Recipes

A recipe tells debaser how to check and build a project: named steps run in
order, the install step and the files that trigger it, the build output and
where to install it, an after-install command and prompt overrides. Recipes are
TOML and come in four layers, each extending the one below:

1. a generic recipe shipped with debaser (`bun-ts`, `rust-cargo`), detected from
   the project's files or named with `base_recipe` in the patch list;
2. a project recipe shipped with debaser, matched by the upstream repository;
3. a recipe the project commits at `.debaser/recipe.toml`, read from the
   fetched upstream tip and used only after you trust it (`debaser trust`, a
   question on a terminal, or `--trust-recipe`);
4. your local override in `debaser/recipe.toml` beside the patch list.

Steps merge by name: a step with an inherited name replaces it in place, a new
one goes `before` or `after` a named step (or at the end), and
`replace_steps = true` drops the inherited list. `after_install = []` under
`[artifact]` switches an inherited after-install command off. `debaser recipe` prints the
effective recipe with the layer of every value, and where each layer came
from (built-in, the committed file at its upstream commit, or the local
override's path).

Steps get `DEBASER_PATCHES`, `DEBASER_FORK_URL`, `DEBASER_COMMIT` and
`DEBASER_MANIFEST` (a JSON manifest with the same data), so a project can stamp
its build. Placeholders in step commands: `{artifact}` (the build output path),
`{root}` (the tree) and `{tests}` (the failing test files on a flaky rerun and
when debaser looks for the patches behind a failure; on a full run, the step's
`tests` list, or nothing when it has none). The
`after_install` command is different: it runs as written in the build directory,
with no placeholders filled, no timeout, and none of the `DEBASER_*` step
variables.

## Acceptance checks

Project-wide checks say the combined build works; an acceptance check says a
patch still does what it is for. Attach one to a patch in `patches.json`:

```json
{
  "source": { "kind": "pr", "repo": "rtk-ai/rtk", "number": 2569 },
  "description": "podman rewrite support",
  "added": "2026-11-21",
  "acceptance": { "run": ["{output}", "rewrite", "podman ps"], "exit": 0, "match": "rtk podman" }
}
```

It runs after every step passed, from the tree root, with `DEBASER_ARTIFACT`
set to the build output. It passes on the expected exit code (default 0) and,
with `match`, when the regular expression is found in the combined output.
The default timeout is 300 seconds. A failing check blames only its patch.
`list` marks patches that have a check with `(with check)`.

## Agent harnesses

Configure an agent in the patch list's `harness` section, or set up a
built-in agent with one command: `debaser config set harness.kind <kind>`
(`claude`, `codex`, `pi` or `opencode`). A `harness.command` that is already
set stays: it runs with the new kind's adapter, and `debaser config unset
harness.command` brings the built-in call back. What the built-in calls pin
beside their streaming flags differs per agent: claude allows only
`Read,Edit,Write,Grep,Glob` (`--allowedTools`), pi only `read,edit,bash`
(`--tools`), codex runs sandboxed rather than allow-listing tools, and
opencode sets no tool limits (it runs on a private server with the project
config disabled). A custom command runs without any of these pins, and
debaser never translates tool permissions from one agent to another. See
[docs/harness.md](docs/harness.md) for a safe example command per agent,
per-task harnesses, timeouts and attempt limits.

## Own branches

Your own branches (local branches, and PRs or branches whose head repository
is the one `origin` pushes to) are rebased onto upstream in throwaway
worktrees, checked alone, and backed up under `refs/debaser/rebase-backup/`.
`debaser rebase` does only that. Pushes always use a lease and need `--push`
or a yes on the terminal. Other people's branches are never rewritten. A
local branch that is only an older copy of its copy on `origin` (another
machine rebased and pushed it) is moved to origin's copy unless a worktree
has it checked out, and the build merges origin's copy either way; a real
divergence is left alone, with the commands that resolve it.

## Publishing to an append-only branch

The integration branch is rebuilt from upstream on every build, which is what
you want for your own patched tool. A downstream `main` that CI systems build
images from, that release branches are cut from and that forbids force-pushes
needs the opposite: it may only ever move forward. A publish target lets the
rebuild feed such a branch.

Name the remote and branch in `patches.json` (the remote defaults to
`origin`):

```json
"publish": { "remote": "downstream", "branch": "main" }
```

After a fully successful build (every step and acceptance check passed and
the artifact was installed), `debaser build --publish` adds one publish
commit on top of the published branch and pushes it without force. The
commit's content is exactly the build; its first parent is the published
head and its second parent is the build, so consumers see a fast-forward
and `git blame` still reaches each patch's commits. Its message names the
upstream commit and every merged patch, and ends with `Debaser-Build`,
`Debaser-Branch` and `Debaser-Upstream` trailers; a commit counts as one of
debaser's publishes only when it carries them and holds exactly the build
they name. When the build's content
equals the published head's, nothing is pushed. A rejected push ends the run
with exit 1, with the artifact already installed; the next build tries again.

- Without `--publish`, a build on a terminal asks whether to publish
  (default no); headless, it says how to publish later.
- `debaser publish` publishes the last finished build without rebuilding, for
  example after you declined, after a rejected push, or after `rollback`
  (which never touches the published branch).
- Commits on the published branch that debaser did not publish (or the
  history of a branch it never published to) are never dropped silently.
  debaser lists them and what the build would change, and publishes only with
  consent: a yes on a terminal, or `--adopt` (`build --adopt`,
  `publish --adopt`). A headless `build --publish` refuses before it creates
  the build directory or fetches any patch. Carry those commits as patches,
  or take the branch over once with `--adopt` after checking them.
- A target that is the upstream branch, or the integration branch that
  `--push` force-pushes, is refused before anything changes, even when a
  remote under another name pushes there.

A nightly CI job publishes with:

```bash
debaser build --publish --json < /dev/null
```

`debaser status` shows the published head, whether it holds the last build,
and how many commits that debaser did not publish sit on top of it;
`status --fetch` fetches the published branch too. `result.json` and `--json` carry a
`publication` record with the outcome (`published`, `unchanged`,
`not-requested`, `declined`, `refused` or `failed`).

## Commands

| Command | What it does |
|---|---|
| `add <source> [description] [--pin <sha>] [--upstream owner/repo]` | add a patch |
| `add <source> --after <patch>` / `--before <patch>` | add a patch at that place in the merge order |
| `remove <source> --reason <text>` | retire a patch by source |
| `remove --index <n> --reason <text>` | retire the patch at position n in `list` |
| `move <patch> --after <patch>` / `--before <patch>` | move a patch in the merge order |
| `move` | reorder with numbered prompts on a terminal |
| `move --propose [--fetch] [--yes]` | propose an order with fewer merge conflicts and apply it on yes |
| `list [--verbose] [--retired] [--json]` | show the patches; `--verbose` or `--retired` lists the retired ones |
| `build [--push] [--rebase all\|conflicting\|off] [--in-worktree] [--trust-recipe] [--verbose] [--json]` | merge the patches onto upstream, run the checks and install the artifact |
| `build --publish [--adopt]` | also publish the build to the publish target; `--adopt` replaces what debaser did not publish |
| `rebase [--push] [--rebase all\|conflicting] [--in-worktree] [--trust-recipe] [--verbose] [--json]` | only rebase own branches |
| `rebase --skip-branch [--verbose]` | give up the branch a rebase run stopped at |
| `continue [--skip-branch] [--trust-recipe] [--verbose]` | resume a stopped run |
| `rollback [--verbose]` | return to the last good build |
| `publish [--adopt] [--json]` | publish the last build to the publish target |
| `status [--fetch] [--json]` | show each patch and upstream drift, read only |
| `recipe [--json]` | print the effective recipe with each value's layer |
| `trust` | trust the project's own recipe |
| `pin [<tag>\|<commit>] [--json]` / `pin --clear` | show, set or clear the upstream pin builds start from |
| `export [--output <file>]` | write the patch list as one shared file |
| `import <file> [--into <dir>] [--branch <name>] [--yes] [--json]` | create a patch list from a shared file |
| `config [<key path>] [--json]` | show every setting with its effective value and source, read only |
| `config set <key> <value>` / `config unset <key>` | change one setting, or return it to its built-in default |

Only one command that changes things runs per checkout at a time; `status`,
`list` and `recipe` never wait. On a terminal, `build`, `rebase` and
`continue` show a live view; piped, they print plain progress lines.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | success |
| 1 | usage or precondition error (modified files in the build directory, a run stopped or running, git too old, fetch failure, untrusted project recipe in a headless run, no matching recipe), a refused push of a rebased branch, a failed push of the integration branch with `build --push`, or a refused or failed publish (the last three after the artifact was installed) |
| 2 | stopped at an unresolved merge conflict, or a rebase conflict in `rebase` |
| 3 | stopped at a step that fails only on the patched tree |
| 4 | the step fails on plain upstream too: upstream is broken |
| 5 | the harness ran out of attempts, hit the fix bound, or kept failing to run |
| 6 | stopped at a failing acceptance check |
| 129, 130, 143 | ended by SIGHUP, SIGINT or SIGTERM; `continue` or `rollback` handles the run |

## Data directory

```text
<git-common-dir>/debaser/
├── patches.json      your patch list
├── recipe.toml       optional local recipe override
├── trust.json        trusted project-recipe fingerprints
├── lock              names the command that changes things while it runs
├── run.lock          the lock itself, held by that command and never deleted
├── run.json          a running or stopped run
├── timings.json      timing history for the live view's estimates
├── manifest.json     the last build's manifest
├── builds/           records of finished builds for `debaser publish` (only
│                     with a publish target), the ten newest kept
├── published.json    what debaser last saw of the published branch (only
│                     with a publish target)
├── work/             throwaway worktrees and the saved start artifact
└── reports/          one directory per run (report.md, result.json, logs,
                      prompts, handoffs), `latest`, the ten newest kept
```

## Development

```bash
cargo test                     # fast tier: unit, smoke and schema tests, about 15 s
cargo test-all                 # every test: adds integration, parity, signals, timing and release guard tests
cargo test -p debaser --features slow-tests --test integration publish::   # one integration module
cargo clippy --workspace --all-targets --features debaser/slow-tests,xtask/slow-tests -- -D warnings
cargo fmt --check
cargo build --release          # writes target/release/debaser
cargo xtask size-check target/release/debaser
cargo xtask inventory check    # the test inventory and the behavior contract
```

`cargo xtask` runs the repository's own tooling (`xtask/`): the test
inventory, the boundary lint (`lint`), the recipe schemas (`schema`), the
parity recordings (`parity`) and the release helpers (`release`).
[docs/release.md](docs/release.md) describes the release pipeline.

[docs/behavior-contract.md](docs/behavior-contract.md) lists every scenario of
the tool debaser replaces as carried over (with its test) or dropped (with
the reason). [docs/test-inventory.md](docs/test-inventory.md) does the same for
every test of the TypeScript implementation (0.1.x).
[docs/pilots.md](docs/pilots.md) describes the manual pilot runs.
