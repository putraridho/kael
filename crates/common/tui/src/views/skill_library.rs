//! `/skill` on the full screen: the skills this session can call, with a filter, tabs by
//! where they come from, and the selected skill's detail beside the list (under it on a
//! narrow screen). The detail shows the whole prompt the skill runs, so it can be read
//! before it is trusted. The popular skills on skills.sh that are not installed yet follow the
//! local ones, under their own tab.
//!
//! ```text
//! ━━ SKILL LIBRARY ──────────────────── 3 skills ┊ release
//! All 3   Project 2   Yours 1                     ┊ project · /release [version]
//! › filter skills                                 ┊ Bump, changelog and release.
//! ──────────────────────────────────────────────  ┊
//!   name         from      usage                  ┊ SAFETY ─────────────────
//! ▸ release      project   /release [version]     ┊ runs in your current mode
//!   db           yours     /db [table]            ┊ FILE ───────────────────
//! [↑↓] move   [←→] tab   [⏎] run   [esc] close    ┊ .jev/skills/release/SKILL.md
//! /skill add search                               ┊ ┆ 1. Read the version.
//! ```
//!
//! Typing narrows the list, ←→ change tab, Enter runs the selected skill (as `/skill <name>`)
//! or installs a skills.sh one, Esc clears the filter, then closes. `/skill add <search>`
//! searches the whole registry, `/skill new <name>` starts one here.

use crossterm::event::{KeyCode, KeyEvent};
use kael_approval::application::extension_library::{Entry, Origin};
use kael_backend::infrastructure::skills_registry::Skill;

use crate::input::editor::Editor;
use crate::render::extension_view::compact;
use crate::render::look::{self, keys, list_row, menu_top, section, Look};
use crate::render::width::pad_to_width;
use crate::render::{display_width, truncate_to_width};
use crate::views::interactive::{field_key, is_cancel, Drawn, Interactive, ListCursor, Step};

/// One skill as the library shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillItem {
    pub name: String,
    pub origin: String,
    pub usage: String,
    pub description: String,
    /// The mode it runs under, in words.
    pub mode: String,
    pub path: String,
    pub body: String,
    /// Set for a skill that is only on skills.sh: choosing it installs it.
    pub offer: Option<Skill>,
}

/// The origin of a skill that is not installed yet.
const REGISTRY: &str = "skills.sh";

/// What was chosen in the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chosen {
    /// Run the installed skill of this name.
    Run(String),
    /// Install this skill from skills.sh.
    Install(Skill),
}

impl From<&Entry> for SkillItem {
    fn from(e: &Entry) -> Self {
        let origin = match &e.origin {
            Origin::Project => "project".to_string(),
            Origin::User => "yours".to_string(),
            Origin::Extension(name) => name.clone(),
        };
        let mode = e.meta.mode.map_or_else(|| "your mode".to_string(), |m| format!("{m} mode"));
        Self { name: e.name.clone(), origin, usage: e.usage(), description: e.meta.description.clone(), mode, path: e.path.display().to_string(), body: e.steps.first().map(|s| s.body.clone()).unwrap_or_default(), offer: None }
    }
}

impl SkillItem {
    /// A skills.sh row: its install count stands where the usage would.
    fn offered(s: Skill) -> Self {
        Self { name: s.skill_id.clone(), origin: REGISTRY.into(), usage: format!("{} installs", compact(s.installs)), description: String::new(), mode: String::new(), path: s.source.clone(), body: String::new(), offer: Some(s) }
    }

    /// The file shown from `dir` when it is inside it (`.jev/skills/release/SKILL.md`).
    pub fn relative_to(mut self, dir: &std::path::Path) -> Self {
        if let Ok(rel) = std::path::Path::new(&self.path).strip_prefix(dir) {
            self.path = rel.display().to_string();
        }
        self
    }
}

/// The widest the detail column is drawn.
const DETAIL_MAX: usize = 44;
/// Under this many columns the detail goes under the list.
const SIDE_BY_SIDE: usize = 90;
/// The column between the list and the detail.
const DIVIDER: &str = " ┊ ";

pub struct SkillLibrary {
    skills: Vec<SkillItem>,
    /// The tabs: `All`, then each origin that has skills.
    tabs: Vec<String>,
    tab: usize,
    filter: Editor,
    cursor: ListCursor,
    /// Why skills.sh could not be listed.
    registry_error: Option<String>,
}

impl SkillLibrary {
    pub fn new(skills: Vec<SkillItem>) -> Self {
        let mut tabs = vec!["all".to_string()];
        for s in &skills {
            if !tabs.contains(&s.origin) {
                tabs.push(s.origin.clone());
            }
        }
        Self { skills, tabs, tab: 0, filter: Editor::default(), cursor: ListCursor::default(), registry_error: None }
    }

    /// Add what skills.sh listed after the local skills, leaving out those already here; a
    /// failed listing is shown as a line and the local skills stay.
    pub fn with_registry(self, listed: Result<Vec<Skill>, String>) -> Self {
        let mut skills = self.skills;
        match listed {
            Ok(found) => {
                let new: Vec<SkillItem> = found.into_iter().filter(|f| !skills.iter().any(|s| s.name == f.skill_id)).map(SkillItem::offered).collect();
                skills.extend(new);
                Self::new(skills)
            }
            Err(e) => Self { registry_error: Some(e), ..Self::new(skills) },
        }
    }

    pub fn is_empty(&self) -> bool {
        self.skills.is_empty()
    }

    /// The key hints; Enter says what it does to the selected skill.
    fn hints(&self, width: usize, lk: &Look) -> String {
        let offered = self.visible().get(self.cursor.selected).is_some_and(|s| s.offer.is_some());
        let enter = if offered { "install" } else { "run" };
        keys(&[("↑↓", "move"), ("←→", "tab"), ("⏎", enter), ("esc", "close"), ("/skill add", "search")], width, lk)
    }

    /// The skills on the tab that match the filter: every word is in the name, the
    /// description or the origin.
    fn visible(&self) -> Vec<&SkillItem> {
        let words: Vec<String> = self.filter.text().split_whitespace().map(str::to_lowercase).collect();
        self.skills
            .iter()
            .filter(|s| self.tab == 0 || s.origin == self.tabs[self.tab])
            .filter(|s| {
                let hay = format!("{} {} {}", s.name, s.description, s.origin).to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .collect()
    }

    fn tab_row(&self, width: usize, lk: &Look) -> String {
        let pieces: Vec<String> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let n = if i == 0 { self.skills.len() } else { self.skills.iter().filter(|s| &s.origin == t).count() };
                let mut word = t.clone();
                if word != REGISTRY {
                    word[..1].make_ascii_uppercase();
                }
                let text = format!("{word} {n}");
                if i == self.tab {
                    lk.strong(&text)
                } else {
                    lk.faint(&text)
                }
            })
            .collect();
        truncate_to_width(&pieces.join("   "), width)
    }

    fn list(&self, width: usize, height: usize, lk: &Look) -> (Vec<String>, Option<(usize, usize)>) {
        let shown = self.visible();
        let mut rows = vec![menu_top("skill library", &crate::render::text::plural(self.skills.len(), "skill", "skills"), width, lk), self.tab_row(width, lk)];
        let before = display_width(&crate::render::clean(&self.filter.text()[..self.filter.cursor()]));
        let cursor = Some((rows.len(), (2 + before).min(width.saturating_sub(1))));
        rows.extend(look::input_line("›", &crate::render::clean(self.filter.text()), "filter skills", width, false, lk));
        let name_w = shown.iter().map(|s| display_width(&s.name)).max().unwrap_or(4).clamp(4, width / 3);
        let from_w = shown.iter().map(|s| display_width(&s.origin)).max().unwrap_or(4).clamp(4, 16);
        let line = |name: &str, from: &str, usage: &str| format!("{}  {}  {usage}", pad_to_width(&truncate_to_width(name, name_w), name_w), pad_to_width(&truncate_to_width(from, from_w), from_w));
        if let Some(e) = &self.registry_error {
            rows.push(truncate_to_width(&lk.alert(&format!("✗ {}", crate::render::clean(e))), width));
        }
        if shown.is_empty() {
            rows.push(lk.faint("  No skill matches."));
        } else {
            rows.push(truncate_to_width(&lk.faint(&format!("  {}", line("name", "from", "usage"))), width));
        }
        let page = height.saturating_sub(rows.len() + 2).max(1);
        for i in self.cursor.window(shown.len(), page) {
            let s = shown[i];
            rows.push(list_row(i == self.cursor.selected, &line(&s.name, &s.origin, &s.usage), width, lk));
        }
        (rows, cursor)
    }

    fn detail(&self, width: usize, lk: &Look) -> Vec<String> {
        let shown = self.visible();
        let Some(s) = shown.get(self.cursor.selected.min(shown.len().saturating_sub(1))) else { return Vec::new() };
        let fit = |t: String| truncate_to_width(&t, width);
        let mut rows = vec![fit(lk.strong(&s.name)), fit(lk.faint(&format!("{} · {}", s.origin, s.usage))), String::new()];
        if !s.description.is_empty() {
            rows.extend(crate::render::wrap_to_width(&crate::render::clean(&s.description), width).iter().map(|l| lk.ink(l)));
            rows.push(String::new());
        }
        if let Some(offer) = &s.offer {
            rows.push(section("safety", "", width, lk));
            rows.extend(crate::render::wrap_to_width("not installed: ⏎ saves it in this project's skills; read it before you run it", width).iter().map(|l| lk.secondary(l)));
            rows.push(String::new());
            rows.push(section("source", "", width, lk));
            rows.push(fit(lk.secondary(&crate::render::clean(&offer.source))));
            return rows;
        }
        rows.push(section("safety", "", width, lk));
        rows.push(fit(lk.secondary(&format!("runs in {}{}", s.mode, if s.mode == "your mode" { "" } else { " (never widens yours)" }))));
        rows.push(String::new());
        rows.push(section("file", "", width, lk));
        rows.push(fit(lk.secondary(&s.path)));
        let body: Vec<String> = crate::render::wrap_to_width(&crate::render::clean(&s.body), width.saturating_sub(2))
            .into_iter()
            .filter(|l| !l.trim().is_empty())
            .map(|l| fit(format!("{}{}", lk.rule_ink("┆ "), lk.faint(&l))))
            .collect();
        if !body.is_empty() {
            rows.push(String::new());
            rows.extend(body);
        }
        rows
    }
}

impl Interactive for SkillLibrary {
    type Out = Option<Chosen>;

    fn key(&mut self, k: &KeyEvent) -> Step<Self::Out> {
        let len = self.visible().len();
        if self.cursor.key(k, len, 10) {
            return Step::Stay;
        }
        match k.code {
            KeyCode::Esc if !self.filter.is_empty() => {
                self.filter.take();
                self.cursor.reset();
            }
            _ if is_cancel(k) => return Step::Done(None),
            KeyCode::Enter => {
                let shown = self.visible();
                if let Some(s) = shown.get(self.cursor.selected) {
                    return Step::Done(Some(s.offer.clone().map_or_else(|| Chosen::Run(s.name.clone()), Chosen::Install)));
                }
            }
            KeyCode::Right | KeyCode::Tab => {
                self.tab = (self.tab + 1) % self.tabs.len();
                self.cursor.reset();
            }
            KeyCode::Left | KeyCode::BackTab => {
                self.tab = (self.tab + self.tabs.len() - 1) % self.tabs.len();
                self.cursor.reset();
            }
            _ => {
                if field_key(&mut self.filter, k) {
                    self.cursor.reset();
                }
            }
        }
        Step::Stay
    }

    fn paste(&mut self, text: &str) {
        self.filter.insert_str(&text.split_whitespace().collect::<Vec<_>>().join(" "));
        self.cursor.reset();
    }

    fn draw(&self, width: usize, height: usize, lk: &Look) -> Drawn {
        let hints = self.hints(width, lk);
        if width < SIDE_BY_SIDE {
            let (mut rows, cursor) = self.list(width, height.saturating_sub(8), lk);
            rows.push(look::dashed(width, lk));
            rows.extend(self.detail(width, lk).into_iter().take(6));
            rows.push(String::new());
            rows.push(hints);
            rows.truncate(height);
            return Drawn { rows, cursor };
        }
        let dw = (width * 2 / 5).min(DETAIL_MAX);
        let lw = width - dw - display_width(DIVIDER);
        let (mut left, cursor) = self.list(lw, height, lk);
        let body = height.saturating_sub(1).max(left.len());
        left.resize(body.saturating_sub(1), String::new());
        left.push(String::new());
        left.push(self.hints(lw, lk));
        let right = self.detail(dw, lk);
        let rows = left
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let r = right.get(i).cloned().unwrap_or_default();
                truncate_to_width(format!("{}{}{r}", pad_to_width(l, lw), lk.rule_ink(DIVIDER)).trim_end(), width)
            })
            .collect();
        Drawn { rows, cursor }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Style;
    use crate::views::interactive::{plain, press_all};

    fn lk() -> Look {
        Look::with(Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK)
    }

    fn item(name: &str, origin: &str, description: &str) -> SkillItem {
        SkillItem { name: name.into(), origin: origin.into(), usage: format!("/{name}"), description: description.into(), mode: "your mode".into(), path: format!(".jev/skills/{name}/SKILL.md"), body: "1. Read the version.\n2. Bump it.".into(), offer: None }
    }

    fn library() -> SkillLibrary {
        SkillLibrary::new(vec![item("release", "project", "Bump, changelog and release."), item("db", "yours", "Query the database."), item("review", "project", "Review a change.")])
    }

    #[test]
    fn the_library_lists_skills_beside_the_selected_ones_detail() {
        let rows = library().draw(100, 20, &lk()).rows;
        assert_eq!(rows.len(), 20);
        assert!(rows[0].starts_with("━━ SKILL LIBRARY ─") && rows[0].contains("3 skills ┊ release"), "{rows:#?}");
        assert!(rows[1].starts_with("All 3   Project 2   Yours 1") && rows[1].ends_with("project · /release"), "{rows:#?}");
        assert!(rows[4].starts_with("  name     from     usage"), "{rows:#?}");
        assert!(rows[5].starts_with("▸ release  project  /release"), "{rows:#?}");
        assert!(rows.iter().any(|r| r.contains("┊ SAFETY ─")) && rows.iter().any(|r| r.contains("┆ 1. Read the version.")), "{rows:#?}");
        assert!(rows[19].starts_with("[↑↓] move   [←→] tab   [⏎] run   [esc] close"), "{rows:#?}");
        assert!(rows.iter().all(|r| display_width(r) <= 100));
    }

    #[test]
    fn typing_filters_tabs_narrow_and_enter_runs() {
        let mut lib = library();
        for c in "data".chars() {
            lib.key(&plain(KeyCode::Char(c)));
        }
        assert_eq!(lib.visible().len(), 1);
        assert_eq!(press_all(&mut lib, &[plain(KeyCode::Enter)]), Some(Some(Chosen::Run("db".into()))));
        let mut lib = library();
        lib.key(&plain(KeyCode::Right));
        assert_eq!(lib.visible().iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["release", "review"]);
        lib.key(&plain(KeyCode::Down));
        assert_eq!(press_all(&mut lib, &[plain(KeyCode::Enter)]), Some(Some(Chosen::Run("review".into()))));
    }

    fn offered(id: &str) -> Skill {
        Skill { skill_id: id.into(), name: id.into(), source: "vercel-labs/skills".into(), installs: 24_500 }
    }

    #[test]
    fn skills_sh_follows_the_local_skills_and_enter_installs_one() {
        let mut lib = library().with_registry(Ok(vec![offered("db"), offered("find-skills")]));
        let rows = lib.draw(100, 20, &lk()).rows;
        assert!(rows[1].starts_with("All 4   Project 2   Yours 1   skills.sh 1"), "an installed one is not offered again: {rows:#?}");
        assert!(rows.iter().any(|r| r.contains("find-skills  skills.sh  24.5k installs")), "{rows:#?}");
        lib.key(&plain(KeyCode::Left));
        let rows = lib.draw(100, 20, &lk()).rows;
        assert!(rows[19].contains("[⏎] install") && rows.iter().any(|r| r.contains("vercel-labs/skills")), "{rows:#?}");
        assert_eq!(press_all(&mut lib, &[plain(KeyCode::Enter)]), Some(Some(Chosen::Install(offered("find-skills")))));
    }

    #[test]
    fn a_failed_listing_keeps_the_local_skills() {
        let rows = library().with_registry(Err("could not reach skills.sh".into())).draw(100, 20, &lk()).rows;
        assert!(rows.iter().any(|r| r.contains("✗ could not reach skills.sh")) && rows.iter().any(|r| r.starts_with("▸ release")), "{rows:#?}");
    }

    #[test]
    fn esc_clears_the_filter_then_closes_and_a_narrow_screen_stacks() {
        let mut lib = library();
        lib.key(&plain(KeyCode::Char('z')));
        assert_eq!(lib.key(&plain(KeyCode::Esc)), Step::Stay);
        assert_eq!(lib.visible().len(), 3);
        assert_eq!(lib.key(&plain(KeyCode::Esc)), Step::Done(None));
        let rows = library().draw(60, 24, &lk()).rows;
        assert!(rows.iter().any(|r| r.starts_with("┄┄┄")) && rows.iter().all(|r| display_width(r) <= 60), "{rows:#?}");
    }
}
