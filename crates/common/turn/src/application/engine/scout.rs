//! Watching what the person sets while an attempt runs, and deciding on a copy of the engine
//! whether another attempt may take the answer over: the running one is stopped only for one that
//! can start.

use kael_shared::domain::kbd::word;
use kael_approval::domain::mode::{Mode, SharedMode};
use kael_backend::Effort;
use kael_catalog::domain::model_table::ModelSpec;
use kael_routing::domain::decide::{NoRoute, Pin, RoutingState, Signals};
use kael_routing::domain::prompt_route::runs;
use kael_shared::ProviderId;

use crate::application::guards::TurnFacts;
use crate::application::judged::Judged;
use crate::domain::effort::EffortSetting;
use super::attempt::Chosen;
use super::beside::SoFar;
use super::choose_model::{plain_reason, ChooseInput};
use super::Engine;

/// What an attempt is chosen from, kept for choosing again while it runs.
#[derive(Clone, Copy)]
pub(super) struct Asked<'a> {
    pub(super) judged: &'a Judged,
    pub(super) signals: Option<&'a Signals>,
    pub(super) prompt: &'a str,
    pub(super) base: &'a RoutingState,
    pub(super) excluded: &'a std::collections::HashSet<(ProviderId, String)>,
    /// The attempts before this one that count as tries.
    pub(super) attempts: u32,
}

/// The running attempt and the copy of the engine that decides for it.
pub(super) struct Scout<'a> {
    engine: Box<Engine>,
    so_far: SoFar,
    asked: Asked<'a>,
    chosen: Chosen,
    /// The effort it was started with, and whether its CLI has the control.
    effort: Option<Effort>,
    takes_effort: bool,
    /// The mode its CLI was started in, and whether that asks Kael before each tool call.
    mode: Mode,
    asks_first: bool,
}

/// What was looked at last, so each change is decided and said once.
struct Seen {
    pin: Pin,
    effort: EffortSetting,
    mode: Mode,
}

impl Engine {
    /// A scout for the attempt `chosen`; `None` when nobody can change a setting meanwhile.
    pub(super) fn scout<'a>(&self, asked: Asked<'a>, chosen: &Chosen, effort: Option<Effort>, takes_effort: bool, asks_first: bool) -> Option<Scout<'a>> {
        self.feed.as_ref()?;
        let so_far = self.so_far.clone();
        so_far.start_attempt();
        Some(Scout { engine: self.stand_in(), so_far, asked, chosen: chosen.clone(), effort, takes_effort, mode: self.mode, asks_first })
    }

    /// A copy that decides as this engine would in the middle of its turn.
    fn stand_in(&self) -> Box<Self> {
        let mut copy = Box::new(self.beside());
        copy.calling_back.clone_from(&self.calling_back);
        copy.images.clone_from(&self.images);
        copy.feed.clone_from(&self.feed);
        copy.lent.clone_from(&self.lent);
        copy.mode = self.mode;
        copy.quality.retry_floor = self.quality.retry_floor;
        copy
    }

    /// Whether the rules, as they are now, let `provider` be sent this request again.
    pub(super) fn may_send_again(&mut self, provider: ProviderId, prompt: &str) -> Result<(), String> {
        let catch_ups = self.privacy_catch_ups_for([provider]);
        let turn = TurnFacts { root: &self.dir, prompt, catch_ups: &catch_ups, task: None, attached: &self.images, pinned: true, attempts: 0 };
        self.guards.verdict(&turn).denial(provider).map_or(Ok(()), Err)
    }

    /// Why the model the person picked cannot take the turn, in a few words.
    fn why_not(&mut self, error: NoRoute, prompt: &str) -> String {
        let picked = self.effective_pin().0.provider();
        if let Some(why) = picked.and_then(|p| self.may_send_again(p, prompt).err()) {
            return why;
        }
        match error {
            NoRoute::PinUnusable { what } => Some(plain_reason(&what)).filter(|why| !why.contains(" rung ")).unwrap_or_else(|| "it isn't ready, /providers shows why".into()),
            NoRoute::Refused { why } | NoRoute::Asked { why } => why,
            NoRoute::NothingUsable { task } => format!("it can't do this {task} work"),
        }
    }
}

impl Scout<'_> {
    fn spec(&self) -> &'static ModelSpec {
        self.chosen.spec
    }

    /// Resolves when the person set something this attempt cannot follow as it runs (another
    /// model, another effort, or a mode its CLI was not started for) and another attempt can take
    /// the answer over. A mode counts for the approvals at once, in `mode` and, as the one the
    /// person is in, in `persons_mode`; `say` tells why the answer stays where it is.
    pub(super) async fn left_behind(self, mode: &SharedMode, persons_mode: &SharedMode, say: impl Fn(&str)) {
        let Some(feed) = self.engine.feed.clone() else { return std::future::pending().await };
        let mut news = feed.news;
        let mut engine = self.engine.stand_in();
        let mut seen = Seen { pin: self.engine.effective_pin().0, effort: feed.taken.effort, mode: self.mode };
        loop {
            news.borrow_and_update();
            let picked = engine.take_news();
            mode.set(engine.mode);
            persons_mode.set(engine.persons_mode());
            if self.look(&engine, picked, &mut seen, &say) {
                return;
            }
            if news.changed().await.is_err() {
                return std::future::pending().await;
            }
        }
    }

    /// `true` to leave the attempt. `picked`: the person just picked a model, maybe the same again.
    fn look(&self, engine: &Engine, picked: bool, seen: &mut Seen, say: &dyn Fn(&str)) -> bool {
        let running = format!("{} {}", self.spec().provider, self.spec().id);
        let mut copy = self.as_if_stopped(engine);
        let pin = engine.effective_pin().0;
        if picked || pin != seen.pin {
            seen.pin.clone_from(&pin);
            self.so_far.keep_model(false);
            if !runs(&pin, self.spec().provider, self.spec().id) {
                let Asked { judged, signals, prompt, base, excluded, attempts } = self.asked;
                let input = ChooseInput { judged, signals, prompt, base, excluded, attempts, pin_released: false, failed: None, now: (engine.now)() };
                match copy.choose(input) {
                    Ok(next) if runs(&pin, next.spec.provider, next.spec.id) => return true,
                    Ok(_) => say(&format!("{pin} can't take this answer over (it can't do this kind of turn), so {running} goes on with it")),
                    Err(e) => say(&format!("{pin} can't take this answer over ({}), so {running} goes on with it", copy.why_not(e, prompt))),
                }
                self.so_far.keep_model(true);
            }
        }
        let effort = std::mem::replace(&mut seen.effort, engine.effort) != engine.effort && self.takes_effort && engine.effort.resolve(&self.chosen.effort) != self.effort;
        let ran_in = std::mem::replace(&mut seen.mode, engine.mode);
        let mode = engine.mode != ran_in && !self.follows_mode(engine.mode);
        if !effort && !mode {
            return false;
        }
        match copy.may_send_again(self.spec().provider, self.asked.prompt) {
            Ok(()) => true,
            Err(why) => {
                say(&format!("{running} can't be started again ({why}), so it goes on with this answer as it was. {esc} stops it", esc = word::ESC));
                false
            }
        }
    }

    /// `engine` as it will be once this attempt is stopped: the next model catches up on what it did.
    fn as_if_stopped(&self, engine: &Engine) -> Box<Engine> {
        let mut copy = engine.stand_in();
        let (tools, said) = self.so_far.attempt();
        copy.record_moved(self.asked.prompt, &self.chosen, &tools, Default::default(), &said);
        copy.work.typed.extend(self.so_far.taken());
        copy
    }

    /// Whether the CLI goes on as it is in `mode`. Into auto and out of it most start again: in auto
    /// a CLI asks Kael about every call, and in edit mode or by the person's own saved rules it asks
    /// about few, so one that was started for the other would run unseen or ask about each file it
    /// reads. Codex and Antigravity start in ask mode as they do in auto.
    fn follows_mode(&self, mode: Mode) -> bool {
        let starts_alike = matches!(self.spec().provider, ProviderId::Codex | ProviderId::Gemini) && self.asks_first;
        mode == self.mode || (self.mode == Mode::Ask && mode == Mode::Auto && starts_alike)
    }
}

impl Engine {
    /// Keeps `mode` and `persons_mode` as the person sets them, while Kael itself asks something
    /// between two attempts. Never ends.
    pub(super) async fn follow_mode(&self, mode: &SharedMode, persons_mode: &SharedMode) {
        let Some(feed) = &self.feed else { return std::future::pending().await };
        let mut news = feed.news.clone();
        let mut copy = self.stand_in();
        loop {
            news.borrow_and_update();
            copy.take_news();
            mode.set(copy.mode);
            persons_mode.set(copy.persons_mode());
            if news.changed().await.is_err() {
                return std::future::pending().await;
            }
        }
    }
}
