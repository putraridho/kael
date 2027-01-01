//! How the pages of `/skill` look.

use kael_shared::domain::kbd::{cap, text, word};
use std::borrow::Cow;

use kael_approval::application::extension_library::SkillTarget;
use kael_approval::domain::plugin_text::without_shell_lines;
use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::skills_registry::Skill;

use super::{as_name, Act, Page, SkillItem, SkillScreen, DOORS, FEWEST};
use crate::input::editor::Editor;
use crate::render::extension_view::compact;
use crate::render::look::{caps, keys, marker, menu_top, section, titled, Line, Look};
use crate::render::text::plural;
use crate::render::width::pad_to_width;
use crate::render::{clean, display_width, truncate_to_width, wrap_to_width};
use crate::views::interactive::{Drawn, ListCursor};
use crate::views::page::{self, about, field, wrapped, Parts};

/// The page shown last. On a screen too short for all of it, the first rows give way to the
/// buttons and the keys.
pub(super) fn draw(screen: &SkillScreen, width: usize, height: usize, lk: &Look) -> Drawn {
    let (width, height) = page::room(width, height);
    let parts = match screen.page() {
        Page::Home => home(screen, width, height, lk),
        Page::Find => find(screen, width, height, lk),
        Page::Offer(skill) => offer(screen, skill, width, height, lk),
        Page::Skill(file) => screen.skill(file).map(|s| own(screen, s, width, height, lk)).unwrap_or_default(),
        Page::Delete(file) => delete(screen, file, width, lk),
        Page::Write => write(screen, width, height, lk),
    };
    let (drawn, legible) = parts.drawn(width, height);
    screen.legible.set(legible);
    drawn
}

/// A box to write several rows in: the `most` rows around the cursor, and where it stands.
fn text_box(editor: &Editor, placeholder: &str, focused: bool, most: usize, width: usize, lk: &Look) -> (Vec<String>, (usize, usize)) {
    let (rows, (row, col)) = editor.layout(width.saturating_sub(3));
    let shown = ListCursor::at(row).window(rows.len(), most);
    let first = shown.start;
    let mut out: Vec<String> = rows[shown].iter().enumerate().map(|(i, r)| format!("{} {r}", if i == 0 { lk.ink("›") } else { " ".into() })).collect();
    if editor.is_empty() {
        out[0].push_str(&lk.faint(placeholder));
    }
    let under = crate::render::look::rule(width);
    out.push(if focused { lk.ink(&under) } else { lk.empty(&under) });
    (out, (row - first, 2 + col))
}

/// What the last button did.
fn said(screen: &SkillScreen, width: usize, lk: &Look) -> Vec<String> {
    match &screen.said {
        Some(Ok(done)) => wrapped(&format!("✓ {done}"), width, |l| lk.added(l)),
        Some(Err(why)) => wrapped(&format!("✗ {why}"), width, |l| lk.alert(l)),
        None => Vec::new(),
    }
}

/// `▸ name   description        from`: `from` flush right, the description cut first.
fn row(selected: bool, name: &str, name_w: usize, about: &str, from: &str, width: usize, lk: &Look) -> String {
    let from = truncate_to_width(from, 24);
    let room = width.saturating_sub(2 + name_w + 3 + display_width(&from) + 2);
    let name = pad_to_width(&truncate_to_width(name, name_w), name_w);
    let about = pad_to_width(&if room < 8 { String::new() } else { truncate_to_width(about, room) }, room);
    let (name, about) = if selected { (lk.strong(&name), lk.ink(&about)) } else { (lk.ink(&name), lk.secondary(&about)) };
    format!("{}{name}   {about}  {}", lk.ink(marker(selected)), lk.faint(&from))
}

/// The room for a name column: the widest of `names`, at most a third of the row (half of a
/// narrow one).
fn name_width<'a>(names: impl Iterator<Item = &'a str>, width: usize) -> usize {
    names.map(display_width).max().unwrap_or(0).clamp(4, (width / if width < 64 { 2 } else { 3 }).max(4))
}

/// The name under the title of its plugin.
fn short_name(skill: &SkillItem) -> &str {
    let after = |plugin: &String| skill.name.strip_prefix(plugin.as_str())?.strip_prefix(':');
    skill.plugin.as_ref().and_then(after).unwrap_or(&skill.name)
}

fn home(screen: &SkillScreen, width: usize, height: usize, lk: &Look) -> Parts {
    let shown = screen.visible();
    let selected = screen.cursor.selected;
    let total = screen.shelf.len();
    let mut head = vec![menu_top("skills", &plural(total, "skill", "skills"), width, lk)];
    head.extend(wrapped("A skill is a saved how-to that the AI follows when you run it.", width, |l| lk.secondary(l)));
    head.extend(said(screen, width, lk));
    head.push(String::new());
    let (line, col) = field(&screen.filter, "search your skills", false, width, lk);
    let in_head = Some((head.len(), col));
    head.extend(line);
    let typed = clean(screen.filter.text().trim()).into_owned();
    let find = if typed.is_empty() { "Find more on skills.sh".to_string() } else { format!("Look for “{typed}” on skills.sh") };
    let write = screen.draft().map_or_else(|| "Write your own".to_string(), |name| format!("Go on writing: {}", clean(name)));
    for (i, door) in [find.as_str(), write.as_str()].into_iter().enumerate() {
        let text = format!("{}+ {door}", marker(selected == i));
        head.push(if selected == i { lk.strong(&text) } else { lk.ink(&text) });
    }
    head.push(String::new());
    let room = height.saturating_sub(head.len() + 2);
    let titles = |window: &std::ops::Range<usize>| shown[window.clone()].chunk_by(|a, b| a.plugin == b.plugin).count();
    let window_of = |page: usize| ListCursor::at(selected.saturating_sub(DOORS)).window(shown.len(), page);
    let page = (1..=room.max(1)).rev().find(|page| *page + titles(&window_of(*page)).max(1) <= room).unwrap_or(1);
    let window = window_of(page);
    let place = if shown.len() > page { format!("{}–{} of {}", window.start + 1, window.end, shown.len()) } else { String::new() };
    let mut body = Vec::new();
    if shown.is_empty() {
        body.push(section("yours", "", width, lk));
        body.push(lk.faint(if total == 0 { "  None yet." } else { "  None of yours match." }));
    }
    let name_w = name_width(shown.iter().map(|s| short_name(s)), width);
    let first = window.start;
    for i in window {
        let s = shown[i];
        if i == first || shown[i - 1].plugin != s.plugin {
            let title = s.plugin.as_ref().map_or("yours".to_string(), |plugin| format!("from the plugin {}", visible(plugin)));
            body.push(section(&title, if i == first { &place } else { "" }, width, lk));
        }
        let from = if s.broken.is_some() { "needs fixing" } else if s.off { "off" } else if s.plugin.is_some() { "" } else { &s.from };
        body.push(row(i + DOORS == selected, &visible(short_name(s)), name_w, &visible(&s.description), from, width, lk));
    }
    let esc = if typed.is_empty() { "close" } else { "clear" };
    Parts { head, body, keys: vec![keys(&[(cap::UP_DOWN, "move"), (cap::ENTER, "open"), (cap::ESC, esc)], width, lk)], in_head, ..Parts::default() }
}

fn find(screen: &SkillScreen, width: usize, height: usize, lk: &Look) -> Parts {
    let f = &screen.find;
    let mut head = vec![menu_top("find a skill", "skills.sh", width, lk)];
    if let Some(why) = screen.host.closed() {
        head.extend(wrapped(&why, width, |l| lk.secondary(l)));
        return Parts { head, keys: vec![keys(&[(cap::ESC, "back")], width, lk)], ..Parts::default() };
    }
    head.extend(wrapped("Skills that other people made and shared. What you type here goes to skills.sh.", width, |l| lk.secondary(l)));
    head.extend(said(screen, width, lk));
    head.push(String::new());
    let (line, col) = field(&f.text, "type what you need, such as react or pdf", false, width, lk);
    let in_head = Some((head.len(), col));
    head.extend(line);
    let typed = f.text.text().trim();
    let busy = f.asked.is_some() || f.typed.is_some();
    let title = match &f.answered {
        Some(text) if text.is_empty() => "most added".to_string(),
        Some(text) => format!("for “{}”", clean(text)),
        None => String::new(),
    };
    let mut body = Vec::new();
    if let Some(e) = &f.error {
        body.extend(wrapped(&format!("✗ {e}"), width, |l| lk.alert(l)));
    } else if busy && f.found.is_empty() {
        body.push(lk.faint("  asking skills.sh…"));
    } else if !typed.is_empty() && typed.chars().count() < FEWEST {
        body.push(lk.faint("  Type one more letter."));
    } else if f.answered.is_some() && f.found.is_empty() {
        body.push(lk.faint(&format!("  Nothing on skills.sh for “{}”. Try another word.", clean(typed))));
    }
    if f.error.is_none() && !f.found.is_empty() {
        body.push(section(&title, if busy { "asking…" } else { "" }, width, lk));
        let page = height.saturating_sub(head.len() + 3).max(1);
        let name_w = name_width(f.found.iter().map(|s| s.skill_id.as_str()), width);
        for i in f.cursor.window(f.found.len(), page) {
            let s = &f.found[i];
            let from = if screen.has(&s.skill_id) { "you have one".to_string() } else { format!("added {} times", compact(s.installs)) };
            body.push(row(i == f.cursor.selected, &visible(&s.skill_id), name_w, &format!("by {}", visible(&s.source)), &from, width, lk));
        }
    }
    let enter = if f.error.is_some() { "try again" } else { "read it" };
    let hints: &[(&str, &str)] = if f.error.is_none() && (busy || f.found.is_empty()) { &[(cap::ESC, "back")] } else { &[(cap::UP_DOWN, "move"), (cap::ENTER, enter), (cap::ESC, "back")] };
    Parts { head, body, keys: vec![keys(hints, width, lk)], in_head, ..Parts::default() }
}

fn label(act: Act) -> &'static str {
    match act {
        Act::Run => "Run it",
        Act::Edit => "Edit",
        Act::Turn(true) => "Turn on",
        Act::Turn(false) => "Turn off",
        Act::AskDelete => "Delete",
        Act::Keep => "Keep it",
        Act::Delete => "Delete it",
        Act::Add(SkillTarget::User) => "Add for all my projects",
        Act::Add(SkillTarget::Project) => "Add to this project",
        Act::Save(SkillTarget::User) => "Save for all my projects",
        Act::Save(SkillTarget::Project) => "Save to this project",
    }
}

/// What Enter does, in the keys.
fn verb(act: Act) -> &'static str {
    match act {
        Act::Run => "run",
        Act::Edit => "edit",
        Act::Turn(true) => "turn on",
        Act::Turn(false) => "turn off",
        Act::AskDelete | Act::Delete => "delete",
        Act::Keep => "keep",
        Act::Add(_) => "add",
        Act::Save(_) => "save",
    }
}

/// The buttons on one row, or one under the other when they do not fit.
fn buttons(screen: &SkillScreen, focused: bool, width: usize, lk: &Look) -> Vec<String> {
    let all: Vec<(String, bool)> = screen.buttons().iter().enumerate().map(|(i, act)| (label(*act).to_string(), focused && i == screen.button)).collect();
    let paint = |(text, on): &(String, bool)| {
        let text = format!("{}{text} ", marker(*on));
        if *on { lk.on_raised(&lk.strong(&text)) } else { lk.secondary(&text) }
    };
    let wide: usize = all.iter().map(|(t, _)| display_width(t) + 5).sum();
    let painted: Vec<String> = all.iter().map(paint).collect();
    if wide <= width { vec![painted.join("  ")] } else { painted }
}

/// The text the AI gets, behind a dashed edge, from the row it is scrolled to; the scroll is
/// kept inside it.
fn reading(screen: &SkillScreen, title: &str, text: &str, room: usize, width: usize, lk: &Look) -> Vec<String> {
    let mut kept = screen.rows.borrow_mut();
    if kept.as_ref().is_none_or(|(w, _)| *w != width) {
        *kept = Some((width, text.lines().flat_map(|l| wrap_to_width(&visible(l), width.saturating_sub(2))).collect()));
    }
    let lines = kept.as_ref().map(|(_, rows)| rows.as_slice()).unwrap_or_default();
    let page = room.saturating_sub(1).max(1);
    let from = screen.scroll.get().min(lines.len().saturating_sub(page));
    screen.scroll.set(from);
    let to = (from + page).min(lines.len());
    let place = if lines.len() > page { format!("{}–{to} of {}", from + 1, lines.len()) } else { String::new() };
    let shown = lines[from..to].iter().map(|l| format!("{}{}", lk.rule_ink("┆ "), lk.secondary(l)));
    std::iter::once(section(title, &place, width, lk)).chain(shown).collect()
}

/// What Enter does now.
fn enter(screen: &SkillScreen) -> Option<String> {
    let does = verb(*screen.buttons().get(screen.button)?);
    Some(if screen.again { format!("press again to {does}") } else { does.to_string() })
}

/// The keys of a page with a text and buttons; Enter says what the chosen one does.
fn page_keys(screen: &SkillScreen, width: usize, lk: &Look) -> String {
    let all = screen.buttons();
    let does = enter(screen);
    let mut hints: Vec<(&str, &str)> = does.iter().map(|does| (cap::ENTER, does.as_str())).collect();
    hints.extend([(cap::ESC, "back"), (cap::UP_DOWN, "scroll")]);
    if all.len() > 1 {
        hints.push((cap::LEFT_RIGHT, "choose"));
    }
    keys(&hints, width, lk)
}

fn own(screen: &SkillScreen, s: &SkillItem, width: usize, height: usize, lk: &Look) -> Parts {
    let mut head = vec![menu_top(&visible(&s.name), if s.off { "off" } else { &s.from }, width, lk)];
    head.extend(said(screen, width, lk));
    match &s.broken {
        Some(why) => head.extend(wrapped(&format!("✗ It can't run: {}", visible(why)), width, |l| lk.alert(l))),
        None => head.extend(about(&s.description, width, lk)),
    }
    let mode = s.mode.as_ref().map(|m| format!(" · asks for {m} mode")).unwrap_or_default();
    head.push(lk.faint(&format!("{}{mode}", visible(&s.shown_file))));
    head.push(String::new());
    let mut foot = vec![String::new()];
    let mut in_foot = None;
    if s.off {
        foot.push(lk.secondary("It is off, so Kael won't run it in any project."));
    } else if s.broken.is_none() {
        let hint = if s.hint.is_empty() { "add what to use it on, or leave this empty".to_string() } else { format!("add {}, or leave this empty", visible(&s.hint)) };
        let (line, col) = field(&screen.more, &hint, false, width, lk);
        in_foot = Some((foot.len(), col));
        foot.extend(line);
    }
    foot.extend(buttons(screen, true, width, lk));
    if screen.buttons().get(screen.button) == Some(&Act::Edit) {
        let program = screen.host.editor();
        let leave = if program.ends_with("vi") || program.ends_with("vim") { text!(" To save and leave it, press ", word::ESC, ", then type :wq and ", word::ENTER, ".") } else { "" };
        foot.extend(wrapped(&format!("Edit opens the file in {program}.{leave}"), width, |l| lk.faint(l)));
    } else if !s.off && s.broken.is_none() {
        foot.push(lk.faint(&format!("Next time you can type /{} in the chat.", s.name)));
    }
    let room = height.saturating_sub(head.len() + foot.len() + 2);
    let body = if s.broken.is_some() { Vec::new() } else { reading(screen, "what the AI gets", &if s.plugin.is_some() { without_shell_lines(&s.body).into() } else { Cow::Borrowed(s.body.as_str()) }, room, width, lk) };
    Parts { head, body, foot, keys: vec![page_keys(screen, width, lk)], in_foot, ..Parts::default() }
}

fn offer(screen: &SkillScreen, skill: &Skill, width: usize, height: usize, lk: &Look) -> Parts {
    let mut head = vec![menu_top(&visible(&skill.skill_id), "skills.sh", width, lk)];
    head.extend(said(screen, width, lk));
    let offered = screen.read.get(&super::key_of(skill));
    let doc = offered.and_then(|o| o.says.as_ref().ok());
    let mode = doc.and_then(|d| d.meta.mode).map(|m| format!(" · asks for {m} mode")).unwrap_or_default();
    head.push(lk.faint(&format!("by {} · added {} times{mode}", visible(&skill.source), compact(skill.installs))));
    let bare = |head: Vec<String>, body: Vec<String>, hints: &[(&str, &str)]| Parts { head, body, keys: vec![keys(hints, width, lk)], ..Parts::default() };
    if let Some(e) = &screen.read_error {
        head.push(String::new());
        return bare(head, wrapped(&format!("✗ {}", visible(e)), width, |l| lk.alert(l)), &[(cap::ENTER, "try again"), (cap::ESC, "back")]);
    }
    let Some(offered) = offered else {
        head.push(String::new());
        return bare(head, vec![lk.faint("reading it from GitHub…")], &[(cap::ESC, "back")]);
    };
    head.splice(1..1, about(doc.map_or("", |d| &d.meta.description), width, lk));
    head.push(String::new());
    let mut foot = vec![String::new()];
    let others: Vec<String> = offered.files.iter().filter(|f| f.path != "SKILL.md").map(|f| truncate_to_width(&visible(&f.path), 30)).collect();
    if !others.is_empty() {
        let named = others.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
        let more = others.len().checked_sub(4).filter(|n| *n > 0).map(|n| format!(" and {n} more")).unwrap_or_default();
        foot.extend(wrapped(&format!("Also adds {}, not shown here: {named}{more}", plural(others.len(), "file", "files")), width, |l| lk.secondary(l)).into_iter().take(3));
    }
    match screen.refused(offered) {
        Some(why) => foot.extend(wrapped(&format!("✗ {why}"), width, |l| lk.alert(l))),
        None => {
            foot.extend(wrapped("Anyone can share a skill, so read it before you add it.", width, |l| lk.decide(l)));
            foot.extend(buttons(screen, true, width, lk));
        }
    }
    let room = height.saturating_sub(head.len() + foot.len() + 2);
    let body = reading(screen, "what the AI gets", doc.map_or("", |d| &d.body), room, width, lk);
    Parts { head, body, foot, keys: vec![page_keys(screen, width, lk)], ..Parts::default() }
}

fn delete(screen: &SkillScreen, file: &std::path::Path, width: usize, lk: &Look) -> Parts {
    let name = screen.skill(file).map_or("it", |s| &s.name);
    let mut head = vec![menu_top(&format!("delete {}?", visible(name)), "", width, lk)];
    head.extend(said(screen, width, lk));
    head.extend(wrapped(&visible(&screen.host.deletes(file)), width, |l| lk.ink(l)));
    head.push(String::new());
    head.extend(buttons(screen, true, width, lk));
    let does = enter(screen).unwrap_or_default();
    Parts { head, keys: vec![keys(&[(cap::ENTER, &does), (cap::LEFT_RIGHT, "choose"), (cap::ESC, "back")], width, lk)], ..Parts::default() }
}

fn write(screen: &SkillScreen, width: usize, height: usize, lk: &Look) -> Parts {
    let mut head = vec![menu_top("write a skill", "", width, lk)];
    head.extend(wrapped("Save something you often ask for, and run it by name.", width, |l| lk.secondary(l)));
    head.push(String::new());
    let mut in_head = None;
    let note = match (&screen.name_wrong, as_name(screen.name.text())) {
        (Some(why), _) => lk.alert(why),
        (None, Ok(name)) => lk.faint(&format!("you'll type /{name}")),
        (None, Err(_)) => String::new(),
    };
    let title = |t: &str, right: &str| titled(&lk.faint(&caps(t)), right, Line::SECTION, width, lk);
    head.push(title("name", &note));
    let (line, col) = field(&screen.name, "such as: tidy-up", screen.field == 0, width, lk);
    if screen.field == 0 {
        in_head = Some((head.len(), col));
    }
    head.extend(line);
    head.push(title("what should the ai do?", ""));
    let mut foot = said(screen, width, lk);
    foot.extend(buttons(screen, screen.field == 2, width, lk));
    let most = height.saturating_sub(head.len() + foot.len() + 4).max(1);
    let (rows, (row, col)) = text_box(&screen.text, "such as: Read my changes and take out leftover debug prints", screen.field == 1, most, width, lk);
    if screen.field == 1 {
        in_head = Some((head.len() + row, col));
    }
    head.extend(rows);
    head.push(String::new());
    head.extend(foot);
    let does = if screen.field == 2 { "save" } else { "next" };
    let choose: &[(&str, &str)] = if screen.field == 2 { &[(cap::LEFT_RIGHT, "choose")] } else { &[] };
    let line: &[(&str, &str)] = if screen.field == 1 { &[(cap::ALT_ENTER, "new line")] } else { &[] };
    let hints = [&[(cap::ENTER, does), (cap::ESC, "back")], choose, line, &[(cap::UP_DOWN, "move")]].concat();
    Parts { head, keys: vec![keys(&hints, width, lk)], in_head, ..Parts::default() }
}
