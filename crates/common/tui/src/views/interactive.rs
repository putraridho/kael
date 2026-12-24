//! Interactive views over the full screen: a command (`/diff`, `/mcp add`, `/skill`,
//! `/resume`) hands the front a view and waits for what the person chose, the way a yes/no
//! question waits. The view is plain state: a key changes it ([`Interactive::key`]) and it
//! draws itself into the box it is given ([`Interactive::draw`]), so every view is a unit test.
//! The front draws it as a centred box over the dimmed screen and gives it every key until it
//! is done; inline and in pipes there is no such view and the command prints what it always did.

use std::sync::mpsc::Sender;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::input::editor::Editor;
use crate::render::look::Look;

/// What a key did to a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step<T> {
    /// The view stays open.
    Stay,
    /// The view is done; this goes back to the command that opened it.
    Done(T),
}

/// A drawn view: its rows (each at most the width it was given) and where the text cursor
/// stands among them, if a field is being typed in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Drawn {
    pub rows: Vec<String>,
    pub cursor: Option<(usize, usize)>,
}

impl Drawn {
    pub fn rows(rows: Vec<String>) -> Self {
        Self { rows, cursor: None }
    }
}

/// A view a command opens over the full screen.
pub trait Interactive: Send + 'static {
    /// What the command gets back when the view is done.
    type Out: Send + 'static;
    fn key(&mut self, k: &KeyEvent) -> Step<Self::Out>;
    /// Pasted text; views without a field ignore it.
    fn paste(&mut self, _text: &str) {}
    /// Whether something was asked that has not answered yet: the front then calls
    /// [`Interactive::poll`] on its ticks, and draws again.
    fn waiting(&self) -> bool {
        false
    }
    /// Take in what has answered.
    fn poll(&mut self) {}
    /// The rows for a box at most `width` columns by `height` rows (every row cut to `width`).
    fn draw(&self, width: usize, height: usize, lk: &Look) -> Drawn;
}

/// A view as the front holds it, whatever it gives back.
pub trait LiveView: Send {
    /// A key; `true` when the view is done (its answer has gone back).
    fn key(&mut self, k: &KeyEvent) -> bool;
    fn paste(&mut self, text: &str);
    fn waiting(&self) -> bool;
    fn poll(&mut self);
    fn draw(&self, width: usize, height: usize, lk: &Look) -> Drawn;
}

/// A view and where its answer goes.
pub struct Hosted<V: Interactive> {
    view: V,
    reply: Option<Sender<V::Out>>,
}

impl<V: Interactive> Hosted<V> {
    pub fn new(view: V, reply: Sender<V::Out>) -> Self {
        Self { view, reply: Some(reply) }
    }
}

impl<V: Interactive> LiveView for Hosted<V> {
    fn key(&mut self, k: &KeyEvent) -> bool {
        match self.view.key(k) {
            Step::Stay => false,
            Step::Done(out) => {
                if let Some(reply) = self.reply.take() {
                    let _ = reply.send(out);
                }
                true
            }
        }
    }

    fn paste(&mut self, text: &str) {
        self.view.paste(text);
    }

    fn waiting(&self) -> bool {
        self.view.waiting()
    }

    fn poll(&mut self) {
        self.view.poll();
    }

    fn draw(&self, width: usize, height: usize, lk: &Look) -> Drawn {
        self.view.draw(width, height, lk)
    }
}

/// A live view in a message: the front takes it, or drops it (and the command hears nothing).
pub struct ViewBox(pub Box<dyn LiveView>);

impl std::fmt::Debug for ViewBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ViewBox")
    }
}

/// Run `view` against keys without a front (tests): the answer of the first key that ends it.
#[cfg(test)]
pub fn press_all<V: Interactive>(view: &mut V, keys: &[KeyEvent]) -> Option<V::Out> {
    keys.iter().find_map(|k| match view.key(k) {
        Step::Done(out) => Some(out),
        Step::Stay => None,
    })
}

/// A key with no modifiers (tests and key tables).
pub fn plain(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

pub fn ctrl(k: &KeyEvent) -> bool {
    k.modifiers.contains(KeyModifiers::CONTROL)
}

/// Esc, or Ctrl-C: every view's way out.
pub fn is_cancel(k: &KeyEvent) -> bool {
    k.code == KeyCode::Esc || (k.code == KeyCode::Char('c') && ctrl(k))
}

/// A typed character (no Ctrl or Alt held).
pub fn typed(k: &KeyEvent) -> Option<char> {
    match k.code {
        KeyCode::Char(c) if !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) && !c.is_control() => Some(c),
        _ => None,
    }
}

/// The editing keys of a one-line field: characters, Backspace, Delete, ←→, Home, End and
/// Ctrl-U. `true` when the key was the field's.
pub fn field_key(editor: &mut Editor, k: &KeyEvent) -> bool {
    if let Some(c) = typed(k) {
        editor.insert_char(c);
        return true;
    }
    match k.code {
        KeyCode::Backspace => editor.backspace(),
        KeyCode::Delete => editor.delete(),
        KeyCode::Left => editor.left(),
        KeyCode::Right => editor.right(),
        KeyCode::Home => editor.home(),
        KeyCode::End => editor.end(),
        KeyCode::Char('u') if ctrl(k) => editor.kill_to_start(),
        _ => return false,
    }
    true
}

pub use crate::input::list_cursor::ListCursor;

/// `n of m` for a list's corner, or nothing when everything shows.
pub fn position(selected: usize, len: usize) -> String {
    if len == 0 {
        String::new()
    } else {
        format!("{} of {len}", selected + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_takes_typing_and_editing_keys_only() {
        let mut e = Editor::default();
        for c in "abc".chars() {
            assert!(field_key(&mut e, &plain(KeyCode::Char(c))));
        }
        assert!(field_key(&mut e, &plain(KeyCode::Backspace)));
        assert_eq!(e.text(), "ab");
        assert!(!field_key(&mut e, &plain(KeyCode::Enter)));
        assert!(!field_key(&mut e, &KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)));
        assert!(is_cancel(&plain(KeyCode::Esc)) && is_cancel(&KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    }

    struct Counter(u8);
    impl Interactive for Counter {
        type Out = u8;
        fn key(&mut self, k: &KeyEvent) -> Step<u8> {
            self.0 += 1;
            if k.code == KeyCode::Enter {
                Step::Done(self.0)
            } else {
                Step::Stay
            }
        }
        fn draw(&self, _: usize, _: usize, _: &Look) -> Drawn {
            Drawn::rows(vec![self.0.to_string()])
        }
    }

    #[test]
    fn a_hosted_view_answers_once_when_it_is_done() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut hosted = Hosted::new(Counter(0), tx);
        assert!(!hosted.key(&plain(KeyCode::Char('a'))));
        assert!(rx.try_recv().is_err());
        assert!(hosted.key(&plain(KeyCode::Enter)));
        assert_eq!(rx.try_recv(), Ok(2));
        assert_eq!(press_all(&mut Counter(0), &[plain(KeyCode::Up), plain(KeyCode::Enter)]), Some(2));
    }
}
