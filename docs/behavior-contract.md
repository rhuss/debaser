# Behavior contract

debaser rewrites an earlier patched-build tool. That tool's integration suite pinned the behavior debaser keeps.
Each of its 141 scenarios (one per `test(...)` case, counted from the frozen reference copy) is listed here as **carried** or **dropped**, per FR-012 and SC-003 of the Rust port (`specs/006-rust-port`).

A **carried** row names what covers the scenario in debaser 0.2: a Rust test, as `cargo test --workspace --features debaser/slow-tests,xtask/slow-tests -- --list` prints it (the slow test tier included), or a parity scenario (`parity:<id>`, `crates/debaser/tests/parity/scenarios/<id>.toml`), with ` + ` joining several.
A **dropped** row gives the reason.
The parity scenarios that name a row in their `covers` key (`contract:<row>`, counted from 1) are listed with it.

`cargo xtask inventory check` checks this table: 141 rows, each reference once, every carried target an existing Rust test or scenario file, every dropped row with a reason.
`docs/test-inventory.md` lists the TypeScript tests of debaser 0.1.x the same way.

Spec 016 (`specs/016-attribution-precision`) replaced how debaser finds the patches a failure belongs to, so the rows about attribution name the tests of the new behavior:
debaser reproduces the failure, finds the merge that brought it in, runs that patch alone on upstream, and then looks for the other side of a clash in pairs.
A failure that names no file is attributed too; nothing is handed off when it does not reproduce, or when no merge shows it and no merged patch touches a file it names.
Progress lines name the phase and the patch or pair being tried, with its position.

| Reference test | Status | debaser test or reason |
|---|---|---|
| add arguments name upstream PRs, other repositories' PRs and branches, or own branches | carried | plugins::sources::parse::tests::add_arguments_name_upstream_prs_other_repositories_prs_and_branches_or_own_branches + parity:build-three-sources + parity:patches-add-branch-forms + parity:patches-add-pr-forms |
| sources display as the report names them and slug into file names | carried | plugins::sources::parse::tests::sources_display_as_the_report_names_them_and_slug_into_file_names + parity:patches-add-branch-forms + parity:patches-add-pr-forms |
| the config directory comes from --dir, then the environment, then the checkout | carried | core::paths::tests::the_config_directory_comes_from_dir_then_the_environment_then_the_checkout + parity:cli-debaser-dir + parity:cli-dir-option |
| a missing config has defaults; a saved one reads back the same | carried | core::patchlist::tests::a_missing_config_has_defaults_a_saved_one_reads_back_the_same |
| a config from a newer tool, or with a broken harness, is refused | carried | core::patchlist::tests::a_config_from_a_newer_tool_or_with_a_broken_harness_is_refused |
| harness.kind must be claude or codex | carried | core::patchlist::tests::harness_kind_must_be_one_of_the_registered_adapters |
| the test world publishes PR heads and fork branches | carried | support::world::tests::the_test_world_publishes_pr_heads_and_fork_branches |
| rebuild merges an own branch, an upstream PR, a fork PR and a fork branch in order | carried | build::build_merges_an_own_branch_an_upstream_pr_a_fork_pr_and_a_fork_branch_in_order + parity:build-three-sources |
| rebuild refuses a dirty checkout or a stopped run and changes nothing | carried | build::build_refuses_a_dirty_checkout_or_a_stopped_run_and_changes_nothing + parity:precondition-modified-tree |
| a patch that can't be fetched stops the run before anything is reset | carried | build::a_patch_that_cant_be_fetched_stops_the_run_before_anything_is_reset |
| merged and contained patches are skipped, closed PRs merged with a warning | carried | build::merged_and_contained_patches_are_skipped_closed_prs_merged_with_a_warning |
| the after-build command runs only after a successful run | carried | build::the_after_build_command_runs_only_after_a_successful_run + parity:build-after-install |
| a conflict without a harness stops with the files, then continue finishes and rerere replays it | carried | stops::a_conflict_without_a_harness_stops_with_the_files_then_continue_finishes_and_rerere_replays_it + parity:stop-conflict-continue + parity:harness-rerere-replay |
| a rebuild records its timings and the next one has history | carried | live::a_build_records_its_timings_and_the_next_one_has_history |
| a run state without timing loads | dropped | pins the 0.1.x run state: a v2 `run.json` always has `timing` (0.2.0 writes it from the first save), and a run state an older tool wrote is a 0.1.x file, which 0.2.0 refuses with the upgrade message (FR-017, `upgrade` tests) |
| a stopped run is recorded once, when it finishes | carried | stops::a_stopped_run_is_recorded_once_when_it_finishes |
| a successful run keeps the previous build as -prev; a stopped run leaves the backups alone | carried | stops::a_successful_run_keeps_the_previous_build_as_prev_a_stopped_run_leaves_the_backups_alone |
| rollback with nothing built says so | carried | build::rollback_with_nothing_built_says_so |
| rolling back a stopped first run returns to the branch it started on | carried | stops::rolling_back_a_stopped_first_run_returns_to_the_branch_it_started_on + parity:stop-conflict-rollback |
| a run that is stopped refuses another with where it stopped and what to run | carried | stops::a_run_that_is_stopped_refuses_another_with_where_it_stopped_and_what_to_run + parity:stop-conflict-continue + parity:patches-while-stopped + parity:rebase-skip-branch + parity:status-stopped |
| rollback on a terminal shows its steps and ends in a card | carried | live::rollback_on_a_terminal_shows_its_steps_and_ends_in_a_card + parity:live-rollback |
| an error before the run began ends the live view in a card | carried | live::an_error_before_the_run_began_ends_the_live_view_in_a_card |
| an own branch behind its pushed copy uses the pushed one; a diverged one uses local with a warning | carried | build::an_own_branch_behind_its_pushed_copy_uses_the_pushed_one_a_diverged_one_uses_local_with_a_warning |
| a step failing only on the custom branch stops with 3; failing on upstream too stops with 4 | carried | stops::a_step_failing_only_on_the_custom_branch_stops_with_3_failing_on_upstream_too_stops_with_4 + parity:stop-step-continue + parity:stop-upstream-broken-continue + parity:stop-step-rollback + parity:stop-upstream-broken-rollback |
| a PR merged on another repository is still merged; one merged upstream is skipped | carried | build::a_pr_merged_on_another_repository_is_still_merged_one_merged_upstream_is_skipped |
| the config directory stays out of git status after the reset drops its .gitignore entry | dropped | debaser keeps its files in the checkout's shared git directory, outside the working tree, so no exclude entry is needed (research R4); the first-add test checks git status stays clean |
| a custom branch checked out in another worktree is refused before anything changes | carried | build::a_custom_branch_checked_out_in_another_worktree_is_refused_before_anything_changes |
| continue after an interrupted step commits only tracked changes | carried | stops::continue_after_an_interrupted_step_commits_only_tracked_changes |
| add creates an ignored config, dates entries, refuses duplicates and takes PR titles | carried | patchlist::add_creates_an_ignored_config_dates_entries_refuses_duplicates_and_takes_pr_titles + parity:patches-add-pr-forms + parity:patches-add-branch-forms + parity:patches-list |
| remove retires a patch with its reason, which it needs off a terminal | carried | patchlist::remove_retires_a_patch_with_its_reason_which_it_needs_off_a_terminal + parity:patches-remove + parity:patches-remove-reason |
| --dir and CORGI_CUSTOM_BUILD_DIR move every read and write, the option winning | carried | patchlist::dir_and_debaser_dir_move_every_read_and_write_the_option_winning + parity:cli-debaser-dir + parity:cli-dir-option |
| a harness resolution that passes the checks is committed with a trailer | carried | parity:harness-conflict-resolved + harness::a_harness_resolution_that_passes_the_checks_is_committed_with_a_trailer |
| harness resolutions with markers, extra edits, commits or timeouts are rejected until attempts run out | carried | parity:harness-reject-markers + parity:harness-reject-extra-edit + parity:harness-reject-commit + parity:harness-reject-timeout + harness::harness_resolutions_with_markers_are_rejected_until_attempts_run_out + harness::harness_resolutions_with_extra_edits_are_rejected_until_attempts_run_out + harness::harness_resolutions_that_commit_are_rejected_until_attempts_run_out + harness::harness_resolutions_that_time_out_are_rejected_until_attempts_run_out |
| a harness that can't be run is a warning, and the run stops as without one | carried | parity:harness-not-executable + harness::a_harness_that_cant_be_run_is_a_warning_and_a_failing_step_stops_as_without_one |
| a harness build fix becomes its own commit and the steps rerun; the next rebuild drops it | carried | parity:harness-check-fixed + harness::a_harness_build_fix_becomes_its_own_commit_and_the_steps_rerun_the_next_build_drops_it |
| a harness that changes nothing exhausts its attempts; upstream breakage never calls it | carried | parity:stop-harness-exhausted-continue + harness::a_harness_that_changes_nothing_exhausts_its_attempts_upstream_breakage_never_calls_it + parity:stop-harness-exhausted-rollback |
| a claude harness logs readable text, keeps the raw stream and records tokens | carried | parity:harness-claude-stream + harness::a_claude_harness_logs_readable_text_keeps_the_raw_stream_and_records_tokens |
| plain run with kind claude shows readable text | carried | parity:harness-claude-stream |
| a claude harness's activity reaches the sink, and a sink that throws on it stops nothing | carried | harness::a_claude_harness_s_activity_reaches_the_live_view + live::events::tests::a_sink_that_panics_never_stops_the_run |
| a harness without kind is run and logged as today | carried | parity:harness-plain-kind + harness::a_harness_without_kind_is_run_and_logged_as_today |
| rejected fixes and rebase conflicts are recorded as harness calls | carried | parity:stop-harness-exhausted-continue + harness::rejected_fixes_are_recorded_as_harness_calls + rebase::rebase_conflicts_are_recorded_as_harness_calls_in_build_and_in_the_rebase_command |
| a patch that conflicts with upstream is reported for a rebase with a handoff | carried | parity:harness-handoff-rebase |
| patches that only clash with each other get a note and no handoff, however resolved | carried | handoffs::patches_that_only_clash_with_each_other_get_a_note_and_no_handoff_however_resolved + parity:harness-conflict-resolved + parity:stop-conflict-continue |
| an agent fix for a patch that fails alone on upstream hands off build drift to that patch | carried | handoffs::an_agent_fix_for_a_patch_that_fails_alone_on_upstream_hands_off_build_drift_to_that_patch + parity:harness-check-fixed |
| an agent fix for patches that only fail together hands off a clash naming each other | carried | parity:harness-handoff-clash |
| a step stop names the patches behind it and writes a prompt for fixing it with an agent | carried | parity:stop-step-clash-continue |
| a harness that fails to start is asked once, and the stop says why | carried | parity:harness-fails-to-start |
| reports/latest follows the newest run and only ten runs and ten rollback logs are kept | carried | build::reports_latest_follows_the_newest_run_and_only_ten_runs_and_ten_rollback_logs_are_kept + report::report::tests::latest_points_at_the_newest_run_and_old_runs_are_pruned |
| the real steps are the repository's checks, the unit tests after a native build | carried | recipes::resolve::tests::the_built_in_project_recipes_resolve_to_the_pilots_step_orders |
| rebuild --push sends the custom branch to origin; a plain rebuild never pushes | carried | build::build_push_sends_the_custom_branch_to_origin_a_plain_build_never_pushes + parity:build-push |
| rebuild refuses a patch named like a branch it resets, and --push to upstream under another name | carried | build::build_refuses_a_patch_named_like_a_branch_it_resets_and_push_to_upstream_under_another_name |
| an own branch known only from a stale origin copy stops instead of building the old commit | carried | build::an_own_branch_known_only_from_a_stale_origin_copy_stops_instead_of_building_the_old_commit |
| rollback of a stopped run keeps uncommitted edits on another branch | carried | stops::rollback_of_a_stopped_run_keeps_uncommitted_edits_on_another_branch |
| install runs when nothing is installed yet, even with unchanged manifests | carried | steps::install::tests::install_runs_when_nothing_is_installed_yet_even_with_unchanged_manifests + parity:build-install-triggers |
| after a harness fix every step runs again, so a fix can't break a step that passed | carried | harness::after_a_harness_fix_every_step_runs_again_so_a_fix_cant_break_a_step_that_passed |
| a second fix for the same step is recorded against the failure it answered | carried | harness::a_second_fix_for_the_same_step_is_recorded_against_the_failure_it_answered |
| a fix for every step within one attempt each still finishes the run | carried | harness::a_fix_for_every_step_within_one_attempt_each_still_finishes_the_run |
| a recorded resolution replays before any harness is called | carried | parity:harness-rerere-replay |
| a harness retry keeps the files rerere replayed staged, so a later attempt can pass | carried | harness::a_harness_retry_keeps_the_files_rerere_replayed_staged_so_a_later_attempt_can_pass |
| the conflict prompt for a PR carries its link and description | carried | harness::the_conflict_prompt_for_a_pr_carries_its_link_and_description |
| continue refuses when the custom branch is no longer checked out | carried | stops::continue_refuses_when_the_custom_branch_is_no_longer_checked_out |
| a reset that fails forgets the run and changes nothing | carried | stops::a_reset_that_fails_forgets_the_run_and_changes_nothing |
| a fork URL with credentials is refused, on add and in the config | carried | patchlist::a_fork_url_with_credentials_is_refused_on_add + parity:patches-add-branch-forms + core::patchlist::tests::fork_branch_sources_have_exactly_one_of_repo_or_url_without_credentials |
| a stopped and continued run keeps one set of handoffs | carried | parity:harness-handoff-continue |
| a harness that times out takes its children with it | carried | harness::a_harness_that_times_out_takes_its_children_with_it |
| a fix never commits the temporary files an interrupted bun build leaves | carried | harness::a_fix_never_commits_the_temporary_files_a_build_leaves + run::leftover::tests::an_interrupted_bun_build_and_the_recipes_globs_are_leftovers |
| an agent fix touching a single patch that passes alone names the other merged patches as its clash | carried | handoffs::an_agent_fix_for_two_patches_that_fail_only_together_hands_each_a_clash_with_the_other + steps::attribute::tests::with_no_candidate_the_found_patch_names_the_patches_merged_before_it |
| a failure log names a file only outside lines that hold nothing but a path | carried | plugins::parsers::generic::tests::a_failure_log_names_a_file_only_outside_lines_that_hold_nothing_but_a_path |
| an agent fix that no patch is named for runs nothing to attribute it and hands off nothing | carried | handoffs::an_agent_fix_whose_failure_names_no_patch_is_attributed_by_the_merge_it_came_in_with + handoffs::an_agent_fix_for_a_failure_that_does_not_reproduce_hands_off_nothing_and_says_so |
| attribution says which patch it runs alone and how many are left | carried | handoffs::attribution_of_a_step_that_takes_no_tests_says_which_merge_it_tries + parity:harness-check-fixed |
| a step that fails once and passes when run again is reported as flaky, never fixed or blamed | carried | stops::a_step_that_fails_once_and_passes_when_run_again_is_reported_as_flaky_never_fixed_or_blamed |
| a rebuild signals stages, items and the end | carried | live::a_build_signals_stages_items_and_the_end |
| a rebuild prints the same with and without a sink | carried | live::a_build_prints_the_same_with_and_without_a_sink |
| a stopped run signals the stop, and continue replays it first | carried | live::a_stopped_run_signals_the_stop_and_continue_replays_it_first |
| a rebase run signals its branches | carried | live::a_rebase_run_signals_its_branches |
| a rebuild's rebase phase signals its branches and harness calls | carried | live::a_builds_rebase_phase_signals_its_branches_and_harness_calls |
| rebuild --verbose is accepted and plain output is unchanged | carried | live::build_verbose_is_accepted_and_plain_output_is_unchanged + parity:live-plain-terminal |
| a live rebuild prints a summary card that points at the report | carried | live::a_live_build_prints_a_summary_card_that_points_at_the_report + parity:live-build-sizes |
| a live command that throws ends its view with the error | carried | live::a_live_command_that_throws_ends_its_view_with_the_error + parity:live-question-trust + parity:live-rollback + parity:live-usage-error |
| a timings history that can't be written is a warning, and the run keeps its outcome | carried | live::a_timings_history_that_can_t_be_written_is_a_warning_and_the_run_keeps_its_outcome |
| the usage names --verbose for every command with a live view | carried | cli::main::tests::the_usage_names_verbose_for_every_command_with_a_live_view + parity:cli-help |
| a live run shows its warnings on the card | carried | live::a_live_run_shows_its_warnings_on_the_card + parity:live-build-sizes |
| a live run pauses for the push question | carried | parity:live-question-push + parity:rebase-push-no + parity:rebase-push-yes |
| step names link to their logs, in a run and in its continue | carried | live::step_names_link_to_their_logs_in_a_run_and_in_its_continue + parity:live-build-sizes + parity:live-continue-step |
| continue shows the earlier progress | carried | live::continue_shows_the_earlier_progress + parity:live-continue-conflict + parity:live-continue-step |
| continue after an interrupted harness conflict call commits leftovers that pass the checks as the agent's | carried | harness::continue_after_an_interrupted_harness_conflict_call_commits_leftovers_that_pass_the_checks_as_the_agents |
| continue after an interrupted harness conflict call rejects leftovers that fail the checks | carried | harness::continue_after_an_interrupted_harness_conflict_call_rejects_leftovers_that_fail_the_checks |
| continue after an interrupted harness build call commits an accepted fix as the agent's and hands it off | carried | harness::continue_after_an_interrupted_harness_build_call_commits_an_accepted_fix_as_the_agents_and_hands_it_off |
| continue after an interrupted harness build call that changed nothing stops without committing | carried | harness::continue_after_an_interrupted_harness_build_call_that_changed_nothing_stops_without_committing |
| a continue that stops again before going on ends its item as stopped | carried | live::a_continue_that_stops_again_before_going_on_ends_its_item_as_stopped |
| rebuild rebases own branches behind upstream, conflicting or not, and merges the rebased tips | carried | rebase::build_rebases_own_branches_behind_upstream_conflicting_or_not_and_merges_the_rebased_tips + parity:build-rebase-modes |
| the rebase mode comes from the config, --rebase overrides it, and conflicting leaves clean branches | carried | rebase::the_rebase_mode_comes_from_the_config_rebase_overrides_it_and_conflicting_leaves_clean_branches + parity:build-rebase-modes |
| other people's branches and PRs are never rebased and keep their rebase handoffs | carried | rebase::other_peoples_branches_and_prs_are_never_rebased_and_keep_their_rebase_handoffs |
| status reads origin from git's own ref, so a branch force-pushed by hand isn't diverged | carried | status::status_reads_origin_from_gits_own_ref_so_a_branch_force_pushed_by_hand_isnt_diverged |
| an own PR's head branch is rebased into a new local branch and pushed to the fork; without gh it is not | carried | rebase::an_own_prs_head_branch_is_rebased_into_a_new_local_branch_and_pushed_to_the_fork_without_gh_it_is_not |
| status checks an own PR's rebased branch against upstream, not the PR as last fetched | carried | status::status_checks_an_own_prs_rebased_branch_against_upstream_not_the_pr_as_last_fetched |
| a rebased branch whose tests fail alone keeps its old tip and gets a rebase-checks handoff | carried | rebase::a_rebased_branch_whose_tests_fail_alone_keeps_its_old_tip_and_gets_a_rebase_checks_handoff |
| the harness adapts a rebased branch whose checks fail, as a fix commit to review before pushing | carried | rebase::the_harness_adapts_a_rebased_branch_whose_checks_fail_as_a_fix_commit_to_review_before_pushing |
| a harness that can't fix a rebased branch's checks leaves it at its old tip after its tries | carried | rebase::a_harness_that_cant_fix_a_rebased_branchs_checks_leaves_it_at_its_old_tip_after_its_tries |
| a rebased branch whose check passes only when run again moves, with a flaky warning | carried | rebase::a_rebased_branch_whose_check_passes_only_when_run_again_moves_with_a_flaky_warning |
| inside rebuild an unresolved rebase conflict keeps the old tip, and the run goes on to merge it | carried | rebase::inside_build_an_unresolved_rebase_conflict_keeps_the_old_tip_and_the_run_goes_on_to_merge_it |
| the rebase command stops at a conflict it can't resolve; continue, --skip-branch and rollback end it | carried | rebase::the_rebase_command_stops_at_a_conflict_it_cant_resolve_continue_skip_branch_and_rollback_end_it + parity:rebase-skip-branch + parity:rebase-continue-skip-branch + parity:rebase-conflict-rollback |
| a rebase run records its timings, without the wait for the push answer | carried | live::a_rebase_run_records_its_timings_without_the_wait_for_the_push_answer |
| rebased branches are pushed with a lease after a yes or with --push, and a moved remote copy is kept | carried | rebase::rebased_branches_are_pushed_with_a_lease_after_a_yes_or_with_push_and_a_moved_remote_copy_is_kept + parity:rebase-basic + parity:rebase-push-refused + parity:rebase-push-no + parity:rebase-push-yes |
| own branches checked out, diverged or already upstream are left alone, and so is everything without a fork | carried | rebase::own_branches_checked_out_diverged_or_already_upstream_are_left_alone_and_so_is_everything_without_a_fork + parity:build-in-worktree |
| rebase --in-worktree rebases a checked-out branch in its own worktree, or skips a dirty one | carried | rebase::rebase_in_worktree_rebases_a_checked_out_branch_in_its_own_worktree_or_skips_a_dirty_one + parity:build-in-worktree |
| a rejected in-worktree resolution keeps the worktree's untracked files | carried | rebase::a_rejected_in_worktree_resolution_keeps_the_worktrees_untracked_files |
| an in-worktree rebase whose checks fail puts the branch back where it was | carried | rebase::an_in_worktree_rebase_whose_checks_fail_puts_the_branch_back_where_it_was |
| an in-worktree rebase records its backup before the rebase moves the branch | carried | rebase::an_in_worktree_rebase_records_its_backup_before_the_rebase_moves_the_branch |
| an in-worktree rebase whose checks approve an edit made while they ran stays unchecked | carried | rebase::an_in_worktree_rebase_whose_checks_approve_an_edit_made_while_they_ran_stays_unchecked |
| an in-worktree rebase whose checks approve a commit made while they ran stays unchecked | carried | rebase::an_in_worktree_rebase_whose_checks_approve_a_commit_made_while_they_ran_stays_unchecked |
| rebase --in-worktree leaves checked-out branches alone that are current or that the mode skips | carried | rebase::rebase_in_worktree_leaves_checked_out_branches_alone_that_are_current_or_that_the_mode_skips |
| rebase --in-worktree rebases a checked-out branch with a pending push onto the newer upstream | carried | rebase::rebase_in_worktree_rebases_a_checked_out_branch_with_a_pending_push_onto_the_newer_upstream + parity:rebase-pending-worktree |
| a rejected in-worktree resolution after an earlier commit keeps the branch attached and moves it | carried | rebase::a_rejected_in_worktree_resolution_after_an_earlier_commit_keeps_the_branch_attached_and_moves_it |
| an in-worktree rebase skips a worktree that switched branches since the run chose it | carried | rebase::an_in_worktree_rebase_skips_a_worktree_that_switched_branches_since_the_run_chose_it |
| rollback of a rebase run interrupted during an in-worktree branch's checks puts the branch back | carried | rebase::rollback_of_a_rebase_run_interrupted_during_an_in_worktree_branchs_checks_puts_the_branch_back |
| rollback after an interrupted in-worktree rebase keeps commits made on the branch since | carried | rebase::rollback_after_an_interrupted_in_worktree_rebase_keeps_commits_made_on_the_branch_since |
| an in-worktree check that fails keeps a commit made in the worktree during the checks | carried | rebase::an_in_worktree_check_that_fails_keeps_a_commit_made_in_the_worktree_during_the_checks |
| an in-worktree check that fails keeps uncommitted edits made during the checks | carried | rebase::an_in_worktree_check_that_fails_keeps_uncommitted_edits_made_during_the_checks |
| a branch named by two patches is rebased once and both merge its new tip | carried | rebase::a_branch_named_by_two_patches_is_rebased_once_and_both_merge_its_new_tip |
| status lists own branches behind, conflicting with or left alone by upstream | carried | parity:status-own-branches |
| add refuses the custom branch and its backup as patches | carried | parity:patches-add-branch-forms |
| a rejected harness resolution is retried from that commit, keeping git's choice of commits | carried | rebase::a_rejected_harness_resolution_is_retried_from_that_commit_keeping_gits_choice_of_commits |
| a rebase conflict resolved once replays through rerere the next time | carried | rebase::a_rebase_conflict_resolved_once_replays_through_rerere_the_next_time |
| a branch moved or checked out while it is rebased stays where it is | carried | rebase::a_branch_moved_or_checked_out_while_it_is_rebased_stays_where_it_is |
| a rebased branch not pushed yet is offered again and keeps its backup until it is rebased again from its new tip | carried | rebase::a_rebased_branch_not_pushed_yet_is_offered_again_and_keeps_its_backup_until_it_is_rebased_again_from_its_new_tip + parity:rebase-basic |
| a rebuild merges an own PR's rebased head that is not pushed yet, not the old PR head | carried | rebase::a_build_merges_an_own_prs_rebased_head_that_is_not_pushed_yet_not_the_old_pr_head |
| a git rebase that fails before stopping is reported as failed, not as rebased | carried | rebase::a_git_rebase_that_fails_before_stopping_is_reported_as_failed_not_as_rebased |
| tips, leases and pushes use the URL origin pushes to | carried | rebase::tips_leases_and_pushes_use_the_url_origin_pushes_to |
| without an origin nothing is rebased, and worktrees an interrupted run left are removed | carried | rebase::without_an_origin_nothing_is_rebased_and_worktrees_an_interrupted_run_left_are_removed |
| continuing a rebase run with unmerged files ends its branch as stopped | carried | rebase::continuing_a_rebase_run_with_unmerged_files_ends_its_branch_as_stopped |
| a stopped rebase run whose worktree is gone can still be skipped or rolled back | carried | rebase::a_stopped_rebase_run_whose_worktree_is_gone_can_still_be_skipped_or_rolled_back |
| remote URLs compare by repository, however they are spelled | carried | git::remotes::tests::remote_urls_compare_by_repository_however_they_are_spelled + rebase::remote_urls_compare_by_repository_however_they_are_spelled |
| a branch that was ahead of its fork copy is still recognized as pending after its rebase | carried | rebase::a_branch_that_was_ahead_of_its_fork_copy_is_still_recognized_as_pending_after_its_rebase |
| a rebase the user aborted in the stopped worktree is reported as failed, not rebased | carried | rebase::a_rebase_the_user_aborted_in_the_stopped_worktree_is_reported_as_failed_not_rebased |
| a leftover directory that is no worktree is removed without touching the user's own rebase | carried | rebase::a_leftover_directory_that_is_no_worktree_is_removed_without_touching_the_users_own_rebase |
| origin fetching upstream and pushing to the fork, with several push URLs, still rebases and pushes | carried | rebase::origin_fetching_upstream_and_pushing_to_the_fork_with_several_push_urls_still_rebases_and_pushes |
| a pending push stays offered while its branch is checked out | carried | rebase::a_pending_push_stays_offered_while_its_branch_is_checked_out + parity:rebase-pending-worktree |
| rollback reinstalls dependencies, and continue finishes a rollback whose install failed | carried | stops::rollback_reinstalls_dependencies_and_continue_finishes_a_rollback_whose_install_failed |
| a rollback refused for uncommitted changes leaves the stopped run to continue | carried | stops::a_rollback_refused_for_uncommitted_changes_leaves_the_stopped_run_to_continue |
| rollback to the previous build reinstalls dependencies | carried | stops::rollback_to_the_previous_build_reinstalls_dependencies |
