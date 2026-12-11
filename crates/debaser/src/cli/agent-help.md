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
