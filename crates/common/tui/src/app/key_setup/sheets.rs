//! The screens of `kael key`, built from what is known (where the key comes from, what Jev
//! said, where it was saved) as rows in Kael's look. Pure: tests read every screen as text.

use kael_shared::domain::kbd::cap;
use std::time::Duration;

use super::card::{self, Mark, Tone};
use super::{ending, Source};
use crate::render::look::{self, Look, Role};

/// Where a Jev key is made.
pub const GET_A_KEY: &str = "console.typesafe.ai, under API Keys";
/// What a key is for.
const WHAT_IT_IS: &str = "Optional. With a key, Jev picks the best model for each task. Without one, Kael picks models with its built-in rules.";
/// The input's placeholder.
pub const PLACEHOLDER: &str = "paste your Jev key";

/// Everything a screen needs to know besides its width.
pub struct Ctx<'a> {
    pub lk: &'a Look,
    /// The program's name, for the commands it suggests: `kael` or `jev-code`.
    pub name: &'a str,
    /// The key file, written as the person would: `~/.kael.env`.
    pub file: &'a str,
}

/// The key in use, as a screen shows it: never the key, only its last characters.
pub enum Now {
    NotSet,
    Set { ending: String, from: Source },
}

impl Now {
    pub fn of(current: Option<&(String, Source)>) -> Self {
        match current {
            None => Self::NotSet,
            Some((key, from)) => Self::Set { ending: ending(key), from: from.clone() },
        }
    }
}

impl Ctx<'_> {
    fn cmd(&self, rest: &str) -> String {
        format!("{} {rest}", self.name).trim_end().to_string()
    }

    /// The rows that say whether a key is set, which one and where it comes from.
    fn now_rows(&self, now: &Now, width: usize) -> Vec<String> {
        let lk = self.lk;
        match now {
            Now::NotSet => card::row("Status", Some(Mark::Off), "not set", Tone::Faint, width, lk),
            Now::Set { ending, from } => {
                let mut rows = card::row("Status", Some(Mark::Done), "set", Tone::Ink, width, lk);
                rows.extend(card::row("Key", None, ending, Tone::Ink, width, lk));
                rows.extend(match from {
                    Source::File(_) => card::row("From", None, self.file, Tone::Path, width, lk),
                    Source::Shell(var) => card::row("From", None, &format!("your shell ({var})"), Tone::Ink, width, lk),
                });
                rows
            }
        }
    }

    /// `kael key`'s card, printed once above the input.
    pub fn set_head(&self, now: &Now, width: usize) -> Vec<String> {
        let lk = self.lk;
        let mut facts = self.now_rows(now, width);
        facts.extend(card::row("Get one", None, GET_A_KEY, Tone::Ink, width, lk));
        let mut rows = vec![String::new()];
        rows.extend(card::stack(vec![[vec![card::title("Jev key", self.name, width, lk)], card::prose(WHAT_IT_IS, width, lk)].concat(), facts]));
        rows.push(String::new());
        rows
    }

    /// The first start's card, in the middle of its own screen.
    pub fn welcome_head(&self, width: usize) -> Vec<String> {
        let lk = self.lk;
        let what = format!("Kael can ask Jev to pick the best model for each task, which takes a Jev key. Without one, Kael picks models with its built-in rules, and `{}` adds a key any time.", self.cmd("key"));
        let mut facts = card::row("Get one", None, GET_A_KEY, Tone::Ink, width, lk);
        facts.extend(card::row("Saves to", None, self.file, Tone::Path, width, lk));
        card::stack(vec![[vec![card::title("Welcome to Kael", "", width, lk)], card::prose(&what, width, lk)].concat(), facts])
    }

    /// The input while someone types: what went wrong last time (if anything), the dots, the
    /// underline and the keys that work. Returns the rows and where the cursor goes. Where the
    /// cursor cannot move (`redraw` off), the keys come first and the input last, so typing
    /// only ever rewrites the last row.
    pub fn typing(&self, typed: usize, note: Option<&(Mark, String)>, hints: &[(&str, &str)], redraw: bool, width: usize) -> (Vec<String>, (usize, usize)) {
        let lk = self.lk;
        let mut rows = note.map(|(mark, text)| card::line(*mark, text, Tone::Secondary, width, lk)).unwrap_or_default();
        let ([input, under], col) = card::field(typed, PLACEHOLDER, true, width, lk);
        let keys = card::keys(hints, width, lk);
        if redraw {
            let at = rows.len();
            rows.extend([input, under, keys]);
            (rows, (at, col))
        } else {
            rows.extend([keys, input]);
            (rows.clone(), (rows.len() - 1, col))
        }
    }

    /// The input while Jev checks the key: the dots held still, the pulse, and Esc to stop.
    pub fn checking(&self, typed: usize, pulse: Role, took: Duration, width: usize) -> Vec<String> {
        let lk = self.lk;
        let ([input, under], _) = card::field(typed, "", false, width, lk);
        let mut rows = vec![input, under];
        rows.extend(card::checking(pulse, took, width, lk));
        rows.push(card::keys(&[(cap::ESC, "stop")], width, lk));
        rows
    }

    /// After a save: what happened, then the facts to keep. `unchecked` is why Jev could not be
    /// asked, when it could not.
    pub fn saved(&self, key_ending: &str, unchecked: Option<&str>, private: bool, shell: Option<&str>, width: usize) -> Vec<String> {
        let lk = self.lk;
        let mut rows = match unchecked {
            None => card::line(Mark::Done, "Key saved. Jev accepted it.", Tone::Strong, width, lk),
            Some(why) => card::line(Mark::Off, &format!("Key saved, but not checked: {why}."), Tone::Strong, width, lk),
        };
        rows.extend(card::row("Key", None, key_ending, Tone::Ink, width, lk));
        rows.extend(card::row("Saved in", None, self.file, Tone::Path, width, lk));
        if private {
            rows.extend(card::row("Access", None, "only you can read it", Tone::Secondary, width, lk));
        }
        if unchecked.is_some() {
            rows.extend(card::row("Check", None, &format!("`{}` once Jev can be reached", self.cmd("doctor")), Tone::Secondary, width, lk));
        }
        rows.extend(card::row("Change", None, &self.cmd("key"), Tone::Ink, width, lk));
        rows.extend(card::row("Remove", None, &self.cmd("key remove"), Tone::Ink, width, lk));
        if let Some(var) = shell {
            rows.push(String::new());
            rows.extend(card::line(Mark::Decide, &format!("Your shell sets {var}, and Kael reads that first. Remove it from your shell's startup file so this key is used."), Tone::Secondary, width, lk));
        }
        rows
    }

    /// What is left once the card is taken away: its title, then how it ended.
    pub fn receipt(&self, rows: Vec<String>, width: usize) -> Vec<String> {
        let mut out = vec![String::new(), card::title("Jev key", self.name, width, self.lk)];
        out.extend(rows);
        out
    }

    /// The one line a run ends on when nothing was saved.
    pub fn ended(&self, mark: Mark, text: &str, width: usize) -> Vec<String> {
        let tone = match mark {
            Mark::Done => Tone::Strong,
            Mark::Off => Tone::Faint,
            _ => Tone::Secondary,
        };
        card::line(mark, text, tone, width, self.lk)
    }

    /// `kael key status`.
    pub fn status(&self, now: &Now, width: usize) -> Vec<String> {
        let lk = self.lk;
        let mut rows = vec![card::title("Jev key", self.name, width, lk)];
        rows.extend(self.now_rows(now, width));
        match now {
            Now::NotSet => {
                rows.extend(card::row("Models", None, "picked by Kael's built-in rules", Tone::Secondary, width, lk));
                rows.extend(card::row("Add one", None, &self.cmd("key"), Tone::Ink, width, lk));
                rows.extend(card::row("Get one", None, GET_A_KEY, Tone::Ink, width, lk));
            }
            Now::Set { from: Source::File(_), .. } => {
                rows.extend(card::row("Change", None, &self.cmd("key"), Tone::Ink, width, lk));
                rows.extend(card::row("Remove", None, &self.cmd("key remove"), Tone::Ink, width, lk));
            }
            Now::Set { from: Source::Shell(_), .. } => {
                rows.extend(card::row("Note", None, &format!("Kael reads the shell's key before {}.", self.file), Tone::Secondary, width, lk));
            }
        }
        rows
    }

    /// `kael key remove`'s card, above the question.
    pub fn remove_head(&self, key_ending: &str, width: usize) -> Vec<String> {
        let lk = self.lk;
        let mut rows = vec![String::new(), card::title("Jev key", self.name, width, lk)];
        rows.extend(card::row("Key", None, key_ending, Tone::Ink, width, lk));
        rows.extend(card::row("Saved in", None, self.file, Tone::Path, width, lk));
        rows.push(String::new());
        rows
    }

    /// The question: remove it? Amber, because the person decides.
    pub fn remove_question(&self, width: usize) -> Vec<String> {
        let lk = self.lk;
        let mut rows = vec![look::decide_rule("Remove this key?", "", width, lk)];
        rows.extend(card::prose("Kael goes back to picking models with its built-in rules.", width, lk));
        rows.push(card::keys(&[("y", "remove"), ("n", "keep it")], width, lk));
        rows
    }

    /// After a removal.
    pub fn removed(&self, shell: Option<&str>, width: usize) -> Vec<String> {
        let lk = self.lk;
        let mut rows = card::line(Mark::Done, &format!("Removed the key from {}.", self.file), Tone::Strong, width, lk);
        rows.extend(card::prose(&format!("Kael picks models with its built-in rules now. Add a key again with `{}`.", self.cmd("key")), width, lk));
        if let Some(var) = shell {
            rows.extend(card::line(Mark::Decide, &format!("Your shell still sets {var}, and Kael reads that first. Remove it from your shell's startup file too."), Tone::Secondary, width, lk));
        }
        rows
    }
}

/// What the first start came to, shown once in the session under its opening lines (the
/// screen is cleared as the session starts, so it cannot be printed before).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartupNote {
    Saved { file: String, unchecked: Option<String> },
    Skipped,
    Failed(String),
}

impl StartupNote {
    pub fn rows(&self, name: &str, width: usize, lk: &Look) -> Vec<String> {
        let (mark, text) = match self {
            Self::Saved { file, unchecked: None } => (Mark::Done, format!("Jev key saved in {file}. `{name} key` changes it.")),
            Self::Saved { file, unchecked: Some(why) } => (Mark::Off, format!("Jev key saved in {file}, not checked yet: {why}. `{name} doctor` checks it.")),
            Self::Skipped => (Mark::Off, format!("No Jev key, so Kael picks models with its built-in rules. `{name} key` adds one.")),
            Self::Failed(why) => (Mark::Failed, format!("{why} `{name} key` tries again.")),
        };
        card::line(mark, &text, Tone::Secondary, width, lk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::color::ColorDepth;
    use crate::render::look::DARK;
    use crate::render::{display_width, strip_ansi, Style};

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, DARK)
    }

    fn colour() -> Look {
        Look::with(Style::on(), ColorDepth::TrueColor, DARK)
    }

    fn text(rows: &[String]) -> String {
        rows.iter().map(|r| strip_ansi(r)).collect::<Vec<_>>().join("\n")
    }

    const KEY: &str = "ts_demo_not_a_real_key";

    fn set_from_file() -> Now {
        Now::of(Some(&(KEY.to_string(), Source::File("JEV_API_KEY"))))
    }

    #[test]
    fn the_set_card_says_what_a_key_is_for_whether_one_is_set_and_where_to_get_one() {
        let lk = plain();
        let ctx = Ctx { lk: &lk, name: "kael", file: "~/.kael.env" };
        let shown = text(&ctx.set_head(&Now::NotSet, 72)).trim_start().to_string();
        assert!(shown.starts_with("━━ JEV KEY ─"), "{shown}");
        assert!(shown.lines().next().unwrap().ends_with(" kael"), "{shown}");
        assert!(shown.contains("  Status    ○ not set"), "{shown}");
        assert!(shown.contains("  Get one   console.typesafe.ai, under API Keys"), "{shown}");
        let set = text(&ctx.set_head(&set_from_file(), 72));
        assert!(set.contains("  Status    ✓ set\n  Key       …_key\n  From      ~/.kael.env"), "{set}");
        assert!(!set.contains(KEY), "the key itself is never shown");
    }

    #[test]
    fn typing_shows_dots_the_last_problem_and_the_keys_that_work() {
        let lk = plain();
        let ctx = Ctx { lk: &lk, name: "kael", file: "~/.kael.env" };
        let note = (Mark::Failed, "Jev turned that key down.".to_string());
        let (rows, cursor) = ctx.typing(5, Some(&note), &[("enter", "check and save"), ("esc", "cancel")], true, 60);
        assert_eq!(text(&rows), format!("✗ Jev turned that key down.\n› •••••  5 characters\n{}\n[enter] check and save   [esc] cancel", "─".repeat(60)));
        assert_eq!(cursor, (1, 7));
        let (dumb, cursor) = ctx.typing(0, None, &[("enter", "skip")], false, 60);
        assert_eq!(text(&dumb), "[enter] skip\n› paste your Jev key");
        assert_eq!(cursor, (1, 2), "without cursor movement the input is the last row");
    }

    #[test]
    fn after_a_save_it_says_what_happened_where_the_key_went_and_how_to_change_or_remove_it() {
        let lk = plain();
        let ctx = Ctx { lk: &lk, name: "kael", file: "~/.kael.env" };
        let shown = text(&ctx.saved("…_key", None, true, None, 72));
        assert_eq!(shown, "✓ Key saved. Jev accepted it.\n  Key       …_key\n  Saved in  ~/.kael.env\n  Access    only you can read it\n  Change    kael key\n  Remove    kael key remove");
        let unchecked = text(&ctx.saved("…_key", Some("could not connect to Jev"), false, Some("JEV_API_KEY"), 72));
        assert!(unchecked.starts_with("○ Key saved, but not checked: could not connect to Jev."), "{unchecked}");
        assert!(!unchecked.contains("only you"), "said only when it is so: {unchecked}");
        assert!(unchecked.contains("  Check     kael doctor once Jev can be reached"), "{unchecked}");
        assert!(unchecked.contains("◆ Your shell sets JEV_API_KEY"), "{unchecked}");
    }

    #[test]
    fn status_says_what_is_set_and_what_to_do_next() {
        let lk = plain();
        let ctx = Ctx { lk: &lk, name: "kael", file: "~/.kael.env" };
        let none = text(&ctx.status(&Now::NotSet, 72));
        assert!(none.contains("○ not set") && none.contains("  Add one   kael key"), "{none}");
        let shell = text(&ctx.status(&Now::of(Some(&(KEY.into(), Source::Shell("TYPESAFE_API_KEY")))), 72));
        assert!(shell.contains("  From      your shell (TYPESAFE_API_KEY)"), "{shell}");
        let file = text(&ctx.status(&set_from_file(), 72));
        assert!(file.contains("  Remove    kael key remove"), "{file}");
    }

    #[test]
    fn remove_asks_in_amber_and_says_what_changes() {
        let lk = plain();
        let ctx = Ctx { lk: &lk, name: "kael", file: "~/.kael.env" };
        let q = text(&ctx.remove_question(60));
        assert!(q.starts_with("── REMOVE THIS KEY? ─"), "{q}");
        assert!(q.ends_with("[y] remove   [n] keep it"), "{q}");
        let done = text(&ctx.removed(Some("JEV_API_KEY"), 72));
        assert!(done.starts_with("✓ Removed the key from ~/.kael.env."), "{done}");
        assert!(done.contains("◆ Your shell still sets JEV_API_KEY"), "{done}");
    }

    #[test]
    fn every_screen_fits_60_80_and_120_columns_with_colour_on_and_off() {
        for lk in [plain(), colour()] {
            let ctx = Ctx { lk: &lk, name: "kael", file: "~/.kael.env" };
            for cols in [60, 80, 120] {
                let width = cols.min(card::MAX_WIDTH);
                let screens = [
                    ctx.set_head(&Now::NotSet, width),
                    ctx.set_head(&set_from_file(), width),
                    ctx.welcome_head(width),
                    ctx.typing(40, Some(&(Mark::Failed, "Jev turned that key down. Check it at console.typesafe.ai and paste it again.".into())), &[("enter", "check and save"), ("ctrl u", "clear"), ("esc", "cancel")], true, width).0,
                    ctx.checking(40, Role::Faint, Duration::from_secs(3), width),
                    ctx.saved("…_key", Some("Jev did not answer within 10 seconds"), true, Some("JEV_API_KEY"), width),
                    ctx.status(&Now::NotSet, width),
                    ctx.remove_question(width),
                    ctx.removed(Some("JEV_API_KEY"), width),
                    StartupNote::Saved { file: "~/.kael.env".into(), unchecked: Some("could not connect to Jev".into()) }.rows("kael", width, &lk),
                ];
                for row in screens.iter().flatten() {
                    assert!(display_width(&strip_ansi(row)) <= width, "{cols}: {row:?}");
                }
            }
        }
    }

    #[test]
    fn the_startup_note_says_how_the_first_start_ended() {
        let lk = plain();
        let saved = text(&StartupNote::Saved { file: "~/.kael.env".into(), unchecked: None }.rows("kael", 100, &lk));
        assert_eq!(saved, "✓ Jev key saved in ~/.kael.env. kael key changes it.");
        let skipped = text(&StartupNote::Skipped.rows("kael", 100, &lk));
        assert!(skipped.starts_with("○ No Jev key"), "{skipped}");
    }
}
