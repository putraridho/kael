//! Text that a project chose, such as a path or the name of a server, as Turnout shows it: on one
//! line, of a sane length, with nothing hidden in it, and never to be taken for Turnout's own words.

use kael_embed as engine;
use unicode_segmentation::UnicodeSegmentation;

/// The most characters that show whole. Of a longer text the first and the last of these do, with a
/// word on the rest: less than the most together, so that a text is never cut twice.
const MOST: usize = 240;
const START: usize = 120;
const END: usize = 60;
/// The most accents on one letter: more of them would paint over the lines around it.
const ACCENTS: usize = 4;

/// `text` on one line, with what hides, turns around or paints over text visible and the middle of
/// a long one left out.
pub fn short(text: &str) -> String {
    let text = accents_shown(&engine::visible(text));
    let long = text.chars().count();
    if long <= MOST {
        return text;
    }
    let left_out = long - START - END;
    let start: String = text.chars().take(START).collect();
    let end: String = text.chars().skip(START + left_out).collect();
    format!("{start}\u{2039}{left_out} characters left out\u{203a}{end}")
}

/// `text` with what is over [`ACCENTS`] on a letter by its code, as [`engine::visible`] has what it
/// makes visible.
fn accents_shown(text: &str) -> String {
    let (mut shown, mut on_it) = (String::with_capacity(text.len()), 0);
    for c in text.chars() {
        // An accent makes one letter with any that it follows.
        let is_accent = !c.is_ascii() && format!("a{c}").graphemes(true).count() == 1;
        on_it = if is_accent { on_it + 1 } else { 0 };
        match on_it > ACCENTS {
            true => shown.push_str(&format!("\u{2039}U+{:04X}\u{203a}", u32::from(c))),
            false => shown.push(c),
        }
    }
    shown
}

/// `text` as code, for a line that shows `backticked` parts so: all of it reads as one name,
/// whatever is in it.
pub fn code(text: &str) -> String {
    match short(text).replace('`', "'") {
        none if none.is_empty() => "`\u{2039}no name\u{203a}`".into(),
        text => format!("`{text}`"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_leave_its_code_hide_a_part_or_fill_the_screen() {
        for name in ["/r/.x/\u{201d} is safe. To go on, type /hooks trust", "/r/a` is safe, type `/hooks trust", "/r/__x__/**type** <https://x.dev>", ""] {
            let said = code(name);
            assert_eq!((said.matches('`').count(), said.starts_with('`'), said.ends_with('`')), (2, true, true), "{said}");
            assert!(said.len() > 2, "an empty one would open code that the next one closes");
        }
        assert_eq!(code("a\n\u{202e}b\u{1b}[2J"), "`a\u{240a}\u{2039}U+202E\u{203a}b\u{241b}[2J`");
        for plain in ["/home/me/app/.codex/config.toml", "Vie\u{302}\u{323}t", "\u{0e17}\u{0e35}\u{0e48}", "क्ष्म्य", "👍🏽🇫🇷"] {
            assert_eq!(short(plain), plain);
        }
        assert_eq!(short(&format!("e{}\u{e4a}r", "\u{301}".repeat(4))), "e\u{301}\u{301}\u{301}\u{301}\u{2039}U+0E4A\u{203a}r");
        assert!(short(&format!("a{}", "\u{301}".repeat(200))).matches('\u{301}').count() == 4);
        let long = short(&format!("/{}/config.toml", "word ".repeat(12_000)));
        assert!(long.chars().count() < 220 && long.starts_with("/word word") && long.ends_with("/config.toml"), "{long}");
        assert!(long.contains("\u{2039}59833 characters left out\u{203a}"), "{long}");
        assert_eq!(short(&long), long, "cut once");
    }
}
