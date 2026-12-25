//! What a terminal in raw mode sends, as the keys and pastes that the views of the full screen
//! understand, so that a form works the same in both.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Asks the terminal to mark what is pasted, and to stop that.
pub const MARK_PASTES: &str = "\x1b[?2004h";
pub const LEAVE_PASTES: &str = "\x1b[?2004l";

const PASTED: &[u8] = b"\x1b[200~";
const END: &[u8] = b"\x1b[201~";

/// More than any README's setup.
const LONGEST_PASTE: usize = 256 * 1024;

/// Pressed while a paste is held up, it is no part of it.
const CTRL_C: u8 = 0x03;

/// How many tenths of a second the rest of a paste is waited for.
const HELD_UP: u32 = 50;

/// One key, or what came as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Key(KeyEvent),
    Paste(String),
    /// Several letters in one read that were not marked as a paste. Nobody types that fast, but
    /// a slow line can bring typed ones together: they are text for a field and never commands.
    Text(String),
    /// A paste longer than [`LONGEST_PASTE`].
    TooLong,
}

/// Reads what the terminal sends, a paste across as many reads as it takes.
#[derive(Default)]
pub struct Decoder {
    /// A paste whose end has not come, `None` once it is longer than [`LONGEST_PASTE`].
    paste: Option<Option<Vec<u8>>>,
    /// The start of a key or a letter that a read ended in, or the last of a paste that is too
    /// long.
    cut: Vec<u8>,
    /// How often nothing came since.
    quiet: u32,
}

impl Decoder {
    /// The events in one read from the terminal. A held key can arrive several times in one, and
    /// an Esc alone ends it.
    pub fn read(&mut self, bytes: &[u8]) -> Vec<Event> {
        self.quiet = 0;
        if bytes == [CTRL_C] {
            (self.paste, self.cut) = (None, Vec::new());
        }
        let whole = [std::mem::take(&mut self.cut), bytes.to_vec()].concat();
        let (mut events, mut rest) = (Vec::new(), whole.as_slice());
        while !rest.is_empty() {
            if let Some(paste) = self.paste.take() {
                let mut held = paste.clone().unwrap_or_default();
                let from = held.len().saturating_sub(END.len());
                held.extend_from_slice(rest);
                let Some(at) = find(&held[from..], END) else {
                    let too_long = paste.is_none() || held.len() > LONGEST_PASTE;
                    if too_long {
                        self.cut = held[held.len().saturating_sub(END.len() - 1)..].to_vec();
                    }
                    self.paste = Some((!too_long).then_some(held));
                    return events;
                };
                let end = from + at;
                rest = &rest[rest.len() - (held.len() - end - END.len())..];
                events.push(if paste.is_some() { pasted(&held[..end]) } else { Event::TooLong });
            } else if let Some(after) = rest.strip_prefix(PASTED) {
                self.paste = Some(Some(Vec::new()));
                rest = after;
            } else {
                let next = find(rest, PASTED).unwrap_or(rest.len());
                let (typed, after) = rest.split_at(next);
                let typed = find(typed, END).map_or(typed, |at| &typed[at + END.len()..]);
                let whole = if after.is_empty() { typed.len() - unfinished(typed) } else { typed.len() };
                events.extend(keys(&typed[..whole]));
                self.cut = typed[whole..].to_vec();
                rest = after;
            }
        }
        events
    }

    /// Nothing came for a tenth of a second. A key whose end is lost is over then, but a paste can
    /// be held up on its way for as long as [`HELD_UP`].
    pub fn quiet(&mut self) -> Option<Event> {
        self.quiet += 1;
        let one_begins = self.cut.len() > 2 && PASTED.starts_with(&self.cut);
        if (self.paste.is_some() || one_begins) && self.quiet < HELD_UP {
            return None;
        }
        self.cut.clear();
        self.paste.take().map(|paste| paste.map_or(Event::TooLong, |paste| pasted(&paste)))
    }
}

/// How many of the last bytes are the start of a key (`ESC [ 2`) or of a letter whose end has not
/// come.
fn unfinished(bytes: &[u8]) -> usize {
    let key = bytes.iter().rposition(|b| *b == 0x1b).filter(|at| matches!(&bytes[at + 1..], [b'[' | b'O', after @ ..] if !after.iter().any(|b| (0x40..=0x7e).contains(b))));
    let letter = || (1..=3.min(bytes.len())).map(|n| bytes.len() - n).find(|at| std::str::from_utf8(&bytes[*at..]).is_err_and(|e| e.valid_up_to() == 0 && e.error_len().is_none()));
    key.or_else(letter).map_or(0, |at| bytes.len() - at)
}

fn find(bytes: &[u8], what: &[u8]) -> Option<usize> {
    bytes.windows(what.len()).position(|window| window == what)
}

/// A terminal sends a paste's line ends as Enter.
fn pasted(bytes: &[u8]) -> Event {
    Event::Paste(String::from_utf8_lossy(bytes).replace("\r\n", "\n").replace('\r', "\n"))
}

fn keys(bytes: &[u8]) -> Vec<Event> {
    let (mut events, mut rest) = (Vec::new(), bytes);
    while !rest.is_empty() {
        let used = match rest {
            [0x1b] | [0x1b, 0x1b, ..] => {
                events.push(key(KeyCode::Esc));
                1
            }
            [0x1b, b'[' | b'O', after @ ..] => {
                let end = after.iter().position(|b| (0x40..=0x7e).contains(b)).map_or(after.len(), |at| at + 1);
                events.extend(sequence(&after[..end]).map(key));
                2 + end
            }
            [0x1b, after @ ..] => 1 + String::from_utf8_lossy(after).chars().next().filter(|c| *c != char::REPLACEMENT_CHARACTER).map_or(1, char::len_utf8),
            _ => {
                let end = rest.iter().position(|b| *b == 0x1b).unwrap_or(rest.len());
                events.extend(letters(&rest[..end]));
                end
            }
        };
        rest = &rest[used..];
    }
    events
}

/// What came between two escape sequences. Letters that differ were not typed one by one.
fn letters(bytes: &[u8]) -> Vec<Event> {
    let text = String::from_utf8_lossy(bytes);
    let mut shown = text.chars().filter(|c| !c.is_control());
    let first = shown.next();
    match shown.any(|c| Some(c) != first) {
        true if text.contains(['\r', '\n']) => vec![pasted(bytes)],
        true => text.split_inclusive(char::is_control).flat_map(typed).collect(),
        false => text.chars().filter_map(character).collect(),
    }
}

/// Letters, and the key that ends them.
fn typed(text: &str) -> Vec<Event> {
    let letters = text.trim_end_matches(char::is_control);
    let one = letters.chars().count() == 1;
    let first = if one { letters.chars().next().and_then(character) } else { (!letters.is_empty()).then(|| Event::Text(letters.into())) };
    first.into_iter().chain(text[letters.len()..].chars().filter_map(character)).collect()
}

fn key(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, if code == KeyCode::BackTab { KeyModifiers::SHIFT } else { KeyModifiers::NONE }))
}

fn sequence(after: &[u8]) -> Option<KeyCode> {
    Some(match after {
        b"A" => KeyCode::Up,
        b"B" => KeyCode::Down,
        b"C" => KeyCode::Right,
        b"D" => KeyCode::Left,
        b"H" | b"1~" | b"7~" => KeyCode::Home,
        b"F" | b"4~" | b"8~" => KeyCode::End,
        b"Z" => KeyCode::BackTab,
        b"3~" => KeyCode::Delete,
        b"5~" => KeyCode::PageUp,
        b"6~" => KeyCode::PageDown,
        _ => return None,
    })
}

fn character(c: char) -> Option<Event> {
    Some(match c {
        '\r' | '\n' => key(KeyCode::Enter),
        '\t' => key(KeyCode::Tab),
        '\u{7f}' | '\u{8}' => key(KeyCode::Backspace),
        '\u{1}'..='\u{1a}' => Event::Key(KeyEvent::new(KeyCode::Char(char::from(c as u8 + b'a' - 1)), KeyModifiers::CONTROL)),
        c if c.is_control() => return None,
        c => key(KeyCode::Char(c)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(chunks: &[&[u8]]) -> Vec<Event> {
        let mut decoder = Decoder::default();
        chunks.iter().flat_map(|chunk| decoder.read(chunk)).collect()
    }

    fn plain(codes: &[KeyCode]) -> Vec<Event> {
        codes.iter().map(|code| key(*code)).collect()
    }

    #[test]
    fn keys_are_read_however_they_arrive() {
        use KeyCode::{BackTab, Backspace, Char, Down, End, Enter, Esc, Home, Left, Tab, Up};
        assert_eq!(read(&[b"\x1b[A\x1bOB\x1bOD\x1b[H\x1b[4~\x1b[Z"]), plain(&[Up, Down, Left, Home, End, BackTab]));
        assert_eq!(read(&[b"a\t\x7f\r"]), plain(&[Char('a'), Tab, Backspace, Enter]));
        assert_eq!(read(&[b"jjj"]), plain(&[Char('j'); 3]), "a held key");
        assert_eq!(read(&[b"\x1b[B\x1b[Bx\x1bq\x1b"]), plain(&[Down, Down, Char('x'), Esc]));
        assert_eq!(read(&[b"\x1b\x1b"]), plain(&[Esc, Esc]), "two quick ones");
        assert_eq!(read(&["é".as_bytes()]), plain(&[Char('é')]));
        assert_eq!(read(&[b"\x03\x15"]), [Event::Key(KeyEvent::new(Char('c'), KeyModifiers::CONTROL)), Event::Key(KeyEvent::new(Char('u'), KeyModifiers::CONTROL))]);
        assert_eq!(read(&[b"\r\r"]), plain(&[Enter, Enter]));
        assert_eq!(read(&[b"\x1b[99;5u\x00"]), []);
        assert_eq!(read(&[b"\x1b[", b"A"]), plain(&[Up]), "one cut in two");
    }

    #[test]
    fn letters_that_come_together_are_text_and_not_keys() {
        let text = |text: &str| Event::Text(text.into());
        assert_eq!(read(&[b"dy"]), [text("dy")]);
        assert_eq!(read(&[b"my\x1b[D"]), [text("my"), key(KeyCode::Left)]);
        assert_eq!(read(&[b"\x1b\xc3\xa9x"]), plain(&[KeyCode::Char('x')]), "Alt and a letter of two bytes");
        assert_eq!(read(&[b"\x1b[200~npx", b"\x03"]), [Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL))], "Ctrl-C gets out of a paste without an end");
        assert_eq!(read(&[b"\xc3", b"\xa9"]), plain(&[KeyCode::Char('é')]), "a letter cut in two");
        assert_eq!(read(&[b"ab\tc\x7f"]), [text("ab"), key(KeyCode::Tab), key(KeyCode::Char('c')), key(KeyCode::Backspace)]);
        assert_eq!(read(&[b"npx srv\r"]), [Event::Paste("npx srv\n".into())], "a line in one read was pasted, and is not sent off");
        assert_eq!(read(&[b"a\rb\r"]), [Event::Paste("a\nb\n".into())], "a terminal that marks nothing");
    }

    #[test]
    fn a_paste_is_one_event_wherever_it_is_cut() {
        let whole = b"x\x1b[200~{\r\n \"a\": 1\r}\x1b[201~y";
        let events = vec![key(KeyCode::Char('x')), Event::Paste("{\n \"a\": 1\n}".into()), key(KeyCode::Char('y'))];
        for at in (0..whole.len()).filter(|at| *at != 2) {
            let (one, two) = whole.split_at(at);
            assert_eq!(read(&[one, two]), events, "cut at {at}");
        }
        let bytes: Vec<&[u8]> = whole[3..].chunks(1).collect();
        assert_eq!(read(&[&[&whole[..3]], bytes.as_slice()].concat()), events);
    }

    #[test]
    fn nothing_of_a_paste_that_is_too_long_or_never_ends_is_a_key() {
        let mut decoder = Decoder::default();
        for part in [PASTED, &vec![b'a'; LONGEST_PASTE + 1], b"d", b"y", b"more\x1b[20"] {
            assert_eq!(decoder.read(part), [], "{}", part.len());
        }
        assert_eq!(decoder.read(b"1~q"), [Event::TooLong, key(KeyCode::Char('q'))], "until its end");
        decoder.read(b"\x1b[200~npx");
        assert_eq!((1..HELD_UP).find_map(|_| decoder.quiet()), None, "it can be held up on its way");
        decoder.read(b" srv");
        assert_eq!((0..HELD_UP).find_map(|_| decoder.quiet()), Some(Event::Paste("npx srv".into())));
        assert_eq!(decoder.read(b"pypi\x1b[201~q"), plain(&[KeyCode::Char('q')]), "and what comes even later is no key");
        decoder.read(b"\x1b[2");
        decoder.quiet();
        assert_eq!(decoder.read(b"00~npx\x1b[201~"), [Event::Paste("npx".into())], "a start that is cut early");
        decoder.read(b"\x1b[3");
        assert_eq!((decoder.quiet(), decoder.read(b"q")), (None, plain(&[KeyCode::Char('q')])));
    }
}
