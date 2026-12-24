//! What you sent, and the row that says where a turn went.

use crate::render::look::{self, Look, GUTTER};
use crate::render::route::{brief_reason, short_reason, RouteFacts};
use crate::render::style::Style;
use crate::render::width::{clamp_width, display_width};
use crate::render::wrap::wrap_to_width;

/// The speaker column's word for what you sent.
pub const YOU: &str = "you";

/// The message you sent, as it stays in the scrollback: `you` in bold ink in the speaker
/// column and your text beside it in ink (links and paths italic and underlined), on a faint
/// `panel` band across the whole chat width where a background can be painted; with colour,
/// the time it was sent (`stamp`, `6:27 PM`) faint and flush right where a turn's rows end.
/// The text wraps to the full available chat width. A blank row sets it apart from the
/// turn above; `first` leaves that out.
pub fn sent_block(text: &str, first: bool, stamp: Option<&str>, style: Style, width: usize) -> String {
    let lk = Look::new(style);
    let row_w = clamp_width(width).saturating_sub(1);
    let text_w = look::turn_width(row_w);
    let stamp = stamp.filter(|_| style.enabled).unwrap_or("");
    let right = if stamp.is_empty() { 0 } else { display_width(stamp) + 2 };
    let avail = text_w.saturating_sub(GUTTER + right).max(1);
    let mut lines: Vec<String> = Vec::new();
    let text = crate::render::clean(text);
    for line in text.split('\n') {
        for part in wrap_to_width(line, avail) {
            let mut row = super::tool::ink_with_paths(&part, &lk);
            if lines.is_empty() && !stamp.is_empty() {
                let fill = avail.saturating_sub(display_width(&part)) + 2;
                row = format!("{row}{}{}", " ".repeat(fill), lk.faint(stamp));
            }
            lines.push(row);
        }
    }
    let mut out = Vec::new();
    if !first {
        out.push(String::new());
    }
    out.extend(look::gutter(YOU, &lines, row_w, &lk).into_iter().map(|r| lk.band(r.trim_end(), row_w, lk.palette.panel)));
    out.push(String::new());
    out.join("\n")
}

/// Where a turn went, as a step under an empty speaker column:
/// `       → route  claude · sonnet-5-5   feature · switched from codex`: a faint arrow, the
/// verb in bold ink, who in ink and why faint. The provider is named, not coloured.
pub fn route_row(f: &RouteFacts, style: Style, width: usize) -> String {
    let lk = Look::new(style);
    let who = if f.model.is_empty() { f.provider.clone() } else { format!("{} · {}", f.provider, f.model) };
    let why = brief_reason(&short_reason(&f.reason));
    let why = if why.is_empty() { f.task.clone() } else { why };
    let (who, why) = (kael_shared::domain::text::one_line(&who), kael_shared::domain::text::one_line(&why));
    let mut body = super::tool::step_body(ROUTE, &who, &lk);
    if !why.is_empty() {
        body.push_str(&format!("   {}", lk.faint(&why)));
    }
    super::tool::step_line(&lk.faint("→"), &body, width)
}

/// The route row's verb.
pub const ROUTE: &str = "route";
