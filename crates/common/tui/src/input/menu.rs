//! The menu under the input box: slash commands as `/` is typed, a command's choices after
//! it, and files after `@`. Built fresh from the text before the cursor on every edit; pure,
//! so what each keystroke offers is a unit test.

use std::path::Path;

use crate::input::line_editor::completion::path_candidates;
use crate::render as uifmt;
use crate::command::Command;
use crate::render::{CompleteCtx, COMMANDS};
use crate::input::fuzzy;
use kael_approval::application::extension_library::SKILL_WORDS;

/// The most rows the menu shows at once; the selection scrolls through the rest.
pub const MENU_ROWS: usize = 8;

/// What accepting an item does after the text is put in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Then {
    /// Nothing more: keep typing (a file path, an argument that needs more).
    Stay,
    /// A command that takes arguments: a space follows, and its choices open.
    Arguments,
    /// A complete command or choice: Enter runs it at once.
    Run,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// What the row shows on the left (`/model`, `auto`, `src/lib.rs`).
    pub label: String,
    /// The arguments it takes (`[target]`, `[ask|edit|plan|auto]`); may be empty. Shown for the
    /// selected row only, so the label column stays as narrow as the names.
    pub usage: String,
    /// The dim description on the right; may be empty.
    pub detail: String,
    /// The text that replaces the word being completed.
    pub replacement: String,
    pub then: Then,
    /// The heading it sits under (a command's group); `None` for choices and files.
    pub group: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub items: Vec<Item>,
    pub selected: usize,
    /// Byte offset in the text where the word being completed starts.
    pub from: usize,
    /// The heading shown above the rows: `commands`, `/model`, `files`.
    pub title: String,
    /// The word being completed, as typed (`/mo`, `@src`); the menu's filter.
    pub typed: String,
    /// The person moved the selection: Enter takes it even when it is not what was typed.
    pub navigated: bool,
}

impl Menu {
    pub fn up(&mut self) {
        self.navigated = true;
        let n = self.items.len();
        if n > 0 {
            self.selected = (self.selected + n - 1) % n;
        }
    }

    pub fn down(&mut self) {
        self.navigated = true;
        let n = self.items.len();
        if n > 0 {
            self.selected = (self.selected + 1) % n;
        }
    }

    pub fn current(&self) -> Option<&Item> {
        self.items.get(self.selected)
    }

    /// The first row shown, so the selection stays in view.
    pub fn first_shown(&self) -> usize {
        self.selected.saturating_sub(MENU_ROWS - 1)
    }
}

/// How well `name` matches what was typed: 0 exactly, 1 as a prefix, 2 as a substring, 3
/// for the letters in order; `None` for no match. Case is ignored.
fn rank(name: &str, typed: &str) -> Option<u8> {
    let (name, typed) = (name.to_lowercase(), typed.to_lowercase());
    if name == typed && !typed.is_empty() {
        return Some(0);
    }
    if name.starts_with(&typed) {
        return Some(1);
    }
    if name.contains(&typed) {
        return Some(2);
    }
    let mut letters = name.chars();
    typed.chars().all(|t| letters.any(|n| n == t)).then_some(3)
}

/// Kael's commands that match, then those that were added. A word that runs one of Kael's without
/// being in the menu (`/exit`) gets no other command under it. The start of `/memory` finds `/init`
/// but runs `/memory`, which asks no model.
fn commands(typed: &str, ctx: &CompleteCtx) -> Vec<Item> {
    const MANY: usize = 1 << 20;
    let mut found: Vec<(u8, usize, Item)> = COMMANDS
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let took_over = crate::command::retired::now_called(typed) == Some(c.name);
            let own = rank(&c.name[1..], typed.trim_start_matches('/'));
            let r = own.or(took_over.then_some(1))?;
            let runs = if own.is_none() && c.name == "/init" { crate::command::retired::MEMORY } else { c.name };
            let then = if c.args.is_empty() { Then::Run } else { Then::Arguments };
            Some((r, i, Item { label: c.name.to_string(), usage: c.args.to_string(), detail: c.about.to_string(), replacement: runs.to_string(), then, group: Some(c.group.title()) }))
        })
        .collect();
    let is_kaels = || found.is_empty() && !matches!(crate::command::parse(typed), Command::Unknown { .. } | Command::Prompt(_) | Command::Empty);
    let own = if is_kaels() { &[][..] } else { &ctx.own_commands[..] };
    found.extend(own.iter().enumerate().filter_map(|(i, c)| {
        let r = rank(&c.name, typed.trim_start_matches('/'))?;
        let name = format!("/{}", c.name);
        let then = if c.hint.is_empty() { Then::Run } else { Then::Arguments };
        let detail = c.about();
        Some((r, (1 + c.of as usize) * MANY + i, Item { label: name.clone(), usage: c.hint.clone(), detail, replacement: name, then, group: Some(c.of.title()) }))
    }));
    if found.iter().any(|(r, _, _)| *r < 3) {
        found.retain(|(r, _, _)| *r < 3);
    }
    found.sort_by_key(|(r, i, item)| (*r, item.replacement != typed, *i));
    found.into_iter().map(|(_, _, item)| item).collect()
}

/// Whether a command's argument choice completes the line (`/mode plan`) or needs more after
/// it (`/permissions allow ...`).
fn choice_runs(command: &str, choice: &str) -> bool {
    !matches!(
        (command, choice),
        ("/permissions", "allow" | "remove" | "dir")
            | ("/mcp", "login" | "remove")
            | ("/plan", "add" | "edit" | "remove" | "done" | "skip" | "todo")
    )
}

/// Whether `name` starts with what was typed, or the part after its plugin does.
fn starts_with(name: &str, typed: &str) -> bool {
    let (name, typed) = (name.to_lowercase(), typed.to_lowercase());
    name.starts_with(&typed) || name.split_once(':').is_some_and(|(_, name)| name.starts_with(&typed))
}

/// `/skill `: every skill with its description. Nothing at a word `/skill` reads itself, which is
/// done as typed: Enter must not take a skill for it.
fn skill_menu(before: &str, ctx: &CompleteCtx, from: usize) -> Option<Menu> {
    if before.split_whitespace().count() > if from == before.len() { 1 } else { 2 } {
        return None;
    }
    let typed = &before[from..];
    if SKILL_WORDS.contains(&typed) {
        return None;
    }
    let mut items: Vec<Item> = ctx
        .skills
        .iter()
        .filter(|s| starts_with(&s.name, typed))
        .map(|s| Item { label: s.name.clone(), usage: s.hint.clone(), detail: s.description.clone(), replacement: s.name.clone(), then: if s.hint.is_empty() { Then::Run } else { Then::Arguments }, group: None })
        .collect();
    items.sort_by_key(|item| item.replacement != typed);
    (!items.is_empty()).then(|| Menu { items, selected: 0, from, title: "skills".into(), typed: typed.to_string(), navigated: false })
}

/// The menu for the text before the cursor, or `None` when there is nothing to offer.
/// `tracked` is the project's git-tracked files, for `@` paths.
pub fn build(before: &str, ctx: &CompleteCtx, project: &Path, tracked: &[String]) -> Option<Menu> {
    let from = uifmt::completion_start(before);
    let word = &before[from..];
    if let Some(path) = word.strip_prefix('@') {
        let mut items: Vec<Item> = path_candidates(path, project, tracked)
            .into_iter()
            .map(|p| Item { label: p.display, usage: String::new(), detail: String::new(), replacement: p.replacement, then: Then::Stay, group: None })
            .collect();
        if items.is_empty() && !path.is_empty() {
            items = fuzzy::rank(path, tracked, MENU_ROWS * 2)
                .into_iter()
                .map(|p| Item { label: p.clone(), usage: String::new(), detail: String::new(), replacement: format!("@{}", p.replace(' ', "\\ ")), then: Then::Stay, group: None })
                .collect();
        }
        return (!items.is_empty()).then(|| Menu { items, selected: 0, from, title: "files".into(), typed: word.to_string(), navigated: false });
    }
    if !before.starts_with('/') {
        return None;
    }
    if from == 0 {
        let items = commands(word, ctx);
        return (!items.is_empty()).then(|| Menu { items, selected: 0, from, title: "commands".into(), typed: word.to_string(), navigated: false });
    }
    let command = before.split_whitespace().next().unwrap_or_default();
    if command == "/skill" {
        return skill_menu(before, ctx, from);
    }
    let items: Vec<Item> = uifmt::complete(before, ctx)
        .into_iter()
        .map(|c| {
            let then = if choice_runs(command, &c.replacement) { Then::Run } else { Then::Arguments };
            Item { label: c.display, usage: String::new(), detail: String::new(), replacement: c.replacement, then, group: None }
        })
        .collect();
    (!items.is_empty()).then(|| Menu { items, selected: 0, from, title: command.to_string(), typed: word.to_string(), navigated: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Whose;

    fn menu(before: &str) -> Option<Menu> {
        let ctx = CompleteCtx { ready_providers: vec!["claude".into(), "codex".into()], models: vec!["claude:claude-opus-5-5".into()], changed_files: vec!["src/a.rs".into()], skills: vec![uifmt::SkillChoice { name: "db".into(), description: "Query the db".into(), hint: "[table]".into(), ..Default::default() }, uifmt::SkillChoice { name: "lint".into(), ..Default::default() }], mcp_servers: Vec::new(), mcp_logins: Vec::new(), panels: Vec::new(), own_commands: vec![uifmt::SkillChoice { name: "tidy".into(), description: "Tidy up".into(), ..Default::default() }, uifmt::SkillChoice { name: "kit:help-me".into(), hint: "[who]".into(), of: Whose::Plugin, ..Default::default() }, uifmt::SkillChoice { name: "exit-survey".into(), of: Whose::Project, ..Default::default() }, uifmt::SkillChoice { name: "tidy-all".into(), ..Default::default() }] };
        build(before, &ctx, Path::new("/nonexistent-project"), &["src/lib.rs".into(), "src/tui/menu.rs".into()])
    }

    fn labels(m: &Menu) -> Vec<&str> {
        m.items.iter().map(|i| i.replacement.as_str()).collect()
    }

    #[test]
    fn a_slash_lists_every_command_in_table_order_with_its_description() {
        let m = menu("/").expect("a menu");
        assert_eq!(m.items.len(), COMMANDS.len() + 4, "and what was added, last");
        assert_eq!(m.items[0].replacement, "/model", "grouped by purpose, not alphabetical: /clear is not first");
        assert!(m.items[0].detail.contains("Pin a model"));
        assert_eq!(m.title, "commands");
    }

    #[test]
    fn commands_carry_their_group_and_the_menu_keeps_what_was_typed() {
        let m = menu("/mo").expect("a menu");
        assert_eq!((m.typed.as_str(), m.items[0].group), ("/mo", Some("Model & routing")));
        let m = menu("/mode ").expect("choices");
        assert_eq!((m.typed.as_str(), m.items[0].group), ("", None));
        assert_eq!(menu("see @tm").expect("files").typed, "@tm");
    }

    #[test]
    fn typing_narrows_prefix_first_then_substring_then_letters_in_order() {
        let m = menu("/re").expect("a menu");
        assert_eq!(&labels(&m)[..3], &["/rename", "/resume", "/rewind"]);
        let m = menu("/dif").expect("a menu");
        assert_eq!(labels(&m), vec!["/diff"]);
        let m = menu("/prv").expect("letters in order");
        assert!(labels(&m).contains(&"/provider") && labels(&m).contains(&"/providers"));
        let m = menu("/he").expect("a menu");
        assert_eq!(labels(&m)[0], "/help", "a prefix match comes before orc-he-strate");
        let m = menu("/hl").expect("letters in order");
        assert_eq!(labels(&m), vec!["/help", "/health", "/kit:help-me"]);
        assert!(menu("/zzz").is_none());
    }

    #[test]
    fn what_the_person_and_their_plugins_added_is_there_after_kaels_own() {
        let m = menu("/help").expect("a menu");
        assert_eq!(labels(&m), ["/help", "/kit:help-me"]);
        assert_eq!((m.items[1].group, m.items[1].usage.as_str(), m.items[1].then), (Some("From plugins"), "[who]", Then::Arguments));
        let m = menu("/tid").expect("a menu");
        assert_eq!((labels(&m), m.items[0].group, m.items[0].then), (vec!["/tidy", "/tidy-all"], Some("Yours"), Then::Run));
        assert_eq!(m.items.iter().map(|item| item.detail.as_str()).collect::<Vec<_>>(), ["Tidy up", "No description"]);
        let all = menu("/").unwrap().items;
        assert_eq!(all[COMMANDS.len()..].iter().map(|item| item.group.unwrap()).collect::<Vec<_>>(), ["Yours", "Yours", "From this project", "From plugins"], "each heading once");
        let theirs = menu("/exi").unwrap().items.remove(0);
        assert_eq!((theirs.group, theirs.detail.as_str()), (Some("From this project"), "From this project: No description"));
        assert!(menu("/exit").is_none(), "Enter after /exit quits");
    }

    #[test]
    fn commands_say_whether_they_run_or_take_arguments() {
        let m = menu("/hel").expect("a menu");
        assert_eq!(m.items[0].then, Then::Run);
        let m = menu("/mode").expect("a menu");
        assert_eq!(m.items[0].then, Then::Arguments);
        assert_eq!((m.items[0].label.as_str(), m.items[0].usage.as_str()), ("/mode", "[ask|edit|plan|auto]"));
    }

    #[test]
    fn after_a_command_its_choices_are_offered() {
        let m = menu("/mode ").expect("choices");
        assert_eq!(labels(&m), vec!["ask", "edit", "plan", "auto"]);
        assert_eq!(m.from, 6);
        assert!(m.items.iter().all(|i| i.then == Then::Run));
        let m = menu("/model co").expect("choices");
        assert_eq!(labels(&m), vec!["codex"]);
        let m = menu("/permissions ").expect("choices");
        assert_eq!(m.items[0].then, Then::Arguments, "`allow` needs a rule after it");
    }

    #[test]
    fn skill_offers_the_skills_with_their_descriptions() {
        let m = menu("/skill ").expect("choices");
        assert_eq!(labels(&m), vec!["db", "lint"]);
        assert_eq!(m.title, "skills");
        assert_eq!((m.items[0].usage.as_str(), m.items[0].detail.as_str(), m.items[0].then), ("[table]", "Query the db", Then::Arguments));
        assert_eq!(m.items[1].then, Then::Run, "a skill with no arguments runs at once");
        assert_eq!(labels(&menu("/skill l").unwrap()), vec!["lint"]);
        assert!(menu("/skill db ").is_none() && menu("/skill db l").is_none() && menu("/skill zzz").is_none());
        let ctx = CompleteCtx { skills: ["address", "kit:go"].map(|name| uifmt::SkillChoice { name: name.into(), ..Default::default() }).to_vec(), ..Default::default() };
        let at = |line: &str| build(line, &ctx, Path::new("/none"), &[]);
        assert_eq!(labels(&at("/skill g").unwrap()), ["kit:go"], "by the part after its plugin too");
        assert!(at("/skill add").is_none() && at("/skill ad").is_some(), "Enter after an old word runs the word, not a skill that starts like it");
    }

    #[test]
    fn an_at_word_offers_tracked_files_and_prose_offers_nothing() {
        let m = menu("look at @men").expect("files");
        assert_eq!(m.from, 8);
        assert_eq!(labels(&m), vec!["@src/tui/menu.rs"]);
        assert!(menu("just words").is_none());
    }

    #[test]
    fn scattered_letters_find_a_file_when_no_name_starts_with_them() {
        let m = menu("see @tm").expect("fuzzy files");
        assert_eq!(labels(&m), vec!["@src/tui/menu.rs"]);
        assert_eq!(m.items[0].replacement, "@src/tui/menu.rs");
        assert!(menu("see @qqq").is_none());
    }

    #[test]
    fn the_selection_wraps_and_stays_in_view() {
        let mut m = menu("/").expect("a menu");
        m.up();
        assert_eq!(m.selected, m.items.len() - 1);
        assert_eq!(m.first_shown(), m.items.len() - MENU_ROWS);
        m.down();
        assert_eq!((m.selected, m.first_shown()), (0, 0));
    }

    #[test]
    fn the_name_typed_whole_is_the_one_that_enter_takes() {
        let of = |name: &str| uifmt::SkillChoice { name: name.into(), of: Whose::Plugin, ..Default::default() };
        let all = vec![of("kit:commit-push"), of("kit:commit")];
        let ctx = CompleteCtx { skills: all.clone(), own_commands: all, ..Default::default() };
        let first = |before: &str, ctx: &CompleteCtx| build(before, ctx, Path::new("/nonexistent-project"), &[]).unwrap().items[0].replacement.clone();
        assert_eq!(first("/kit:commit", &ctx), "/kit:commit");
        let capitals = vec![of("kit:Run"), of("kit:run")];
        let caps = CompleteCtx { skills: capitals.clone(), own_commands: capitals, ..Default::default() };
        let got = (first("/skill kit:commit", &ctx), first("/kit:run", &caps), first("/skill kit:run", &caps));
        assert_eq!(got, ("kit:commit".into(), "/kit:run".into(), "kit:run".into()));
    }
}
