//! What the panel keeps from one start to the next: whether it's open, how wide it is, and which
//! folders are closed. In a small JSON file beside Turnout's settings.

use std::path::PathBuf;

use gpui::Context;

use crate::theme::Type;
use crate::window::{default_panel_width, PanelSide, Workspace};

/// What is kept.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Kept {
    pub(crate) open: bool,
    pub(crate) width: f32,
    /// The closed folders, in order.
    pub(crate) closed: Vec<String>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            open: true,
            width: default_panel_width(PanelSide::Left),
            closed: Vec::new(),
        }
    }
}

fn file() -> Option<PathBuf> {
    Some(crate::settings::folder()?.join("panel.json"))
}

fn parse(text: &str) -> Kept {
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let usual = Kept::default();
    Kept {
        open: v.get("open").and_then(|x| x.as_bool()).unwrap_or(usual.open),
        width: v
            .get("width")
            .and_then(|x| x.as_f64())
            .map(|w| w as f32)
            .filter(|w| w.is_finite())
            .map_or(usual.width, |w| w.clamp(180.0, 560.0)),
        closed: v
            .get("closed")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|f| f.as_str().map(str::to_owned)).collect())
            .unwrap_or_default(),
    }
}

fn text(kept: &Kept) -> String {
    serde_json::json!({
        "open": kept.open,
        "width": kept.width,
        "closed": kept.closed,
    })
    .to_string()
}

/// What was kept last, or how the panel starts.
pub(crate) fn load() -> Kept {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| parse(&t))
        .unwrap_or_default()
}

/// How wide the panel shows at text size `t`: as wide as it was dragged, or, when it never was,
/// wide enough for as many letters as at the usual size.
fn shown(width: f32, t: Type) -> f32 {
    if width == default_panel_width(PanelSide::Left) {
        width * (f32::from(t.body()) / f32::from(Type::default().body())).max(1.0)
    } else {
        width
    }
}

impl Workspace {
    /// How wide the panel shows, in a window that has the room.
    pub(crate) fn left_shown(&self, t: Type) -> f32 {
        shown(self.left_width, t)
    }

    /// Puts the panel as it was when the window was last closed.
    pub(crate) fn restore_panel(&mut self) {
        self.left_open = self.panel.kept.open;
        self.left_width = self.panel.kept.width;
    }

    /// Writes down how the panel is, off the UI thread, when that changed; not while its edge is
    /// being dragged. A failure only means it isn't remembered.
    pub(super) fn keep_panel(&mut self, cx: &mut Context<Self>) {
        if self.resizing.is_some() {
            return;
        }
        let kept = &self.panel.kept;
        let same = kept.open == self.left_open
            && kept.width == self.left_width
            && kept.closed.len() == self.panel.fold.closed.len()
            && kept.closed.iter().all(|f| self.panel.fold.closed.contains(f));
        if same {
            return;
        }
        let mut closed: Vec<String> = self.panel.fold.closed.iter().cloned().collect();
        closed.sort_unstable();
        self.panel.kept = Kept {
            open: self.left_open,
            width: self.left_width,
            closed,
        };
        let Some(file) = file() else {
            return;
        };
        let text = text(&self.panel.kept);
        cx.background_executor()
            .spawn(async move {
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(file, text);
            })
            .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_comes_back() {
        let kept = Kept {
            open: false,
            width: 312.5,
            closed: vec!["/w/a \"b\"".into(), "/w/c".into()],
        };
        assert_eq!(parse(&text(&kept)), kept);
    }

    #[test]
    fn a_panel_never_dragged_goes_with_the_text_size_and_one_that_was_does_not() {
        use crate::theme::TextSize;
        let at = |width, size| shown(width, Type { size, ..Type::default() });
        assert_eq!(at(260.0, TextSize::Default), 260.0);
        assert_eq!(at(260.0, TextSize::Small), 260.0);
        let larger = at(260.0, TextSize::Larger);
        assert_eq!(larger, 260.0 * TextSize::Larger.body() / 13.0);
        assert!(larger > at(260.0, TextSize::Large));
        assert_eq!(at(300.0, TextSize::Larger), 300.0);
    }

    #[test]
    fn a_missing_or_broken_file_starts_as_usual() {
        assert_eq!(parse(""), Kept::default());
        assert_eq!(parse("{\"width\": 9999, \"open\": 3}").width, 560.0);
        assert!(parse("[]").open);
    }
}
