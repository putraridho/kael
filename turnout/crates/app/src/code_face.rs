//! The code face at the sizes that code inside a sentence is shown in.
//!
//! GPUI lays a line of text out at one size, so a sentence can't have its code in another. What
//! it can have is another face there. So for each size code may have beside each size of text
//! there is a copy of the code face whose letters are that much larger or smaller: the same
//! outlines, said to be drawn on a finer or a coarser grid (`unitsPerEm`), under a name of its
//! own. The line stays one text, which wraps, is selected and is copied as before.

use std::borrow::Cow;

use crate::theme::{face, TextSize, Type};

const CODE: &[u8] = include_bytes!("../../../assets/fonts/DMMono-Regular.ttf");

/// The face for code of size `code` in text of size `text`; the code face itself when they are
/// the same.
fn named(code: TextSize, text: TextSize) -> String {
    if code == text {
        return face::MONO.to_owned();
    }
    format!("{} {}-{}", face::MONO, code.body(), text.body())
}

/// The face of the code in a sentence of body text, for the look `t`.
pub(crate) fn in_sentence(t: Type) -> String {
    named(t.code.unwrap_or(t.size), t.size)
}

/// All the faces [`in_sentence`] names, besides the code face itself.
pub(crate) fn all() -> Vec<Cow<'static, [u8]>> {
    let pairs = TextSize::ALL.into_iter().flat_map(|code| TextSize::ALL.map(|text| (code, text)));
    pairs
        .filter(|(code, text)| code != text)
        .filter_map(|(code, text)| scaled(CODE, &named(code, text), code.body() / text.body()))
        .map(Cow::Owned)
        .collect()
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// Tables that hold for the grid the font was made on, or sign the file as it was.
const LEFT_OUT: [&[u8]; 4] = [b"DSIG", b"hdmx", b"VDMX", b"LTSH"];

/// `font`, a TrueType file, under the name `family` and with its letters `by` times as large.
fn scaled(font: &[u8], family: &str, by: f32) -> Option<Vec<u8>> {
    let count = usize::from(u16_at(font, 4)?);
    let mut tables: Vec<(&[u8], Vec<u8>)> = Vec::new();
    for i in 0..count {
        let entry = 12 + i * 16;
        let tag = font.get(entry..entry + 4)?;
        let (from, len) = (u32_at(font, entry + 8)? as usize, u32_at(font, entry + 12)? as usize);
        if !LEFT_OUT.contains(&tag) {
            tables.push((tag, font.get(from..from + len)?.to_vec()));
        }
    }
    for (tag, table) in &mut tables {
        if *tag == b"name" {
            *table = names(family);
        } else if *tag == b"head" {
            let grid = f32::from(u16_at(table, 18)?) / by;
            table.get_mut(18..20)?.copy_from_slice(&(grid.round() as u16).to_be_bytes());
            table.get_mut(8..12)?.fill(0);
        }
    }
    file(font.get(..4)?, &tables)
}

/// A `name` table that calls a regular face `family`, for Macs and for everything else.
fn names(family: &str) -> Vec<u8> {
    let file = family.replace(' ', "");
    let says = [(1, family), (2, "Regular"), (3, &file), (4, family), (6, &file)];
    let (mut entries, mut text) = (Vec::new(), Vec::new());
    for (platform, encoding, language) in [(1_u16, 0_u16, 0_u16), (3, 1, 0x409)] {
        for (id, words) in says {
            let words: Vec<u8> = if platform == 1 {
                words.bytes().collect()
            } else {
                words.encode_utf16().flat_map(u16::to_be_bytes).collect()
            };
            for part in [platform, encoding, language, id, words.len() as u16, text.len() as u16] {
                entries.extend(part.to_be_bytes());
            }
            text.extend(words);
        }
    }
    let count = (entries.len() / 12) as u16;
    let mut table = Vec::new();
    for part in [0, count, 6 + entries.len() as u16] {
        table.extend(part.to_be_bytes());
    }
    table.extend(entries);
    table.extend(text);
    table
}

/// The sum the format asks for: of all four-byte numbers in `bytes`.
fn sum(bytes: &[u8]) -> u32 {
    let four = |c: &[u8]| c.iter().chain(&[0; 3]).take(4).fold(0, |n: u32, b| n << 8 | u32::from(*b));
    bytes.chunks(4).map(four).fold(0, u32::wrapping_add)
}

/// A font file of `kind` with `tables`, in their order.
fn file(kind: &[u8], tables: &[(&[u8], Vec<u8>)]) -> Option<Vec<u8>> {
    let count = u16::try_from(tables.len()).ok()?;
    let halvings = count.checked_ilog2()?;
    let search = 16_u16 << halvings;
    let mut out = kind.to_vec();
    for part in [count, search, halvings as u16, count * 16 - search] {
        out.extend(part.to_be_bytes());
    }
    let mut at = 12 + tables.len() * 16;
    for (tag, table) in tables {
        out.extend(*tag);
        for part in [sum(table), at as u32, table.len() as u32] {
            out.extend(part.to_be_bytes());
        }
        at += table.len().next_multiple_of(4);
    }
    let mut head = None;
    for (tag, table) in tables {
        if *tag == b"head" {
            head = Some(out.len());
        }
        out.extend(table);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let makes_up = 0xB1B0_AFBA_u32.wrapping_sub(sum(&out));
    let head = head?;
    out.get_mut(head + 8..head + 12)?.copy_from_slice(&makes_up.to_be_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table<'a>(font: &'a [u8], tag: &[u8]) -> Option<&'a [u8]> {
        let entries = 0..usize::from(u16_at(font, 4)?);
        let mut entries = entries.map(|i| 12 + i * 16);
        let entry = entries.find(|e| font.get(*e..e + 4) == Some(tag))?;
        let from = u32_at(font, entry + 8)? as usize;
        font.get(from..from + u32_at(font, entry + 12)? as usize)
    }

    #[test]
    fn code_in_a_sentence_has_a_face_for_every_pair_of_sizes() {
        let look = |code, size| Type { code, size, ..Type::default() };
        assert_eq!(in_sentence(look(None, TextSize::Large)), face::MONO);
        assert_eq!(in_sentence(look(Some(TextSize::Large), TextSize::Large)), face::MONO);
        let faces = all();
        assert_eq!(faces.len(), 12);
        for code in TextSize::ALL {
            for size in TextSize::ALL.into_iter().filter(|s| *s != code) {
                let name = in_sentence(look(Some(code), size));
                let wide: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
                let named = |f: &&Cow<[u8]>| table(f, b"name").is_some_and(|n| n.windows(wide.len()).any(|w| w == wide));
                let font = faces.iter().find(named);
                let grid = font.and_then(|f| u16_at(table(f, b"head")?, 18)).map(f32::from);
                let was = u16_at(table(CODE, b"head").unwrap_or_default(), 18).map(f32::from);
                let by = was.zip(grid).map(|(was, grid)| was / grid);
                assert!(by.is_some_and(|by| (by * size.body() - code.body()).abs() < 0.02), "{name}: {by:?}");
            }
        }
    }

    #[test]
    fn a_scaled_face_is_a_sound_file_with_the_same_letters() {
        let made = scaled(CODE, "DM Mono 17-12", 17.0 / 12.0).unwrap_or_default();
        assert_eq!(sum(&made), 0xB1B0_AFBA);
        for tag in [b"glyf", b"cmap", b"hmtx", b"loca"] {
            assert!(table(&made, tag).is_some_and(|t| Some(t) == table(CODE, tag)));
        }
        assert_eq!(scaled(b"no font at all, only words", "x", 1.0), None);
    }
}
