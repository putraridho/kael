//! What every `kael party` screen is built from: a frame of exactly as many rows as the terminal
//! has, the header and footer bars, the question card, dialogs over a dimmed screen, and the
//! painter that writes only the rows that changed.

use std::io::Write;

use super::party::{Drawer, OpenQuestion};
use crate::input::editor::Editor;
use crate::render::look::{self, Look, Role};
use crate::render::motion::{Edge, Reveal};
use crate::render::width::{char_width, clean, display_width, spread, truncate_to_width};
use crate::render::{strip_ansi, wrap_to_width, ColorDepth};

pub(super) const MIN_COLS: usize = 40;
pub(super) const MIN_ROWS: usize = 10;
/// Under this many rows, or [`ROOMY_COLS`], a screen drops its rules and blank rows.
pub(super) const ROOMY_ROWS: usize = 14;
pub(super) const ROOMY_COLS: usize = 56;

/// One screen: its rows from the top, and where the cursor stands (row, column) when it shows.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Frame {
    pub rows: Vec<String>,
    pub cursor: Option<(usize, usize)>,
}

impl Frame {
    /// Exactly `height` rows: a row too many would scroll the header off the screen.
    pub fn fit(mut self, height: usize) -> Self {
        self.rows.resize(height, String::new());
        self
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        self.rows.join("\n")
    }
}

pub(super) fn too_small(width: usize, height: usize) -> Option<Frame> {
    (width < MIN_COLS || height < MIN_ROWS).then(|| {
        let said = format!("Too small: need {MIN_COLS}×{MIN_ROWS}");
        Frame { rows: vec![truncate_to_width(&said, width), truncate_to_width("Ctrl-C leaves", width)], cursor: None }.fit(height)
    })
}

/// Writes frames, each time only the rows that differ from what the terminal shows.
#[derive(Default)]
pub(super) struct Painter {
    shown: Option<(Frame, (usize, usize))>,
}

impl Painter {
    pub fn paint(&mut self, out: &mut impl Write, frame: Frame, size: (usize, usize)) {
        let before = self.shown.take().filter(|(_, at)| *at == size).map(|(f, _)| f);
        if before.as_ref() == Some(&frame) {
            self.shown = Some((frame, size));
            return;
        }
        let mut bytes = String::from("\x1b[?2026h\x1b[?25l");
        if before.is_none() {
            bytes.push_str("\x1b[0m\x1b[2J");
        }
        for (i, row) in frame.rows.iter().enumerate() {
            if before.as_ref().and_then(|f| f.rows.get(i)) != Some(row) {
                bytes.push_str(&format!("\x1b[{};1H\x1b[0m\x1b[2K{row}", i + 1));
            }
        }
        if let Some((row, col)) = frame.cursor {
            bytes.push_str(&format!("\x1b[{};{}H\x1b[?25h", row + 1, col + 1));
        }
        bytes.push_str("\x1b[?2026l");
        let _ = out.write_all(bytes.as_bytes());
        let _ = out.flush();
        self.shown = Some((frame, size));
    }
}

/// `path` with the home folder written as `~`.
pub(super) fn tilde(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let path = clean(path);
    match path.strip_prefix(home.as_str()).filter(|rest| !home.is_empty() && (rest.is_empty() || rest.starts_with('/'))) {
        Some(rest) => format!("~{rest}"),
        None => path.into_owned(),
    }
}

fn key_hint(key: &str, label: &str, lk: &Look) -> String {
    let cap = if lk.style.enabled && lk.depth != ColorDepth::Ansi16 { lk.on_raised(&lk.ink(&format!(" {key} "))) } else { lk.strong(key) };
    format!("{cap} {}", lk.faint(label))
}

/// A key hint for the footer. The higher `spare`, the sooner it is left out for want of room.
#[cfg(test)]
pub(super) struct Hint<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub spare: u8,
}

#[cfg(test)]
pub(super) fn hint<'a>(key: &'a str, label: &'a str, spare: u8) -> Hint<'a> {
    Hint { key, label, spare }
}

/// The bottom bar: whole hints only, `last` (the way out) always shown at the right edge.
#[cfg(test)]
pub(super) fn footer(hints: &[Hint<'_>], last: (&str, &str), width: usize, lk: &Look) -> String {
    let right = key_hint(last.0, last.1, lk);
    let mut kept: Vec<&Hint<'_>> = hints.iter().collect();
    loop {
        let left = kept.iter().map(|h| key_hint(h.key, h.label, lk)).collect::<Vec<_>>().join("  ");
        if kept.is_empty() || display_width(&left) + display_width(&right) + 2 <= width {
            return lk.band(&spread(&left, &right, width), width, lk.palette.panel);
        }
        let worst = kept.iter().enumerate().max_by_key(|(i, h)| (h.spare, *i)).map_or(0, |(i, _)| i);
        kept.remove(worst);
    }
}

/// `rows` inside a rounded border of `role`, every row `width` wide on the panel colour.
pub(super) fn boxed(rows: &[String], width: usize, role: Role, lk: &Look) -> Vec<String> {
    let inner = width.saturating_sub(4);
    let bar = lk.paint(role, "│");
    let edge = |l: &str, r: &str| lk.paint(role, &format!("{l}{}{r}", look::rule(width.saturating_sub(2))));
    let mut out = vec![edge("╭", "╮")];
    for row in rows {
        let row = truncate_to_width(row, inner);
        let pad = " ".repeat(inner.saturating_sub(display_width(&row)));
        out.push(format!("{bar}{}{bar}", lk.on_panel(&format!(" {row}{pad} "))));
    }
    out.push(edge("╰", "╯"));
    out
}

pub(super) fn is_permission(q: &OpenQuestion) -> bool {
    q.choices.iter().any(|c| c == "allow") && q.choices.iter().any(|c| c == "deny")
}

fn choice_label(choice: &str, permission: bool) -> String {
    match choice {
        "allow" if permission => "Allow once".into(),
        "always" if permission => "Always allow".into(),
        "deny" if permission => "Deny".into(),
        other => clean(other).into_owned(),
    }
}

/// The amber card of an open question. `rows` is the most it may take. With `answers` it offers
/// the number keys, without them it only says what is asked.
pub(super) fn question_card(q: &OpenQuestion, waiting: usize, answers: bool, width: usize, rows: usize, lk: &Look) -> Vec<String> {
    let inner = width.saturating_sub(4).max(16);
    let permission = is_permission(q);
    let kind = if permission { "Permission needed" } else { "Question" };
    let title = lk.decide(&format!("● {kind} · {}", clean(&q.ask).replace('\n', " ")));
    let more = if waiting > 1 { lk.faint(&format!("1 of {waiting}")) } else { String::new() };
    let mut choices = Vec::new();
    if answers {
        let shown: Vec<String> = q.choices.iter().take(9).enumerate().map(|(i, c)| key_hint(&(i + 1).to_string(), &choice_label(c, permission), lk)).collect();
        let one = shown.join("   ");
        choices = if display_width(&one) <= inner { vec![one] } else { shown };
        if q.choices.is_empty() || q.choices.len() > 9 {
            choices.push(lk.faint("/answer <your answer>"));
        }
    }
    let said: Vec<String> = clean_lines(&q.summary).iter().flat_map(|l| wrap_to_width(l, inner)).collect();
    let room = rows.saturating_sub(3 + choices.len()).max(1);
    let mut body = vec![spread(&title, &more, inner)];
    if said.len() > room {
        body.extend(said.iter().take(room.saturating_sub(1)).map(|l| lk.ink(l)));
        body.push(lk.decide(&format!("… {} more lines not shown", said.len() + 1 - room)));
    } else {
        body.extend(said.iter().map(|l| lk.ink(l)));
    }
    body.extend(choices);
    boxed(&body, width, Role::Decide, lk)
}

pub(super) fn clean_lines(text: &str) -> Vec<String> {
    text.lines().map(|l| clean(l).into_owned()).collect()
}

/// The columns `from..from + len` of plain `text`, padded with spaces to `len`.
fn columns(text: &str, from: usize, len: usize) -> String {
    let (mut at, mut used, mut out) = (0, 0, String::new());
    for c in text.chars() {
        let w = char_width(c);
        if at < from && at + w > from && used < len {
            out.push(' ');
            used += 1;
        } else if at >= from && used + w <= len {
            out.push(c);
            used += w;
        }
        at += w;
        if at >= from + len {
            break;
        }
    }
    out.push_str(&" ".repeat(len.saturating_sub(used)));
    out
}

/// `dialog` centred over `under`, which dims in two steps while `open` plays before the dialog's
/// top border draws out from the centre and its rows ink in. `cursor` counts in the dialog's own rows.
pub(super) fn over(under: Frame, dialog: &[String], cursor: Option<(usize, usize)>, width: usize, open: &Reveal, lk: &Look) -> Frame {
    let height = under.rows.len();
    let wide = dialog.first().map_or(0, |r| display_width(r));
    let (top, left) = (height.saturating_sub(dialog.len()) / 2, width.saturating_sub(wide) / 2);
    let scrim = |text: &str| lk.paint(open.scrim(), text);
    let waiting = !open.done() && open.since < open.delay;
    let mut body = dialog.to_vec();
    open.rows(&mut body, wide, Edge::Centre, lk);
    let rows = under
        .rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let plain = strip_ansi(row);
            if waiting {
                return scrim(&plain);
            }
            match i.checked_sub(top).and_then(|at| body.get(at)).filter(|part| !part.is_empty()) {
                Some(part) => {
                    let right = columns(&plain, left + wide, width.saturating_sub(left + wide));
                    format!("{}{part}{}", scrim(&columns(&plain, 0, left)), scrim(right.trim_end()))
                }
                None => scrim(&plain),
            }
        })
        .collect();
    let cursor = if waiting { None } else { cursor.map(|(r, c)| (top + r, left + c)).filter(|(r, _)| *r < height) };
    Frame { rows, cursor }
}

/// The rows of `text` that show in a field `width` wide and `most` rows high, with the cursor
/// kept in sight, and the cursor's place in them.
pub(super) fn field(text: &Editor, width: usize, most: usize) -> (Vec<String>, (usize, usize)) {
    let (rows, (row, col)) = text.layout(width);
    let most = most.max(1);
    let from = (row + 1).saturating_sub(most).min(rows.len().saturating_sub(most));
    (rows.into_iter().skip(from).take(most).collect(), (row - from, col.min(width.saturating_sub(1))))
}

/// The dialog that takes a new task's first message.
pub(super) fn new_task_dialog(text: &Editor, dir: &str, mode: &str, width: usize, height: usize, lk: &Look) -> (Vec<String>, (usize, usize)) {
    let roomy = height >= ROOMY_ROWS + 4;
    let wide = if width >= 84 { 80 } else { width.saturating_sub(2) };
    let inner = wide.saturating_sub(4);
    let mut rows = vec![spread(&lk.strong("New task"), &lk.faint(&format!("{mode} mode")), inner)];
    let folder = truncate_to_width(&format!("in {}", tilde(dir)), inner);
    rows.push(lk.faint(&folder));
    if roomy {
        rows.push(String::new());
        rows.push(lk.secondary("What should it do?"));
    }
    let most = if roomy { 6 } else { height.saturating_sub(7).clamp(1, 3) };
    let (shown, (row, col)) = field(text, inner.saturating_sub(3), most);
    let first = rows.len();
    let bar = lk.ink("▎");
    let lines = shown.len().max(if roomy { 3 } else { 1 });
    rows.extend((0..lines).map(|i| format!("{bar} {}", lk.ink(shown.get(i).map_or("", String::as_str)))));
    if roomy {
        rows.push(String::new());
    }
    let keys = [key_hint("Enter", "start", lk), key_hint("Alt-Enter", "new line", lk)].join("  ");
    rows.push(spread(&keys, &key_hint("Esc", "close", lk), inner));
    (boxed(&rows, wide, Role::Faint, lk), (first + row + 1, 2 + 2 + col))
}

const BOARD_KEYS: &[(&str, &str)] = &[
    ("↑↓ j k", "move"),
    ("[ ] h l", "switch tab"),
    ("/", "filter tasks"),
    ("Enter", "open the task"),
    ("i", "reply to task"),
    ("1-9", "answer question"),
    ("n", "new task"),
    ("e", "Everything coordinator"),
    ("a", "accept a suggestion"),
    ("x x", "dismiss or delete resolved"),
    ("r", "resolve or reopen"),
    ("Shift-Tab", "mode for new tasks"),
    ("w", "watch in a browser"),
    ("Ctrl-B Alt-B", "back to the task"),
    ("q", "leave, tasks keep running"),
];

const TASK_KEYS: &[(&str, &str)] = &[
    ("Ctrl-B Alt-B", "board (or /board)"),
    ("/everything", "coordinator chat"),
    ("Alt-A", "inspect sub-agents"),
    ("Alt-↑↓", "switch task"),
    ("1-9", "answer the question"),
    ("/answer", "answer in your words"),
    ("Shift-Tab", "change this task's mode"),
    ("/mode", "ask, edit, plan or auto"),
    ("/skipped", "calls skipped in auto"),
    ("Esc", "stop the turn"),
    ("Ctrl-V", "paste text or image"),
    ("/copy", "copy last answer"),
    ("Alt-Enter", "new line"),
    ("↑", "your last messages"),
    ("PgUp PgDn", "scroll"),
    ("/new /open", "another task"),
    ("/rename", "rename this task"),
    ("/resolve", "mark it done"),
    ("/delete", "delete a resolved task"),
    ("/quit", "leave, it keeps running"),
];

fn key_table(title: &str, keys: &[(&str, &str)], width: usize, lk: &Look) -> Vec<String> {
    let mut rows = vec![look::section(title, "", width, lk)];
    rows.extend(keys.iter().map(|(k, does)| truncate_to_width(&format!("{} {}", lk.strong(&format!("{k:<13}")), lk.secondary(does)), width)));
    rows
}

/// The keys of both screens side by side, or of the one that is open where there is no room.
pub(super) fn help_dialog(on_board: bool, width: usize, height: usize, lk: &Look) -> Vec<String> {
    let both = width >= 84;
    let wide = if both { 88.min(width - 2) } else { width.saturating_sub(2).min(52) };
    let inner = wide - 4;
    let mut rows = vec![spread(&lk.strong("Keys"), &key_hint("Esc", "close", lk), inner)];
    if height >= ROOMY_ROWS + 4 {
        rows.push(String::new());
    }
    if both {
        let col = (inner - 3) / 2;
        let (left, right) = (key_table("board", BOARD_KEYS, col, lk), key_table("task", TASK_KEYS, col, lk));
        rows.extend((0..left.len().max(right.len())).map(|i| {
            let l = left.get(i).map_or("", String::as_str);
            let pad = " ".repeat(col + 3 - display_width(l));
            format!("{l}{pad}{}", right.get(i).map_or("", String::as_str))
        }));
    } else {
        rows.extend(if on_board { key_table("board", BOARD_KEYS, inner, lk) } else { key_table("task", TASK_KEYS, inner, lk) });
    }
    rows.truncate(height.saturating_sub(2));
    boxed(&rows, wide, Role::Faint, lk)
}

fn agent_glyph_and_role(state: &str) -> (&'static str, Role) {
    match state {
        "grilling" => ("●", Role::Decide),
        "spawned" | "running" => ("●", Role::Ink),
        "done" | "merged" => ("✓", Role::Added),
        "failed" => ("✗", Role::Alert),
        _ => ("■", Role::Faint),
    }
}

/// Scrollable sub-agents inspector overlay (`/agents` or `Alt-A` or clicking `AGENTS`/`WORKERS` in sidebar).
pub(super) fn agents_dialog(drawer: &Drawer, width: usize, height: usize, lk: &Look) -> Vec<String> {
    let wide = width.saturating_sub(4).clamp(36, 112);
    let inner = wide.saturating_sub(4);
    let max_body = height.saturating_sub(4).max(6);
    let agents = drawer.all_agents();
    let total = agents.len();
    let live = agents.iter().filter(|a| super::party::is_live_agent_state(&a.state)).count();
    let heading = if live > 0 {
        format!("Sub-agents · {live} live · {total} total")
    } else {
        format!("Sub-agents · {total} total")
    };
    let keys = [key_hint("↑↓", "select", lk), key_hint("Esc", "close", lk)].join("  ");
    let mut rows = vec![spread(&lk.strong(&heading), &keys, inner)];
    rows.push(lk.rule_ink(&look::rule(inner)));

    if total == 0 {
        rows.push(String::new());
        rows.push(lk.faint("  No sub-agents in this task yet."));
        return boxed(&rows, wide, Role::Faint, lk);
    }

    let sel = drawer.selected_agent.min(total - 1);
    let body_h = max_body.saturating_sub(rows.len()).max(4);

    let list_pane = |list_w: usize, list_h: usize| -> Vec<String> {
        let mut all_rows = Vec::with_capacity(total);
        for (ord_idx, a) in agents.iter().enumerate() {
            let selected = ord_idx == sel;
            let (glyph, role) = agent_glyph_and_role(&a.state);
            let right = lk.faint(&clean(&a.state).replace('\n', " "));
            let title = truncate_to_width(&clean(&a.name).replace('\n', " "), list_w.saturating_sub(5 + display_width(&right)));
            let title_painted = if selected { lk.strong(&title) } else if super::party::is_live_agent_state(&a.state) { lk.ink(&title) } else { lk.secondary(&title) };
            let left = format!("{}{} {title_painted}", look::marker(selected), lk.paint(role, glyph));
            let row = spread(&left, &right, list_w);
            all_rows.push(if selected { lk.band(&row, list_w, lk.palette.raised) } else { row });
        }
        if all_rows.len() <= list_h {
            return all_rows;
        }
        let room = list_h.saturating_sub(2).max(1);
        let from = sel.saturating_sub(room / 2).min(all_rows.len().saturating_sub(room));
        let above = from;
        let below = all_rows.len().saturating_sub(from + room);
        let mut out = vec![if above > 0 { lk.faint(&format!("  ↑ {above} more")) } else { String::new() }];
        out.extend(all_rows[from..from + room].iter().cloned());
        out.push(if below > 0 { lk.faint(&format!("  ↓ {below} more")) } else { String::new() });
        out
    };

    let detail_pane = |det_w: usize, det_h: usize| -> Vec<String> {
        let a = &agents[sel];
        let (glyph, role) = agent_glyph_and_role(&a.state);
        let mut out = Vec::new();
        let state_badge = lk.paint(role, &format!("{glyph} {}", clean(&a.state).replace('\n', " ")));
        let name = truncate_to_width(&clean(&a.name).replace('\n', " "), det_w.saturating_sub(display_width(&state_badge) + 2));
        out.push(spread(&lk.strong(&name), &state_badge, det_w));
        let kind_prefix = if a.is_worker { "worker · " } else { "" };
        let meta = match a.model.as_deref().filter(|m| !m.is_empty()) {
            Some(m) => format!("{kind_prefix}{} · id {}", clean(m).replace('\n', " "), clean(&a.id).replace('\n', " ")),
            None => format!("{kind_prefix}id {}", clean(&a.id).replace('\n', " ")),
        };
        out.push(lk.faint(&truncate_to_width(&meta, det_w)));

        let push_section = |out: &mut Vec<String>, title: &str, body: &str, max_lines: usize, role: Role| {
            if max_lines == 0 {
                return;
            }
            out.push(String::new());
            out.push(look::section(title, "", det_w, lk));
            let lines: Vec<String> = clean_lines(body).iter().flat_map(|l| if l.is_empty() { vec![String::new()] } else { wrap_to_width(l, det_w) }).collect();
            if lines.len() > max_lines {
                out.extend(lines.iter().take(max_lines.saturating_sub(1)).map(|l| lk.paint(role, l)));
                out.push(lk.faint(&format!("… {} more lines", lines.len() + 1 - max_lines)));
            } else {
                out.extend(lines.iter().map(|l| lk.paint(role, l)));
            }
        };

        let rem = det_h.saturating_sub(out.len());
        let has_prompt = a.prompt.as_deref().is_some_and(|p| !p.trim().is_empty());
        let has_msg = a.message.as_deref().is_some_and(|m| !m.trim().is_empty());
        let prompt_budget = if has_prompt { (rem / 2).clamp(2, 8).min(rem.saturating_sub(2)) } else { 0 };
        if let Some(prompt) = a.prompt.as_deref().filter(|p| !p.trim().is_empty()) {
            push_section(&mut out, "Prompt", prompt, prompt_budget.saturating_sub(2).max(1), Role::Secondary);
        }
        let msg_rem = det_h.saturating_sub(out.len() + 2);
        let section_title = if a.is_worker { "Activity" } else { "Output" };
        if has_msg {
            if let Some(msg) = a.message.as_deref() {
                push_section(&mut out, section_title, msg, msg_rem.max(1), Role::Ink);
            }
        } else if msg_rem >= 1 {
            let note = if a.state == "grilling" {
                "Grilling…"
            } else if super::party::is_live_agent_state(&a.state) {
                "Still working…"
            } else if a.is_worker {
                "No activity recorded."
            } else {
                "No output message recorded."
            };
            push_section(&mut out, section_title, note, 1, Role::Faint);
        }
        out.truncate(det_h);
        out
    };

    if wide >= 84 {
        let list_w = (inner * 38 / 100).clamp(26, 38);
        let det_w = inner.saturating_sub(list_w + 3).max(20);
        let left = list_pane(list_w, body_h);
        let right = detail_pane(det_w, body_h);
        let bar = format!(" {} ", lk.rule_ink("┊"));
        for i in 0..body_h {
            let l = left.get(i).map_or("", String::as_str);
            let r = right.get(i).map_or("", String::as_str);
            let pad = " ".repeat(list_w.saturating_sub(display_width(l)));
            rows.push(format!("{l}{pad}{bar}{r}"));
        }
    } else {
        let list_h = (body_h / 2).max(3);
        rows.extend(list_pane(inner, list_h));
        rows.push(lk.rule_ink(&look::rule(inner)));
        let det_h = body_h.saturating_sub(list_h + 1).max(3);
        rows.extend(detail_pane(inner, det_h));
    }

    rows.truncate(height.saturating_sub(2));
    boxed(&rows, wide, Role::Faint, lk)
}

/// The keys as plain lines, for `/help` without a screen.
pub(super) fn help_text() -> String {
    "  /board  /everything  /new <message>  /open <n>  /answer <choice>  /mode <ask|edit|plan|auto>\n  /skipped  /agents  /rename [name]  /accept <n>  /dismiss <n>  /resolve [n]  /reopen [n]  /delete [n]  /web  /stop  /quit\n".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Style;

    fn painted(painter: &mut Painter, rows: &[&str], size: (usize, usize)) -> String {
        let mut out = Vec::new();
        painter.paint(&mut out, Frame { rows: rows.iter().map(|r| r.to_string()).collect(), cursor: None }, size);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn only_changed_rows_are_written_and_no_row_ends_in_a_line_break() {
        let mut painter = Painter::default();
        let first = painted(&mut painter, &["head", "one", "foot"], (10, 3));
        assert!(first.contains("\x1b[2J") && first.contains("head") && !first.contains('\n'), "{first:?}");
        let second = painted(&mut painter, &["head", "two", "foot"], (10, 3));
        assert!(second.contains("\x1b[2;1H\x1b[0m\x1b[2Ktwo") && !second.contains("head"), "{second:?}");
        assert_eq!(painted(&mut painter, &["head", "two", "foot"], (10, 3)), "", "nothing changed, nothing written");
        assert!(painted(&mut painter, &["head", "two", "foot"], (12, 3)).contains("head"), "a new size draws it all again");
    }

    #[test]
    fn the_footer_leaves_out_whole_hints_and_keeps_the_way_out() {
        let lk = Look::new(Style::off());
        let hints = [hint("n", "new", 0), hint("w", "web", 9), hint("r", "resolve", 5)];
        assert_eq!(footer(&hints, ("q", "leave"), 40, &lk), format!("n new  w web  r resolve{}q leave", " ".repeat(10)));
        assert_eq!(footer(&hints, ("q", "leave"), 27, &lk), format!("n new  r resolve{}q leave", " ".repeat(4)));
        assert_eq!(footer(&hints, ("q", "leave"), 10, &lk), "   q leave");
    }

    #[test]
    fn a_dialog_covers_the_middle_and_keeps_both_sides_in_place() {
        let lk = Look::new(Style::off());
        let under = Frame { rows: vec!["0123456789".into(), "0界3456789".into(), "0123456789".into()], cursor: None };
        let shown = over(under, &["[##]".to_string()], Some((0, 1)), 10, &Reveal::OPEN, &lk);
        assert_eq!(shown.rows, ["0123456789", "0界[##]789", "0123456789"]);
        assert_eq!(shown.cursor, Some((1, 4)));
    }

    #[test]
    fn a_long_question_says_how_much_of_it_is_not_shown() {
        let lk = Look::new(Style::off());
        let summary = (1..=20).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let q = OpenQuestion { id: "q1".into(), ask: "Bash".into(), summary, choices: vec!["allow".into(), "always".into(), "deny".into()] };
        let card = question_card(&q, 3, true, 60, 9, &lk).join("\n");
        assert!(card.contains("Permission needed · Bash") && card.contains("1 of 3"), "{card}");
        assert!(card.contains("… 16 more lines not shown") && card.contains("line 4") && !card.contains("line 5"), "{card}");
        assert!(card.contains("1 Allow once   2 Always allow   3 Deny"), "{card}");
    }
}
