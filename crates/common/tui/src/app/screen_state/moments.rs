//! When each thing on the screen last appeared or changed, so the views can play the design's
//! motions on the change (see [`crate::render::motion`]) and the loop asks for frames only while
//! one plays. [`App::observe`] notes what the screen shows before each draw; once every motion
//! has ended, [`Moments::busy`] is false and the screen waits for the next key or message.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::render::motion;

use super::App;

/// One noted thing: what it showed, what it showed before, and since when.
#[derive(Debug, Clone)]
struct Mark {
    shows: String,
    before: String,
    at: Instant,
}

/// The moments things changed, by key (`overlay`, `card`, `worker:w1`, `plan:claude`, …).
#[derive(Debug, Default)]
pub struct Moments {
    marks: HashMap<String, Mark>,
    /// When the last running motion ends; `None` when nothing moves.
    until: Option<Instant>,
}

impl Moments {
    /// Note that `key` shows `shows` at `now`. A change (or a first sighting) starts a motion
    /// that lasts `lasts`; showing the same again changes nothing.
    pub fn note(&mut self, key: &str, shows: &str, lasts: Duration, now: Instant) {
        match self.marks.get_mut(key) {
            Some(mark) if mark.shows == shows => return,
            Some(mark) => {
                mark.before = std::mem::replace(&mut mark.shows, shows.to_string());
                mark.at = now;
            }
            None => {
                self.marks.insert(key.to_string(), Mark { shows: shows.to_string(), before: String::new(), at: now });
            }
        }
        self.hold(now + lasts, now);
    }

    /// Note `key` as showing `shows` since long ago, with no motion: a starting state.
    pub fn seed(&mut self, key: &str, shows: &str, now: Instant) {
        let at = now.checked_sub(Duration::from_secs(60)).unwrap_or(now);
        self.marks.entry(key.to_string()).or_insert_with(|| Mark { shows: shows.to_string(), before: shows.to_string(), at });
    }

    /// Forget every key under `prefix` that `keep` does not want, so one that comes back
    /// later plays its motion again.
    pub fn forget(&mut self, prefix: &str, keep: impl Fn(&str) -> bool) {
        self.marks.retain(|k, _| !k.starts_with(prefix) || keep(&k[prefix.len()..]));
    }

    /// How long ago `key` last changed; `None` for a key never noted.
    pub fn since(&self, key: &str, now: Instant) -> Option<Duration> {
        self.marks.get(key).map(|m| now.saturating_duration_since(m.at))
    }

    /// What `key` showed before its last change (empty for a first sighting).
    pub fn before(&self, key: &str) -> &str {
        self.marks.get(key).map_or("", |m| m.before.as_str())
    }

    /// What `key` currently shows (empty for a key never noted).
    pub fn shows(&self, key: &str) -> &str {
        self.marks.get(key).map_or("", |m| m.shows.as_str())
    }

    /// Keep frames coming until `until`, if that is still to come at `now`.
    pub fn hold(&mut self, until: Instant, now: Instant) {
        if until <= now {
            return;
        }
        self.until = Some(self.until.map_or(until, |u| u.max(until)));
    }

    /// A motion is playing (or has just ended and its last frame is still to be drawn).
    pub fn busy(&self) -> bool {
        self.until.is_some()
    }

    /// A motion plays at `now`.
    pub fn playing(&self, now: Instant) -> bool {
        self.until.is_some_and(|u| now < u)
    }

    /// Let go of motions that have ended by `now`: after the frame that shows their end, no
    /// more frames are asked for.
    pub fn expire(&mut self, now: Instant) {
        if self.until.is_some_and(|u| now >= u) {
            self.until = None;
        }
    }
}

/// Which box sits over the full screen, topmost first, as the frame draws them.
fn overlay(app: &App) -> &'static str {
    if app.picker.is_some() {
        "picker"
    } else if app.view.is_some() {
        "view"
    } else if app.sheet.is_some() {
        "sheet"
    } else if app.stop_menu.is_some() {
        "stop"
    } else {
        ""
    }
}

/// Which card or menu stands in the input's place.
fn card(app: &App) -> &'static str {
    let up = !app.command_over_card;
    if up && (app.elicitation.is_some() || app.asking.is_some()) {
        "question"
    } else if app.confirm.is_some() {
        "confirm"
    } else if up && app.approval.is_some() {
        "approval"
    } else if app.menu.is_some() {
        "menu"
    } else {
        ""
    }
}

/// How long a thing that just `appeared` (not just closed) moves.
fn lasting(appeared: bool, lasts: Duration) -> Duration {
    if appeared {
        lasts
    } else {
        Duration::ZERO
    }
}

impl App {
    /// Note what the screen shows at `now`, before it is drawn: a box that opened, a card, a
    /// side-panel section, the header's rules, the panel folding, a worker that joined or changed, a plan that moved or hit its limit,
    /// the mode. Each change starts its motion; a still screen notes nothing and never moves.
    pub fn observe(&mut self, now: Instant) {
        if self.motion.is_still() {
            return;
        }
        let open = overlay(self);
        let card = card(self);
        let mode = self.mode_word();
        let m = &mut self.moments;
        m.note("overlay", open, lasting(!open.is_empty(), motion::OPEN_TIME), now);
        m.note("card", card, lasting(!card.is_empty(), motion::BLOCK_TIME), now);

        let team = !self.workers.is_empty();
        let plans = self.providers.iter().any(|p| p.cooling.is_some() || p.used.is_some() || p.credit.is_some());
        for (name, shown) in [("team", team), ("this turn", !team), ("plans", plans), ("context", self.context.is_some())] {
            m.note(&format!("section:{name}"), if shown { "1" } else { "" }, lasting(shown, motion::BLOCK_TIME), now);
        }

        for w in &self.workers {
            let state = format!("{:?}", w.status());
            let lasts = if m.since(&format!("worker:{}", w.id), now).is_none() { motion::ARRIVE_TIME } else { motion::INK_TIME };
            m.note(&format!("worker:{}", w.id), &state, lasts, now);
        }
        let ids: Vec<&str> = self.workers.iter().map(|w| w.id.as_str()).collect();
        m.forget("worker:", |id| ids.contains(&id));
        if let Some(at) = self.ready_since.values().max() {
            m.hold(*at + motion::blink_time(motion::REVIEW_BLINKS), now);
        }

        for p in &self.providers {
            let limit = p.cooling.is_some();
            m.note(&format!("limit:{}", p.name), if limit { "1" } else { "" }, lasting(limit, motion::blink_time(motion::LIMIT_BLINKS)), now);
            let dots = p.used.map(crate::render::look::meter_dots).unwrap_or_default();
            let key = format!("plan:{}", p.name);
            let from = m.marks.get(&key).and_then(|mk| mk.shows.parse::<usize>().ok()).unwrap_or(0);
            m.note(&key, &dots.to_string(), motion::fill_time(from.abs_diff(dots)), now);
        }

        if self.fullscreen {
            m.note("header", "1", motion::RULE_DRAW, now);
            m.note("input_rule", "1", motion::RULE_DRAW, now);
            let welcome = self.sent == 0 && self.working.is_none();
            m.note("welcome", if welcome { "1" } else { "" }, lasting(welcome, motion::BLOCK_TIME), now);
            if self.cols > 0 {
                let wide = crate::views::frontend_view::has_panel(self.cols);
                let (shows, lasts) = if wide { ("wide", motion::FOLD_TIME) } else { ("narrow", motion::FOLD_INTO_STRIP) };
                m.seed("panel", shows, now);
                m.note("panel", shows, lasts, now);
            }
        }

        m.seed("mode", &mode, now);
        let before = m.marks.get("mode").map_or(0, |mk| mk.shows.chars().count());
        m.note("mode", &mode, motion::swap_time(before, mode.chars().count()), now);
    }

    /// A shell command is being typed (`!ls`, not the `!!` that types a `!`).
    pub fn shell_line(&self) -> bool {
        let t = self.editor.text();
        t.starts_with('!') && !t.starts_with("!!")
    }

    /// The mode word the footer shows: the shell's while a shell command is typed.
    pub fn mode_word(&self) -> String {
        crate::render::look::caps(if self.shell_line() { "shell" } else { self.mode.name() })
    }

    /// How a block keyed `key` shows at `now`: still unless it changed a moment ago.
    pub fn reveal(&self, key: &str, now: Instant) -> motion::Reveal {
        match self.moments.since(key, now) {
            Some(since) if !self.motion.is_still() => motion::Reveal::block(self.motion, since),
            _ => motion::Reveal::OPEN,
        }
    }

    /// How the box over the full screen shows at `now`: opening, or open.
    pub fn reveal_sheet(&self, now: Instant) -> motion::Reveal {
        match self.moved("overlay", now) {
            Some(since) => motion::Reveal::sheet(self.motion, since),
            None => motion::Reveal::OPEN,
        }
    }

    /// How long ago `key` changed, while the screen moves; `None` when it keeps still.
    pub fn moved(&self, key: &str, now: Instant) -> Option<Duration> {
        self.moments.since(key, now).filter(|_| !self.motion.is_still())
    }
}
