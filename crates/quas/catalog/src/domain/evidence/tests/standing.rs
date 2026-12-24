//! The route line's words for why the evidence chose a model.

use super::*;

#[test]
fn the_best_measured_model_names_its_heaviest_figure_and_source() {
    let chain = default_chain(TaskType::Feature, false);
    let st = standing(spec("claude-sonnet-5-5"), &chain, Basis::Task(TaskType::Feature)).unwrap();
    assert_eq!(st.note(Basis::Task(TaskType::Feature)), "best measured for feature: Coding Agent Index 56 (Artificial Analysis, Dec 2026)");
}

#[test]
fn a_tie_says_so_and_why_the_winner_won() {
    let pool = [spec("claude-opus-5-5"), spec("gemini-4-argon")];
    let st = standing(spec("gemini-4-argon"), &pool, Basis::Task(TaskType::Review)).unwrap();
    assert!(matches!(st, Standing::Tied { cheaper: Some(Cheaper::PerTask), .. }), "{st:?}");
    assert_eq!(
        st.note(Basis::Task(TaskType::Review)),
        "tied on measured score for review, cheaper per task: Coding Agent Index 46 (Artificial Analysis, Dec 2026)"
    );
}

#[test]
fn the_same_model_under_two_ids_is_not_a_tie() {
    let pool = [spec("claude-opus-5-5"), spec("claude-opus-5-5-high")];
    assert!(matches!(standing(spec("claude-opus-5-5"), &pool, Basis::Task(TaskType::HardDebug)), Some(Standing::Best(_))));
}

#[test]
fn a_vendor_figure_is_marked() {
    let pool = [spec("gemini-4-hydrogen")];
    let note = standing(spec("gemini-4-hydrogen"), &pool, Basis::Situation(Situation::Video)).unwrap().note(Basis::Situation(Situation::Video));
    assert_eq!(note, "best measured for video: native video input: yes (Google, Oct 2026, vendor-reported)");
}

#[test]
fn missing_evidence_is_said_plainly() {
    let pool = [spec("gemini-4-neon-low"), spec("claude-sonnet-5-5-low")];
    let st = standing(spec("gemini-4-neon-low"), &pool, Basis::Task(TaskType::Review)).unwrap();
    assert_eq!(st, Standing::Unmeasured);
    assert_eq!(st.note(Basis::Task(TaskType::HardDebug)), "no measured evidence for hard debug, ranked by tier");
    assert_eq!(st.note(Basis::Situation(Situation::Video)), "no measured evidence for video");
}

#[test]
fn a_model_the_evidence_did_not_put_first_gets_no_standing() {
    let pool = [spec("claude-opus-5-5"), spec("gpt-6.1-sol")];
    assert_eq!(standing(spec("gpt-6.1-sol"), &pool, Basis::Task(TaskType::HardDebug)), None);
}

#[test]
fn notes_never_hold_the_route_lines_clause_separator() {
    for t in TaskType::ALL {
        let chain = default_chain(t, true);
        if let Some(st) = standing(chain[0], &chain, Basis::Task(t)) {
            assert!(!st.note(Basis::Task(t)).contains("; "), "{t}");
        }
    }
}
