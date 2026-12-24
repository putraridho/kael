//! Test support for the look (a fixed depth and palette per thread, literal SGRs), and the
//! colour checks that pin every role at each depth and palette, and with colour off. The whole
//! module is compiled for unit tests only.

/// What the process-wide look resolves to in unit tests: true colour on the dark palette,
/// whatever the environment says, unless a test draws a screen [`test_look::under`] another
/// depth or palette. Per thread, so tests running side by side never see each other's.
pub(crate) mod test_look {
    use std::cell::Cell;

    use crate::render::look::Palette;
    use crate::render::ColorDepth;

    thread_local! {
        static LOOK: Cell<Option<(ColorDepth, Palette)>> = const { Cell::new(None) };
    }

    /// The depth [`ColorDepth::detect`] answers in a unit test.
    pub(crate) fn depth() -> ColorDepth {
        LOOK.with(Cell::get).map_or(ColorDepth::TrueColor, |l| l.0)
    }

    pub(crate) fn palette() -> Option<Palette> {
        LOOK.with(Cell::get).map(|l| l.1)
    }

    /// Runs `f` with every `Look::new` on this thread drawing at `depth` in `palette`.
    pub(crate) fn under<R>(depth: ColorDepth, palette: Palette, f: impl FnOnce() -> R) -> R {
        let before = LOOK.with(|l| l.replace(Some((depth, palette))));
        let out = f();
        LOOK.with(|l| l.set(before));
        out
    }
}

/// The dark palette's roles as true-colour SGRs, written out by hand: a test that expects
/// these catches a wrong palette entry or SGR inside [`Look`], which an expectation built with
/// `Look` itself never could.
pub(crate) mod sgr {
    pub(crate) const INK: &str = "\x1b[38;2;242;239;232m";
    pub(crate) const SECONDARY: &str = "\x1b[38;2;179;172;160m";
    pub(crate) const FAINT: &str = "\x1b[38;2;138;132;120m";
    pub(crate) const EMPTY: &str = "\x1b[38;2;74;72;68m";
    pub(crate) const RULE: &str = "\x1b[38;2;52;51;47m";
    pub(crate) const ALERT: &str = "\x1b[38;2;239;125;97m";
    pub(crate) const DECIDE: &str = "\x1b[38;2;226;174;76m";
    pub(crate) const ADDED: &str = "\x1b[38;2;156;203;138m";
    /// The raised background (keycaps, inline code).
    pub(crate) const ON_RAISED: &str = "\x1b[48;2;38;37;41m";
    pub(crate) const ON_ADD: &str = "\x1b[48;2;31;42;28m";
    pub(crate) const ON_DEL: &str = "\x1b[48;2;51;32;27m";
    /// The light palette's ink, for telling a light screen from a dark one.
    pub(crate) const LIGHT_INK: &str = "\x1b[38;2;30;30;34m";
    pub(crate) const RESET: &str = "\x1b[0m";
}

/// Every true-colour SGR in `s` (`38;2;r;g;b` or `48;2;r;g;b`) whose colour is not one of
/// `palette`'s: a check that a screen paints in the palette's roles only (providers are
/// named, never given a colour of their own).
pub(crate) fn colours_outside(s: &str, palette: crate::render::look::Palette) -> Vec<String> {
    let p = palette;
    let roles = [p.bg, p.panel, p.raised, p.ink, p.secondary, p.faint, p.empty, p.rule, p.alert, p.decide, p.added, p.del_bg, p.add_bg];
    let mut out = Vec::new();
    for (i, _) in s.match_indices(";2;") {
        let kind = &s[i.saturating_sub(2)..i];
        if kind != "38" && kind != "48" {
            continue;
        }
        let rgb: Vec<u8> = s[i + 3..].split(['m', ';']).take(3).filter_map(|n| n.parse().ok()).collect();
        if rgb.len() != 3 || !roles.contains(&crate::render::Rgb(rgb[0], rgb[1], rgb[2])) {
            out.push(s[i.saturating_sub(2)..(i + 16).min(s.len())].to_string());
        }
    }
    out
}

mod tests {
    use super::sgr::*;
    use crate::render::look::*;
    use crate::render::{ColorDepth, Style};

    fn at(depth: ColorDepth, palette: Palette) -> Look {
        Look::with(Style::on(), depth, palette)
    }

    /// The number in a `38;5;n` or `48;5;n` SGR at the start of `painted`.
    fn code_256(painted: &str) -> u8 {
        let rest = painted.strip_prefix("\x1b[").unwrap_or_default();
        let n = rest.strip_prefix("38;5;").or_else(|| rest.strip_prefix("48;5;")).unwrap_or_else(|| panic!("not a 256-colour SGR: {painted:?}"));
        n.split('m').next().and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{painted:?}"))
    }

    /// A grey of the 256-colour table: the 24-step ramp, or the cube's own greys (r = g = b).
    fn grey_256(n: u8) -> bool {
        (232..=255).contains(&n) || [16, 59, 102, 145, 188, 231].contains(&n)
    }

    #[test]
    fn every_role_paints_its_own_true_colour_on_the_dark_palette() {
        let lk = at(ColorDepth::TrueColor, DARK);
        let x = |sgr: &str| format!("{sgr}x{RESET}");
        assert_eq!(lk.ink("x"), x(INK));
        assert_eq!(lk.secondary("x"), x(SECONDARY));
        assert_eq!(lk.faint("x"), x(FAINT));
        assert_eq!(lk.empty("x"), x(EMPTY));
        assert_eq!(lk.rule_ink("x"), x(RULE));
        assert_eq!(lk.alert("x"), x(ALERT));
        assert_eq!(lk.decide("x"), x(DECIDE));
        assert_eq!(lk.added("x"), x(ADDED));
        assert_eq!(lk.on_raised("x"), format!("{ON_RAISED}x{ON_RAISED}{RESET}"));
        assert!(lk.add_line("+x").starts_with(&format!("{ON_ADD}{ADDED}+x")), "{:?}", lk.add_line("+x"));
        assert!(lk.del_line("-x").starts_with(&format!("{ON_DEL}{ALERT}-x")), "{:?}", lk.del_line("-x"));
        assert!(lk.keycap("esc").starts_with(&format!("{ON_RAISED}{INK} esc ")), "{:?}", lk.keycap("esc"));
        assert_eq!(lk.strong("x"), format!("\x1b[1m{INK}x{RESET}"));
    }

    #[test]
    fn the_light_palette_paints_dark_ink_and_deep_hues() {
        let lk = at(ColorDepth::TrueColor, LIGHT);
        assert_eq!(lk.ink("x"), format!("{LIGHT_INK}x{RESET}"));
        assert!(lk.secondary("x").starts_with("\x1b[38;2;85;80;74m"));
        assert!(lk.faint("x").starts_with("\x1b[38;2;110;104;93m"));
        assert!(lk.empty("x").starts_with("\x1b[38;2;207;201;188m"));
        assert!(lk.rule_ink("x").starts_with("\x1b[38;2;221;215;203m"));
        assert!(lk.alert("x").starts_with("\x1b[38;2;168;51;26m"));
        assert!(lk.decide("x").starts_with("\x1b[38;2;138;90;0m"));
        assert!(lk.added("x").starts_with("\x1b[38;2;47;107;39m"));
        assert!(lk.keycap("esc").starts_with("\x1b[48;2;230;225;214m\x1b[38;2;30;30;34m esc "), "{:?}", lk.keycap("esc"));
        assert!(lk.add_line("+x").starts_with("\x1b[48;2;221;235;214m"));
        assert!(lk.del_line("-x").starts_with("\x1b[48;2;246;221;213m"));
        let dark = at(ColorDepth::TrueColor, DARK);
        for (l, d) in [(lk.ink("x"), dark.ink("x")), (lk.faint("x"), dark.faint("x")), (lk.rule_ink("x"), dark.rule_ink("x")), (lk.decide("x"), dark.decide("x"))] {
            assert_ne!(l, d);
        }
    }

    #[test]
    fn at_256_colours_rules_keycaps_and_panels_take_greys_and_the_tints_stay_apart() {
        for p in [DARK, LIGHT] {
            let lk = at(ColorDepth::Ansi256, p);
            for (what, painted) in [("rule", lk.rule_ink("─")), ("dashed", dashed(4, &lk)), ("keycap", lk.keycap("esc")), ("raised", lk.on_raised("x")), ("panel", lk.on_panel("x")), ("empty", lk.empty("●"))] {
                let n = code_256(&painted);
                assert!(grey_256(n), "{what} at 256 colours should be grey, is {n} ({painted:?})");
            }
            let (alert, decide, added) = (code_256(&lk.alert("x")), code_256(&lk.decide("x")), code_256(&lk.added("x")));
            assert!(!grey_256(alert) && !grey_256(decide) && !grey_256(added), "{alert} {decide} {added}");
            assert!(alert != decide && decide != added && alert != added);
            let (add, del, bg) = (code_256(&lk.add_line("+")), code_256(&lk.del_line("-")), code_256(&format!("\x1b[{}m", p.bg.sgr(ColorDepth::Ansi256))));
            assert!(add != bg && del != bg && add != 16 && del != 16, "add {add} del {del} bg {bg}");
            assert_ne!(lk.add_line("+"), lk.del_line("+"), "an added and a removed line never look alike");
            for painted in [lk.ink("x"), lk.keycap("esc"), meter(42, &lk), menu_top("model", "now", 30, &lk), lk.add_line("+")] {
                assert!(!painted.contains("38;2;") && !painted.contains("48;2;"), "{painted:?}");
            }
        }
        let lk = at(ColorDepth::Ansi256, DARK);
        assert_eq!(code_256(&lk.rule_ink("─")), 236, "a dark rule stays grey, not olive (58)");
        assert_eq!(code_256(&lk.keycap("esc")), 235, "a keycap keeps its plate, not black (16)");
        assert_eq!(code_256(&lk.ink("x")), 255);
    }

    #[test]
    fn sixteen_colours_use_the_persons_own_palette() {
        let lk = at(ColorDepth::Ansi16, DARK);
        assert_eq!(lk.ink("x"), "\x1b[39mx\x1b[0m");
        assert_eq!(lk.alert("x"), "\x1b[31mx\x1b[0m");
        assert_eq!(lk.decide("x"), "\x1b[33mx\x1b[0m");
        assert_eq!(lk.added("x"), "\x1b[32mx\x1b[0m");
        for dim in [lk.secondary("x"), lk.faint("x"), lk.empty("x"), lk.rule_ink("x")] {
            assert_eq!(dim, "\x1b[2mx\x1b[0m");
        }
        assert_eq!(lk.add_line("+x"), "\x1b[32m+x\x1b[0m");
        assert_eq!(lk.del_line("-x"), "\x1b[31m-x\x1b[0m");
        assert_eq!(lk.on_raised("x"), "x");
        assert_eq!(lk.keycap("esc"), "\x1b[7m esc \x1b[0m");
    }

    #[test]
    fn with_colour_off_nothing_writes_an_escape_byte_at_any_depth_or_palette() {
        for depth in [ColorDepth::TrueColor, ColorDepth::Ansi256, ColorDepth::Ansi16] {
            for p in [DARK, LIGHT] {
                let lk = Look::with(Style::off(), depth, p);
                let painted = [
                    lk.ink("x"), lk.secondary("x"), lk.faint("x"), lk.empty("x"), lk.rule_ink("x"), lk.alert("x"), lk.decide("x"), lk.added("x"),
                    lk.strong("x"), lk.on_raised("x"), lk.on_panel("x"), lk.add_line("+x"), lk.del_line("-x"),
                ];
                for s in &painted {
                    assert!(s == "x" || s == "+x" || s == "-x", "{s:?}");
                }
                assert_eq!(lk.keycap("esc"), "[esc]");
                let shapes = [
                    meter(42, &lk), dots(2, 5, Role::Alert, &lk), menu_top("model", "now opus", 40, &lk), section("team", "2 live", 30, &lk),
                    header("jev", &["~/p"], "14:02", 40, &lk), keys(&[("esc", "stop")], 40, &lk), mode_word("ask", &lk), dashed(5, &lk),
                    list_row(true, "x", 10, &lk), input_line("›", "", "ask anything", 30, false, &lk).join("\n"),
                ];
                for s in &shapes {
                    assert!(!s.contains('\x1b'), "{s:?}");
                }
                assert_eq!(meter(42, &lk), "●●●●○○○○○○");
            }
        }
    }

    #[test]
    fn colours_outside_the_palette_are_found() {
        let lk = at(ColorDepth::TrueColor, DARK);
        assert!(super::colours_outside(&format!("{}{}", lk.ink("a"), lk.keycap("b")), DARK).is_empty());
        assert_eq!(super::colours_outside("\x1b[38;2;1;2;3mx", DARK).len(), 1);
        assert_eq!(super::colours_outside(&lk.ink("a"), LIGHT).len(), 1);
    }

    #[test]
    fn the_meter_rounds_to_the_nearest_dot_and_reads_without_colour() {
        let plain = Look::with(Style::off(), ColorDepth::TrueColor, DARK);
        for (pct, want) in [(0, "○○○○○○○○○○"), (4, "○○○○○○○○○○"), (5, "●○○○○○○○○○"), (42, "●●●●○○○○○○"), (94, "●●●●●●●●●○"), (95, "●●●●●●●●●●"), (100, "●●●●●●●●●●"), (200, "●●●●●●●●●●")] {
            assert_eq!(meter(pct, &plain), want, "{pct}%");
        }
        let on = at(ColorDepth::TrueColor, DARK);
        assert_eq!(meter(42, &on), format!("{INK}●●●●{RESET}{EMPTY}○○○○○○{RESET}"), "filled in ink, the rest hollow in the empty colour");
        assert_eq!(meter(0, &on), format!("{EMPTY}○○○○○○○○○○{RESET}"));
    }
}
