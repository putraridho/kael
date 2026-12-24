//! `turnout --check-text`: whether this build turns letters into pixels with the bundled faces.
//! A platform built without its text system (macOS without gpui_platform's `font-kit`) still
//! opens windows and draws every shape, but no letter; this catches it on the built binary,
//! before a release, without a screen.

use gpui::{font, point, px, FontId, PlatformTextSystem, RenderGlyphParams};

use crate::theme::face;

/// The faces whose letters every screen draws, and one of the code faces for inside a sentence.
const FACES: [&str; 4] = [face::SANS, face::MONO, face::SERIF, "DM Mono 17-12"];

/// The system's own interface face, which GPUI falls back to when a face isn't found.
const SYSTEM_FACE: &str = ".SystemUIFont";

/// Whether a bundled face that can't be selected is only a warning: on Windows, DirectWrite
/// doesn't select in-memory faces yet, so the window draws its text in the system face there.
const MISSING_FACE_WARNS: bool = cfg!(target_os = "windows");

/// Whether `text` draws letters: a letter of each bundled face, or, for a face it can't select
/// where that only warns, a letter of the system face. Returns the faces that weren't found.
pub fn draws(
    text: &dyn PlatformTextSystem,
    missing_face_warns: bool,
) -> Result<Vec<String>, String> {
    text.add_fonts(crate::fonts())
        .map_err(|why| format!("the bundled fonts don't load: {why}"))?;
    let mut missing = Vec::new();
    for family in FACES {
        match text.font_id(&font(family)) {
            Ok(id) => letter(text, id, family)?,
            Err(why) if missing_face_warns => {
                missing.push(format!("{family} isn't found ({why})"));
                let id = text.font_id(&font(SYSTEM_FACE)).map_err(|why| {
                    format!("neither {family} nor the system face is found: {why}")
                })?;
                letter(text, id, SYSTEM_FACE)?;
            }
            Err(why) => return Err(format!("{family} isn't found: {why}")),
        }
    }
    Ok(missing)
}

/// Whether the letter A of `id` (named `family`) draws any pixels.
fn letter(text: &dyn PlatformTextSystem, id: FontId, family: &str) -> Result<(), String> {
    let glyph = text
        .glyph_for_char(id, 'A')
        .ok_or_else(|| format!("{family} has no letter A"))?;
    let params = RenderGlyphParams {
        font_id: id,
        glyph_id: glyph,
        font_size: px(16.0),
        subpixel_variant: point(0, 0),
        scale_factor: 2.0,
        is_emoji: false,
        subpixel_rendering: false,
        dilation: 0,
    };
    let bounds = text
        .glyph_raster_bounds(&params)
        .map_err(|why| format!("{family} can't be drawn: {why}"))?;
    if bounds.size.width.0 <= 0 || bounds.size.height.0 <= 0 {
        return Err(format!(
            "{family} draws no pixels: this build has no text system"
        ));
    }
    Ok(())
}

/// Runs [`draws`] on this system's text system and exits: 0 when letters draw, 1 when not.
pub fn run_and_exit() -> ! {
    let platform = gpui_platform::current_platform(!cfg!(target_os = "windows"));
    match draws(platform.text_system().as_ref(), MISSING_FACE_WARNS) {
        Ok(missing) => {
            for m in &missing {
                eprintln!("turnout: warning: {m}; its text draws in the system face");
            }
            println!("turnout: text draws ({})", FACES.join(", "));
            std::process::exit(0)
        }
        Err(why) => {
            eprintln!("turnout: {why}");
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_platform_without_a_text_system_is_caught_even_where_missing_faces_warn() {
        for warns in [false, true] {
            let Err(why) = draws(&gpui::NoopTextSystem::new(), warns) else {
                panic!("a text system that draws nothing passed");
            };
            assert!(why.contains("draws no pixels"), "{why}");
        }
    }
}
