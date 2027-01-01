//! The trust, team and insight commands (`/profile`, `/team`, `/audit`, `/history`, `/bench`,
//! `/health`, `/replay`) and the hooks the turn loop calls for them (audit lines, the in-flight
//! marker, shared team rules).

use kael_shared::domain::kbd::{cap, text, word};
use crate::render::Notice;
use crate::render::provider_health;
use kael_turn::domain::provider_day;
use kael_turn::infrastructure::turn_log;
use crate::repl::session::Repl;
use kael_shared::domain::audit as audit_log;
use kael_turn::infrastructure::audit;
use crate::repl::extended_commands::ExtCmd;
use kael_approval::domain::mode::Mode;
use kael_approval::domain::profile::Profile;
use kael_routing::domain::decide::Pin;
use kael_session::domain::session_log::TurnRecord;
use kael_turn::application::team_rules as team;
use kael_turn::application::team_rules::Team;
use kael_turn::application::bench;
use kael_turn::infrastructure::inflight;
use kael_session::application::replay;
use crate::render::look::{self, Look};
use crate::repl::session_cmds::pickers::{self, Group, Row, Sheet, Tone};

/// Said after a choice the repo's shared file does not allow.
const ABOVE_LIMIT: &str = "above this repo's limit";

/// Whether `p` is above the repo's limit `cap`.
fn above(p: Profile, cap: Option<Profile>) -> bool {
    cap.is_some_and(|c| p > c)
}

/// `/mode`: ask, edit, plan, auto; auto in amber (nothing asks first). Choosing one runs
/// `/mode <name>`; 1-4 choose by number.
fn mode_picker(current: Mode, cap: Option<Profile>) -> pickers::Picker {
    let choices = Mode::ALL
        .into_iter()
        .map(|m| {
            let blocked = above(Profile::of_mode(m), cap);
            let about = if blocked { ABOVE_LIMIT } else { m.about() };
            let tone = match (blocked, m) {
                (true, _) => Tone::Off,
                (false, Mode::Auto) => Tone::Decide,
                (false, _) => Tone::Plain,
            };
            pickers::Choice::new(m.name(), about, m == current).tone(tone).runs(format!("/mode {}", m.name()))
        })
        .collect();
    pickers::Picker {
        title: "mode".into(),
        right: text!("/mode · ", word::SHIFT_TAB, ": ask, plan, auto").into(),
        choices,
        enter: "use".into(),
        esc: "keep".into(),
        numbers: true,
        printed_keys: pickers::keys(&[("/mode <name>", "switch"), (cap::SHIFT_TAB, "cycle")]),
        ..pickers::Picker::default()
    }
}

#[cfg(test)]
fn mode_sheet(current: Mode, cap: Option<Profile>, width: usize, lk: &Look) -> String {
    mode_picker(current, cap).printed(width, lk)
}

/// `/profile`: the profiles, most to least restrictive, the current one marked.
fn profile_sheet(current: Profile, cap: Option<Profile>, file: &str, width: usize, lk: &Look) -> String {
    let rows = Profile::ALL
        .into_iter()
        .map(|p| {
            let blocked = above(p, cap);
            let about = if blocked { ABOVE_LIMIT } else { p.about() };
            Row::new(p.name(), about, p == current).tone(if blocked { Tone::Off } else { Tone::Plain })
        })
        .collect();
    let sheet = Sheet {
        title: "profile",
        right: format!("now {current}"),
        groups: vec![Group { label: Some("most to least restrictive".into()), rows }],
        detail: vec![lk.faint(&format!("A profile sets the mode; {file} can cap it."))],
        keys: vec![("/profile <name>", "switch")],
        ..Sheet::default()
    };
    pickers::render(sheet, width, lk)
}

/// `/team`: the repo's shared rules under a titled rule.
fn team_sheet(t: &Team, file: &str, width: usize, lk: &Look) -> String {
    let w = pickers::sheet_width(width);
    let mut out = vec![look::menu_top("team", file, w, lk), String::new()];
    if t.is_empty() {
        out.push(lk.secondary(&format!("No shared rules: create {file} to route and limit this repo for the whole team.")));
        return out.into_iter().map(|l| crate::render::truncate_to_width(&l, w)).collect::<Vec<_>>().join("\n");
    }
    out.push(look::section("max profile", "", w, lk));
    out.push(match t.max_profile {
        Some(p) => format!("{} {}", lk.ink(p.name()), lk.faint(&format!("· {}", p.about()))),
        None => lk.secondary("not limited"),
    });
    if !t.routing.is_empty() {
        out.push(String::new());
        out.push(look::section("routing", &t.routing.len().to_string(), w, lk));
        out.extend(t.routing.iter().map(|r| lk.secondary(&format!("prompts containing \"{}\" go to {}", r.contains, r.pin))));
    }
    out.into_iter().map(|l| crate::render::truncate_to_width(&l, w)).collect::<Vec<_>>().join("\n")
}

impl Repl {
    pub(super) fn trust(&mut self, cmd: ExtCmd) {
        let style = self.out_style();
        match cmd {
            ExtCmd::Profile(None) => {
                let (cap, _) = self.cap_or_locked(true);
                self.page_out(&profile_sheet(Profile::of_mode(self.engine.mode()), cap, &self.team_file(), self.console.width(), &self.sheet_look()));
            }
            ExtCmd::Profile(Some(wanted)) => {
                let (cap, readable) = self.cap_or_locked(true);
                if !readable {
                    self.engine.set_mode(Profile::Locked.mode());
                    self.warn("fix it before changing the profile");
                    return;
                }
                let applied = wanted.capped_by(cap);
                if applied != wanted {
                    self.warn(&format!("{wanted} is above this repo's limit ({applied}); using {applied}"));
                }
                self.mode_picked();
                self.engine.set_mode(applied.mode());
                self.remember_mode();
                self.audit_event(audit_log::Event::Profile { name: applied.name().to_string() });
                let lk = self.sheet_look();
                self.console.out(&format!("  {} {}", lk.ink(&format!("profile: {applied}")), lk.faint(&format!("({})", applied.about()))));
            }
            ExtCmd::Team => match self.team() {
                Ok(t) => self.page_out(&team_sheet(&t, &self.team_file(), self.console.width(), &self.sheet_look())),
                Err(e) => self.console.out(&format!("{} {e}", Notice::Failed.paint(style))),
            },
            ExtCmd::Audit(n) => self.page_out(&audit_log::audit_text(&self.audit_entries(), n)),
            ExtCmd::History => self.page_out(&audit_log::history_text(&audit_log::history(&self.audit_entries()))),
            ExtCmd::Bench => {
                self.page_out(&bench::bench_report(&self.audit_entries(), self.engine.dir(),
                        self.engine.cache_book()));
            }
            ExtCmd::Health => self.health(),
            ExtCmd::Replay(n) => self.replay(n),
            ExtCmd::Invalid(message) => self.console.out(&format!("{} {message}", Notice::Failed.paint(style))),
        }
    }

    /// `/health`: the last 24 hours of the turn log, and what holds a provider back now.
    fn health(&self) {
        let now = self.now();
        let rows = match self.engine.turn_log_path() {
            Some(path) => turn_log::read_since(path, now.saturating_sub(provider_day::WINDOW_MS)),
            None => Ok(Vec::new()),
        };
        match rows {
            Ok(rows) => {
                let day = provider_day::summarize(&rows, now);
                let holds = crate::views::status_facts::providers::holds(&self.engine.runtime, now);
                self.page_out(&provider_health::health_text(&day, &holds, &self.sheet_look()));
            }
            Err(e) => self.console.out(&format!("{} could not read the turn log: {e}", Notice::Failed.paint(self.out_style()))),
        }
    }

    fn replay(&mut self, n: usize) {
        let style = self.out_style();
        let offered = match self.offered() {
            Ok(offered) => offered,
            Err(e) => return self.resume_failed(&e),
        };
        let all = &offered.all;
        let Some(entry) = n.checked_sub(1).and_then(|i| all.get(i)) else {
            let text = format!("There is no session {n}; there are {}.", all.len());
            return self.console.out(&format!("  {}", style.dim(&text)));
        };
        if let Some(chat) = offered.own(&entry.path) {
            return match kael_session::infrastructure::session_import::load(chat.source, &chat.path, self.engine.dir()).map(|turns| replay::replay_text(&entry.title, &turns)) {
                Ok(text) => self.page_out(&text.unwrap_or_default()),
                Err(e) => self.console.out(&format!("  {}", style.dim(&format!("That chat can't be read: {e}")))),
            };
        }
        match kael_session::infrastructure::session_file::load_path(self.engine.dir(), &entry.path) {
            Ok(saved) => match replay::replay_text(&entry.title, saved.sessions.records()) {
                Some(text) => self.page_out(&text),
                None => self.console.out(&format!("  {}", style.dim("That session has no turns."))),
            },
            Err(e) => self.resume_failed(&e),
        }
    }


    fn team(&self) -> Result<Team, team::TeamError> {
        Team::load(self.engine.dir())
    }

    /// The team file's name as this repo has it: `.kael/team.json`, or `.jev/team.json` in a
    /// repo from before the rename.
    fn team_file(&self) -> String {
        team::file_in(kael_shared::application::kael_paths::project_folder_name(self.engine.dir()))
    }

    /// `/mode` with no argument: the modes, the current one marked, those above the repo's
    /// limit faint.
    pub(super) fn show_mode(&self) {
        let (cap, _) = self.cap_or_locked(false);
        self.offer(mode_picker(self.engine.mode(), cap));
    }

    /// The mode, lowered to what the repo's shared file allows (and said so).
    pub(super) fn within_team_limit(&self, mode: Mode) -> Mode {
        self.held_to_limit(mode).0
    }

    /// The mode held to the repo's limit, and whether the limit could be read. A limit that
    /// cannot be read must not lift itself: the mode is held to plan until the file is fixed.
    fn held_to_limit(&self, mode: Mode) -> (Mode, bool) {
        let (cap, readable) = self.cap_or_locked(mode != Mode::Plan);
        let allowed = Profile::of_mode(mode).capped_by(cap).mode();
        if readable && allowed != mode {
            self.warn(&format!("{mode} mode is above this repo's limit ({}); using {allowed}", self.team_file()));
        }
        (allowed, readable)
    }

    /// The repo's profile limit and whether it could be read; an unreadable one is the
    /// narrowest profile (warned about when `warn` is set).
    fn cap_or_locked(&self, warn: bool) -> (Option<Profile>, bool) {
        match Team::load_cap(self.engine.dir()) {
            Ok(cap) => (cap, true),
            Err(e) => {
                if warn {
                    self.warn(&format!("{e}; holding to plan mode until the limit can be read"));
                }
                (Some(Profile::Locked), false)
            }
        }
    }

    /// A warning on stderr: in -p mode stdout carries the answer alone.
    pub(super) fn warn(&self, text: &str) {
        self.console.err(&format!("  {}", crate::render::notice(Notice::NeedsYou, text, self.console.err_style())));
    }


    /// Pin the model a shared rule names for `prompt`, only while nothing is pinned by hand.
    /// True when it pinned (the caller puts the pin back after the turn).
    pub(super) fn apply_team_route(&mut self, prompt: &str) -> bool {
        if *self.engine.pin() != Pin::Auto {
            return false;
        }
        let Ok(team) = self.team() else { return false };
        let Some(pin) = team.pin_for(prompt).cloned() else { return false };
        self.console.err(&format!("  {}", self.console.err_style().dim(&format!("{}: asks for {pin} (your routing rules still apply)", self.team_file()))));
        self.engine.set_team_pin(pin);
        true
    }


    fn audit_path(&self) -> Option<std::path::PathBuf> {
        self.state_dir.as_deref().map(audit::path_in)
    }

    /// The log's entries for this project (the file is shared by every project).
    fn audit_entries(&self) -> Vec<audit_log::Entry> {
        let project = self.engine.dir().display().to_string();
        let mut all = self.audit_path().map(|p| audit::read(&p)).unwrap_or_default();
        all.retain(|e| e.project == project);
        all
    }

    /// Hold the mode a session starts in (`--mode`, else the saved preference)
    /// to the repo's limit, the same way a mode chosen later is.
    pub fn enforce_team_limit(&mut self) {
        let mode = self.engine.mode();
        let allowed = self.within_team_limit(mode);
        if allowed != mode {
            self.engine.set_mode(allowed);
        }
    }

    /// A mode picked by a key (not a command): held to the repo's limit, kept as the
    /// preference, and the mode that applies is returned.
    pub fn adopt_mode(&mut self, mode: Mode) -> Mode {
        let (held, readable) = self.held_to_limit(mode);
        self.mode_picked();
        if held == Mode::Plan && self.engine.mode() != Mode::Plan {
            self.before_plan = Some(self.engine.mode());
        }
        self.engine.set_mode(held);
        if readable || held == mode {
            self.remember_mode();
        }
        held
    }

    /// A turn that was abandoned (second Ctrl-C) still happened: say so in the log.
    pub(super) fn audit_aborted(&self, prompt: &str, elapsed: std::time::Duration) {
        let record = TurnRecord {
            prompt: prompt.to_string(),
            answer: String::new(),
            status: kael_session::domain::turn_status::TurnStatus::Cancelled,
            model: String::new(),
            route: None,
            usage: None,
            elapsed_ms: elapsed.as_millis() as u64,
            ended_ms: self.now(),
            tool_calls: 0,
            verdict: None,
        };
        self.audit_turn(&record, &Default::default(), "", self.engine.trial_facts_between_turns(), None);
    }

    pub(super) fn audit_event(&self, event: audit_log::Event) {
        if let Some(path) = self.audit_path() {
            let entry = audit_log::Entry { ts_ms: self.now(), project: self.engine.dir().display().to_string(), event };
            audit::append(&path, &entry);
        }
    }

    pub(super) fn audit_turn(&self, record: &TurnRecord, quality: &kael_shared::domain::acceptance::Quality, message: &str, trial: kael_shared::domain::trial::TrialFacts, route: Option<kael_shared::domain::route_note::RouteNote>) {
        if let Some(path) = self.audit_path() {
            audit::append(&path, &audit::turn_entry_with(self.now(), &self.engine.dir().display().to_string(), audit_log::Surface::Tui, record, quality.clone(), message, trial, route));
        }
    }

    pub(super) fn mark_turn_started(&self, prompt: &str) {
        if let Some(dir) = &self.state_dir {
            inflight::begin(dir, self.engine.dir(), prompt, self.now());
        }
    }

    pub(super) fn mark_turn_ended(&self) {
        if let Some(dir) = &self.state_dir {
            inflight::end(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::repl::session::tests::{rig, run, ANSWER};

    #[tokio::test]
    async fn profile_command_sets_the_mode_and_a_team_file_caps_it() {
        let mut r = rig("profile", ANSWER);
        run(&mut r, "/profile").await;
        let o = r.out.text();
        assert!(o.contains("━━ PROFILE ─") && o.contains("MOST TO LEAST RESTRICTIVE") && o.contains("▸ standard"), "{o}");
        std::fs::create_dir_all(r.dir.join(".jev")).unwrap();
        std::fs::write(r.dir.join(".jev/team.json"), r#"{"max_profile":"careful"}"#).unwrap();
        run(&mut r, "/profile trusted").await;
        assert_eq!(r.repl.engine.mode(), kael_approval::domain::mode::Mode::Ask);
        assert!(r.err.text().contains("above this repo's limit"), "{}", r.err.text());
        run(&mut r, "/mode auto").await;
        assert_eq!(r.repl.engine.mode(), kael_approval::domain::mode::Mode::Ask);
    }

    #[tokio::test]
    async fn an_unreadable_team_limit_holds_profile_and_keys_to_plan() {
        let mut r = rig("badteam", ANSWER);
        std::fs::create_dir_all(r.dir.join(".jev")).unwrap();
        std::fs::write(r.dir.join(".jev/team.json"), r#"{"max_profile":"careful",}"#).unwrap();
        run(&mut r, "/profile trusted").await;
        assert_eq!(r.repl.engine.mode(), kael_approval::domain::mode::Mode::Plan, "held to plan until the file is fixed");
        assert!(r.err.text().contains("fix it before changing the profile"), "{}", r.err.text());
        let seen = r.err.text().len();
        assert_eq!(r.repl.adopt_mode(kael_approval::domain::mode::Mode::Auto), kael_approval::domain::mode::Mode::Plan);
        let said = r.err.text()[seen..].to_string();
        assert!(said.matches("holding to plan mode").count() == 1 && !said.contains("above this repo's limit"), "one warning: {said}");
        std::fs::write(r.dir.join(".jev/team.json"), r#"{"routing":[{"contains":"x","pin":"nosuch:m"}],"max_profile":"careful"}"#).unwrap();
        assert_eq!(r.repl.adopt_mode(kael_approval::domain::mode::Mode::Auto), kael_approval::domain::mode::Mode::Ask);
    }

    #[tokio::test]
    async fn a_new_conversation_leaves_the_reopened_ones_mode_unless_the_person_picked_it_meanwhile() {
        use kael_approval::domain::mode::Mode;
        for (picked, then) in [(false, Mode::Auto), (true, Mode::Ask)] {
            let mut r = rig(&format!("chatmode-{picked}"), ANSWER);
            r.repl.engine.set_mode(Mode::Ask);
            r.repl.mode_before_chat = Some(Mode::Auto);
            let (before, mut copy) = (r.repl.before(), r.repl.beside());
            if picked {
                copy.adopt_mode(Mode::Ask);
            }
            r.repl.take_in(&before, copy);
            run(&mut r, "/new").await;
            assert_eq!(r.repl.engine.mode(), then, "picked during a turn: {picked}");
        }
    }

    #[tokio::test]
    async fn a_mode_picked_by_key_is_held_to_the_team_limit() {
        let mut r = rig("keymode", ANSWER);
        std::fs::create_dir_all(r.dir.join(".jev")).unwrap();
        std::fs::write(r.dir.join(".jev/team.json"), r#"{"max_profile":"careful"}"#).unwrap();
        let applied = r.repl.adopt_mode(kael_approval::domain::mode::Mode::Auto);
        assert_eq!(applied, kael_approval::domain::mode::Mode::Ask);
        assert_eq!(r.repl.engine.mode(), kael_approval::domain::mode::Mode::Ask);
    }

    fn state_in(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("jev-state-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn insight_commands_read_only_this_projects_entries() {
        let mut r = rig("scoped", ANSWER);
        let state = state_in("scoped");
        r.repl.state_dir = Some(state.clone());
        let entry = |project: &str, prompt: &str| kael_shared::domain::audit::Entry {
            ts_ms: 1000,
            project: project.into(),
            event: kael_shared::domain::audit::Event::Turn { model: "m".into(), outcome: kael_shared::domain::audit::Outcome::Answered, measurement: kael_shared::Measurement::Reported, elapsed_ms: 1, in_tokens: 1, out_tokens: 1, prompt: prompt.into(), cached_tokens: 0, context_tokens: 0, tool_calls: 0, verdict: None, quality: Default::default(), why: None, surface: kael_shared::domain::audit::Surface::Tui, trial: Default::default(), route: None },
        };
        let path = kael_turn::infrastructure::audit::path_in(&state);
        kael_turn::infrastructure::audit::append(&path, &entry("/somewhere/else", "other project prompt"));
        kael_turn::infrastructure::audit::append(&path, &entry(&r.dir.display().to_string(), "this project prompt"));
        run(&mut r, "/audit").await;
        let text = r.out.text();
        assert!(text.contains("this project prompt") && !text.contains("other project prompt"), "{text}");
    }

    #[tokio::test]
    async fn an_abandoned_turn_is_in_the_audit_log() {
        let mut r = rig("abandoned", ANSWER);
        let state = state_in("abandoned");
        r.repl.state_dir = Some(state.clone());
        r.repl.audit_aborted("long task", std::time::Duration::from_millis(1500));
        let entries = kael_turn::infrastructure::audit::read(&kael_turn::infrastructure::audit::path_in(&state));
        assert_eq!(entries.len(), 1);
        assert!(matches!(&entries[0].event, kael_shared::domain::audit::Event::Turn { outcome: kael_shared::domain::audit::Outcome::Cancelled, elapsed_ms: 1500, prompt, .. } if prompt == "long task"), "{entries:?}");
    }

    #[tokio::test]
    async fn the_crash_marker_names_the_prompt_not_the_waiting_notes() {
        let state = state_in("marker");
        let script = format!("cp '{}'/inflight-*.json seen.json; printf 'FIN:ok\\n'", state.display());
        let mut r = rig("marker", &script);
        r.repl.state_dir = Some(state.clone());
        r.repl.carry.push("summary of earlier work".into());
        run(&mut r, "my actual question").await;
        let seen = std::fs::read_to_string(r.dir.join("seen.json")).expect("the marker existed during the turn");
        assert!(seen.contains("my actual question") && !seen.contains("summary of earlier"), "{seen}");
    }

    fn plain() -> crate::render::look::Look {
        crate::render::look::Look::with(crate::render::Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn mode_sheet_marks_the_mode_and_fades_what_the_repo_forbids() {
        use kael_approval::domain::mode::Mode;
        use kael_approval::domain::profile::Profile;
        let text = super::mode_sheet(Mode::Edit, Some(Profile::Standard), 72, &plain());
        let expected = "\
━━ MODE ───────────────────────────── /mode · Shift-Tab: ask, plan, auto

  ask   asks before every edit and command
▸ edit  changes files freely, asks before some commands
  plan  plans only, changes nothing
  auto  above this repo's limit

/mode <name> switch   [shift+tab] cycle";
        assert_eq!(text, expected);
        let lk = crate::render::look::Look::with(crate::render::Style::on(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
        let painted = super::mode_sheet(Mode::Ask, None, 72, &lk);
        assert!(painted.contains("\x1b[38;2;226;174;76m  auto"), "auto is amber: {painted:?}");
    }

    #[test]
    fn profile_and_team_sheets_open_under_a_titled_rule() {
        use kael_approval::domain::profile::Profile;
        let text = super::profile_sheet(Profile::Careful, None, ".kael/team.json", 60, &plain());
        let expected = "\
━━ PROFILE ───────────────────────────────────── now careful

MOST TO LEAST RESTRICTIVE
  locked    reads and plans, changes nothing
▸ careful   asks before every edit and command
  standard  changes files freely, asks before some commands
  trusted   works alone, and skips what is too risky
┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
A profile sets the mode; .kael/team.json can cap it.

/profile <name> switch";
        assert_eq!(text, expected);
        let team = kael_turn::application::team_rules::Team::parse(r#"{"routing":[{"contains":"docs","pin":"codex"}],"max_profile":"standard"}"#).unwrap();
        let text = super::team_sheet(&team, ".kael/team.json", 60, &plain());
        let expected = "\
━━ TEAM ──────────────────────────────────── .kael/team.json

MAX PROFILE ────────────────────────────────────────────────
standard · changes files freely, asks before some commands

ROUTING ────────────────────────────────────────────────── 1
prompts containing \"docs\" go to codex";
        assert_eq!(text, expected);
    }

    #[tokio::test]
    async fn team_command_shows_the_rules() {
        let mut r = rig("team", ANSWER);
        run(&mut r, "/team").await;
        assert!(r.out.text().contains("No shared rules"), "{}", r.out.text());
        std::fs::create_dir_all(r.dir.join(".kael")).unwrap();
        std::fs::write(r.dir.join(".kael/team.json"), r#"{"routing":[{"contains":"docs","pin":"codex"}]}"#).unwrap();
        run(&mut r, "/team").await;
        assert!(r.out.text().contains("\"docs\" go to codex"), "{}", r.out.text());
    }

    #[tokio::test]
    async fn health_sums_up_the_turn_log() {
        let mut r = rig("health", ANSWER);
        run(&mut r, "/health").await;
        assert!(r.out.text().contains("No turns in the last 24 hours."), "{}", r.out.text());
        let log = r.dir.join("code-turns.jsonl");
        let now = kael_shared::infrastructure::jsonl_log::now_ms();
        std::fs::write(&log, format!("{{\"ts_ms\":{now},\"provider\":\"claude\",\"ok\":true,\"attempt\":1,\"wall_ms\":2000}}\n")).unwrap();
        r.repl.engine = r.repl.engine.with_turn_log(Some(log.to_string_lossy().into_owned()));
        run(&mut r, "/health").await;
        let text = r.out.text();
        assert!(text.contains("Last 24 hours · 1 turn · 0 failovers"), "{text}");
        assert!(text.contains("claude   1 attempt   1 ok  median 2s"), "{text}");
    }

    #[tokio::test]
    async fn insight_commands_are_calm_when_nothing_is_recorded() {
        let mut r = rig("insight", ANSWER);
        for line in ["/audit", "/history", "/bench", "/replay"] {
            run(&mut r, line).await;
        }
        let text = r.out.text();
        assert!(text.contains("audit log is empty") || text.contains("No usage history") || text.contains("No ranking"), "{text}");
    }
}
