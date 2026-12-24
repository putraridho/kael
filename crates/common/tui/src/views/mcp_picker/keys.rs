use super::Key;

/// The keys in one read from the terminal. A held key can arrive several times in one, and
/// pasted text as many characters; an Esc alone ends it.
pub(super) fn decode(bytes: &[u8]) -> Vec<Key> {
    let (mut keys, mut rest) = (Vec::new(), bytes);
    while !rest.is_empty() {
        let (key, used) = match rest {
            [0x1b] => (Some(Key::Cancel), 1),
            [0x1b, b'[' | b'O', after @ ..] => {
                let end = after.iter().position(|b| (0x40..=0x7e).contains(b)).unwrap_or(after.len());
                (sequence(&after[..after.len().min(end + 1)]), 2 + after.len().min(end + 1))
            }
            [0x1b, 0x1b, ..] => (Some(Key::Cancel), 1),
            [0x1b, ..] => (None, 2),
            _ => {
                let end = rest.iter().position(|b| *b == 0x1b).unwrap_or(rest.len());
                keys.extend(String::from_utf8_lossy(&rest[..end]).chars().filter_map(key_for_char));
                (None, end)
            }
        };
        keys.extend(key);
        rest = &rest[used..];
    }
    keys
}

fn sequence(after: &[u8]) -> Option<Key> {
    match after {
        b"A" => Some(Key::Up),
        b"B" => Some(Key::Down),
        b"C" => Some(Key::Right),
        b"D" => Some(Key::Left),
        b"5~" => Some(Key::PageUp),
        b"6~" => Some(Key::PageDown),
        _ => None,
    }
}

fn key_for_char(c: char) -> Option<Key> {
    match c {
        '\r' | '\n' => Some(Key::Enter),
        '\u{7f}' | '\u{8}' => Some(Key::Backspace),
        '\u{3}' => Some(Key::Interrupt),
        '\u{4}' => Some(Key::Cancel),
        '\u{10}' => Some(Key::Up),
        '\u{e}' => Some(Key::Down),
        c if c.is_control() => None,
        c => Some(Key::Char(c)),
    }
}
