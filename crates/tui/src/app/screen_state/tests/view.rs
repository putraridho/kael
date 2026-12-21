use super::*;
use crate::views::diff_viewer::DiffViewer;
use crate::views::interactive::{Hosted, ViewBox};

fn diff_view() -> (ViewBox, std::sync::mpsc::Receiver<()>) {
    let files = kael_changes::domain::diff_parse::parse("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old\n+new\n");
    let (tx, rx) = std::sync::mpsc::channel();
    (ViewBox(Box::new(Hosted::new(DiffViewer::new("last turn", files, Vec::new(), crate::render::Layout::Auto), tx))), rx)
}

#[test]
fn full_screen_a_view_takes_the_keys_until_it_is_done_then_answers() {
    let mut a = app();
    a.fullscreen = true;
    let (view, answer) = diff_view();
    a.on_front(FrontMsg::Sheet("━━ COST ──\nx".into()));
    a.on_front(FrontMsg::View(view));
    assert!(a.view.is_some() && a.sheet.is_none(), "the view goes over the sheet");
    let opened = a.view.as_ref().unwrap().1;
    a.on_key(key(KeyCode::Esc), opened);
    assert!(a.view.is_some(), "a key in the first moments was typed before the view showed");
    let later = opened + CARD_GRACE;
    typed_at(&mut a, "jk", later);
    assert_eq!(a.editor.text(), "", "the view took the keys");
    assert!(answer.try_recv().is_err());
    a.on_key(key(KeyCode::Esc), later);
    assert!(a.view.is_none());
    assert_eq!(answer.try_recv(), Ok(()), "the command hears the view closed");
}

#[test]
fn inline_a_view_is_dropped_and_the_command_hears_nothing() {
    let mut a = app();
    let (view, answer) = diff_view();
    a.on_front(FrontMsg::View(view));
    assert!(a.view.is_none());
    assert!(answer.recv().is_err(), "the sender is gone: the command goes on to print");
}

#[test]
fn the_view_is_drawn_over_the_full_screen_with_its_keys() {
    let mut a = app();
    a.fullscreen = true;
    a.on_front(FrontMsg::View(diff_view().0));
    let (frame, _) = crate::views::frontend_view::render_full(&a, 100, 30, Instant::now(), crate::render::Style::off());
    assert_eq!(frame.rows.len(), 30);
    assert!(frame.rows.iter().any(|r| r.contains("CHANGES ── last turn · 1 file")), "{:#?}", frame.rows);
    assert!(frame.rows.iter().any(|r| r.contains("[esc] close")), "{:#?}", frame.rows);
    assert!(frame.rows.iter().all(|r| !r.contains('\x1b')));
}

fn typed_at(a: &mut App, text: &str, at: Instant) {
    for c in text.chars() {
        a.on_key(key(KeyCode::Char(c)), at);
    }
}
