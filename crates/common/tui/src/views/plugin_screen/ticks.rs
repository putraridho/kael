//! The AIs that a page adds a plugin to or deletes it from: `✓ claude   ○ codex`.

use crossterm::event::{KeyCode, KeyEvent};
use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::Provider;

use crate::render::look::{marker, Look};
use crate::render::{display_width, truncate_to_width};
use crate::views::page::wrapped;

#[derive(Default)]
pub(super) struct Ticks {
    /// Each AI, whether it is ticked, and why it can't be.
    all: Vec<(Provider, bool, Option<String>)>,
    at: usize,
}

impl Ticks {
    /// Those that can be ticked start so: `only` these, unless that is none of them.
    pub fn new(all: impl IntoIterator<Item = (Provider, Option<String>)>, only: &[Provider]) -> Self {
        let mut all: Vec<_> = all.into_iter().map(|(provider, why_not)| (provider, why_not.is_none(), why_not)).collect();
        if all.iter().any(|(provider, can, _)| *can && only.contains(provider)) {
            all.iter_mut().for_each(|(provider, on, _)| *on &= only.contains(provider));
        }
        let at = all.iter().position(|(_, on, _)| *on).unwrap_or(0);
        Self { all, at }
    }

    pub fn ticked(&self) -> Vec<Provider> {
        self.all.iter().filter(|(_, on, _)| *on).map(|(provider, ..)| *provider).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// What a yes does: `add it to claude, codex`, or `add it` where a row has no room for that next
    /// to the way out.
    pub fn yes(&self, does: &str, whom: &str, width: usize) -> String {
        const BESIDES: usize = 22;
        let whole = format!("{does} {whom} {}", self.names());
        if self.all.is_empty() || display_width(&whole) + BESIDES > width { does.into() } else { whole }
    }

    fn names(&self) -> String {
        self.ticked().into_iter().map(Provider::name).collect::<Vec<_>>().join(", ")
    }

    /// Whether there is anything to choose.
    pub fn has_a_choice(&self) -> bool {
        self.all.iter().filter(|(.., why_not)| why_not.is_none()).count() > 1
    }

    pub fn key(&mut self, k: &KeyEvent) -> bool {
        match k.code {
            KeyCode::Left => self.at = self.at.saturating_sub(1),
            KeyCode::Right => self.at = (self.at + 1).min(self.all.len().saturating_sub(1)),
            KeyCode::Char(' ') => {
                if let Some((_, on, None)) = self.all.get_mut(self.at) {
                    *on = !*on;
                }
            }
            _ => return false,
        }
        true
    }

    pub fn rows(&self, width: usize, lk: &Look) -> Vec<String> {
        let mut rows = vec![String::new()];
        for (at, (provider, on, _)) in self.all.iter().enumerate() {
            let text = format!("{} {}", if *on { "✓" } else { "○" }, provider.name());
            let here = at == self.at && self.has_a_choice();
            let tick = format!("{}{}", marker(here), if here { lk.strong(&text) } else if *on { lk.secondary(&text) } else { lk.faint(&text) });
            match rows.last_mut() {
                Some(row) if row.is_empty() => *row = tick,
                Some(row) if display_width(row) + 1 + display_width(&tick) <= width => *row = format!("{row} {tick}"),
                _ => rows.push(tick),
            }
        }
        let mut rows: Vec<String> = rows.iter().map(|row| truncate_to_width(row, width)).collect();
        for (provider, _, why_not) in &self.all {
            rows.extend(why_not.iter().flat_map(|why| wrapped(&visible(&format!("{}: {why}", provider.name())), width.saturating_sub(2), |l| format!("  {}", lk.faint(l)))));
        }
        rows
    }
}
