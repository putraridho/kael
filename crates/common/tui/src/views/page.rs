//! What the pages of a one-screen command (`/skill`, `/plugins`) are drawn with: the parts of a
//! page, a line to type in and wrapped text.

use kael_approval::domain::visible_text::visible;

use crate::input::editor::Editor;
use crate::render::look::Look;
use crate::render::{char_width, clean, display_width, truncate_to_width, wrap_to_width};
use crate::views::interactive::Drawn;

/// The widest and tallest the screen is drawn.
const WIDEST: usize = 96;
const TALLEST: usize = 28;

/// The rows of a page: what stands above the part that grows, that part (cut or padded to the
/// room left), what stands below it, and the keys on the last rows.
#[derive(Default)]
pub struct Parts {
    pub head: Vec<String>,
    pub body: Vec<String>,
    pub foot: Vec<String>,
    pub keys: Vec<String>,
    /// The cursor's row counted in `head`, or in `foot`.
    pub in_head: Option<(usize, usize)>,
    pub in_foot: Option<(usize, usize)>,
}

impl Parts {
    /// The whole page. On a screen too short for all of it, the first rows give way to the
    /// buttons and the keys; the second value is whether it all fits and the text can be read.
    pub fn drawn(mut self, width: usize, height: usize) -> (Drawn, bool) {
        let end = 1 + self.keys.len();
        let room = height.saturating_sub(self.head.len() + self.foot.len() + end);
        self.body.resize(room, String::new());
        let spare = (self.head.len() + room + self.foot.len() + end).saturating_sub(height);
        let foot_at = self.head.len() + room;
        let cursor = self.in_head.or(self.in_foot.map(|(r, c)| (foot_at + r, c)));
        let rows = [self.head, self.body, self.foot, vec![String::new()], self.keys].concat();
        let rows = rows.into_iter().skip(spare).map(|r| truncate_to_width(&r, width)).collect();
        let cursor = cursor.and_then(|(r, c)| Some((r.checked_sub(spare)?, c.min(width.saturating_sub(1)))));
        (Drawn { rows, cursor }, room >= 2 && spare == 0)
    }
}

/// The room a page takes of what there is.
pub fn room(width: usize, height: usize) -> (usize, usize) {
    (width.min(WIDEST), height.min(TALLEST))
}

/// A line to type in, and the column of its cursor: the part around the cursor when it is
/// longer than the row.
pub fn field(editor: &Editor, placeholder: &str, focused: bool, width: usize, lk: &Look) -> ([String; 2], usize) {
    let room = width.saturating_sub(4);
    let (mut used, mut from) = (0, editor.cursor());
    for (i, c) in editor.before_cursor().char_indices().rev() {
        used += char_width(c);
        if used > room {
            break;
        }
        from = i;
    }
    let cut = if from > 0 { "…" } else { "" };
    let before = clean(&editor.text()[from..editor.cursor()]).into_owned();
    let at = 2 + display_width(cut) + display_width(&before);
    let after: String = editor.text()[editor.cursor()..].chars().take(width).collect();
    let text = format!("{cut}{before}{}", clean(&after));
    (crate::render::look::input_line("›", &text, placeholder, width, focused, lk), at)
}

/// `text` in rows of at most `width`, each painted.
pub fn wrapped(text: &str, width: usize, paint: impl Fn(&str) -> String) -> Vec<String> {
    wrap_to_width(&clean(text), width).iter().map(|l| paint(l)).collect()
}

/// What a skill or a plugin is for, in a few rows at most.
pub fn about(description: &str, width: usize, lk: &Look) -> Vec<String> {
    in_short(description, 3, width, lk)
}

/// The first `most` rows of `text`.
pub fn in_short(text: &str, most: usize, width: usize, lk: &Look) -> Vec<String> {
    let mut rows = wrapped(&visible(text), width, str::to_string);
    if rows.len() > most {
        rows.truncate(most);
        let last = truncate_to_width(&rows[most - 1], width.saturating_sub(2));
        rows[most - 1] = format!("{} …", last.trim_end_matches([' ', '…']));
    }
    rows.iter().map(|r| lk.ink(r)).collect()
}
