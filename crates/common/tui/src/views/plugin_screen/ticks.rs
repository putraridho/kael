//! The AIs that a page adds a plugin to or deletes it from: `✓ claude   ○ codex`.

use crossterm::event::{KeyCode, KeyEvent};
use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::Provider;

use crate::render::look::{marker, Look};
use crate::render::{display_width, truncate_to_width};
use crate::views::page::wrapped;

#[derive(Default)]
pub(super) struct Ticks {
    all: Vec<Tick>,
    at: usize,
}

pub(super) struct Tick {
    pub provider: Provider,
    /// The marketplace, where the AIs have another one each.
    pub from: Option<String>,
    pub is_on: bool,
    /// Why it can't be ticked.
    pub why_not: Option<String>,
}

impl Ticks {
    pub fn new(all: impl IntoIterator<Item = Tick>) -> Self {
        Self::as_they_are(all.into_iter().map(|one| Tick { is_on: one.is_on && one.why_not.is_none(), ..one }))
    }

    /// With a tick also at one that can't be changed.
    pub fn as_they_are(all: impl IntoIterator<Item = Tick>) -> Self {
        let all: Vec<Tick> = all.into_iter().collect();
        let at = all.iter().position(|one| one.is_on && one.why_not.is_none()).or_else(|| all.iter().position(|one| one.why_not.is_none())).unwrap_or(0);
        Self { all, at }
    }

    pub fn ticked(&self) -> Vec<Provider> {
        self.all.iter().filter(|one| one.is_on).map(|one| one.provider).collect()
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
        let can = || self.all.iter().filter(|one| one.why_not.is_none());
        can().count() > 1 || can().any(|one| !one.is_on)
    }

    pub fn key(&mut self, k: &KeyEvent) -> bool {
        match k.code {
            KeyCode::Left => self.at = self.at.saturating_sub(1),
            KeyCode::Right => self.at = (self.at + 1).min(self.all.len().saturating_sub(1)),
            KeyCode::Char(' ') => {
                if let Some(one) = self.all.get_mut(self.at).filter(|one| one.why_not.is_none()) {
                    one.is_on = !one.is_on;
                }
            }
            _ => return false,
        }
        true
    }

    pub fn rows(&self, width: usize, lk: &Look) -> Vec<String> {
        let mut rows = vec![String::new()];
        for (at, one) in self.all.iter().enumerate() {
            let from = one.from.as_ref().map(|from| format!(" · {}", visible(from))).unwrap_or_default();
            let text = format!("{} {}{from}", if one.is_on { "✓" } else { "○" }, one.provider.name());
            let here = at == self.at && self.has_a_choice();
            let tick = format!("{}{}", marker(here), if here { lk.strong(&text) } else if one.is_on { lk.secondary(&text) } else { lk.faint(&text) });
            match rows.last_mut() {
                Some(row) if row.is_empty() => *row = tick,
                Some(row) if display_width(row) + 1 + display_width(&tick) <= width => *row = format!("{row} {tick}"),
                _ => rows.push(tick),
            }
        }
        let mut rows: Vec<String> = rows.iter().map(|row| truncate_to_width(row, width)).collect();
        for Tick { provider, why_not, .. } in &self.all {
            rows.extend(why_not.iter().flat_map(|why| wrapped(&visible(&format!("{}: {why}", provider.name())), width.saturating_sub(2), |l| format!("  {}", lk.faint(l)))));
        }
        rows
    }
}
