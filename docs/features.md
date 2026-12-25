# Feature map

Every user-facing slash command in Kael, in one place. The command table
`crates/common/tui/src/command_table.rs` is the source of truth; `kael check feature-map`
(`cargo xtask feature-map` in the gate) fails the build when a command is missing here or a name here is absent from the
table, so this map cannot go stale unnoticed.

Columns: **Command** — what it does; **Proves it** — a PTY scenario that asserts the
command's behaviour, or a `cargo xtask drive` invocation that shows its screen (a weaker,
not-yet-asserted proof).

## Model & routing

| Command | What it does | Proves it |
|---|---|---|
| `/model` | Pin a model or provider; `asks` shows or drops what your messages asked for the session | `orchestrate_starts_on_and_it_and_provider_carry_over_to_the_next_session`, `a_message_steers_routing_for_one_turn_or_for_the_session` |
| `/provider` | Route by task or by tier only | `orchestrate_starts_on_and_it_and_provider_carry_over_to_the_next_session` |
| `/orchestrate` | Orchestration: planner and workers | `orchestrate_starts_on_and_it_and_provider_carry_over_to_the_next_session` |
| `/verify` | Check each turn's changes | `orchestrate_starts_on_and_it_and_provider_carry_over_to_the_next_session` |
| `/workflows` | Running workers and delegations | `workflows_shows_orchestration_and_is_in_the_menu` |
| `/effort` | How hard the model thinks | `orchestrate_starts_on_and_it_and_provider_carry_over_to_the_next_session` |
| `/persistent` | Let Codex work for hours | `persistent_starts_off_and_turns_on_for_the_session` |
| `/thinking` | Print the model's whole reasoning | `thinking_shows_the_whole_reasoning_when_turned_on_and_the_choice_is_kept` |
| `/why` | Why the router picked the model | `a_sheet_opens_over_the_full_screen_and_esc_or_q_closes_it` |

## Session

| Command | What it does | Proves it |
|---|---|---|
| `/new` | New session | `new_starts_a_session_without_the_old_title` |
| `/clear` | Clear the screen, new session | `clear_starts_a_new_session_without_the_old_title` |
| `/rename` | Name this session | `rename_names_the_session_in_the_header_and_in_resume` |
| `/resume` | Resume a session | `continue_resumes_the_saved_session` |
| `/fork` | Go on in a copy of this chat | `fork_goes_on_in_a_copy_and_resume_brings_the_first_chat_back` |
| `/sessions` | Saved sessions of every project | `sessions_lists_the_saved_session_with_its_turns` |
| `/project` | Project map, checks and notes | `project_reports_the_folder_it_has_no_checks_for_and_keeps_a_note` |
| `/edit` | Write the message in your editor | `edit_sends_what_the_editor_wrote` |
| `/diff` | Review what the agent changed | `diff_and_undo_review_what_a_turn_changed` |
| `/undo` | Undo the last turn's file changes | `diff_and_undo_review_what_a_turn_changed` |
| `/rewind` | Go back to before an earlier turn | `rewind_asks_before_putting_files_back` |
| `/mode` | How much the agent may do unasked | `the_permission_mode_carries_over_to_the_next_session` |
| `/plan` | The plan beside the chat: change it, start its build, or auto-build across turns | `a_plan_is_written_by_hand_built_and_still_there_after_a_restart` |
| `/panel` | Pick the side panel: the built-in one or a program of yours | `panel_lists_picks_draws_and_sets_aside_a_panel_of_your_own` |
| `/permissions` | Tool calls allowed without asking | `permissions_command_lists_adds_and_removes_rules` |
| `/quit` | Quit | `piped_stdin_still_works_line_by_line` |
| `/profile` | Set a permission profile | `profile_switches_the_mode_and_the_choice_is_shown` |

## Context & output

| Command | What it does | Proves it |
|---|---|---|
| `/compact` | Compact the conversation | `compact_summarises_and_the_next_message_starts_from_the_summary` |
| `/context` | How full the context window is | `context_shows_the_window_and_the_turns_so_far` |
| `/copy` | Copy the last answer | `copy_puts_the_last_answer_on_the_clipboard` |
| `/export` | Save the conversation as Markdown | `export_saves_the_session_as_markdown_with_the_answer` |

## Project

| Command | What it does | Proves it |
|---|---|---|
| `/init` | Write AGENTS.md for this project | `init_asks_the_model_to_write_agents_md` |
| `/memory` | Edit the project's instructions | `memory_opens_the_projects_instructions_in_the_editor` |
| `/review` | Review uncommitted changes for bugs | `review_runs_in_plan_mode_on_the_uncommitted_changes` |
| `/recipe` | Recipes: saved sequences of steps | `recipe_lists_a_recipe_and_runs_one_turn_per_step` |
| `/skill` | Skills | `skill_starts_lists_shows_and_completes_a_skill`, `skill_writes_and_runs_a_skill_on_one_screen` |
| `/extensions` | Custom commands, skills and recipes | `extensions_lists_a_custom_command_and_runs_it` |
| `/hooks` | Hooks that run on tool calls | `hooks_stay_off_until_trusted_and_then_can_refuse_a_tool`, `a_projects_rules_for_codex_wait_for_a_yes` |
| `/team` | The repo's shared team rules | `team_shows_the_shared_rules_and_caps_the_profile` |

## Info

| Command | What it does | Proves it |
|---|---|---|
| `/help` | Help, or search it | `help_lists_every_command_and_the_keys` |
| `/settings` | Settings and where they come from | `settings_names_the_file_each_value_came_from` |
| `/audit` | What was run, with which model | `audit_lists_each_turn_with_its_model` |
| `/history` | Turns and tokens per day | `history_counts_the_turns_and_tokens_of_the_day` |
| `/bench` | Rank models by your own turns | `bench_ranks_nothing_until_three_turns_are_recorded` |
| `/health` | Providers over the last 24 hours | `health_sums_up_the_last_day_per_provider` |
| `/replay` | Read a saved session back | `replay_reads_a_saved_session_back` |
| `/status` | Project, routing and providers | `piped_stdin_still_works_line_by_line` |
| `/cost` | Tokens and time used, by model | `cost_adds_up_the_session_by_model_and_cache` |
| `/cache` | Cache hit rate per provider | `cache_reports_the_hit_rate_and_what_is_warm` |
| `/worker` | Watch a worker | `agents_and_orchestration_views_show_recorded_workers` |
| `/agents` | The workers and their state | `agents_and_orchestration_views_show_recorded_workers` |
| `/agentview` | Every agent and saved session on one screen, grouped by what needs you | `slash_agentview_opens_the_list_on_the_first_row_and_needs_the_full_screen`, `one_and_two_answer_the_selected_workers_question_once` |
| `/orchestration` | Orchestration state and flow | `workflows_shows_orchestration_and_is_in_the_menu` |
| `/privacy` | Privacy rules and audit trail | `privacy_local_only_switches_on_and_the_sheet_says_so` |
| `/failover` | How a turn fails over | `failover_changes_how_many_models_a_turn_may_try` |
| `/scoreboard` | How each provider did | `scoreboard_counts_answers_per_provider` |
| `/config` | Effective settings | `config_shows_the_effective_settings_without_the_key_value` |
| `/providers` | Providers and what was detected | `the_banner_is_one_line_naming_the_ready_providers` |
| `/mcp` | MCP servers | `mcp_picker_shows_health_opens_a_card_and_logs_in`, `an_mcp_server_is_added_and_deleted_from_the_list`, `an_mcp_server_goes_to_antigravity_and_grok_too_and_is_edited`, `a_projects_mcp_server_waits_for_a_yes` |
| `/tips` | Tips | `help_search_tips_cheat_sheet_and_whatsnew_teach_the_tool` |
| `/keys` | Key cheat sheet | `help_lists_every_command_and_the_keys` |
| `/whatsnew` | What changed in this version | `help_search_tips_cheat_sheet_and_whatsnew_teach_the_tool` |
| `/doctor` | Check the setup | `doctor_exit_codes` |
| `/update` | Update Kael | `update_shows_the_new_commits_asks_then_pulls_and_reinstalls` |
| `/uninstall` | Uninstall Kael; settings, API key, sessions and audit log stay | `applying_removes_only_the_planned_files_and_the_mod` |
| `/terminal-setup` | Make Shift-Enter add a new line | `terminal_setup_names_the_terminal_and_the_snippet` |
