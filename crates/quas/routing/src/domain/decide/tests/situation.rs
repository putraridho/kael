//! Situations: a video or a long context puts the best measured model for it first, and the
//! route line names the evidence.

use super::*;
use crate::domain::decide::situation::{LONG_CONTEXT_TOKENS, mentions_video};

#[test]
fn quick_questions_go_to_a_good_enough_model_that_is_cheapest_per_task() {
    let f = Fixture::new(&PROVIDERS);
    let d = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Explain)), NEW_TASK_WORDS).unwrap();
    assert_eq!(d.spec.id, "gpt-6.1-terra", "{}", d.reason);
    assert!(d.reason.contains("tied on measured score for explain, cheaper per token"), "{}", d.reason);
}

#[test]
fn a_video_puts_the_best_measured_video_model_first_even_over_a_warm_model() {
    let mut f = Fixture::new(&PROVIDERS);
    f.video = true;
    let mut st = on("claude-sonnet-5-5");
    let d = f.run(&mut st, Some(&sig(TaskType::Feature)), 5).unwrap();
    assert_eq!(d.spec.provider, Gemini, "{}", d.reason);
    assert!(d.reason.contains("for video") && d.reason.contains("native video input: yes"), "{}", d.reason);
    assert!(d.reason.contains("vendor-reported"), "Google's own docs are the only source for Hydrogen: {}", d.reason);
}

#[test]
fn a_video_without_a_measured_video_model_still_routes_and_says_so() {
    let mut f = Fixture::new(&[Claude, Codex]);
    f.video = true;
    let d = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Feature)), NEW_TASK_WORDS).unwrap();
    assert_ne!(d.spec.provider, Gemini);
    assert!(d.reason.contains("no measured evidence for video"), "{}", d.reason);
    assert!(d.reason.contains("best measured for feature"), "{}", d.reason);
}

#[test]
fn a_long_context_leads_reading_work_to_the_best_graphwalks_score_but_not_edits() {
    let mut f = Fixture::new(&PROVIDERS);
    f.context_tokens = LONG_CONTEXT_TOKENS;
    let review = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Review)), NEW_TASK_WORDS).unwrap();
    assert_eq!(review.spec.id, "gemini-4-neon", "{}", review.reason);
    assert!(review.reason.contains("for long context") && review.reason.contains("GraphWalks"), "{}", review.reason);
    let feature = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Feature)), NEW_TASK_WORDS).unwrap();
    assert!(!feature.reason.contains("long context"), "{}", feature.reason);
    f.context_tokens = LONG_CONTEXT_TOKENS - 1;
    let short = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Review)), NEW_TASK_WORDS).unwrap();
    assert_ne!(short.spec.id, "gemini-4-neon", "{}", short.reason);
}

#[test]
fn a_long_context_past_neons_antigravity_window_goes_to_the_next_best_measured() {
    let mut f = Fixture::new(&PROVIDERS);
    f.context_tokens = 600_000;
    let d = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Review)), NEW_TASK_WORDS).unwrap();
    assert_eq!(d.spec.id, "claude-opus-5-5", "Neon holds 512K in Antigravity and Argon is listed-only: {}", d.reason);
    f.usable = Usable::new([(Gemini, "gemini-4-neon"), (Gemini, "gemini-4-argon"), (Claude, "claude-opus-5-5")]);
    let d = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Review)), NEW_TASK_WORDS).unwrap();
    assert_eq!(d.spec.id, "gemini-4-argon", "when Argon is listed it beats Opus at 600K: {}", d.reason);
}

#[test]
fn a_users_own_chain_is_not_reordered_by_a_situation() {
    let mut f = Fixture::new(&PROVIDERS);
    f.video = true;
    f.overrides = Overrides::from_raw(vec![("feature".into(), catalog::RawChain::of(&["claude:claude-sonnet-5-5", "gemini:gemini-4-hydrogen"]))]);
    let d = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Feature)), NEW_TASK_WORDS).unwrap();
    assert_eq!(d.spec.id, "claude-sonnet-5-5", "{}", d.reason);
    assert!(!d.reason.contains("measured"), "{}", d.reason);
}

#[test]
fn video_files_are_recognised_in_any_attached_form() {
    for prompt in [
        "what happens here? /home/me/clip.mp4",
        "Attached files (read them at these paths):\n- /tmp/Screen Recording.MOV",
        "see 'demo.webm', then fix it",
    ] {
        assert!(mentions_video(prompt), "{prompt}");
    }
    for prompt in ["the .mp4 format", "mp4 vs webm", "src/video.rs", "notes.txt"] {
        assert!(!mentions_video(prompt), "{prompt}");
    }
}
