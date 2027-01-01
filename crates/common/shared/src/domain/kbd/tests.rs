use super::shortcuts::{BOARD, KEYS, TASK};
use super::{cap, on, text, word, TABLE};

#[test]
fn a_mac_has_its_own_names_only_where_its_keyboard_says_something_else() {
    for (key, [cap, word], mac) in TABLE {
        for name in [cap, word] {
            let low = name.to_lowercase();
            for mac_only in ["option", "return", "fn"] {
                assert!(!low.contains(mac_only), "{key}: {name} is a Mac's name");
            }
        }
        let low = cap.to_lowercase();
        let differs = low.contains("alt") || low.contains("enter") || low == "backspace" || low == "del";
        assert_eq!(differs, !mac.is_empty(), "{key}: {cap}");
        for name in mac.iter().flatten() {
            let low = name.to_lowercase();
            assert!(!low.contains("alt") && !low.contains("enter") && !low.contains("backspace"), "{key}: {name} is a PC's name");
        }
    }
}

#[test]
fn no_two_keys_read_the_same_on_either_keyboard() {
    for mac in [false, true] {
        let mut seen: Vec<String> = TABLE.iter().map(|(_, [cap, _], own)| on(mac, cap, &own.iter().map(|[c, _]| *c).collect::<Vec<_>>()).to_string()).collect();
        seen.sort();
        let all = seen.len();
        seen.dedup();
        assert_eq!(seen.len(), all, "{seen:?}");
    }
}

#[test]
fn a_keycap_and_its_word_name_the_same_key() {
    let bare = |s: &str| s.to_lowercase().replace(['-', '+'], " ");
    for (key, pc, mac) in TABLE {
        for [cap, word] in [pc].into_iter().chain(*mac) {
            assert_eq!(bare(cap), bare(word), "{key}");
        }
    }
}

#[test]
fn the_name_follows_the_system() {
    assert_eq!((on(false, "enter", &["return"]), on(true, "enter", &["return"]), on(true, "esc", &[])), ("enter", "return", "esc"));
    assert_eq!((cap::ENTER, word::ALT_G, cap::BACKSPACE), ("enter", "Alt-G", "backspace"), "tests read the same on every system");
}

#[test]
fn fixed_text_takes_the_names_in() {
    const SAID: &str = text!("… ", word::ESC, " stops · ", cap::UP_DOWN);
    assert_eq!(SAID, "… Esc stops · ↑↓");
}

#[test]
fn every_list_says_what_each_key_does_once() {
    for list in [&KEYS[..], BOARD, TASK] {
        assert!(list.iter().all(|(key, does)| !key.is_empty() && !does.is_empty()));
        let mut keys: Vec<&str> = list.iter().map(|(key, _)| *key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), list.len(), "a key is listed twice");
    }
}
