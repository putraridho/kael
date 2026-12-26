//! How a message's work is run: by one model, by a planner and its workers, or by a swarm of
//! them, and whether another worker grills what they make before it merges.
//!
//! The person's words win ("swarm this", "no grilling"); without any, Jev's answers decide:
//! whether the work splits is the orchestration gate's, how wide it splits and how risky it is
//! are read here. Pure, so each rule is a unit test.

use kael_judgment::domain::orchestration::Orchestration;
use kael_orchestration::domain::grilling::GrillMode;
use kael_orchestration::domain::orchestration_gate::{SWARM_HOW, TEAM_PLANNER_NOTE};
use kael_routing::domain::prompt_route::TeamAsk;

/// What to do with work Jev finds risky, when the message says nothing (`/settings grilling`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Grilling {
    /// Ask the person, once for each such message.
    #[default]
    Ask,
    Always,
    Never,
}

impl Grilling {
    pub const ALL: [Self; 3] = [Self::Ask, Self::Always, Self::Never];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Always => "always",
            Self::Never => "never",
        }
    }

    /// The setting's word, whatever its case; `None` for any other.
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|g| g.as_str().eq_ignore_ascii_case(word.trim()))
    }
}

/// What a message says about the team that works on it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TeamWords {
    pub swarm: bool,
    pub ask: TeamAsk,
}

impl TeamWords {
    pub fn read(message: &str) -> Self {
        let ask = TeamAsk::read(message);
        Self { swarm: ask.swarm == Some(true), ask }
    }

    /// The message that has a planner collect finished work.
    pub fn collecting(self) -> Self {
        Self { swarm: true, ..self }
    }

    /// Whether the person asks for more than one agent.
    pub fn agents(&self) -> bool {
        self.ask.agents == Some(true)
    }

    /// Whether the person asks for workers, so Jev's word on whether to split does not count.
    /// Talk of agents is no command, so it asks only while Kael may start workers by itself
    /// (`by_itself`, `/agents on`).
    pub fn wants_team(&self, by_itself: bool) -> bool {
        self.swarm || self.ask.orchestrate == Some(true) || ((self.ask.grill == Some(true) || (self.agents() && by_itself)) && !self.refuses_team())
    }

    /// Whether the person asks for one model to do it.
    pub fn refuses_team(&self) -> bool {
        !self.swarm && self.ask.orchestrate != Some(true) && (self.ask.orchestrate == Some(false) || self.ask.agents == Some(false))
    }
}

/// How many workers a planner is told to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    /// As many as the parts of the work need.
    Parts,
    /// A swarm: as many small pieces as it can be cut into.
    Swarm,
}

/// How wide a team works. Jev picks a swarm only for work it is very sure is many small pieces,
/// and never while every plan is nearly used up (`plans_low`).
pub fn width(words: &TeamWords, judged: Option<&Orchestration>, plans_low: bool) -> Width {
    let picked = words.ask.orchestrate != Some(true) && !words.agents() && words.ask.swarm != Some(false) && !plans_low && judged.is_some_and(Orchestration::wants_swarm);
    if words.swarm || picked { Width::Swarm } else { Width::Parts }
}

/// Whether the work is grilled, and on whose word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrillPick {
    Off,
    Asked,
    /// Jev finds it risky, and the person said to always grill such work.
    Always,
    /// Jev finds it risky: the person is asked.
    Ask,
}

/// Whether a team's work is grilled. `can_ask`: somebody sees the question; where nobody does,
/// risky work merges on its tests and the planner's review, as it does without grilling.
pub fn grill(words: &TeamWords, judged: Option<&Orchestration>, setting: Grilling, can_ask: bool) -> GrillPick {
    match words.ask.grill {
        Some(true) => return GrillPick::Asked,
        Some(false) => return GrillPick::Off,
        None => {}
    }
    match setting {
        _ if !judged.is_some_and(Orchestration::risky) => GrillPick::Off,
        Grilling::Always => GrillPick::Always,
        Grilling::Ask if can_ask => GrillPick::Ask,
        Grilling::Ask | Grilling::Never => GrillPick::Off,
    }
}

impl GrillPick {
    /// The pick behind work that was handed out as `mode` says.
    pub fn of(mode: &GrillMode) -> Self {
        match mode {
            GrillMode::Off => Self::Off,
            GrillMode::On => Self::Asked,
            GrillMode::Ask(_) => Self::Ask,
        }
    }

    /// What the workers' server is told; `key` names the question this turn asks.
    pub fn mode(self, key: &str) -> GrillMode {
        match self {
            Self::Off => GrillMode::Off,
            Self::Asked | Self::Always => GrillMode::On,
            Self::Ask => GrillMode::Ask(key.into()),
        }
    }
}

/// The question whether to grill a message's work, for the person.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrillQuestion {
    /// The conversation whose workers wait for the answer, and the key it is kept under.
    pub conversation: String,
    pub key: String,
    /// What those workers work on.
    pub parts: Vec<String>,
}

/// What the person reads when risky work is grilled on their "always".
pub const GRILLED_WITHOUT_ASKING: &str = "This job looks risky, so another worker grills it before it merges (/settings grilling).";

const LOW: &str = "-low";

impl GrillQuestion {
    /// The key of the question about the message sent at `asked_ms`: the same for every model
    /// that takes the message up, so it is asked once.
    pub fn key_of(asked_ms: u64, plans_low: bool) -> String {
        format!("g{asked_ms}{}", if plans_low { LOW } else { "" })
    }

    /// Every plan is nearly used up, and grilling uses more of them.
    pub fn plans_low(&self) -> bool {
        self.key.ends_with(LOW)
    }
}

/// Whether a tool call's row is the planner handing work to a worker, as each CLI writes it:
/// `mcp__kael__delegate …`, `delegate …`, or Antigravity's `call_mcp_tool kael delegate …`.
pub fn hands_out(row: &str) -> bool {
    let words: Vec<&str> = row.split_whitespace().take(3).collect();
    words.first().is_some_and(|name| name.ends_with("delegate")) || words == ["call_mcp_tool", "kael", "delegate"]
}

/// What a turn did with work that was to be grilled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Made {
    /// It handed work to a worker, or collects what workers made.
    pub with_workers: bool,
    /// The planner's own tool calls changed a file.
    pub edited: bool,
    /// Files are different after the turn, whoever changed them.
    pub changed: bool,
}

/// What the person is told when files of work that was to be grilled, or that they were asked
/// about, were changed by the planner itself: only what workers make is grilled.
pub fn ungrilled(pick: GrillPick, made: Made) -> Option<&'static str> {
    if pick == GrillPick::Off || !(made.edited || (made.changed && !made.with_workers)) {
        return None;
    }
    Some(match pick {
        _ if made.with_workers => "The planner changed some files itself, and only what workers change is grilled. Say \"grill this\" to have another model look at them.",
        GrillPick::Ask => "This job looked risky, but it was not grilled: one model made the changes itself. Say \"grill this\" to have another one look at them.",
        _ => "This was not grilled: one model made the changes itself, without a worker. Say \"grill this\" to have another one look at them.",
    })
}

const SWARM_ASKED: &str = "[swarm] The user asked for a swarm: fan this out as wide as the work allows.";
const SWARM_PICKED: &str = "[swarm] This is many small pieces that can be worked on at the same time: fan it out as wide as the work allows.";
const TEAM_ASKED: &str = "[orchestrate] The user asked for workers on this: hand the parts out with the `delegate` tool (MCP server `kael`), \
independent ones at the same time, rather than doing them all yourself. Each worker needs a complete, self-contained brief.";
const GRILLED: &str = "[grill] Kael has another worker look for what is wrong with each editing worker's changes, and has them fixed, before they merge";
const GRILL_HOW: &str = "Only what workers change is grilled, so hand the edits out with `delegate`, one piece if it does not split, instead of making \
them yourself. Do not pass `review: true` or start a worker to review another's work: that is done.";
const GRILL_HOW_WITH_AGENTS: &str = "Only what workers change is grilled, so hand the edits out with `delegate` instead of making them yourself. Do not pass \
`review: true`. A check that the user asked for still runs, once the grilled work is in; add no other.";
const GRILL_WHAT_IS_THERE: &str = "If the user means changes that are already in their folder, no worker made them, so they are not grilled: \
have a `read_only` worker look for what is wrong with them, and fix what it finds. Not every worker sees them by itself, \
so put the diff in its brief, or where to find it when it is long.";

const RISKY_ALONE: &str = "[grill] This work looks risky, and in auto mode nobody is there to say whether another worker should grill it, so each \
editing worker's changes come to you for review instead of merging on their own. Read each diff as somebody who wants to find what is wrong with it, \
have what you find fixed, and only then merge it. Hand the edits out with `delegate`, one piece if it does not split, instead of making them yourself.";

/// What goes in front of the planner's prompt; `None` when the tool says all it needs. `alone`: the
/// person is in auto mode, where they are asked nothing.
pub fn planner_note(width: Width, words: &TeamWords, pick: GrillPick, alone: bool) -> Option<String> {
    let mut notes: Vec<String> = Vec::new();
    match width {
        Width::Swarm => notes.push(format!("{} {SWARM_HOW}", if words.swarm { SWARM_ASKED } else { SWARM_PICKED })),
        Width::Parts if words.agents() => notes.push(TEAM_PLANNER_NOTE.into()),
        Width::Parts if words.ask.orchestrate == Some(true) => notes.push(TEAM_ASKED.into()),
        Width::Parts => {}
    }
    let how = if words.agents() { GRILL_HOW_WITH_AGENTS } else { GRILL_HOW };
    match pick {
        GrillPick::Off => {}
        GrillPick::Ask if alone => notes.push(RISKY_ALONE.into()),
        GrillPick::Ask => notes.push(format!("{GRILLED}, if the user wants that: Kael asks them, so do not. {how}")),
        GrillPick::Asked | GrillPick::Always => {
            let already = if pick == GrillPick::Asked { format!(" {GRILL_WHAT_IS_THERE}") } else { String::new() };
            notes.push(format!("{GRILLED}. {how}{already}"));
        }
    }
    (!notes.is_empty()).then(|| notes.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judged(swarm: f64, risky: f64) -> Orchestration {
        Orchestration::new(0.9, 0.1).with_team(Some(swarm), Some(risky))
    }

    fn words(message: &str) -> TeamWords {
        TeamWords::read(message)
    }

    #[test]
    fn jev_picks_a_swarm_only_when_very_sure_and_the_plans_have_room() {
        let plain = words("port every handler to the new router");
        assert_eq!(width(&plain, Some(&judged(0.95, 0.1)), false), Width::Swarm);
        assert_eq!(width(&plain, Some(&judged(0.8, 0.1)), false), Width::Parts);
        assert_eq!(width(&plain, Some(&judged(0.95, 0.1)), true), Width::Parts, "plans nearly used up");
        assert_eq!(width(&plain, None, false), Width::Parts);
    }

    #[test]
    fn words_win_over_jev_on_how_wide() {
        let wide = judged(0.95, 0.1);
        assert_eq!(width(&words("swarm this"), None, true), Width::Swarm, "asked for, so also with low plans");
        assert_eq!(width(&words("orchestrate this"), Some(&wide), false), Width::Parts);
        assert_eq!(width(&words("port every handler, no swarm"), Some(&wide), false), Width::Parts);
        assert_eq!(width(&words("port every handler and grill it"), Some(&wide), false), Width::Swarm, "how wide is still Jev's");
    }

    #[test]
    fn words_ask_for_a_team_or_refuse_one() {
        for yes in ["swarm this", "orchestrate this", "move the login check and grill it"] {
            assert!(words(yes).wants_team(false) && !words(yes).refuses_team(), "{yes}");
        }
        for no in ["rename it, no orchestration", "do this without orchestration"] {
            assert!(words(no).refuses_team() && !words(no).wants_team(true), "{no}");
        }
        assert!(!words("rename the field everywhere, no swarm").wants_team(true), "a refused swarm starts none");
        assert!(!words("rename it, no orchestration, but grill it").wants_team(true), "nobody is there to grill it");
        let plain = words("add a grill menu page and fix the orchestrate function");
        assert!(!plain.wants_team(true) && !plain.refuses_team());
    }

    #[test]
    fn asking_for_agents_asks_for_a_team_while_kael_may_start_one() {
        let two = words("do it with 2 agents, one checks the other");
        assert!(two.agents() && two.wants_team(true) && !two.refuses_team());
        assert!(!two.wants_team(false), "/agents off is kept");
        assert_eq!(width(&two, Some(&judged(0.95, 0.1)), false), Width::Parts, "as many as were asked for");
        assert!(words("orchestrate this with 2 agents").wants_team(false), "a command holds with /agents off");
        assert_eq!(width(&words("swarm it with 3 agents"), None, false), Width::Swarm);
        for no in ["fix it, don't use subagents", "rename the field without multiple agents", "do it with 2 agents, no orchestration"] {
            assert!(words(no).refuses_team() && !words(no).wants_team(true), "{no}");
        }
        assert!(words("orchestrate this, no subagents of your own").wants_team(false));
    }

    #[test]
    fn a_team_keeps_its_own_check_beside_grilling() {
        let two = words("do it with 2 agents, a separate agent checks it");
        let note = planner_note(Width::Parts, &two, GrillPick::Always, false).unwrap();
        assert!(note.starts_with("[team]") && note.contains("[grill]") && note.contains("still runs"), "{note}");
        assert!(!note.contains("start a worker to review"), "{note}");
    }

    #[test]
    fn risky_work_asks_unless_the_setting_or_the_message_says() {
        let (plain, risky, safe) = (words("move the login check"), judged(0.1, 0.9), judged(0.1, 0.2));
        assert_eq!(grill(&plain, Some(&risky), Grilling::Ask, true), GrillPick::Ask);
        assert_eq!(grill(&plain, Some(&risky), Grilling::Ask, false), GrillPick::Off, "nobody sees the question");
        assert_eq!(grill(&plain, Some(&risky), Grilling::Always, false), GrillPick::Always);
        assert_eq!(grill(&plain, Some(&risky), Grilling::Never, true), GrillPick::Off);
        for setting in Grilling::ALL {
            assert_eq!(grill(&plain, Some(&safe), setting, true), GrillPick::Off, "{setting:?}");
            assert_eq!(grill(&plain, None, setting, true), GrillPick::Off, "{setting:?}");
            assert_eq!(grill(&words("grill this"), Some(&safe), setting, true), GrillPick::Asked, "{setting:?}");
            assert_eq!(grill(&words("move the login check, no grilling"), Some(&risky), setting, true), GrillPick::Off, "{setting:?}");
        }
    }

    #[test]
    fn work_the_planner_did_itself_is_said_not_to_be_grilled() {
        let made = |with_workers, edited, changed| Made { with_workers, edited, changed };
        for pick in [GrillPick::Ask, GrillPick::Asked, GrillPick::Always] {
            assert!(ungrilled(pick, made(false, true, true)).unwrap().contains("grill this"), "{pick:?}");
            assert!(ungrilled(pick, made(false, false, true)).is_some(), "a CLI that does not report its edits: {pick:?}");
            assert_eq!(ungrilled(pick, made(true, false, true)), None, "the workers' own changes: {pick:?}");
            assert_eq!(ungrilled(pick, made(false, false, false)), None, "{pick:?}");
            assert!(ungrilled(pick, made(true, true, true)).unwrap().contains("some files itself"), "{pick:?}");
        }
        assert_eq!(ungrilled(GrillPick::Off, made(false, true, true)), None);
    }

    #[test]
    fn handing_out_is_seen_however_a_cli_writes_it() {
        for row in ["mcp__kael__delegate add paging", "delegate add paging", "kael.delegate", "call_mcp_tool kael delegate {}"] {
            assert!(hands_out(row), "{row}");
        }
        for row in ["Bash ./delegate", "call_mcp_tool docs delegate", "mcp__kael__wait", "Edit delegate.rs", ""] {
            assert!(!hands_out(row), "{row}");
        }
    }

    #[test]
    fn a_question_carries_whether_the_plans_are_low() {
        for low in [true, false] {
            assert_eq!(GrillQuestion { key: GrillQuestion::key_of(12, low), ..Default::default() }.plans_low(), low);
        }
    }

    #[test]
    fn the_setting_reads_its_own_words() {
        for g in Grilling::ALL {
            assert_eq!(Grilling::parse(&g.as_str().to_uppercase()), Some(g));
        }
        assert_eq!(Grilling::parse("sometimes"), None);
        assert_eq!(Grilling::default(), Grilling::Ask);
    }

    #[test]
    fn the_planner_is_told_only_what_applies() {
        let plain = words("port every handler");
        assert_eq!(planner_note(Width::Parts, &plain, GrillPick::Off, false), None);
        let swarm = planner_note(Width::Swarm, &plain, GrillPick::Off, false).unwrap();
        assert!(swarm.contains("[swarm]") && swarm.contains("messaging: true") && !swarm.contains("The user asked"), "{swarm}");
        assert!(planner_note(Width::Swarm, &words("swarm this"), GrillPick::Off, false).unwrap().contains("The user asked for a swarm"));
        let both = planner_note(Width::Parts, &words("orchestrate this"), GrillPick::Asked, false).unwrap();
        assert!(both.contains("[orchestrate]") && both.contains("[grill]") && both.contains("already in their folder"), "{both}");
        let asking = planner_note(Width::Parts, &plain, GrillPick::Ask, false).unwrap();
        assert!(asking.contains("if the user wants that") && !asking.contains("already in their folder"), "{asking}");
    }
}
