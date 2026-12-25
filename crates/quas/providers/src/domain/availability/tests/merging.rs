//! The slow-probe retry selection and the merging of late answers.

use super::ready;
use crate::domain::availability::retry::{merge_late, merge_refresh, retry_candidates};
use crate::domain::availability::{avail, Availability, State};
use kael_backend::ProviderId;

fn unknown(p: ProviderId) -> Availability {
    avail(p, State::Unknown, "probe timed out after 5s")
}

#[test]
fn only_providers_that_could_not_tell_are_retried() {
    let first = [ready(ProviderId::Claude, None), unknown(ProviderId::Codex), avail(ProviderId::Gemini, State::NotLoggedIn, "x"), unknown(ProviderId::Grok)];
    assert_eq!(retry_candidates(&first), [ProviderId::Codex, ProviderId::Grok]);
    assert!(retry_candidates(&[ready(ProviderId::Claude, None)]).is_empty());
}

#[test]
fn a_fresh_answer_replaces_a_cached_one_only_when_it_differs_and_is_definite() {
    let mut cached = vec![ready(ProviderId::Claude, None), avail(ProviderId::Codex, State::NotLoggedIn, "x")];
    assert!(!merge_refresh(&mut cached, ready(ProviderId::Claude, None)), "same answer");
    assert!(!merge_refresh(&mut cached, avail(ProviderId::Claude, State::Unknown, "slow")), "unknown teaches nothing");
    assert!(merge_refresh(&mut cached, avail(ProviderId::Claude, State::NotLoggedIn, "logged out")));
    assert!(merge_refresh(&mut cached, ready(ProviderId::Codex, None)));
    assert_eq!((cached[0].state, cached[1].state), (State::NotLoggedIn, State::Ready));
}

#[test]
fn go_keeps_the_list_it_had_when_the_new_one_cannot_be_read() {
    let go = ProviderId::OpenCodeGo;
    let mut cached = vec![ready(go, Some(vec!["glm-5.4"]))];
    merge_refresh(&mut cached, ready(go, None));
    assert_eq!(cached[0].models, Some(vec!["glm-5.4".to_string()]), "a model that left the plan stays out");
    assert!(merge_refresh(&mut cached, ready(go, Some(vec!["hy4"]))));
    assert_eq!(cached[0].models, Some(vec!["hy4".to_string()]));
}

#[test]
fn a_late_answer_fills_in_only_a_provider_that_is_still_unknown() {
    let mut now = vec![ready(ProviderId::Claude, None), unknown(ProviderId::Codex), avail(ProviderId::Gemini, State::NotLoggedIn, "x")];
    assert!(merge_late(&mut now, ready(ProviderId::Codex, Some(vec!["m"]))));
    assert_eq!((now[1].state, now[1].models.clone()), (State::Ready, Some(vec!["m".to_string()])));
    assert!(!merge_late(&mut now, avail(ProviderId::Codex, State::NotLoggedIn, "x")), "a definite answer is never overwritten");
    assert!(!merge_late(&mut now, ready(ProviderId::Gemini, None)), "nor is a refresh's result");
    assert_eq!(now[2].state, State::NotLoggedIn);
    let mut still = vec![unknown(ProviderId::Codex)];
    assert!(!merge_late(&mut still, unknown(ProviderId::Codex)), "Unknown teaches nothing");
}
