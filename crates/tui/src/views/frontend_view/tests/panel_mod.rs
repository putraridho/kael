use super::full::{panel_of, team_app};
use super::*;
use crate::app::panel_mod::{snapshot::snapshot, PanelDef, PanelMod};
use crate::app::screen_state::{Asked, Away};

fn def() -> PanelDef {
    PanelDef { name: "mine".into(), dir: "/nonexistent".into(), command: vec!["true".into()], about: String::new() }
}

#[test]
fn a_panel_mod_s_lines_take_the_built_in_panel_s_place() {
    let mut a = team_app();
    a.panel_mod = Some(PanelMod::showing(def(), "\x1b[1mMY TEAM\x1b[0m\n\x1b[2J\x1b[Hw1 \x1b[31mrunning\x1b[0m\n\x1b]0;stolen title\x07plans 42%"));
    let (f, _) = render_full(&a, 140, 30, Instant::now(), OFF);
    let panel = panel_of(&f);
    assert_eq!(&panel[..4], ["", "MY TEAM", "w1 running", "plans 42%"], "{panel:#?}");
    let all = panel.join("\n");
    assert!(!all.contains("TEAM ─") && !all.contains("PLANS") && !all.contains("CONTEXT"), "the built-in sections give way: {all}");
    assert_eq!(f.rows.len(), 30);
}

#[test]
fn what_needs_you_stays_on_top_of_a_panel_mod() {
    let mut a = team_app();
    a.workers[0].asks = Some(Asked { tool: "Bash".into(), detail: "rm -rf target".into(), answers_in_ms: Some(20_000) });
    a.workers[2].away = Some(Away::Finished);
    a.panel_mod = Some(PanelMod::showing(def(), "nothing to see"));
    let panel = panel_of(&render_full(&a, 140, 30, Instant::now(), OFF).0);
    assert_eq!(panel[1], "NEEDS YOU ────────────────────── 2", "{panel:#?}");
    assert!(panel.iter().any(|r| r.contains("rm -rf target")), "{panel:#?}");
    let card_end = panel.iter().position(|r| r == "nothing to see").expect("the panel's own line follows the card");
    assert_eq!(panel[card_end - 1], "", "{panel:#?}");
    a.panel_mod = Some(PanelMod::showing(def(), ""));
    let panel = panel_of(&render_full(&a, 140, 30, Instant::now(), OFF).0);
    assert_eq!(panel[1], "NEEDS YOU ────────────────────── 2", "a panel that prints nothing still has the card: {panel:#?}");
}

#[test]
fn a_long_panel_mod_is_cut_to_the_pane_and_its_width() {
    let mut a = team_app();
    let long: String = (0..200).map(|i| format!("line {i} {}\n", "x".repeat(60))).collect();
    a.panel_mod = Some(PanelMod::showing(def(), &long));
    let (f, pane) = render_full(&a, 140, 30, Instant::now(), OFF);
    let panel = panel_of(&f);
    assert_eq!(panel.len(), pane, "{panel:#?}");
    assert_eq!(panel.last().map(String::as_str), Some("…"));
    let pw = crate::views::frontend_view::panel_width(140);
    assert!(panel.iter().all(|r| display_width(r) <= pw), "{panel:#?}");
    assert!(panel[1].ends_with('…'));
}

#[test]
fn a_failing_panel_mod_brings_the_built_in_panel_back_with_why() {
    let mut a = team_app();
    a.panel_mod = Some(PanelMod::failing(def(), "took longer than 1s", 1));
    let panel = panel_of(&render_full(&a, 140, 30, Instant::now(), OFF).0);
    assert_eq!(panel[1], "panel mine: took longer than 1s", "{panel:#?}");
    assert!(panel.iter().any(|r| r.starts_with("PLANS")), "{panel:#?}");
    a.panel_mod = Some(PanelMod::failing(def(), "exited with 1: boom", 3));
    let panel = panel_of(&render_full(&a, 140, 30, Instant::now(), OFF).0);
    assert_eq!(&panel[1..3], ["panel mine stopped: exited with 1:", "boom · /panel mine tries again"], "{panel:#?}");
    a.panel_mod = None;
    a.panel_missing = Some("panel gone: no panel named `gone` in /x/panels".into());
    let panel = panel_of(&render_full(&a, 140, 30, Instant::now(), OFF).0);
    assert!(panel[1].starts_with("panel gone: no panel named"), "{panel:#?}");
    assert!(panel.iter().any(|r| r.starts_with("PLANS")));
}

#[test]
fn a_narrow_terminal_keeps_its_strips_whatever_the_panel() {
    let mut a = team_app();
    let (before, _) = render_full(&a, 90, 30, Instant::now(), OFF);
    a.panel_mod = Some(PanelMod::showing(def(), "MY TEAM"));
    let (after, _) = render_full(&a, 90, 30, Instant::now(), OFF);
    assert_eq!(before.rows, after.rows);
}

#[test]
fn the_snapshot_carries_every_fact_the_built_in_panel_shows() {
    let mut a = team_app();
    a.workers[0].asks = Some(Asked { tool: "Bash".into(), detail: "rm -rf target".into(), answers_in_ms: Some(20_500) });
    a.workers[0].part.title = "importer tests".into();
    a.workers[0].model = "gpt-6.1-sol".into();
    a.workers[0].tools = 4;
    a.workers[1].away = Some(Away::KeptRunning);
    a.workers[2].files = vec!["src/a.rs".into()];
    let mut w3 = a.workers[2].clone();
    w3.id = "w3".into();
    a.workers.push(w3);
    a.providers[0].window = Some("5h".into());
    a.providers[0].other = Some((18, "week".into()));
    a.providers[1].cooling = Some("2m".into());
    a.providers[2].credit = Some("$12.34 left".into());
    a.providers[2].via = Some("gemini".into());
    let now = Instant::now();
    let s = snapshot(&a, 34, 30, now, 1_000, false);
    let panel = panel_of(&render_full(&a, 140, 34, now, OFF).0).join("\n");
    assert!(panel.contains("rm -rf target") && panel.contains("NEEDS YOU"), "{panel}");
    assert_eq!(s.needs_you.asks[0].worker, "w1");
    assert_eq!((s.needs_you.asks[0].tool.as_str(), s.needs_you.asks[0].detail.as_str(), s.needs_you.asks[0].refused_in_seconds), ("Bash", "rm -rf target", Some(20)));
    assert_eq!(s.needs_you.away.iter().map(|w| (w.worker.as_str(), w.what)).collect::<Vec<_>>(), [("w2", "kept_running")]);
    assert_eq!(s.needs_you.shared_files.len(), 1);
    assert_eq!(s.needs_you.shared_files[0].path, "src/a.rs");
    assert_eq!(s.workers.iter().map(|w| (w.id.as_str(), w.state)).collect::<Vec<_>>(), [("w1", "running"), ("w2", "running"), ("w0", "done"), ("w3", "done")]);
    let w1 = &s.workers[0];
    assert_eq!((w1.provider.as_str(), w1.model.as_str(), w1.part.as_str(), w1.seconds, w1.tool_calls, w1.doing.as_deref(), w1.asks), ("codex", "gpt-6.1-sol", "importer tests", 42, 4, Some("cargo test importer"), true));
    for (shown, plan) in [("42%", &s.plans[0]), ("18%", &s.plans[1]), ("7%", &s.plans[2])] {
        assert!(panel.contains(shown), "{shown} in {panel}");
        assert_eq!(plan.used_percent.map(|u| format!("{u}%")).as_deref(), Some(shown));
    }
    assert_eq!(s.plans[0].other.as_ref().map(|o| (o.used_percent, o.window.as_str())), Some((18, "week")));
    assert_eq!(s.plans[1].cooling.as_deref(), Some("2m"));
    assert_eq!((s.plans[2].credit.as_deref(), s.plans[2].via.as_deref()), (Some("$12.34 left"), Some("gemini")));
    assert_eq!(s.context.as_ref().map(|c| (c.percent, c.tokens)), Some((Some(21), Some(41_203))));
    let turn = s.turn.as_ref().expect("a turn is running");
    assert_eq!((turn.label.as_str(), turn.waiting_for_you), ("claude · opus", false));
    assert_eq!((s.version, s.width, s.height, s.mode.as_str(), s.color), (1, 34, 30, "edit", false));
    a.on_front(FrontMsg::TurnEnded);
    a.workers.clear();
    a.last_turn = Some(crate::render::SummaryFacts { ok: true, provider: "codex".into(), model: "gpt-6.1-sol".into(), elapsed_ms: 38_040, in_tokens: 41_000, cached_tokens: 30_000, out_tokens: 900, files_changed: Some((2, 10, 3)), ..Default::default() });
    a.last_route = Some(crate::render::RouteFacts { provider: "codex".into(), model: "gpt-6.1-sol".into(), task: "edit".into(), reason: "task: edit (0.91) → codex; cheapest that fits".into(), switched_provider: false, dropped_tier: false, team: None });
    let s = snapshot(&a, 34, 30, now, 1_000, false);
    let t = s.last_turn.expect("the last turn");
    assert_eq!((t.ok, t.provider.as_str(), t.model.as_str(), t.seconds, t.tokens_in, t.tokens_cached, t.tokens_out), (true, "codex", "gpt-6.1-sol", 38.0, 41_000, 30_000, 900));
    assert_eq!((t.files_changed, t.lines_added, t.lines_removed), (Some(2), Some(10), Some(3)));
    assert_eq!(t.why.as_deref(), Some("task: edit (0.91) → codex; cheapest that fits"));
    let json = serde_json::to_value(snapshot(&a, 34, 30, now, 1_000, false)).unwrap();
    let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["color", "context", "height", "last_turn", "mode", "needs_you", "now_ms", "plans", "turn", "version", "width", "workers"], "version 1's fields: add, never rename");
}
