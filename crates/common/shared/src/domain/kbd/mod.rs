//! Every key Kael names on screen, in one place. A screen never spells a key itself: it takes
//! it from [`cap`] (as a keycap reads, `esc`) or [`word`] (in a sentence, `Esc`), so a key has
//! one name everywhere, and the name printed on the keyboard of the system Kael runs on. The
//! lists of shortcuts are in [`shortcuts`].
//!
//! Windows and Linux keyboards say the same. A Mac's say Return, Option and Delete where those
//! say Enter, Alt and Backspace; what a PC calls Del is Fn and Delete there.
//!
//! A letter or a sign that is typed as it is (`y`, `/`, `?`) has no other name and is not here.

pub mod shortcuts;
#[cfg(test)]
mod tests;

/// Whether keys are named as on a Mac's keyboard. Tests read the same on every system.
pub const MAC: bool = cfg!(all(target_os = "macos", not(any(test, feature = "testing"))));

/// `mac`'s name on a Mac when it has one of its own, else `name`.
const fn on(is_mac: bool, name: &'static str, mac: &[&'static str]) -> &'static str {
    if is_mac && !mac.is_empty() {
        mac[0]
    } else {
        name
    }
}

/// A key of the table: its constant, `[keycap, word]`, and the same for a Mac where they differ.
#[cfg(test)]
type Named = (&'static str, [&'static str; 2], &'static [[&'static str; 2]]);

/// A row is the key, its keycap and word everywhere, and after `=>` both as a Mac has them.
macro_rules! names {
    ($($key:ident: $cap:literal, $word:literal $(=> $mac_cap:literal, $mac_word:literal)?;)*) => {
        /// Keys as a keycap reads: `[esc] close`.
        pub mod cap {
            $(pub const $key: &str = super::on(super::MAC, $cap, &[$($mac_cap)?]);)*
        }
        /// Keys as a sentence or a table writes them: `Esc stops the turn`.
        pub mod word {
            $(pub const $key: &str = super::on(super::MAC, $word, &[$($mac_word)?]);)*
        }
        #[cfg(test)]
        const TABLE: &[Named] = &[$((stringify!($key), [$cap, $word], &[$([$mac_cap, $mac_word])?])),*];
    };
}

names! {
    ENTER:          "enter", "Enter"               => "return", "Return";
    BACKSPACE:      "backspace", "Backspace"       => "delete", "Delete";
    DEL:            "del", "Del"                   => "fn delete", "Fn-Delete";
    ESC:            "esc", "Esc";
    TAB:            "tab", "Tab";
    SPACE:          "space", "Space";
    PAGE_UP:        "pgup", "PgUp";
    PAGE_DOWN:      "pgdn", "PgDn";

    UP:             "↑", "↑";
    DOWN:           "↓", "↓";
    LEFT:           "←", "←";
    RIGHT:          "→", "→";
    UP_DOWN:        "↑↓", "↑↓";
    LEFT_RIGHT:     "←→", "←→";

    SHIFT_TAB:      "shift+tab", "Shift-Tab";
    SHIFT_ENTER:    "shift+enter", "Shift-Enter"   => "shift+return", "Shift-Return";

    ALT_ENTER:      "alt+enter", "Alt-Enter"       => "option+return", "Option-Return";
    ALT_UP_DOWN:    "alt ↑↓", "Alt-↑↓"             => "option ↑↓", "Option-↑↓";
    ALT_DOT:        "alt .", "Alt-."               => "option .", "Option-.";
    ALT_A:          "alt a", "Alt-A"               => "option a", "Option-A";
    ALT_B:          "alt b", "Alt-B"               => "option b", "Option-B";
    ALT_E:          "alt e", "Alt-E"               => "option e", "Option-E";
    ALT_G:          "alt g", "Alt-G"               => "option g", "Option-G";
    ALT_O:          "alt o", "Alt-O"               => "option o", "Option-O";

    CTRL_DOT:       "ctrl .", "Ctrl-.";
    CTRL_B:         "ctrl b", "Ctrl-B";
    CTRL_C:         "ctrl c", "Ctrl-C";
    CTRL_D:         "ctrl d", "Ctrl-D";
    CTRL_G:         "ctrl g", "Ctrl-G";
    CTRL_J:         "ctrl j", "Ctrl-J";
    CTRL_L:         "ctrl l", "Ctrl-L";
    CTRL_N:         "ctrl n", "Ctrl-N";
    CTRL_O:         "ctrl o", "Ctrl-O";
    CTRL_P:         "ctrl p", "Ctrl-P";
    CTRL_R:         "ctrl r", "Ctrl-R";
    CTRL_T:         "ctrl t", "Ctrl-T";
    CTRL_U:         "ctrl u", "Ctrl-U";
    CTRL_V:         "ctrl v", "Ctrl-V";
}

/// Fixed text that names keys, as one `&'static str`:
/// `text!("press ", word::ESC, " to stop")`. Text with values of its own uses `format!`.
#[doc(hidden)]
#[macro_export]
macro_rules! __kbd_text {
    ($($part:expr),+ $(,)?) => {{
        const PARTS: &[&str] = &[$($part),+];
        const BYTES: [u8; $crate::domain::kbd::length(PARTS)] = $crate::domain::kbd::joined(PARTS);
        const TEXT: &str = match ::core::str::from_utf8(&BYTES) {
            Ok(text) => text,
            Err(_) => panic!("whole strings joined are UTF-8"),
        };
        TEXT
    }};
}
pub use __kbd_text as text;

/// How many bytes `parts` are together (for [`text!`]).
#[doc(hidden)]
pub const fn length(parts: &[&str]) -> usize {
    let (mut sum, mut i) = (0, 0);
    while i < parts.len() {
        sum += parts[i].len();
        i += 1;
    }
    sum
}

/// `parts` one after the other; `N` is their [`length`] (for [`text!`]).
#[doc(hidden)]
pub const fn joined<const N: usize>(parts: &[&str]) -> [u8; N] {
    let mut out = [0; N];
    let (mut at, mut i) = (0, 0);
    while i < parts.len() {
        let part = parts[i].as_bytes();
        let mut j = 0;
        while j < part.len() {
            out[at] = part[j];
            at += 1;
            j += 1;
        }
        i += 1;
    }
    out
}
