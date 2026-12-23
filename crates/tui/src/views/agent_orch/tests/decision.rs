use super::*;
use kael_orchestration::domain::orchestration_gate::Gate;
use crate::render::{display_width, strip_ansi};
use crate::views::agent_orch::decision::*;

fn facts(d: Decision) -> DecisionFacts {
    DecisionFacts { decision: d, multi_part: 0.82, cutoff: 0.7, would_use_opus: true, planner: Some("claude opus".into()), swarm: false }
}

#[test]
fn orchestrated_card_has_score_planner_opus_answer_and_reason() {
    let c = decision_card(&facts(Decision::Orchestrated), 100, OFF);
    let rows: Vec<&str> = c.lines().collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0], "       → route    orchestration  ●●●●●●●│●○○  0.82 ≥ 0.70");
    assert_eq!(rows[1], "       → planner  claude opus · would have gone to opus anyway");
    assert!(rows[2].starts_with("         why      it splits into independent pieces"), "{c}");
    let mut up = facts(Decision::Orchestrated);
    up.would_use_opus = false;
    assert!(decision_card(&up, 100, OFF).contains("↑ planner  claude opus · upgraded from a lighter route"));
}

#[test]
fn a_skipped_prompt_is_one_line_with_its_reason() {
    let mut f = facts(Decision::BelowCutoff);
    f.multi_part = 0.3;
    let c = decision_card(&f, 120, OFF);
    assert_eq!(c.lines().count(), 1);
    assert!(c.starts_with("       → route    solo  ●●●○○○○│○○○  0.30 < 0.70 · "), "{c}");
    assert!(c.contains("one model does it"), "{c}");
    for l in decision_card(&f, 40, OFF).lines().chain(decision_card(&facts(Decision::Orchestrated), 40, OFF).lines()) {
        assert!(display_width(l) <= 40, "{l:?}");
    }
}

#[test]
fn the_score_meter_sets_the_cutoff_into_ten_dots() {
    let lk = crate::render::look::Look::with(ON, crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
    let m = crate::render::gauge::score_meter(0.42, 0.60, 10, &lk);
    assert_eq!(strip_ansi(&m), "●●●●●●│●●●●");
    assert_eq!(crate::render::gauge::score_meter(0.42, 0.60, 10, &crate::render::look::Look::with(OFF, crate::render::ColorDepth::TrueColor, crate::render::look::DARK)), "●●●●○○│○○○○");
    assert!(m.contains("38;2;226;174;76"), "the line is amber: {m:?}");
    assert_eq!(strip_ansi(&decision_card(&facts(Decision::Orchestrated), 100, ON)), decision_card(&facts(Decision::Orchestrated), 100, OFF).replace('○', "●"));
}

#[test]
fn every_gate_outcome_maps_to_a_decision() {
    assert_eq!(Decision::from(&Gate::Trigger), Decision::Orchestrated);
    assert_eq!(Decision::from(&Gate::Vetoed), Decision::Vetoed);
    assert_eq!(Decision::from(&Gate::BelowCutoff), Decision::BelowCutoff);
    assert_eq!(Decision::from(&Gate::SingleModelRoute), Decision::SingleModelRoute);
}

#[test]
fn a_turn_given_a_team_shows_the_card_under_its_route_and_a_solo_one_does_not() {
    use kael_orchestration::domain::orchestration_gate::{TeamScore, TeamVerdict};
    let team = |verdict, planner_moved| crate::render::RouteFacts {
        provider: "claude".into(),
        model: "claude-opus-5-5".into(),
        team: Some(TeamScore { multi_part: 0.78, cutoff: 0.6, verdict, planner_moved, swarm: false }),
        ..Default::default()
    };
    let card = team_route_card(&team(TeamVerdict::Team, true), OFF, 100).unwrap();
    assert!(card.contains("→ route    orchestration") && card.contains("0.78 ≥ 0.60"), "{card}");
    assert!(card.contains("↑ planner  claude claude-opus-5-5 · upgraded from a lighter route"), "{card}");
    assert!(team_route_card(&team(TeamVerdict::Team, false), OFF, 100).unwrap().contains("would have gone to opus anyway"));
    assert_eq!(team_route_card(&team(TeamVerdict::BelowCutoff, false), OFF, 100), None);
    assert_eq!(team_route_card(&team(TeamVerdict::Refused, false), OFF, 100), None);
    let asked = team_route_card(&team(TeamVerdict::Asked, false), OFF, 100).unwrap();
    assert!(asked.contains("you asked for workers"), "whatever the score: {asked}");
    let mut swarm = team(TeamVerdict::Team, false);
    swarm.team.as_mut().unwrap().swarm = true;
    assert!(team_route_card(&swarm, OFF, 100).unwrap().contains("→ route    swarm"));
    assert_eq!(team_route_card(&crate::render::RouteFacts::default(), OFF, 100), None);
}
