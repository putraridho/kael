//! Panel mods: the person's own side panel, drawn by a program of theirs.
//!
//! A panel is a folder `<config>/panels/<name>/` with a `panel.json` naming a command
//! ([`found`]). `/panel <name>` picks it, and the pick is kept for the next session. While the
//! side panel shows, the panel's program is given a [`snapshot`] of what the built-in panel
//! knows, as one JSON object on stdin, and prints the lines to show ([`ink`] makes them safe
//! to draw). It runs on a thread of its own ([`runner`]): when the snapshot changes, at most
//! once every [`runner::GAP`], each run stopped after [`runner::TIMEOUT`].
//!
//! A panel only shows things. It is never told anything it could act on, and nothing it
//! prints reaches anything but the screen. What needs the person is never left to it: the
//! built-in NEEDS YOU card stays on top whatever the panel prints, and the box and the tab
//! title keep their counts. When a run fails the built-in panel comes back, with a line that
//! says why; three failures in a row and the panel is not run again until it is picked again.

pub mod found;
pub mod ink;
pub mod runner;
pub mod snapshot;
#[cfg(test)]
mod tests;

pub use found::PanelDef;
use ink::InkLine;
use runner::{Outcome, Runner};

/// Failures in a row after which a panel is not run again until it is picked again.
pub const FAILURES_MOST: u8 = 3;
/// The most lines read from a run.
const LINES_MOST: usize = 500;

/// The picked panel, its runs and what it last showed.
pub struct PanelMod {
    pub def: PanelDef,
    runner: Runner,
    /// The last snapshot offered, without its clock, to run only when something changed.
    offered: Option<String>,
    /// What the last good run printed; `None` before the first.
    pub lines: Option<Vec<InkLine>>,
    /// Why the last run failed, while the failures last.
    pub failed: Option<String>,
    failures: u8,
}

impl PanelMod {
    pub fn start(def: PanelDef) -> Self {
        let runner = Runner::start(def.clone());
        Self { def, runner, offered: None, lines: None, failed: None, failures: 0 }
    }

    /// A panel that already showed `output` (tests of how it is drawn).
    #[cfg(test)]
    pub fn showing(def: PanelDef, output: &str) -> Self {
        let mut m = Self::start(def);
        m.lines = Some(ink::ink_lines(output, LINES_MOST));
        m
    }

    /// A panel whose last `times` runs failed with `why` (tests of how that is drawn).
    #[cfg(test)]
    pub fn failing(def: PanelDef, why: &str, times: u8) -> Self {
        let mut m = Self::start(def);
        m.failed = Some(why.to_string());
        m.failures = times;
        m
    }

    /// The panel is not run any more: it failed [`FAILURES_MOST`] times in a row.
    pub fn gave_up(&self) -> bool {
        self.failures >= FAILURES_MOST
    }

    /// Run the panel on `snap` if it differs from the last one offered (its clock aside),
    /// and take in what earlier runs came to.
    pub fn feed(&mut self, snap: &snapshot::Snapshot) {
        self.collect();
        if self.gave_up() {
            return;
        }
        let key = serde_json::to_string(&snapshot::Snapshot { now_ms: 0, ..snap.clone() }).unwrap_or_default();
        if self.offered.as_deref() != Some(key.as_str()) {
            self.offered = Some(key);
            if let Ok(input) = serde_json::to_string(snap) {
                self.runner.offer(input);
            }
        }
    }

    /// Take in the outcomes of the runs that ended.
    pub fn collect(&mut self) {
        for outcome in self.runner.take() {
            match outcome {
                Outcome::Printed(text) => {
                    self.lines = Some(ink::ink_lines(&text, LINES_MOST));
                    self.failed = None;
                    self.failures = 0;
                }
                Outcome::Failed(why) => {
                    self.failed = Some(why);
                    self.failures = self.failures.saturating_add(1);
                }
            }
        }
    }

    /// A run is going, waits to go or has an outcome to take: the screen should look again.
    pub fn waiting(&self) -> bool {
        !self.gave_up() && self.runner.busy()
    }

    /// What the panel shows, when it shows its own lines: none before its first good run, and
    /// none while it fails (the built-in panel shows then, with [`PanelMod::note`]).
    pub fn shown(&self) -> Option<&[InkLine]> {
        self.lines.as_deref().filter(|_| self.failed.is_none())
    }

    /// The line over the built-in panel while this one fails.
    pub fn note(&self) -> Option<String> {
        let why = self.failed.as_deref()?;
        Some(if self.gave_up() {
            format!("panel {} stopped: {why} · /panel {} tries again", self.def.name, self.def.name)
        } else {
            format!("panel {}: {why}", self.def.name)
        })
    }
}

/// The panel the person picked with `/panel`, and how many times they picked: picking the
/// same panel again starts it afresh (after it stopped, say).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelPick {
    /// `None`: the built-in panel.
    pub name: Option<String>,
    pub times: u32,
}

/// Bring the running panel in line with `app.panel_pick` (start it, or stop it), and while
/// the side panel shows on a terminal `cols` by `rows`, run it on what the app knows now.
pub fn feed(app: &mut crate::app::screen_state::App, cols: usize, rows: usize, style: crate::render::Style) {
    if app.panel_applied.as_ref() != Some(&app.panel_pick) {
        app.panel_applied = Some(app.panel_pick.clone());
        app.panel_missing = None;
        app.panel_mod = None;
        if let Some(name) = app.panel_pick.name.clone() {
            match kael_approval::application::extensions::config_dir(|n| std::env::var(n).ok()) {
                Some(config) => match found::find_one(&config, &name) {
                    Ok(def) => app.panel_mod = Some(PanelMod::start(def)),
                    Err(why) => app.panel_missing = Some(format!("panel {name}: {why}")),
                },
                None => app.panel_missing = Some(format!("panel {name}: there is no config folder (no HOME)")),
            }
        }
    }
    let shows = app.fullscreen && crate::views::frontend_view::has_panel(cols);
    let Some(m) = app.panel_mod.as_ref() else { return };
    if !shows || m.gave_up() {
        if let Some(m) = app.panel_mod.as_mut() {
            m.collect();
        }
        return;
    }
    let width = crate::views::frontend_view::panel_width(cols);
    let height = if app.pane_rows > 0 { app.pane_rows } else { rows };
    let snap = snapshot::snapshot(app, width, height, std::time::Instant::now(), kael_shared::infrastructure::jsonl_log::now_ms(), style.enabled);
    if let Some(m) = app.panel_mod.as_mut() {
        m.feed(&snap);
    }
}
