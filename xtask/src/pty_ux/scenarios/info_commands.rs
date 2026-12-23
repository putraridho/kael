//! Scenarios: the information commands (/settings, /audit, /history, /bench, /cost, /cache,
//! /privacy, /failover, /scoreboard, /config). Each runs real fake-CLI turns first, so
//! the numbers they print are the ones the fake reported (15 tokens in, 3 out, 5 of them cached).

use super::prelude::*;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(settings_names_the_file_each_value_came_from),
    scenario!(audit_lists_each_turn_with_its_model),
    scenario!(history_counts_the_turns_and_tokens_of_the_day),
    scenario!(health_sums_up_the_last_day_per_provider),
    scenario!(bench_ranks_nothing_until_three_turns_are_recorded),
    scenario!(cost_adds_up_the_session_by_model_and_cache),
    scenario!(cost_counts_this_conversations_workers_and_no_others),
    scenario!(cache_reports_the_hit_rate_and_what_is_warm),
    scenario!(caps_saved_by_an_older_version_are_named_once_as_gone),
    scenario!(privacy_local_only_switches_on_and_the_sheet_says_so),
    scenario!(failover_changes_how_many_models_a_turn_may_try),
    scenario!(scoreboard_counts_answers_per_provider),
    scenario!(config_shows_the_effective_settings_without_the_key_value),
];

/// Start Kael, run `turns` turns, hand the live Pty to `then`, quit.
fn session(w: &World, name: &str, turns: usize, then: impl FnOnce(&mut Pty) -> R) -> R {
    let mut p = Pty::new(w, &[&w.repo], name)?;
    prompt_ready(&mut p, 15)?;
    for _ in 0..turns {
        ask(&mut p, "explain quick")?;
    }
    then(&mut p)?;
    quit_with_ctrl_d(&mut p)
}

fn sheet(p: &mut Pty, command: &str, needles: &[&str]) -> R {
    p.send(&format!("{command}\r"))?;
    for needle in needles {
        p.expect(needle, 10, &format!("{needle:?} in the answer to {command}"))?;
    }
    wait_prompt(p, 5, "the prompt")?;
    Ok(())
}

fn settings_names_the_file_each_value_came_from(w: &World) -> R {
    let folder = path_in(&w.home, ".config/jev-code");
    std::fs::create_dir_all(&folder)?;
    std::fs::write(path_in(&folder, "config.env"), "JEV_THEME=mono\n")?;
    session(w, "settings", 0, |p| sheet(p, "/settings", &["settings from files", "JEV_THEME", "mono"]))
}

fn audit_lists_each_turn_with_its_model(w: &World) -> R {
    session(w, "audit", 1, |p| sheet(p, "/audit", &["Audit log: the last 1 of 1 entries", "Answered · claude · claude-sonnet-5-5", "explain quick"]))
}

fn history_counts_the_turns_and_tokens_of_the_day(w: &World) -> R {
    session(w, "history", 2, |p| sheet(p, "/history", &["Usage history", "2 turns (0 failed)", "30 in / 6 out tokens", "claude-sonnet-5-5 x2"]))
}

fn health_sums_up_the_last_day_per_provider(w: &World) -> R {
    session(w, "health", 2, |p| sheet(p, "/health", &["Last 24 hours · 2 turns · 0 failovers", "claude", "2 attempts", "2 ok"]))
}

fn bench_ranks_nothing_until_three_turns_are_recorded(w: &World) -> R {
    session(w, "bench-two", 2, |p| sheet(p, "/bench", &["No ranking yet: a model needs 3 recorded turns", "33% of input read from cache"]))?;
    session(w, "bench-three", 1, |p| {
        let mark = p.raw.len();
        sheet(p, "/bench", &["claude-sonnet-5-5"])?;
        if p.printed_since(mark).contains("No ranking yet") {
            fail!("after 3 recorded turns /bench should rank the model:\n{}", p.tail());
        }
        Ok(())
    })
}

fn cost_adds_up_the_session_by_model_and_cache(w: &World) -> R {
    session(w, "cost", 2, |p| sheet(p, "/cost", &["COST THIS SESSION", "2 turns", "claude · claude-sonnet-5-5       2", "30 / 6", "33%", "CACHE BY PROVIDER"]))
}

fn cost_counts_this_conversations_workers_and_no_others(w: &World) -> R {
    std::fs::create_dir_all(w.jev_state())?;
    let conversation = w.seed_conversation()?;
    let row = |id: &str, conversation: &str, usage: serde_json::Value| {
        serde_json::json!({
            "ts_ms": 1000, "kind": "delegate", "worker_id": id, "provider": "codex", "model": "gpt-worker", "ok": true, "wall_ms": 5,
            "repo": std::fs::canonicalize(&w.repo).unwrap_or_default(), "conversation": conversation, "usage": usage
        })
    };
    let used = serde_json::json!({"input_tokens": 4000, "cached_input_tokens": 1000, "output_tokens": 500});
    let rows = [row("w1", &conversation, used.clone()), row("w2", &conversation, serde_json::Value::Null), row("w3", "another-terminal", used)];
    std::fs::write(path_in(&w.jev_state(), "orchestration.jsonl"), rows.map(|r| format!("{r}\n")).concat())?;
    let mut p = Pty::new(w, &["-c", &w.repo], "cost-workers")?;
    prompt_ready(&mut p, 15)?;
    ask(&mut p, "explain quick")?;
    sheet(&mut p, "/cost", &["THIS CONVERSATION'S FINISHED WORKERS", "gpt-worker  billing unknown", "2 attempts · 1 did not report · in >=4k (>=1k cached) · out >=500", "Paid totals are incomplete"])?;
    quit_with_ctrl_d(&mut p)
}

fn cache_reports_the_hit_rate_and_what_is_warm(w: &World) -> R {
    session(w, "cache", 1, |p| sheet(p, "/cache", &["CACHE BY PROVIDER", "hit  33%", "read      5", "rebuilt     10", "WARM NOW", "first turn"]))
}

fn caps_saved_by_an_older_version_are_named_once_as_gone(w: &World) -> R {
    std::fs::create_dir_all(w.jev_state())?;
    let saved = path_in(&w.jev_state(), "budget");
    std::fs::write(&saved, "usd 5\ndaily usd 20")?;
    let mut p = Pty::new(w, &[&w.repo], "caps-gone")?;
    p.expect("Kael no longer caps spending", 15, "the word on the saved caps")?;
    p.expect("usd 5, daily usd 20", 5, "which caps they were")?;
    prompt_ready(&mut p, 15)?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = Pty::new(w, &[&w.repo], "caps-said")?;
    prompt_ready(&mut q, 15)?;
    if q.printed().contains("no longer caps spending") {
        fail!("the word on the saved caps is said once:\n{}", q.tail());
    }
    quit_with_ctrl_d(&mut q)
}

fn privacy_local_only_switches_on_and_the_sheet_says_so(w: &World) -> R {
    session(w, "privacy", 0, |p| {
        sheet(p, "/privacy", &["local-only     off", "secret scan    on"])?;
        sheet(p, "/privacy local-only on", &["✓"])?;
        sheet(p, "/privacy", &["local-only     on"])
    })
}

fn failover_changes_how_many_models_a_turn_may_try(w: &World) -> R {
    session(w, "failover-1", 0, |p| {
        sheet(p, "/failover", &["max-attempts   all", "paid-fallback  on"])?;
        sheet(p, "/failover max-attempts 2", &["✓"])?;
        sheet(p, "/failover paid-fallback off", &["✓"])?;
        sheet(p, "/failover", &["max-attempts   2", "paid-fallback  off"])
    })?;
    session(w, "failover-2", 0, |p| sheet(p, "/failover", &["max-attempts   2", "paid-fallback  off"]))
}

fn scoreboard_counts_answers_per_provider(w: &World) -> R {
    session(w, "scoreboard", 2, |p| sheet(p, "/scoreboard", &["SCOREBOARD", "claude     2 answered   0 failed  100% ok"]))
}

fn config_shows_the_effective_settings_without_the_key_value(w: &World) -> R {
    session(w, "config", 0, |p| {
        sheet(p, "/config", &["JEV_API_KEY", "FILES", "permissions", "history"])?;
        let rows: Vec<String> = p.vt.screen().into_iter().filter(|r| r.starts_with("JEV_API_KEY")).collect();
        let Some(row) = rows.last().filter(|r| r.contains(" set ")) else {
            fail!("the key should show as set:\n{}", p.tail());
        };
        if row.contains("test") {
            fail!("the key's value must never be shown: {row:?}");
        }
        Ok(())
    })
}
