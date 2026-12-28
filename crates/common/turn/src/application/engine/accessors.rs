//! What an [`Engine`] shows and lets a command change in its own state.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kael_routing::domain::prompt_route::PromptRoute;
use kael_routing::domain::route_intent::{RouteIntent, SessionAsks};
use kael_routing::domain::warm_cache::WarmCache;
use crate::domain::effort::EffortSetting;
use kael_catalog::domain::model_table::{models, ModelSpec, Tier};
use kael_shared::ProviderId;
use kael_approval::application::extension_hooks::Hooks;
use kael_approval::domain::listing::{settings_notice, waiting_notice, WaitingFolder};
use kael_approval::domain::mode::Mode;
use kael_routing::domain::decide::{Pin, PinOrigin};
use kael_orchestration::domain::grilling::GrillMode;
use crate::domain::outcomes::Outcomes;
use crate::domain::team_choice::{Grilling, TeamWords};
use crate::domain::verify_mode::VerifyMode;
use super::Engine;

/// Why a planner cannot be called back to collect its workers' results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallBackBlocked {
    /// Nothing may merge in plan mode.
    PlanMode,
    /// Routing is off, so no turn plans.
    RoutingOff,
    /// Every turn goes to an uncensored model, which plans nothing.
    Uncensored,
    /// `kael-delegate-mcp` is not installed beside Kael.
    NoTool,
    /// No model that could plan can take a turn now: `why` the one that handed the work out
    /// cannot, what the person `asked` not to use, and whether another could but for the `/model`
    /// pin.
    NoPlanner { why: Option<String>, asked: Option<String>, pinned: bool },
}

impl Engine {
    /// The project's places for judging grants: its folder, the home and temp folders, and
    /// the disk they are on.
    pub(super) fn places(&self) -> kael_approval::domain::grantable::Places {
        kael_approval::domain::grantable::Places {
            project: self.dir.clone(),
            home: self.host.home().map(std::path::PathBuf::from),
            temp: self.host.temp_dir(),
            disk: kael_approval::domain::grantable::Disk(self.path_facts.clone()),
        }
    }

    /// The guards and the folder their settings are saved in: what `/privacy`, `/failover`
    /// and `/scoreboard` act on.
    ///
    /// They are read again first: what a command writes back must not undo what was set elsewhere.
    pub fn guards_and_settings(&mut self) -> (&mut crate::application::guards::Guards, Option<&Path>) {
        self.refresh_guards();
        (&mut self.guards, self.settings.as_deref())
    }

    /// Take in what the settings files say by now ([`crate::application::guards::Guards::refresh`]).
    pub fn refresh_guards(&mut self) {
        self.guards.refresh(&*self.host, self.settings.as_deref(), &self.dir);
    }

    /// The file each attempt is logged to, which `/health` reads; `None` when logging is off.
    pub fn turn_log_path(&self) -> Option<&str> {
        self.turn_log.as_deref()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Hooks for tool calls and turn events.
    pub fn with_hooks(mut self, hooks: Arc<Hooks>) -> Self {
        self.hooks = hooks;
        self
    }

    pub fn set_hooks(&mut self, hooks: Arc<Hooks>) {
        self.hooks = hooks;
    }

    pub fn hooks(&self) -> &Arc<Hooks> {
        &self.hooks
    }

    pub fn pin(&self) -> &Pin {
        &self.pin
    }

    /// The last answer the session got (resumed sessions included), for the next-prompt
    /// suggestion.
    pub fn last_answer(&self) -> Option<&str> {
        self.previous.as_ref().map(|(_, reply)| reply.as_str())
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// The person's own pin: routing rules step aside for it. Choosing a provider whose
    /// backend rerouted an earlier turn is the person's answer to that report, so the next
    /// turn runs on it again (and is reported again if the backend reroutes it again);
    /// automatic routing keeps away from it until then.
    pub fn set_pin(&mut self, pin: Pin) {
        if pin.provider().is_some() && pin.provider() == self.routing.steered_off {
            self.routing.steered_off = None;
        }
        self.trial.own_pin &= pin == self.pin && self.pin_origin == PinOrigin::User;
        self.pin = pin;
        self.picks += 1;
        self.pin_origin = PinOrigin::User;
    }

    /// Read what the person's own words (never carried notes or command output) ask of
    /// routing: "use claude", "don't use codex" for the next turn, "from now on use codex",
    /// "never use claude" for the rest of the session, "back to auto" to drop those. The pin
    /// stays as it is. `JEV_PROMPT_ROUTE=off` turns this off. `true` when they take back what they
    /// asked before.
    pub fn read_prompt_route(&mut self, typed: &str) -> bool {
        let on = PromptRoute::enabled(self.host.env("JEV_PROMPT_ROUTE").as_deref());
        let read = if on { PromptRoute::read(typed) } else { PromptRoute::default() };
        let cleared = self.session_asks.take(&read);
        let clears = read.clears;
        self.asked = RouteIntent::new(read, &self.session_asks, cleared);
        self.so_far.asks(&self.session_asks);
        let anew = self.asked.turn_avoids();
        self.lifted.retain(|word| !anew.contains(word));
        self.team_words = Some(TeamWords::read(typed));
        clears
    }

    /// The same for a command's own prompt (a skill, `/review`), which asks nothing else of
    /// routing: only it can ask for workers, not the notes in front of it.
    pub fn read_command_prompt(&mut self, prompt: &str) {
        self.team_words = Some(TeamWords::read(prompt));
    }

    /// What the session asks of routing until it is handed back, for `/model asks`.
    pub fn session_asks(&self) -> &SessionAsks {
        &self.session_asks
    }

    /// Drop what the session asked (`/model asks clear`, a new session); `true` when there
    /// was something.
    pub fn clear_session_asks(&mut self) -> bool {
        let cleared = self.session_asks.clear();
        self.asks_dropped += u32::from(cleared);
        self.settle_asks();
        cleared
    }

    /// After a turn: the next one obeys the session's asks until its message is read.
    pub(super) fn settle_asks(&mut self) {
        self.asked = RouteIntent::standing(&self.session_asks);
        self.team_words = None;
        self.work_grill = None;
    }

    /// A pin that came from the repo's team file: the person's routing rules still apply.
    pub fn set_team_pin(&mut self, pin: Pin) {
        if self.trial.arm.is_some() {
            return;
        }
        self.pin = pin;
        self.pin_origin = PinOrigin::Team;
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// What auto mode skipped in this conversation, shared with the copies of this engine.
    pub fn skips(&self) -> &crate::application::skips::Skips {
        &self.skips
    }

    /// Applies from the next turn on. A running turn hears of it through
    /// [`Engine::follow_settings`].
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.mode_saved = false;
        self.mode_changed();
    }

    /// The person's mode may be another one now: their workers hear of it, and it is saved with
    /// the conversation at once, so closing the window cannot bring the one before back.
    pub(super) fn mode_changed(&mut self) {
        self.only_opened = false;
        self.tell_workers(false);
        if self.saves_mode && !self.mode_saved {
            self.save_mode();
        }
    }

    /// Write the mode down for the workers of this conversation, which look at it as they run and
    /// before their work is merged. Only a turn that can hand out work is `starting` to, so while a
    /// command that only reads runs, they go by the person's mode.
    ///
    /// Another program may have the conversation open in a mode of its own, and workers there. For
    /// those only a mode that asks as much counts: more leave takes a pick where they were started.
    pub(super) fn tell_workers(&self, starting: bool) {
        let Some(file) = self.workers_mode_file() else { return };
        let mode = if self.runs_read_only() { self.persons_mode() } else { self.mode };
        let mut told = self.workers_told.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if starting {
            *told = Some(file.clone());
        } else if told.as_ref() != Some(&file) {
            let theirs = self.host.read_text(&file).ok().and_then(|told| told.trim().parse::<Mode>().ok());
            if !theirs.is_some_and(|theirs| mode.asks_as_much_as(theirs)) {
                return;
            }
        }
        let _ = self.host.write_private(&file, mode.name());
    }

    /// No other program has the conversation open: the workers it has running, from before a restart
    /// maybe, go by the modes the person picks here from now on.
    pub fn claim_workers(&self) {
        let file = self.workers_mode_file().filter(|file| self.host.exists(file));
        if let Some(file) = file {
            *self.workers_told.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(file);
        }
    }

    pub(super) fn workers_mode_file(&self) -> Option<std::path::PathBuf> {
        let state = &self.orch_setup.as_ref()?.config_dir;
        Some(kael_orchestration::domain::leave::mode_file(state, &self.conversation_key()?))
    }

    pub fn effort(&self) -> EffortSetting {
        self.effort
    }

    /// Applies from the next turn on.
    pub fn set_effort(&mut self, effort: EffortSetting) {
        self.effort = effort;
    }

    /// The level the last attempt ran at; `None` before the first turn and under
    /// `/effort default`.
    pub fn last_effort(&self) -> Option<kael_backend::Effort> {
        self.last_effort
    }

    /// Whether Codex turns run in persistent mode: `/persistent` when it was used, else
    /// what a Codex backend starts with (`CODEX_PERSISTENT`).
    pub fn persistent(&self) -> bool {
        self.persistent.unwrap_or_else(|| (self.backend_factory)(ProviderId::Codex).persistent())
    }

    /// Applies from the next turn on.
    pub fn set_persistent(&mut self, on: bool) {
        self.persistent = Some(on);
    }

    /// Whether the models are asked for their reasoning (`/thinking`). From the next turn on.
    pub fn set_show_thinking(&mut self, on: bool) {
        self.show_thinking = Some(on);
    }

    /// The prefix the last answering provider has cached, for `/cache` and the footer.
    pub fn warm_cache(&self) -> Option<WarmCache> {
        self.routing.warm.clone()
    }

    /// What counted turns showed about each prompt cache, for `/bench`.
    pub fn cache_book(&self) -> &kael_routing::domain::cache_facts::CacheBook {
        &self.cache_book
    }

    pub fn orchestrate(&self) -> bool {
        self.orchestrate
    }

    /// When a turn is orchestrated: the gate settings the engine was built with (the defaults
    /// when orchestration was not set up).
    pub fn gate(&self) -> kael_orchestration::domain::orchestration_gate::GateSettings {
        self.orch_setup.as_ref().map(|s| s.gate).unwrap_or_default()
    }

    /// The host calls a planner back when its workers have ended
    /// ([`Engine::call_planner_back`]): planners end their turn instead of waiting for them.
    pub fn set_calls_back(&mut self, on: bool) {
        if let Some(setup) = self.orch_setup.as_mut() {
            setup.call_back = on;
        }
    }

    /// Whether this host calls planners back.
    pub fn calls_back(&self) -> bool {
        self.orch_setup.as_ref().is_some_and(|s| s.call_back)
    }

    /// The next turn builds on this one (a recipe's next step), so until this is off again a
    /// planner waits for its workers in its own turn, though this host calls planners back.
    pub fn set_waits_for_workers(&mut self, on: bool) {
        self.waits_for_workers = on;
    }

    /// Where to read the pieces that workers have while the next turns run: each model that
    /// starts is told, and neither the saved conversation nor Jev holds it.
    pub fn set_open_work(&mut self, read: Option<super::OpenWorkReader>) {
        self.open_work = read;
    }

    /// Why no planner can be called back now; `None` when one can.
    pub fn call_back_blocked(&self) -> Option<CallBackBlocked> {
        if self.mode == kael_approval::domain::mode::Mode::Plan {
            Some(CallBackBlocked::PlanMode)
        } else if !self.enabled {
            Some(CallBackBlocked::RoutingOff)
        } else if !self.may_swarm() {
            Some(CallBackBlocked::Uncensored)
        } else if self.orch_setup.as_ref().is_none_or(|s| s.bin.is_none()) {
            Some(CallBackBlocked::NoTool)
        } else {
            None
        }
    }

    /// Whether it was plan mode, not the person, that stopped the last collecting turn. They may
    /// have left it since.
    pub fn held_by_plan(&self) -> bool {
        self.held_by_plan
    }

    /// The next turn collects the workers' results: it goes to `planner` (`provider:model`), who
    /// started them, when that can still serve, else to another planner, and Jev is not asked.
    /// It keeps to what the message the work is for `asked` not to use, unless that was taken
    /// back, and what it hands out again is grilled as that work was (`grill`). Holds until
    /// [`Engine::planner_called`].
    pub fn call_planner_back(&mut self, planner: &str, asked: &[String], grill: GrillMode) {
        self.asked = self.going_on_with(asked);
        self.calling_back = Some(planner.to_string());
        self.work_grill = Some(grill);
        self.held_by_plan = false;
    }

    /// A message about something else came while work of one that `asked` not to use some models is
    /// open: a model it names for the turns to come is that work's to use too.
    pub fn meanwhile(&mut self, asked: &[String]) {
        self.lift(&self.asked.overrules(asked, true));
    }

    /// The next turn has a planner collect finished work of a message that `asked` not to use some
    /// models. The one the person names for it now is theirs to use. What it hands out again is
    /// grilled as that work was (`grill`).
    pub fn go_on_with(&mut self, asked: &[String], grill: GrillMode) {
        self.team_words = Some(self.team_words.unwrap_or_default().collecting());
        self.work_grill = Some(grill);
        self.lift(&self.asked.overrules(asked, false));
        self.asked = self.going_on_with(asked);
    }

    fn going_on_with(&self, asked: &[String]) -> RouteIntent {
        self.asked.clone().avoiding_too(&self.still_asked(asked))
    }

    /// What of `asked`, an earlier message's words for work that is still open, was not taken back.
    pub fn still_asked(&self, asked: &[String]) -> Vec<String> {
        asked.iter().filter(|word| !self.lifted.contains(word)).cloned().collect()
    }

    /// The person takes back what an earlier message `asked` for work that is still open, but for
    /// what the message read last rules out itself.
    pub fn lift(&mut self, asked: &[String]) {
        let anew = self.asked.turn_avoids();
        self.lifted.extend(self.still_asked(asked).into_iter().filter(|word| !anew.contains(word)));
    }

    /// Why no model can collect the workers' results now, though the host could call one back:
    /// the `planner` that started them cannot serve, nor can another planner that the message
    /// (`asked`) allows. `None` when one can.
    pub fn no_planner_for(&self, planner: &str, asked: &[String]) -> Option<CallBackBlocked> {
        let now = self.host.now_ms();
        let intent = self.going_on_with(asked);
        let usable = self.runtime.usable(now).filter(|p, m| !intent.rules_out(p, m));
        let planners = self.mcp_providers();
        let pin = intent.replaces(&self.pin).unwrap_or_else(|| self.pin.clone());
        let takes_over = |m: &ModelSpec| m.tier == Tier::Top && kael_routing::domain::prompt_route::runs(&pin, m.provider, m.id);
        let serves = |m: &ModelSpec| planners.contains(&m.provider) && usable.contains(m) && (takes_over(m) || planner == format!("{}:{}", m.provider, m.id));
        if models().iter().any(serves) {
            return None;
        }
        let pinned = !matches!(pin, Pin::Auto) && models().iter().any(|m| planners.contains(&m.provider) && usable.contains(m) && m.tier == Tier::Top);
        let provider: Option<ProviderId> = planner.split_once(':').and_then(|(p, _)| p.parse().ok());
        let why = provider.and_then(|p| Some(format!("{p}: {}", self.runtime.pin_exclusion(p, now)?)));
        Some(CallBackBlocked::NoPlanner { why, asked: intent.avoid_summary(), pinned })
    }

    /// Whether the turn collects the workers' results.
    pub fn collects_work(&self) -> bool {
        self.calling_back.is_some()
    }

    /// The turn that collects the workers' results is over.
    pub fn planner_called(&mut self) {
        self.calling_back = None;
        self.settle_asks();
    }

    pub fn set_orchestrate(&mut self, on: bool) {
        self.orchestrate = on;
    }

    /// What is done with work Jev finds risky (`/settings grilling`).
    pub fn grilling(&self) -> Grilling {
        self.grilling
    }

    pub fn set_grilling(&mut self, grilling: Grilling) {
        self.grilling = grilling;
    }

    pub fn verify_mode(&self) -> &VerifyMode {
        &self.quality.verify
    }

    pub fn set_verify_mode(&mut self, mode: VerifyMode) {
        self.quality.verify = mode;
    }

    /// What past turns came to, per model and task type.
    pub fn outcomes(&self) -> &Outcomes {
        &self.quality.past.get().outcomes
    }

    /// Whether accepted outcomes may reorder equal-tier models.
    pub fn learned_routing(&self) -> bool {
        self.quality.learn
    }

    pub fn set_learned_routing(&mut self, on: bool) {
        self.quality.learn = on;
    }

    /// Images to send with the next turn (and only that one).
    pub fn attach_images(&mut self, images: Vec<PathBuf>) {
        self.images = images;
    }

    /// The session's other repositories: every later turn may read and edit them besides
    /// [`Engine::dir`], and routes only to providers that can reach them.
    pub fn set_session_dirs(&mut self, dirs: Vec<PathBuf>) {
        self.session_dirs = dirs;
    }

    /// The session's other repositories, see [`Engine::set_session_dirs`].
    pub fn session_dirs(&self) -> &[PathBuf] {
        &self.session_dirs
    }

    /// The folders besides [`Engine::dir`] a turn is given: the project's own (`/add-dir`),
    /// then the session's other repositories, each once.
    pub fn extra_dirs(&self) -> Vec<PathBuf> {
        self.with_session_dirs(self.remembered_rules.folders(&self.dir).0)
    }

    fn with_session_dirs(&self, mut dirs: Vec<PathBuf>) -> Vec<PathBuf> {
        for dir in &self.session_dirs {
            if !dirs.contains(dir) {
                dirs.push(dir.clone());
            }
        }
        dirs
    }

    /// The folders that files of the project ask for and that no turn is given, until the person
    /// says yes to them.
    pub fn folders_waiting(&self) -> Vec<WaitingFolder> {
        self.remembered_rules.folders(&self.dir).1
    }

    /// What to tell the person of [`Engine::folders_waiting`], once for each folder. `at` comes
    /// before the command that says yes.
    pub fn folder_news(&mut self, at: &str) -> Option<String> {
        let (given, waiting) = self.remembered_rules.folders(&self.dir);
        self.next_folders = Some(self.with_session_dirs(given));
        let now: std::collections::BTreeSet<PathBuf> = waiting.iter().filter_map(|w| w.folder.clone()).collect();
        let news = !now.is_subset(&self.folders_told);
        self.folders_told = now;
        waiting_notice(&waiting, at).filter(|_| news)
    }

    /// What to tell the person of settings in their own file that something else may have written,
    /// once for each change. `at` as for [`Engine::folder_news`].
    pub fn settings_news(&mut self, at: &str) -> Option<String> {
        let new = self.remembered_rules.new_settings(&self.dir);
        let now: std::collections::BTreeSet<String> = new.iter().flat_map(|new| new.each()).collect();
        let news = !now.is_subset(&self.settings_told);
        self.settings_told = now;
        settings_notice(&new, at).filter(|_| news)
    }
}
