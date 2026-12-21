//! The skills.sh registry on the full screen: the skills a search found, narrowed by what is
//! typed, with Enter installing the selected one into the project. The caller fetches the
//! list before opening the view and writes the files after it returns, so the view is pure
//! state and unit-tested like the rest.
//!
//! ```text
//! ━━ SKILL REGISTRY ────────────────────────────── 60 skills
//! › react
//! ──────────────────────────────────────────────────────
//!   name                      source                 installs
//! ▸ Web Design Guidelines     vercel-labs/skills     24.5k
//!   Frontend Design           anthropics/skills      17.2k
//!   …
//! ──────────────────────────────────────────────────────
//!   Web Design Guidelines · vercel-labs/skills · installs as /web-design-guidelines
//! [↑↓] move   [⏎] install   [esc] close
//! ```

use crossterm::event::{KeyCode, KeyEvent};
use kael_backend::infrastructure::skills_registry::Skill;

use crate::input::editor::Editor;
use crate::render::extension_view::compact;
use crate::render::look::{self, keys, list_row, menu_top, Look};
use crate::render::width::pad_to_width;
use crate::render::{display_width, truncate_to_width};
use crate::views::interactive::{field_key, is_cancel, Drawn, Interactive, ListCursor, Step};

/// The widest the list is drawn.
const FORM_MAX: usize = 88;

/// The name a skill is shown and installed under: its display name, or its id when the
/// registry sent no name.
fn label(s: &Skill) -> &str {
    if s.name.is_empty() { &s.skill_id } else { &s.name }
}

/// The registry list: the skills fetched from skills.sh, and why it is empty when the fetch
/// failed.
pub struct SkillRegistry {
    skills: Vec<Skill>,
    error: Option<String>,
    filter: Editor,
    cursor: ListCursor,
}

impl SkillRegistry {
    pub fn new(skills: Vec<Skill>, error: Option<String>) -> Self {
        Self { skills, error, filter: Editor::default(), cursor: ListCursor::default() }
    }

    /// The skills that match what was typed: every word, in any case, in the name, id or
    /// source.
    fn visible(&self) -> Vec<&Skill> {
        let words: Vec<String> = self.filter.text().split_whitespace().map(str::to_lowercase).collect();
        self.skills
            .iter()
            .filter(|s| {
                let hay = format!("{} {} {}", s.name, s.skill_id, s.source).to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .collect()
    }
}

impl Interactive for SkillRegistry {
    /// The skill to install.
    type Out = Option<Skill>;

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
                    return Step::Done(Some((*s).clone()));
                }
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
        let width = width.min(FORM_MAX);
        let shown = self.visible();
        let mut rows = vec![menu_top("skill registry", &format!("{} skills", self.skills.len()), width, lk)];
        let before = display_width(&crate::render::clean(&self.filter.text()[..self.filter.cursor()]));
        let cursor = Some((rows.len(), (2 + before).min(width.saturating_sub(1))));
        rows.extend(look::input_line("›", &crate::render::clean(self.filter.text()), "filter results", width, false, lk));
        if let Some(e) = &self.error {
            rows.push(truncate_to_width(&lk.alert(&format!("✗ {e}")), width));
        } else if shown.is_empty() {
            rows.push(lk.faint("  No skill matches."));
        }
        let name_w = shown.iter().map(|s| display_width(label(s))).max().unwrap_or(4).clamp(4, width / 3);
        let from_w = shown.iter().map(|s| display_width(&s.source)).max().unwrap_or(4).clamp(4, 24);
        let line = |name: &str, from: &str, n: &str| format!("{}  {}  {n}", pad_to_width(&truncate_to_width(name, name_w), name_w), pad_to_width(&truncate_to_width(from, from_w), from_w));
        if !shown.is_empty() {
            rows.push(truncate_to_width(&lk.faint(&format!("  {}", line("name", "source", "installs"))), width));
        }
        let page = height.saturating_sub(rows.len() + 5).max(1);
        for i in self.cursor.window(shown.len(), page) {
            let s = shown[i];
            rows.push(list_row(i == self.cursor.selected, &line(label(s), &s.source, &compact(s.installs)), width, lk));
        }
        if let Some(s) = shown.get(self.cursor.selected) {
            rows.push(look::dashed(width, lk));
            rows.push(truncate_to_width(&format!("{}  {}", lk.ink(label(s)), lk.secondary(&format!("{} · installs as /{}", s.source, s.skill_id))), width));
        }
        rows.push(String::new());
        rows.push(keys(&[("↑↓", "move"), ("⏎", "install"), ("esc", "close")], width, lk));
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

    fn skill(id: &str, name: &str, source: &str, installs: u64) -> Skill {
        Skill { skill_id: id.into(), name: name.into(), source: source.into(), installs }
    }

    fn registry() -> SkillRegistry {
        SkillRegistry::new(
            vec![
                skill("web-design-guidelines", "Web Design Guidelines", "vercel-labs/skills", 24_500),
                skill("frontend-design", "Frontend Design", "anthropics/skills", 17_200),
                skill("find-skills", "", "vercel-labs/skills", 340),
            ],
            None,
        )
    }

    #[test]
    fn the_registry_lists_skills_with_install_counts() {
        let rows = registry().draw(88, 20, &lk()).rows;
        assert!(rows[0].starts_with("━━ SKILL REGISTRY ─") && rows[0].contains("3 skills"), "{rows:#?}");
        assert!(rows.iter().any(|r| r.starts_with("  name")) && rows.iter().any(|r| r.contains("24.5k")), "{rows:#?}");
        assert!(rows.iter().any(|r| r.starts_with("▸ Web Design Guidelines  vercel-labs/skills")), "{rows:#?}");
        assert!(rows.iter().any(|r| r.contains("installs as /web-design-guidelines")), "{rows:#?}");
        assert!(rows.last().unwrap().starts_with("[↑↓] move"), "{rows:#?}");
        assert!(rows.iter().all(|r| display_width(r) <= 88));
    }

    #[test]
    fn typing_narrows_and_enter_installs_the_id() {
        let mut reg = registry();
        for c in "find".chars() {
            reg.key(&plain(KeyCode::Char(c)));
        }
        assert_eq!(reg.visible().len(), 1);
        assert_eq!(reg.visible()[0].skill_id, "find-skills", "a missing display name still matches by id");
        assert_eq!(press_all(&mut reg, &[plain(KeyCode::Enter)]).map(|s| s.map(|s| s.skill_id)), Some(Some("find-skills".into())));
        let mut reg = registry();
        assert_eq!(press_all(&mut reg, &[plain(KeyCode::Esc)]), Some(None));
    }

    #[test]
    fn a_failed_fetch_is_shown_instead_of_an_empty_list() {
        let rows = SkillRegistry::new(vec![], Some("could not reach skills.sh".into())).draw(60, 20, &lk()).rows;
        assert!(rows.iter().any(|r| r.contains("✗ could not reach skills.sh")), "{rows:#?}");
    }
}
