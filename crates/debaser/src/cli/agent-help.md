# Using Debaser as a coding agent

## Add a pull request and rebuild

1. In the target Git checkout, inspect the existing patch list and run state.

   ```sh
   debaser status --json
   debaser list --json
   ```

   If `running` or `run` in the status output is set, report the active or
   stopped run before changing the list. If the PR is already in `patches`,
   go straight to the build once the checkout is ready.

2. Add the PR by its full GitHub URL.

   ```sh
   debaser add '<PR URL>'
   ```

   If Debaser cannot obtain the PR title, supply a short description as a
   second argument. Proceed once the PR is in the list.

3. Run the build with non-interactive stdin.

   ```sh
   debaser build --json
   ```

   The build follows the project's rebase, check, and install settings.
   Pushing and publishing are separate actions.

4. Check the exit code. On success, report `artifact.installed` if present
   and the `report` file from the JSON result. On failure, read stderr and any
   JSON result. Run `debaser status --json` again to check for a stopped run.
   `run.report` gives its report directory and `run.next` describes how to
   proceed. Use the worktree named in the stop output for an authorized repair.
   `config.tree.path` identifies the integration worktree. Run `debaser continue`
   after resolving the issue when the stop calls for it. Run `debaser rollback`
   if the user asks to abandon the run.

5. Push what waits only when the user asks for it.

   ```sh
   debaser status --json
   debaser push <branch>
   ```

   `patches[].rebaseDetail` of kind `pending` names branches waiting for a
   push; `fixes` lists the agent's fixes on them, and `fixesAccepted: false`
   means nobody accepted them yet. Naming a branch accepts its fixes; never
   run its `command`, which pushes them unasked. Pass `--accept-fixes` only
   when the user said so.

## Build on a release, or share the patch list

- `debaser pin <tag|commit>` makes builds start from that upstream commit
  instead of the branch head; `debaser pin --json` shows the pin and
  `debaser pin --clear` removes it. Change the pin only when the user asks.
  `status --json` has `upstream.pin` only when the list is pinned.

- `debaser export --output <file>` writes the patch list as one shared file.
  It stops when an own branch was never pushed; report the `debaser push`
  command it names instead of pushing unasked.

- `debaser import <file> --json` creates a patch list from such a file and
  prints the next commands in `next`; it never builds. Pass `--yes` only
  after the user reviewed the commands the file brings, which `import`
  lists when it refuses without a terminal.
