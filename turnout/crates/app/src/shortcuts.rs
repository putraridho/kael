//! Every key Turnout hears, and what it does: the list Settings shows under Shortcuts. The caps
//! of a key that is bound are read off the binding itself, so they can't say another key than the
//! one that works. A binding that isn't here has to be in [`LEFT_OUT`] with the reason, or a test
//! fails.

use gpui::{App, Keymap, Keystroke, Modifiers};

/// Binds all of Turnout's keys. Every list of bindings is bound here and nowhere else. The one
/// bound last hears a key first: a text box has its Copy, Home and End before the window does, and
/// passes on what it has no use for.
pub fn bind_all(cx: &mut App) {
    crate::window::bind_keys(cx);
    crate::focus::bind_keys(cx);
    crate::input::bind_keys(cx);
}

/// Where the keys of a [`Shortcut`] come from.
#[derive(Debug, Clone, Copy)]
pub enum Key {
    /// The ones that are bound to this action.
    Bound(&'static str),
    /// One that is heard as it is pressed, without a binding.
    Heard(&'static str),
}

/// A line of the list.
pub struct Shortcut {
    pub does: &'static str,
    pub keys: &'static [Key],
}

pub struct Group {
    pub title: &'static str,
    /// When the keys of the group count, where that isn't always.
    pub when: Option<&'static str>,
    pub shortcuts: &'static [Shortcut],
}

/// A binding that Settings doesn't show.
pub struct LeftOut {
    pub key: &'static str,
    pub action: &'static str,
    #[cfg_attr(not(test), allow(dead_code))]
    pub why: &'static str,
}

use Key::{Bound, Heard};

const fn does(does: &'static str, keys: &'static [Key]) -> Shortcut {
    Shortcut { does, keys }
}

pub const GROUPS: &[Group] = &[
    Group {
        title: "Chats",
        when: None,
        shortcuts: &[
            does("New chat", &[Bound("turnout::NewSession")]),
            does("Find a chat, or run a command", &[Heard("secondary-k")]),
        ],
    },
    Group {
        title: "List of chats",
        when: Some("Once Tab has taken you to the list."),
        shortcuts: &[
            does("Go up or down", &[Heard("up"), Heard("down"), Heard("pageup"), Heard("pagedown")]),
            does("Go to the first or the last", &[Heard("home"), Heard("end")]),
            does("Open the chat", &[Heard("enter")]),
            does("Open or close a folder", &[Heard("right"), Heard("left")]),
            does("Pick the chat, for more than one at once", &[Heard("space"), Heard("shift-up"), Heard("shift-down")]),
            does("Pick all chats", &[Heard("secondary-a")]),
            does("Rename", &[Heard("f2")]),
            does("Delete, after a question", &[Heard("delete")]),
            does("Take back what you archived", &[Heard("secondary-z")]),
            does("Open the chat's menu", &[Heard("menu"), Heard("shift-f10")]),
        ],
    },
    Group {
        title: "Writing",
        when: None,
        shortcuts: &[
            does("Send, or reply to a question", &[Bound("turnout_area::Submit")]),
            does("New line", &[Bound("turnout_area::Newline")]),
            does("Pick a command, at the start of a message", &[Heard("/")]),
            does("Run a shell command, at the start of a message", &[Heard("!")]),
            does("Your earlier messages, from an empty box", &[Bound("turnout_area::Up"), Bound("turnout_area::Down")]),
            does("Undo", &[Bound("turnout_area::Undo")]),
            does("Redo", &[Bound("turnout_area::Redo")]),
            does("Cut", &[Bound("turnout_area::Cut")]),
            does("Copy, also what you selected in the chat", &[Bound("turnout_area::Copy"), Bound("turnout::CopySelection")]),
            does("Paste", &[Bound("turnout_area::Paste")]),
            does("Go a word back or on", &[Bound("turnout_area::WordLeft"), Bound("turnout_area::WordRight")]),
            does("Go to the start or end of the line", &[Bound("turnout_area::Home"), Bound("turnout_area::End")]),
            does("Go a paragraph up or down", &[Bound("turnout_area::ParagraphUp"), Bound("turnout_area::ParagraphDown")]),
            does("Go to the start or end of the message", &[Bound("turnout_area::Top"), Bound("turnout_area::Bottom")]),
            does("Select everything", &[Bound("turnout_area::SelectAll")]),
            does("Select a letter or a line", &[
                Bound("turnout_area::SelectLeft"),
                Bound("turnout_area::SelectRight"),
                Bound("turnout_area::SelectUp"),
                Bound("turnout_area::SelectDown"),
            ]),
            does("Select a word", &[Bound("turnout_area::SelectWordLeft"), Bound("turnout_area::SelectWordRight")]),
            does("Select to the start or end of the line", &[Bound("turnout_area::SelectHome"), Bound("turnout_area::SelectEnd")]),
            does("Select a paragraph", &[Bound("turnout_area::SelectParagraphUp"), Bound("turnout_area::SelectParagraphDown")]),
            does("Select to the start or end of the message", &[Bound("turnout_area::SelectTop"), Bound("turnout_area::SelectBottom")]),
            does("Delete a word", &[Bound("turnout_area::DeleteWordBack"), Bound("turnout_area::DeleteWordForward")]),
            #[cfg(target_os = "macos")]
            does("Delete to the start or end of the line", &[Bound("turnout_area::DeleteToLineStart"), Bound("turnout_area::DeleteToLineEnd")]),
        ],
    },
    Group {
        title: "Answers and cards",
        when: Some("When the AI asks you something."),
        shortcuts: &[
            does("Allow once, or the next question", &[Heard("secondary-enter")]),
            does("Go through the choices", &[Heard("up"), Heard("down")]),
            does("Pick the choice", &[Heard("enter"), Heard("space")]),
            does("Back to the question before", &[Heard("alt-left")]),
        ],
    },
    Group {
        title: "Plan",
        when: Some("Once Tab has taken you to a step."),
        shortcuts: &[
            does("Rewrite the step", &[Heard("enter")]),
            does("Move it up or down", &[Heard("alt-up"), Heard("alt-down")]),
            does("Take it out", &[Heard("delete"), Heard("backspace")]),
        ],
    },
    Group {
        title: "View",
        when: None,
        shortcuts: &[
            does("Larger text", &[Bound("turnout::TextLarger")]),
            does("Smaller text", &[Bound("turnout::TextSmaller")]),
            does("A screen up or down", &[Bound("turnout::PageUp"), Bound("turnout::PageDown")]),
            does("Start of the chat, from an empty message box", &[Bound("turnout::ChatStart")]),
            does("End of the chat, from an empty message box", &[Bound("turnout::ChatEnd")]),
            does("The picture before or after, with one open", &[Heard("left"), Heard("right")]),
        ],
    },
    Group {
        title: "App",
        when: None,
        shortcuts: &[
            does("Stop the turn, or go back", &[Bound("turnout::StopTurn"), Bound("turnout_area::Escape")]),
            does("Settings", &[Bound("turnout::OpenSettings")]),
            does("Search settings, while they show", &[Bound("turnout::FindSetting")]),
            does("To the next button, or the one before", &[Bound("turnout_focus::FocusNext"), Bound("turnout_focus::FocusPrevious")]),
            does("Press the button", &[Heard("enter"), Heard("space")]),
            does("Go through a menu", &[Heard("up"), Heard("down")]),
            does("Open what a row of the model menu holds, or shut it", &[Heard("right"), Heard("left")]),
            does("Pick from a menu", &[Heard("enter")]),
            does("Close Turnout", &[Bound("turnout::CloseWindow"), Bound("turnout::Quit")]),
        ],
    },
];

const fn left_out(key: &'static str, action: &'static str, why: &'static str) -> LeftOut {
    LeftOut { key, action, why }
}

const PLAIN: &str = "It does what it says on the key, in every program";

/// The bindings that Settings doesn't show, whatever the computer.
pub const LEFT_OUT: &[LeftOut] = &[
    left_out("backspace", "turnout_area::Backspace", PLAIN),
    left_out("shift-backspace", "turnout_area::Backspace", PLAIN),
    left_out("delete", "turnout_area::Delete", PLAIN),
    left_out("left", "turnout_area::Left", PLAIN),
    left_out("right", "turnout_area::Right", PLAIN),
];

#[cfg(not(target_os = "macos"))]
const ALT: &str = "A Mac's way; Ctrl does the same here and shows";
#[cfg(not(target_os = "macos"))]
const COMMAND: &str = "A Mac's Command key, which this computer doesn't have";

/// And the ones for another kind of computer than this.
#[cfg(not(target_os = "macos"))]
pub const LEFT_OUT_HERE: &[LeftOut] = &[
    left_out("alt-backspace", "turnout_area::DeleteWordBack", ALT),
    left_out("alt-delete", "turnout_area::DeleteWordForward", ALT),
    left_out("alt-left", "turnout_area::WordLeft", ALT),
    left_out("alt-right", "turnout_area::WordRight", ALT),
    left_out("alt-shift-left", "turnout_area::SelectWordLeft", ALT),
    left_out("alt-shift-right", "turnout_area::SelectWordRight", ALT),
    left_out("cmd-backspace", "turnout_area::DeleteToLineStart", COMMAND),
    left_out("cmd-delete", "turnout_area::DeleteToLineEnd", COMMAND),
    left_out("cmd-left", "turnout_area::Home", COMMAND),
    left_out("cmd-right", "turnout_area::End", COMMAND),
    left_out("cmd-shift-left", "turnout_area::SelectHome", COMMAND),
    left_out("cmd-shift-right", "turnout_area::SelectEnd", COMMAND),
];

#[cfg(target_os = "macos")]
const CONTROL: &str = "Everywhere else's way; Option does the same here and shows";

#[cfg(target_os = "macos")]
pub const LEFT_OUT_HERE: &[LeftOut] = &[
    left_out("ctrl-backspace", "turnout_area::DeleteWordBack", CONTROL),
    left_out("ctrl-delete", "turnout_area::DeleteWordForward", CONTROL),
    left_out("ctrl-left", "turnout_area::WordLeft", CONTROL),
    left_out("ctrl-right", "turnout_area::WordRight", CONTROL),
    left_out("ctrl-shift-left", "turnout_area::SelectWordLeft", CONTROL),
    left_out("ctrl-shift-right", "turnout_area::SelectWordRight", CONTROL),
];

/// The key a list above writes as `spec`: "secondary" is Cmd on a Mac, Ctrl elsewhere.
fn read(spec: &'static str) -> Option<Keystroke> {
    let Some(plain) = spec.strip_prefix("secondary-") else {
        return Keystroke::parse(spec).ok();
    };
    let mut key = Keystroke::parse(plain).ok()?;
    let mac = cfg!(target_os = "macos");
    key.modifiers.platform = mac;
    key.modifiers.control = !mac;
    Some(key)
}

/// Whether `spec`, as a list above has it, is `key`.
fn is(spec: &'static str, key: &Keystroke) -> bool {
    read(spec).is_some_and(|k| k.key == key.key && k.modifiers == key.modifiers)
}

fn is_left_out(key: &Keystroke, action: &str) -> bool {
    let mut named = LEFT_OUT.iter().chain(LEFT_OUT_HERE);
    named.any(|l| l.action == action && is(l.key, key))
}

/// Each binding as its one key and the name of what it does.
fn bound(keymap: &Keymap) -> impl Iterator<Item = (&Keystroke, &'static str)> {
    let one = |b: &gpui::KeyBinding| b.keystrokes().first().map(|k| k.inner()).is_some();
    keymap.bindings().filter(move |b| one(b)).filter_map(|b| {
        let key = b.keystrokes().first()?.inner();
        Some((key, b.action().name()))
    })
}

/// The ways to press `shortcut`, each as the caps to press together, none twice.
pub fn ways(shortcut: &Shortcut, keymap: &Keymap) -> Vec<Vec<String>> {
    let mut ways: Vec<Vec<String>> = Vec::new();
    let mut add = |key: &Keystroke| {
        let caps = caps(key);
        if !ways.contains(&caps) {
            ways.push(caps);
        }
    };
    for key in shortcut.keys {
        match key {
            Bound(action) => bound(keymap)
                .filter(|(key, name)| name == action && !is_left_out(key, name))
                .for_each(|(key, _)| add(key)),
            Heard(key) => {
                if let Some(key) = read(key) {
                    add(&key);
                }
            }
        }
    }
    ways
}

/// What is on the caps of `key`, in the order they are held down.
fn caps(key: &Keystroke) -> Vec<String> {
    let Modifiers { control, alt, shift, platform, .. } = key.modifiers;
    let mac = cfg!(target_os = "macos");
    let held = [
        (control, if mac { "\u{2303}" } else { "Ctrl" }),
        (alt, if mac { "\u{2325}" } else { "Alt" }),
        (shift, if mac { "\u{21e7}" } else { "Shift" }),
        (platform, if mac { "\u{2318}" } else { "Super" }),
    ];
    let mut caps: Vec<String> = held.into_iter().filter(|(on, _)| *on).map(|(_, cap)| cap.to_owned()).collect();
    caps.push(match key.key.as_str() {
        "enter" => "\u{21b5}".into(),
        "escape" => "Esc".into(),
        "up" => "\u{2191}".into(),
        "down" => "\u{2193}".into(),
        "left" => "\u{2190}".into(),
        "right" => "\u{2192}".into(),
        "pageup" => "Page Up".into(),
        "pagedown" => "Page Down".into(),
        "-" => "\u{2212}".into(),
        other => {
            let mut letters = other.chars();
            let first = letters.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            first + letters.as_str()
        }
    });
    caps
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// What of `keymap` is neither shown nor left out for a reason.
    fn unnamed(keymap: &Keymap) -> Vec<String> {
        let shown: Vec<&str> = GROUPS
            .iter()
            .flat_map(|g| g.shortcuts.iter().flat_map(|s| s.keys))
            .filter_map(|k| if let Bound(action) = k { Some(*action) } else { None })
            .collect();
        bound(keymap)
            .filter(|(key, action)| !shown.contains(action) && !is_left_out(key, action))
            .map(|(key, action)| format!("{key:?} {action}"))
            .collect()
    }

    /// The keys as the window has them bound.
    pub(crate) fn check(keymap: &Keymap) {
        assert_eq!(unnamed(keymap), Vec::<String>::new(), "put them in GROUPS, or in LEFT_OUT with the reason");
        for shortcut in GROUPS.iter().flat_map(|g| g.shortcuts) {
            assert!(!ways(shortcut, keymap).is_empty(), "no key does this: {}", shortcut.does);
            for key in shortcut.keys {
                if let Bound(action) = key {
                    assert!(bound(keymap).any(|(_, name)| name == *action), "{action} isn't bound");
                }
            }
        }
        for left in LEFT_OUT.iter().chain(LEFT_OUT_HERE) {
            let real = bound(keymap).any(|(key, action)| action == left.action && is(left.key, key));
            assert!(real, "{} isn't bound to {} any more", left.key, left.action);
            assert!(!left.why.is_empty());
        }
    }

    #[test]
    fn a_key_nobody_named_is_found() {
        gpui::actions!(shortcuts_test, [Unheard]);
        let mut keymap = Keymap::default();
        keymap.add_bindings([gpui::KeyBinding::new("ctrl-j", Unheard, None)]);
        assert_eq!(unnamed(&keymap).len(), 1);
    }

    #[test]
    fn caps_read_as_they_are_on_the_keyboard() {
        let caps = |key| read(key).map(|k| caps(&k)).unwrap_or_default();
        assert_eq!(caps("pagedown"), ["Page Down"]);
        assert_eq!(caps("f2"), ["F2"]);
        assert_eq!(caps("secondary-k"), [crate::ui::cmd(), "K"]);
        if !cfg!(target_os = "macos") {
            assert_eq!(caps("ctrl-shift-z"), ["Ctrl", "Shift", "Z"]);
            assert_eq!(caps("ctrl--"), ["Ctrl", "\u{2212}"]);
        }
    }
}
