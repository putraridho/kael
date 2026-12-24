//! `/agents`: this conversation's workers in one list, what needs the person first, under the
//! switch that lets Kael split big work across them. Pure: facts in, rows of text out. The
//! full screen draws it beside the selected worker's steps (`frontend_view::agent_screen`), and
//! everywhere else [`agents_text`] prints it.

use std::time::Instant;

use kael_orchestration::domain::worker_part::WorkerState;

use crate::app::screen_state::{Away, WorkerChip, WorkerView};
use crate::render::look::{self, Look, Role};
use crate::render::text::{elapsed_clock, human_duration, plural, worker_names};
use crate::render::width::pad_to_width;
use crate::render::{clean, display_width, truncate_to_width, wrap_to_width, Style};

/// What the switch is called on the screen.
pub const SWITCH: &str = "Split big tasks across workers";

/// The widest a worker's part gets in the list, so what it does now lines up beside it.
const TITLE_MAX: usize = 24;

/// The groups a worker can be in, in the order they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// It waits for the person's answer.
    NeedsYou,
    Working,
    /// It ended, and the planner has not started anything new since.
    Finished,
    /// Older work of this conversation, from the log.
    Earlier,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::NeedsYou, Group::Working, Group::Finished, Group::Earlier];

    pub fn title(self) -> &'static str {
        match self {
            Group::NeedsYou => "needs you",
            Group::Working => "working",
            Group::Finished => "finished",
            Group::Earlier => "earlier",
        }
    }
}

/// Work of this conversation that is over, from the log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Earlier {
    pub id: String,
    pub provider: String,
    pub model: String,
    /// The part of the plan it carried.
    pub part: String,
    pub ok: bool,
    /// Why it failed, in a word.
    pub why: Option<String>,
    pub wall_ms: u64,
    pub files: usize,
    /// `2h ago`.
    pub ago: String,
}

/// One worker in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Its whole id.
    pub id: String,
    /// What the screen calls it (`w1`).
    pub name: String,
    pub title: String,
    pub group: Group,
    glyph: &'static str,
    tone: Role,
    /// What it does now, or how it ended.
    pub says: String,
    /// Flush right: how long it has run, or when it ended.
    pub time: String,
    /// It takes messages and can be stopped.
    pub running: bool,
    who: String,
}

impl Row {
    fn of(w: &WorkerChip, name: String) -> Row {
        let state = w.status();
        let (group, glyph, tone, says) = match (&w.asks, state) {
            (Some(q), _) if w.running => (Group::NeedsYou, "?", Role::Decide, format!("asks · {} {}", q.tool, q.detail)),
            (_, WorkerState::Starting) => (Group::Working, "◌", Role::Faint, "starting".into()),
            (_, WorkerState::Running) if w.grilling => (Group::Working, "▶", Role::Ink, "its work is being grilled".into()),
            (_, WorkerState::Running) => (Group::Working, "▶", Role::Ink, crate::views::frontend_view::doing(w.activity.as_deref())),
            (_, WorkerState::Done) if w.collected => (Group::Finished, "✓", Role::Added, "done".into()),
            (_, WorkerState::Done) => (Group::Finished, "◆", Role::Decide, "done, waiting for the planner".into()),
            (_, WorkerState::Failed) => (Group::Finished, "✗", Role::Alert, w.failure.as_ref().map_or("failed".into(), |why| format!("failed: {why}"))),
            (_, WorkerState::Stopped) => (Group::Finished, "■", Role::Alert, "stopped".into()),
        };
        let away = matches!(w.away, Some(Away::Finished)).then_some(" · while you were away").unwrap_or_default();
        Row {
            id: w.id.clone(),
            name,
            title: clean(w.role()).trim().to_string(),
            group,
            glyph,
            tone,
            says: format!("{}{away}", one_line(&says)),
            time: if w.running { elapsed_clock(w.age_ms) } else { String::new() },
            running: w.running,
            who: format!("{} {}", w.provider, w.model).trim().to_string(),
        }
    }

    fn earlier(e: &Earlier, name: String) -> Row {
        let took = human_duration(e.wall_ms);
        let says = match (e.ok, &e.why) {
            (true, _) => format!("done in {took} · {}", plural(e.files, "file", "files")),
            (false, Some(why)) => format!("failed after {took}: {why}"),
            (false, None) => format!("failed after {took}"),
        };
        let who = format!("{} {}", e.provider, e.model).trim().to_string();
        Row {
            id: e.id.clone(),
            name,
            title: if e.part.is_empty() { who.clone() } else { clean(&e.part).trim().to_string() },
            group: Group::Earlier,
            glyph: if e.ok { "✓" } else { "✗" },
            tone: if e.ok { Role::Added } else { Role::Alert },
            says: one_line(&says),
            time: e.ago.clone(),
            running: false,
            who,
        }
    }

    /// Whether every word of `find` (lower case) is in what the row shows.
    fn has(&self, find: &str) -> bool {
        let hay = format!("{} {} {} {} {}", self.name, self.title, self.says, self.who, self.group.title()).to_lowercase();
        find.split_whitespace().all(|word| hay.contains(word))
    }
}

fn one_line(text: &str) -> String {
    clean(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The rows for `workers` (in the order the side panel has them) and the `earlier` work, newest
/// first: group by group, as they are listed.
pub fn rows(workers: &[WorkerChip], earlier: &[Earlier]) -> Vec<Row> {
    let earlier: Vec<&Earlier> = earlier.iter().filter(|e| !workers.iter().any(|w| w.id == e.id)).collect();
    let open = worker_names(workers.iter().map(|w| w.id.as_str()));
    let past = worker_names(earlier.iter().map(|e| e.id.as_str()));
    let mut out: Vec<Row> = workers.iter().zip(&open).map(|(w, name)| Row::of(w, name.clone())).collect();
    out.extend(earlier.iter().zip(past).map(|(e, name)| Row::earlier(e, if open.contains(&name) { e.id.clone() } else { name })));
    out.sort_by_key(|r| Group::ALL.iter().position(|g| *g == r.group));
    out
}

/// `3 working · 1 needs you`: the title's right side.
pub fn summary(rows: &[Row]) -> String {
    let count = |group| rows.iter().filter(|r| r.group == group).count();
    let (working, needs) = (count(Group::Working), count(Group::NeedsYou));
    let mut parts = Vec::new();
    if working > 0 {
        parts.push(format!("{working} working"));
    }
    if needs > 0 {
        parts.push(format!("{needs} need{} you", if needs == 1 { "s" } else { "" }));
    }
    if parts.is_empty() { "no workers running".into() } else { parts.join(" · ") }
}

/// What the cursor is on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum At {
    /// The switch above the list.
    #[default]
    Switch,
    /// The worker with this id.
    Worker(String),
}

/// The open screen: where the person is in it, and what was read for it.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub at: At,
    /// What `/` was asked to find, lower case; the list holds only the workers that match.
    pub find: String,
    /// `/` has the keys.
    pub finding: bool,
    /// The worker `s` was pressed on, and when: a second press soon after stops it.
    pub stop_asked: Option<(String, Instant)>,
    /// The selected worker's steps and question, as last read.
    pub peek: Option<WorkerView>,
    /// This conversation's earlier work, once it has been read.
    pub earlier: Option<Vec<Earlier>>,
}

impl State {
    /// Open on what needs the person first, else on what works, else on the switch.
    pub fn open(workers: &[WorkerChip]) -> State {
        let first = rows(workers, &[]).into_iter().next();
        State { at: first.map_or(At::Switch, |r| At::Worker(r.id)), ..State::default() }
    }

    /// The rows listed now.
    pub fn listed(&self, workers: &[WorkerChip]) -> Vec<Row> {
        let mut rows = rows(workers, self.earlier.as_deref().unwrap_or_default());
        rows.retain(|r| r.has(&self.find));
        rows
    }

    /// The selected worker's row; `None` on the switch, and when the worker is not listed.
    pub fn current<'a>(&self, rows: &'a [Row]) -> Option<&'a Row> {
        let At::Worker(id) = &self.at else { return None };
        rows.iter().find(|r| r.id == *id)
    }

    /// Go `by` places down (negative is up): the switch, then the workers. A worker that left
    /// the list counts as the first one.
    pub fn step(&mut self, rows: &[Row], by: isize) {
        let now = match &self.at {
            At::Switch => 0,
            At::Worker(id) => rows.iter().position(|r| r.id == *id).map_or(1.min(rows.len()), |i| i + 1),
        };
        let to = now.saturating_add_signed(by).min(rows.len());
        self.at = to.checked_sub(1).map_or(At::Switch, |i| At::Worker(rows[i].id.clone()));
    }

    /// Keep the cursor on something listed after what is found changed.
    pub fn settle(&mut self, rows: &[Row]) {
        if self.at != At::Switch && self.current(rows).is_none() {
            self.at = rows.first().map_or(At::Switch, |r| At::Worker(r.id.clone()));
        }
    }
}

/// The switch's row: `▸ Split big tasks across workers ── on`.
fn switch_row(on: bool, selected: bool, width: usize, lk: &Look) -> String {
    let label = if selected { lk.strong(SWITCH) } else { lk.secondary(SWITCH) };
    let state = if on { lk.added("● on") } else { lk.faint("○ off") };
    let left = format!("{}{label}", look::marker(selected));
    let gap = width.saturating_sub(display_width(&left) + display_width(&state));
    truncate_to_width(&format!("{left}{}{state}", " ".repeat(gap.max(1))), width)
}

/// How wide the name and the title columns of `rows` are in a list `width` wide.
fn columns(rows: &[Row], width: usize) -> (usize, usize) {
    let name = rows.iter().map(|r| display_width(&r.name)).max().unwrap_or(0);
    let title = rows.iter().map(|r| display_width(&r.title)).max().unwrap_or(0);
    (name, title.min(TITLE_MAX).min((width / 2).max(8)))
}

/// `▸ ▶ w2  settings page    Editing src/settings.tsx    2:16`.
fn worker_row(r: &Row, selected: bool, (name_w, title_w): (usize, usize), width: usize, lk: &Look) -> String {
    let title = pad_to_width(&truncate_to_width(&r.title, title_w), title_w);
    let title = if selected { lk.strong(&title) } else { lk.secondary(&title) };
    let left = format!("{}{} {}  {title}", look::marker(selected), lk.paint(r.tone, r.glyph), if selected { lk.strong(&pad_to_width(&r.name, name_w)) } else { lk.ink(&pad_to_width(&r.name, name_w)) });
    let time_w = display_width(&r.time);
    let room = width.saturating_sub(display_width(&left) + time_w + 4);
    let says = truncate_to_width(&r.says, room);
    let says = if r.time.is_empty() { says } else { pad_to_width(&says, room) };
    let says = lk.paint(if r.group == Group::NeedsYou { Role::Decide } else { Role::Faint }, &says);
    let time = if r.time.is_empty() { String::new() } else { format!("  {}", lk.faint(&r.time)) };
    truncate_to_width(&format!("{left}  {says}{time}"), width)
}

/// What the list says while it holds no worker.
fn nobody(on: bool, finding: bool, width: usize, lk: &Look) -> Vec<String> {
    let text = match (finding, on) {
        (true, _) => "Nothing matches.",
        (_, true) => "No workers yet. Ask for something with several parts, like \"fix the importer, write its docs and test both\", and they show up here.",
        (_, false) => "No workers yet, and Kael won't start any by itself while the switch is off.",
    };
    wrap_to_width(text, width.saturating_sub(2).max(10)).iter().map(|l| format!("  {}", lk.faint(l))).collect()
}

/// How many rows [`list_rows`] needs to show everything.
pub fn list_height(rows: &[Row], state: &State) -> usize {
    let groups = Group::ALL.iter().filter(|g| rows.iter().any(|r| r.group == **g)).count();
    let find = if state.finding || !state.find.is_empty() { 2 } else { 0 };
    1 + find + if rows.is_empty() { 4 } else { groups * 2 + rows.len() }
}

/// The list in exactly `height` rows: the switch, what is being found, then the workers group by
/// group. The switch stays, and the workers scroll so that the selected one shows.
pub fn list_rows(rows: &[Row], state: &State, on: bool, width: usize, height: usize, lk: &Look) -> Vec<String> {
    let mut out = vec![switch_row(on, state.at == At::Switch, width, lk)];
    if state.finding || !state.find.is_empty() {
        out.push(String::new());
        out.push(look::input_line("/", &clean(&state.find), "find a worker", width, state.finding, lk)[0].clone());
    }
    let cols = columns(rows, width);
    let (mut lines, mut selected) = (Vec::new(), 0);
    for group in Group::ALL {
        let members: Vec<&Row> = rows.iter().filter(|r| r.group == group).collect();
        if members.is_empty() {
            continue;
        }
        lines.push(String::new());
        lines.push(look::section(group.title(), &members.len().to_string(), width, lk));
        for r in members {
            let here = matches!(&state.at, At::Worker(id) if *id == r.id);
            if here {
                selected = lines.len();
            }
            lines.push(worker_row(r, here, cols, width, lk));
        }
    }
    if rows.is_empty() {
        lines.push(String::new());
        lines.extend(nobody(on, !state.find.is_empty(), width, lk));
    }
    let room = height.saturating_sub(out.len());
    let from = if selected < room { 0 } else { (selected + 1 - room + (room / 3)).min(lines.len().saturating_sub(room)) };
    out.extend(lines.into_iter().skip(from).take(room));
    out.resize(height, String::new());
    out
}

/// When Kael starts workers by itself, for the switch's words.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TeamRule {
    /// The score from which a message counts as work in several parts.
    pub cutoff: f64,
    /// Only work that is hard enough for a top model.
    pub top_only: bool,
    /// The model that would plan now.
    pub planner: Option<String>,
}

/// What the switch does, beside the list while the cursor is on it.
pub fn switch_rows(on: bool, rule: Option<&TeamRule>, width: usize, lk: &Look) -> Vec<String> {
    let mut out = vec![look::titled(&lk.strong(if on { "Workers are on" } else { "Workers are off" }), "", look::Line::SECTION, width, lk), String::new()];
    let mut say = |text: &str, role: Role| {
        out.extend(wrap_to_width(text, width.max(10)).iter().map(|l| lk.paint(role, l)));
        out.push(String::new());
    };
    if on {
        say("When a hard task has several independent parts, a planner hands each part to a worker, and they work at the same time.", Role::Ink);
        say("Each worker has its own copy of the project. Work that passes your tests is merged. The planner reviews the rest.", Role::Secondary);
        say("Everything else goes to one model, as usual.", Role::Secondary);
    } else {
        say("Every message goes to one model.", Role::Ink);
        say("Workers that already run go on.", Role::Secondary);
    }
    say("\"orchestrate this\" in a message always asks for workers, and \"no workers\" refuses them.", Role::Secondary);
    say("Your choice is kept for the next session.", Role::Faint);
    if let Some(rule) = rule.filter(|_| on) {
        let which = if rule.top_only { "Only work routed to a top model is split" } else { "Work for an everyday model is split too" };
        say(&format!("{which}, from a score of {:.2} (KAEL_ORCH_TRIGGER_P).", rule.cutoff), Role::Faint);
        if let Some(planner) = &rule.planner {
            say(&format!("The planner is a top model, like {planner}."), Role::Faint);
        }
    }
    out.pop();
    out.into_iter().map(|l| truncate_to_width(&l, width)).collect()
}

/// The keys that do something where the cursor is, as many as fit in `width`: moving and finding
/// give way first, and the way out never does.
pub fn keys_row(state: &State, rows: &[Row], on: bool, width: usize, lk: &Look) -> String {
    let mut keys: Vec<(&str, &str)> = Vec::new();
    if state.finding {
        return look::keys(&[("⏎", "keep"), ("esc", "clear")], width, lk);
    }
    match (&state.at, state.current(rows)) {
        (At::Switch, _) => keys.push(("⏎", if on { "turn off" } else { "turn on" })),
        (_, Some(r)) => {
            if r.group == Group::NeedsYou {
                keys.extend([("y", "allow"), ("n", "refuse")]);
            }
            keys.push(("⏎", if r.running { "open and message" } else { "open" }));
            if r.running {
                keys.push(("s", "stop"));
            }
        }
        _ => {}
    }
    keys.push(("esc", if state.find.is_empty() { "close" } else { "show all" }));
    if !rows.is_empty() || !state.find.is_empty() {
        for extra in [("↑↓", "move"), ("/", "find")] {
            let mut more = keys.clone();
            more.insert(more.len() - 1, extra);
            if more.iter().map(|(k, does)| display_width(k) + display_width(does) + 6).sum::<usize>() <= width + 3 {
                keys = more;
            }
        }
    }
    look::keys(&keys, width, lk)
}

/// `/agents` printed: the same list without a cursor, and the lines to type.
pub fn agents_text(workers: &[WorkerChip], earlier: &[Earlier], on: bool, width: usize, style: Style) -> String {
    let lk = Look::new(style);
    let width = crate::views::agent_render::clamp_width(width);
    let rows = rows(workers, earlier);
    let cols = columns(&rows, width);
    let mut out = vec![look::menu_top("agents", &summary(&rows), width, &lk), String::new(), switch_row(on, false, width, &lk)];
    for group in Group::ALL {
        let members: Vec<&Row> = rows.iter().filter(|r| r.group == group).collect();
        if !members.is_empty() {
            out.push(String::new());
            out.push(look::section(group.title(), &members.len().to_string(), width, &lk));
            out.extend(members.iter().map(|r| worker_row(r, false, cols, width, &lk)));
        }
    }
    if rows.is_empty() {
        out.push(String::new());
        out.extend(nobody(on, false, width, &lk));
    }
    for shared in crate::views::team::shared_files(workers) {
        out.push(lk.decide(&format!("  {} both changed {}", shared.workers.join(" and "), shared.path)));
    }
    out.push(String::new());
    let watch = rows.first().map(|r| format!("/agents {}", r.name));
    let mut typed: Vec<(&str, &str)> = watch.iter().map(|line| (line.as_str(), "shows what it did")).collect();
    typed.push(if on { ("/agents off", "stops splitting tasks") } else { ("/agents on", "splits big tasks again") });
    out.push(look::keys(&typed, width, &lk));
    out.iter().map(|l| truncate_to_width(l, width).trim_end().to_string()).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests;
