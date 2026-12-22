//! Attachments in a sent message, and the preview that opens when one is clicked: pictures and
//! videos as tiles first, other files as one-line chips, two rows at most and then a count.

use std::path::{Path, PathBuf};

use gpui::{div, img, prelude::*, ClipboardItem, Context, Div, ObjectFit, Rgba};
use turnout_core::domain::attachment::{
    inside, kind_of, label, name, size_label, tiles_first, Kind,
};
use turnout_core::infrastructure::engine::provider_name;

use crate::icon::Icon;
use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{icon_button, kbd, Button};
use crate::window::Workspace;

/// Tiles shown in a sent message before the rest go behind the count.
const TILES: usize = 4;
/// Chips shown in a sent message before the rest go behind the count.
const CHIPS: usize = 3;

/// "4:38 PM" for a moment in ms since the epoch, in the computer's own time zone.
pub fn wall_clock(ms: u64) -> String {
    // Zero is a time the engine never kept (a turn saved before it did), not midnight in 1970.
    let Some(ms) = i64::try_from(ms).ok().filter(|&m| m != 0) else {
        return String::new();
    };
    jiff::Timestamp::from_millisecond(ms)
        .map(|ts| {
            ts.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%-I:%M %p")
                .to_string()
        })
        .unwrap_or_default()
}

fn mark(kind: Kind, path: &str) -> Icon {
    match kind {
        Kind::Image => Icon::Image,
        Kind::Video => Icon::Video,
        Kind::Folder => Icon::Folder,
        Kind::Text if path.ends_with(".log") || path.ends_with(".txt") => Icon::Log,
        Kind::Text => Icon::FileText,
        Kind::Other => Icon::File,
    }
}

/// A tile for a picture or a video.
fn tile(path: &str, kind: Kind, w: f32, h: f32, t: Type) -> Div {
    let d = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(t.len(w))
        .h(t.len(h))
        .rounded(Radius::CARD)
        .overflow_hidden()
        .border_1()
        .border_color(Palette::line())
        .bg(Palette::well());
    if kind == Kind::Image {
        d.child(
            img(PathBuf::from(path))
                .size_full()
                .object_fit(ObjectFit::Cover),
        )
    } else {
        d.child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(t.len(32.0))
                .rounded_full()
                .bg(Palette::raised())
                .child(Icon::Video.view(t.icon(), Palette::text())),
        )
    }
}

/// A one-line chip for any other file; one from the session's folder goes by its path there.
/// `size` is the file's size once known (see [`crate::file_facts`]): drawing never reads it.
pub(crate) fn chip(path: &str, kind: Kind, folder: &str, size: Option<u64>, t: Type) -> Div {
    let shown = label(path, folder);
    let in_folder = inside(path, folder).is_some();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.len(8.0))
        .h(t.control())
        .max_w(t.len(300.0))
        .px(t.len(10.0))
        .rounded(Radius::CONTROL)
        .border_1()
        .border_color(Palette::line())
        .bg(Palette::surface())
        .hover(|s| s.bg(Palette::hover()))
        .cursor_pointer()
        .child(mark(kind, path).view(t.icon(), Palette::text2()))
        .child(
            div()
                .min_w_0()
                .truncate()
                .when(!kind.is_tile(), |d| {
                    d.font_family(face::MONO).text_size(t.mono())
                })
                .child(shown.to_owned()),
        )
        .children(
            size.map(size_label)
                .filter(|_| kind != Kind::Folder && !in_folder)
                .map(|s| {
                    div()
                        .flex_none()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child(s)
                }),
        )
}

impl Workspace {
    /// What a turn sent besides its words.
    pub(crate) fn sent_attachments(
        &self,
        turn: usize,
        paths: &[String],
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let order = tiles_first(paths);
        let tiles: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&i| kind_of(&paths[i]).is_tile())
            .collect();
        let chips: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&i| !kind_of(&paths[i]).is_tile())
            .collect();
        let shown_tiles = tiles.len().min(TILES);
        // When some go behind the count, the count takes the last chip's place in the row.
        let shown_chips = if tiles.len() + chips.len() > shown_tiles + CHIPS {
            chips.len().min(CHIPS - 1)
        } else {
            chips.len()
        };
        let hidden = paths.len() - shown_tiles - shown_chips;
        // One picture alone gets a bigger tile.
        let (w, h) = if tiles.len() == 1 {
            (180.0, 112.0)
        } else {
            (112.0, 84.0)
        };

        let mut col = div().flex().flex_col().items_end().gap(t.len(6.0));
        if shown_tiles > 0 {
            let mut row = div().flex().justify_end().gap(t.len(6.0));
            for &i in &tiles[..shown_tiles] {
                let path = paths[i].clone();
                row = row.child(
                    tile(&path, kind_of(&path), w, h, t)
                        .id(("sent-tile", turn * 1000 + i))
                        .cursor_pointer()
                        .tooltip(crate::tooltip::text(name(&path).to_owned()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.preview = Some((turn, i));
                            cx.notify();
                        })),
                );
            }
            col = col.child(row);
        }
        if shown_chips > 0 || hidden > 0 {
            let mut row = div().flex().flex_wrap().justify_end().gap(t.len(6.0));
            for &i in &chips[..shown_chips] {
                let path = paths[i].clone();
                row = row.child(
                    chip(
                        &path,
                        kind_of(&path),
                        &self.session.folder,
                        self.files.size(&path),
                        t,
                    )
                    .id(("sent-chip", turn * 1000 + i))
                    .tooltip(crate::tooltip::text(name(&path).to_owned()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.preview = Some((turn, i));
                        cx.notify();
                    })),
                );
            }
            if hidden > 0 {
                let first = order[shown_tiles + shown_chips..]
                    .first()
                    .copied()
                    .unwrap_or(0);
                row = row.child(
                    Button::new(("sent-more", turn), format!("+{hidden} more"))
                        .render(t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.preview = Some((turn, first));
                            cx.notify();
                        })),
                );
            }
            col = col.child(row);
        }
        col
    }

    /// Moves the preview to the next or the previous attachment of its turn.
    pub(crate) fn preview_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some((turn, i)) = self.preview else {
            return;
        };
        let Some(paths) = self.session.turns.get(turn).map(|t| &t.attachments) else {
            return;
        };
        let order = tiles_first(paths);
        let Some(at) = order.iter().position(|&j| j == i) else {
            return;
        };
        let next = at as isize + by;
        if next >= 0 && (next as usize) < order.len() {
            self.preview = Some((turn, order[next as usize]));
            cx.notify();
        }
    }

    fn copy_attachment(&self, path: &str, cx: &mut Context<Self>) {
        let item = match kind_of(path) {
            Kind::Image => {
                let format = match name(path)
                    .rsplit_once('.')
                    .map(|(_, e)| e.to_ascii_lowercase())
                {
                    Some(e) if e == "jpg" || e == "jpeg" => Some(gpui::ImageFormat::Jpeg),
                    Some(e) if e == "png" => Some(gpui::ImageFormat::Png),
                    Some(e) if e == "gif" => Some(gpui::ImageFormat::Gif),
                    Some(e) if e == "webp" => Some(gpui::ImageFormat::Webp),
                    Some(e) if e == "bmp" => Some(gpui::ImageFormat::Bmp),
                    _ => None,
                };
                match (format, std::fs::read(path)) {
                    (Some(f), Ok(bytes)) => {
                        ClipboardItem::new_image(&gpui::Image::from_bytes(f, bytes))
                    }
                    _ => ClipboardItem::new_string(path.to_owned()),
                }
            }
            Kind::Text => ClipboardItem::new_string(
                crate::file_facts::read_text(path).unwrap_or_else(|| path.to_owned()),
            ),
            _ => ClipboardItem::new_string(path.to_owned()),
        };
        cx.write_to_clipboard(item);
    }

    /// The preview over the window, when an attachment is open.
    pub(crate) fn preview_view(
        &self,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let (turn_index, i) = self.preview?;
        let turn = self.session.turns.get(turn_index)?;
        let paths = &turn.attachments;
        let path = paths.get(i)?.clone();
        let kind = kind_of(&path);
        let order = tiles_first(paths);
        let at = order.iter().position(|&j| j == i).unwrap_or(0);

        let mut meta = Vec::new();
        if let Some(size) = self.files.size(&path).filter(|_| kind != Kind::Folder) {
            meta.push(size_label(size));
        }
        meta.push(format!("{} of {}", at + 1, order.len()));
        let when = wall_clock(turn.asked_ms);
        match (&turn.route, when.is_empty()) {
            (Some(r), false) => meta.push(format!("sent to {} at {when}", provider_name(&r.provider))),
            (Some(r), true) => meta.push(format!("sent to {}", provider_name(&r.provider))),
            (None, false) => meta.push(format!("sent at {when}")),
            (None, true) => {}
        }
        let reveal = if cfg!(target_os = "macos") {
            "Open in Finder"
        } else if cfg!(target_os = "windows") {
            "Show in Explorer"
        } else {
            "Show in folder"
        };
        let copy_path = path.clone();
        let reveal_path = path.clone();
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(10.0))
            .h(t.len(48.0))
            .px(t.len(16.0))
            .bg(Palette::chrome())
            .border_b_1()
            .border_color(Palette::line())
            .child(mark(kind, &path).view(t.icon(), Palette::text2()))
            .child(div().flex_none().child(name(&path).to_owned()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(meta.join(" · ")),
            )
            .child(
                Button::new("preview-copy", "Copy")
                    .icon(Icon::Copy)
                    .render(t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_attachment(&copy_path, cx);
                    })),
            )
            .child(
                Button::new("preview-reveal", reveal)
                    .icon(Icon::Open)
                    .render(t)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.reveal_path(Path::new(&reveal_path));
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.len(6.0))
                    .child(
                        icon_button("preview-close", Icon::Close, false, t).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.preview = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(kbd("Esc", t)),
            );

        let body = match kind {
            Kind::Image => div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .p(t.len(8.0))
                .rounded(Radius::CARD)
                .border_1()
                .border_color(Palette::line_strong())
                .bg(Palette::well())
                .child(
                    img(PathBuf::from(&path))
                        .size_full()
                        .min_w_0()
                        .min_h_0()
                        .object_fit(ObjectFit::Contain),
                ),
            Kind::Text => {
                // Read in the background the first time it opens; "Reading…" until then.
                let text = match self.files.text(&path) {
                    Some(text) => text.unwrap_or_default(),
                    None => "Reading…".into(),
                };
                let mut lines = div()
                    .id("preview-text")
                    .flex()
                    .flex_col()
                    .size_full()
                    .overflow_y_scroll()
                    .p(t.len(24.0))
                    .font_family(face::MONO)
                    .text_size(t.mono())
                    .line_height(gpui::relative(1.8))
                    .text_color(Palette::text2());
                for line in text.lines().take(2000) {
                    lines = lines.child(div().whitespace_nowrap().child(if line.is_empty() {
                        " ".to_owned()
                    } else {
                        line.to_owned()
                    }));
                }
                div()
                    .flex()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .rounded(Radius::CARD)
                    .overflow_hidden()
                    .border_1()
                    .border_color(Palette::line_strong())
                    .bg(Palette::well())
                    .child(lines)
            }
            _ => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(t.len(10.0))
                .p(t.len(32.0))
                .rounded(Radius::CARD)
                .border_1()
                .border_color(Palette::line_strong())
                .bg(Palette::well())
                .child(mark(kind, &path).view(t.len(28.0), Palette::text2()))
                .child(name(&path).to_owned())
                .child(
                    div()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child(match kind {
                            Kind::Video => {
                                "Videos play in your own player. Open it from its folder."
                            }
                            Kind::Folder => "A folder goes to the AI as one path.",
                            _ => "Turnout can't show this kind of file. Open it from its folder.",
                        }),
                ),
        };

        let side = |id: &'static str, icon: Icon, enabled: bool, by: isize| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(t.len(36.0))
                .rounded_full()
                .border_1()
                .border_color(Palette::line_strong())
                .bg(Palette::surface())
                .when(enabled, |d| {
                    d.cursor_pointer().hover(|s| s.bg(Palette::hover()))
                })
                .child(icon.view(
                    t.icon(),
                    if enabled {
                        Palette::text()
                    } else {
                        Palette::faint()
                    },
                ))
                .on_click(cx.listener(move |this, _, _, cx| this.preview_step(by, cx)))
        };
        let stage = div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_between()
            .px(t.len(24.0))
            .child(side("preview-prev", Icon::ChevronLeft, at > 0, -1))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .px(t.len(16.0))
                    .py(t.len(12.0))
                    .child(body),
            )
            .child(side(
                "preview-next",
                Icon::ChevronRight,
                at + 1 < order.len(),
                1,
            ));

        let mut strip = div()
            .flex()
            .flex_none()
            .justify_center()
            .gap(t.len(8.0))
            .pb(t.len(20.0))
            .pt(t.len(12.0));
        for &j in &order {
            let p = &paths[j];
            let k = kind_of(p);
            let on = j == i;
            let thumb = div()
                .id(("preview-thumb", j))
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .justify_center()
                .gap(t.len(2.0))
                .w(t.len(60.0))
                .h(t.len(40.0))
                .rounded(Radius::ROW)
                .overflow_hidden()
                .border_1()
                .border_color(if on {
                    Palette::text()
                } else {
                    Palette::line_strong()
                })
                .bg(Palette::surface())
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.preview = Some((turn_index, j));
                    cx.notify();
                }));
            let thumb = if k == Kind::Image {
                thumb.child(
                    img(PathBuf::from(p))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            } else {
                let n = name(p);
                let label = if n.chars().count() > 9 {
                    n.rsplit_once('.')
                        .map(|(_, e)| format!(".{e}"))
                        .unwrap_or_else(|| n.chars().take(8).collect())
                } else {
                    n.to_owned()
                };
                thumb
                    .child(mark(k, p).view(t.len(12.0), Palette::text2()))
                    .child(
                        div()
                            .font_family(face::MONO)
                            .text_size(t.len(10.0))
                            .text_color(Palette::text2())
                            .child(label),
                    )
            };
            strip = strip.child(thumb);
        }

        Some(
            div()
                .id("preview")
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .occlude()
                .bg(Rgba {
                    r: 0.04,
                    g: 0.04,
                    b: 0.05,
                    a: 0.82,
                })
                .child(bar)
                .child(stage)
                .child(strip),
        )
    }
}
