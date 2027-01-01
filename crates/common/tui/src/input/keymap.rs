//! User keybindings: a small file of `key = action` lines that rebinds keys for a few
//! actions, e.g. `ctrl-o = clear`. Lines starting with `#` and blank lines are ignored; a
//! line that cannot be read is reported and skipped, never fatal.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// What a user key can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserAction {
    /// Clear the screen (Ctrl-L by default).
    Clear,
    /// Cycle the mode (Shift-Tab by default).
    CycleMode,
    /// Leave Kael.
    Quit,
}

impl UserAction {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "clear" => Some(Self::Clear),
            "cycle-mode" | "mode" => Some(Self::CycleMode),
            "quit" => Some(Self::Quit),
            _ => None,
        }
    }
}

/// A key and its modifiers, as written in the file. A Mac's names (`option-`, `return`) are read on
/// every system, as `alt-` and `enter` are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Chord {
    code: KeyCode,
    modifiers: KeyModifiers,
}

fn parse_chord(text: &str) -> Option<Chord> {
    let lower = text.trim().to_ascii_lowercase();
    let mut modifiers = KeyModifiers::NONE;
    let mut rest = lower.as_str();
    loop {
        if let Some(r) = rest.strip_prefix("ctrl-") {
            modifiers |= KeyModifiers::CONTROL;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("alt-").or_else(|| rest.strip_prefix("option-")) {
            modifiers |= KeyModifiers::ALT;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("shift-").filter(|r| *r != "tab") {
            modifiers |= KeyModifiers::SHIFT;
            rest = r;
        } else {
            break;
        }
    }
    let code = match rest {
        "tab" => KeyCode::Tab,
        "shift-tab" => {
            modifiers |= KeyModifiers::SHIFT;
            KeyCode::BackTab
        }
        "enter" | "return" => KeyCode::Enter,
        "esc" => KeyCode::Esc,
        "space" => KeyCode::Char(' '),
        f if f.starts_with('f') && f.len() > 1 => KeyCode::F(f[1..].parse().ok().filter(|n| (1..=12).contains(n))?),
        c if c.chars().count() == 1 => KeyCode::Char(c.chars().next()?),
        _ => return None,
    };
    Some(Chord { code, modifiers })
}

/// The user's key bindings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keymap {
    bindings: HashMap<Chord, UserAction>,
}

impl Keymap {
    /// Read `text`; the problems are one line each, naming the line.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        let mut map = Self::default();
        let mut problems = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parsed = line.split_once('=').and_then(|(k, a)| Some((parse_chord(k)?, UserAction::parse(a.trim())?)));
            match parsed {
                Some((chord, action)) => {
                    map.bindings.insert(chord, action);
                }
                None => problems.push(format!("keybindings line {}: cannot read `{line}` (use `ctrl-o = clear`; actions: clear, cycle-mode, quit)", i + 1)),
            }
        }
        (map, problems)
    }

    /// The action this key press is bound to.
    pub fn action(&self, k: &KeyEvent) -> Option<UserAction> {
        let modifiers = if matches!(k.code, KeyCode::Char(_)) { k.modifiers - KeyModifiers::SHIFT } else { k.modifiers };
        let code = match k.code {
            KeyCode::Char(c) => KeyCode::Char(c.to_ascii_lowercase()),
            other => other,
        };
        self.bindings.get(&Chord { code, modifiers }).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }
}

/// Where the file lives: `KAEL_KEYBINDINGS` (or `JEV_KEYBINDINGS`), else
/// `$XDG_CONFIG_HOME/kael/keybindings`, else `~/.config/kael/keybindings`. A file in the older
/// `jev-router` config folder is read while there is none in the `kael` one.
pub fn keymap_path(over: Option<String>, xdg: Option<String>, home: Option<String>, exists: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    use kael_shared::domain::kael_names::{config_base, CONFIG_FOLDER, OLD_KEYBINDINGS_FOLDER};
    let non_empty = |v: Option<String>| v.filter(|s| !s.is_empty());
    if let Some(p) = non_empty(over) {
        return Some(PathBuf::from(p));
    }
    let base = config_base(xdg, home)?;
    let (kael, old) = (base.join(CONFIG_FOLDER).join("keybindings"), base.join(OLD_KEYBINDINGS_FOLDER).join("keybindings"));
    Some(if !exists(&kael) && exists(&old) { old } else { kael })
}

/// The user's keymap from disk, empty when there is no file, with the problems found.
pub fn load() -> (Keymap, Vec<String>) {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let Some(path) = keymap_path(var("KAEL_KEYBINDINGS").or_else(|| var("JEV_KEYBINDINGS")), var("XDG_CONFIG_HOME"), var("HOME"), &|p| p.is_file()) else { return Default::default() };
    match std::fs::read_to_string(&path) {
        Ok(text) => Keymap::parse(&text),
        Err(_) => Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(code: KeyCode, m: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, m)
    }

    #[test]
    fn a_macs_names_are_the_same_keys() {
        for (mac, pc) in [("option-g", "alt-g"), ("ctrl-option-x", "ctrl-alt-x"), ("return", "enter"), ("Option-Return", "Alt-Enter")] {
            assert!(parse_chord(mac).is_some() && parse_chord(mac) == parse_chord(pc), "{mac}");
        }
    }

    #[test]
    fn lines_bind_keys_to_actions_and_bad_lines_are_reported() {
        let (map, problems) = Keymap::parse("# mine\n\nctrl-o = clear\nf2 = cycle-mode\nalt-q=quit\nctrl-x = fly\nnonsense\nf13 = quit\n");
        assert_eq!(map.action(&press(KeyCode::Char('o'), KeyModifiers::CONTROL)), Some(UserAction::Clear));
        assert_eq!(map.action(&press(KeyCode::F(2), KeyModifiers::NONE)), Some(UserAction::CycleMode));
        assert_eq!(map.action(&press(KeyCode::Char('q'), KeyModifiers::ALT)), Some(UserAction::Quit));
        assert_eq!(map.action(&press(KeyCode::Char('o'), KeyModifiers::NONE)), None);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems[0].contains("line 6") || problems[0].contains("line 5"), "{problems:?}");
    }

    #[test]
    fn shift_tab_and_capitals_match_how_terminals_send_them() {
        let (map, _) = Keymap::parse("shift-tab = quit\nctrl-g = clear\n");
        assert_eq!(map.action(&press(KeyCode::BackTab, KeyModifiers::SHIFT)), Some(UserAction::Quit));
        assert_eq!(map.action(&press(KeyCode::Char('G'), KeyModifiers::CONTROL | KeyModifiers::SHIFT)), Some(UserAction::Clear));
        assert!(Keymap::default().is_empty());
    }

    #[test]
    fn the_path_prefers_the_override_then_xdg_then_home() {
        let s = |v: &str| Some(v.to_string());
        let none = |_: &Path| false;
        let old = |p: &Path| p == Path::new("/h/.config/jev-router/keybindings");
        assert_eq!(keymap_path(s("/k"), s("/x"), s("/h"), &none), Some(PathBuf::from("/k")));
        assert_eq!(keymap_path(None, s("/x"), s("/h"), &none), Some(PathBuf::from("/x/kael/keybindings")));
        assert_eq!(keymap_path(None, s(""), s("/h"), &none), Some(PathBuf::from("/h/.config/kael/keybindings")));
        assert_eq!(keymap_path(None, s(""), s("/h"), &old), Some(PathBuf::from("/h/.config/jev-router/keybindings")), "an older file is still read");
        assert_eq!(keymap_path(None, None, None, &none), None);
    }
}
