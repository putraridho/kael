//! The motions start on a change and end: the loop asks for frames only while one plays.

use super::*;
use crate::render::motion::{self, Motion};

fn moving() -> App {
    let mut a = app();
    a.motion = Motion::MOVING;
    a.fullscreen = true;
    a
}

fn chip(id: &str, running: bool) -> WorkerChip {
    WorkerChip { id: id.into(), provider: "codex".into(), running, ..Default::default() }
}

/// Run the loop's frames from `t0` (expire, then observe and draw, a frame apart) until it
/// stops asking for frames at the frame rate (a running worker's clock still ticks slowly);
/// how long that took, or `None` if it never stopped within 5 s.
fn frames_until_idle(a: &mut App, t0: Instant) -> Option<Duration> {
    let mut t = t0;
    while t < t0 + Duration::from_secs(5) {
        a.observe(t);
        if !a.animating(t) {
            return Some(t - t0);
        }
        t += motion::FRAME;
        a.expire(t);
    }
    None
}

#[test]
fn a_change_starts_a_motion_and_its_frames_stop_when_it_ends() {
    let mut a = moving();
    let t0 = Instant::now();
    assert_eq!(frames_until_idle(&mut a, t0).map(|d| d <= motion::BLOCK_TIME + motion::FRAME * 2), Some(true), "the first screen settles");
    a.on_front(FrontMsg::Sheet("━━ COST ──\nmodel".into()));
    let t1 = t0 + Duration::from_secs(1);
    a.observe(t1);
    assert!(a.needs_ticks() && a.animating(t1), "the sheet opens at the frame rate");
    let took = frames_until_idle(&mut a, t1).expect("the frames stop");
    assert!(took >= motion::OPEN_TIME && took <= motion::OPEN_TIME + motion::FRAME * 2, "{took:?}");
    a.sheet = None;
    a.observe(t1 + Duration::from_secs(1));
    assert!(!a.needs_ticks(), "closing asks for no frames");
}

/// A change made to the app.
type Change = Box<dyn Fn(&mut App)>;

#[test]
fn each_motion_ends_within_its_time() {
    let cases: Vec<(&str, Change, Duration)> = vec![
        ("chat row", Box::new(|a: &mut App| a.show_at("a new answer\nin two rows", a_now())), motion::BLOCK_TIME),
        ("card", Box::new(|a: &mut App| {
            a.on_front(FrontMsg::Confirm { question: "undo?".into(), reply: std::sync::mpsc::channel().0 });
        }), motion::BLOCK_TIME),
        ("worker joins", Box::new(|a: &mut App| a.set_workers(vec![chip("w1", true)], a_now())), motion::BLOCK_TIME.max(motion::ARRIVE_TIME)),
        ("review blink", Box::new(|a: &mut App| a.set_workers(vec![chip("w1", false)], a_now())), motion::blink_time(motion::REVIEW_BLINKS)),
        (
            "limit blink",
            Box::new(|a: &mut App| a.providers = vec![ProviderChip { shared: None, name: "claude".into(), used: None, window: None, other: None, cooling: Some("1h".into()), via: None, credit: None }]),
            motion::blink_time(motion::LIMIT_BLINKS),
        ),
        ("mode", Box::new(|a: &mut App| a.mode = Mode::Plan), motion::swap_time(4, 4)),
        ("panel folds", Box::new(|a: &mut App| a.cols = 100), motion::FOLD_INTO_STRIP),
        ("panel unfolds", Box::new(|a: &mut App| a.cols = 140), motion::FOLD_TIME),
    ];
    for (name, change, lasts) in cases {
        let mut a = moving();
        a.cols = if name == "panel unfolds" { 100 } else { 140 };
        let t0 = a_now();
        frames_until_idle(&mut a, t0).expect("settles");
        change(&mut a);
        let took = frames_until_idle(&mut a, a_now()).unwrap_or_else(|| panic!("{name}: the frames never stop"));
        assert!(took <= lasts + motion::FRAME * 2 + Duration::from_millis(20), "{name}: {took:?} for a {lasts:?} motion");
    }
}

/// Now, for changes made outside the simulated frames (they start at the real clock).
fn a_now() -> Instant {
    Instant::now()
}

#[test]
fn the_header_rules_draw_in_once_on_the_full_screen_only() {
    let mut a = moving();
    let t0 = Instant::now();
    a.observe(t0);
    assert!(a.moments.since("header", t0).is_some() && a.animating(t0), "the full screen's first frame draws the header in");
    let took = frames_until_idle(&mut a, t0).expect("it ends");
    assert!(took >= motion::RULE_DRAW && took <= motion::BLOCK_TIME + motion::FRAME * 2, "{took:?}");
    let t1 = t0 + Duration::from_secs(1);
    a.observe(t1);
    assert!(!a.needs_ticks(), "only once");
    let mut inline = app();
    inline.motion = Motion::MOVING;
    inline.observe(t0);
    assert!(inline.moments.since("header", t0).is_none(), "inline, the header rides on the live area and keeps still");
}

#[test]
fn a_still_screen_never_asks_for_frames() {
    let mut a = app();
    assert!(a.motion.is_still(), "the app keeps still until the loop says it may move");
    let t0 = Instant::now();
    a.fullscreen = true;
    a.on_front(FrontMsg::Sheet("━━ COST ──\nmodel".into()));
    a.show_at("an answer", t0);
    a.mode = Mode::Plan;
    a.cols = 140;
    a.observe(t0);
    a.cols = 100;
    a.observe(t0);
    assert!(!a.needs_ticks() && !a.animating(t0), "reduced motion, a pipe, -p or NO_COLOR: the final state at once");
}

#[test]
fn an_idle_screen_stays_idle() {
    let mut a = moving();
    a.providers = vec![ProviderChip { shared: None, name: "codex".into(), used: Some(40), window: None, other: None, cooling: None, via: None, credit: None }];
    a.set_workers(vec![chip("w1", false)], Instant::now() - Duration::from_secs(10));
    let t0 = Instant::now();
    frames_until_idle(&mut a, t0).expect("settles");
    let started = Instant::now();
    for i in 0..10_000u32 {
        a.observe(t0 + Duration::from_secs(1) + Duration::from_millis(u64::from(i)));
        assert!(!a.needs_ticks(), "nothing changed, so no frame is asked for");
    }
    assert!(started.elapsed() < Duration::from_secs(2), "noting an unchanged screen is cheap: {:?}", started.elapsed());
}
