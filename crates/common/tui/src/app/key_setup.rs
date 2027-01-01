//! `kael key` (also `jev-code key`) and the first-start question: add, check, show or remove the
//! Jev key without editing a file. The key is optional (without one, Kael picks models with its
//! built-in rules), so the first start asks once, and a skip is remembered so it never asks
//! again.

mod card;
mod prompt;
mod sheets;

use kael_shared::domain::kbd::cap;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kael_judgment::infrastructure::typesafe_http::{check_key, KeyCheck};
use kael_shared::infrastructure::env_file;

use self::card::Mark;
use self::prompt::{Inline, Screen, Surface, Typed};
use self::sheets::{Ctx, Now, StartupNote};
use crate::render::look::{self, Look};
use crate::render::motion::Motion;
use crate::render::Style;

/// The setting the key is saved under: TypeSafe's Jev key.
const KEY_NAME: &str = "JEV_API_KEY";
/// Every name the Jev client reads the key from, in the order it reads them.
const KEY_NAMES: [&str; 2] = ["TYPESAFE_API_KEY", KEY_NAME];
/// The file in the state folder that records the first-start question was answered.
const ASKED_MARKER: &str = "key-question-asked";
/// The fewest and most characters a key can have.
const KEY_LENGTH: std::ops::RangeInclusive<usize> = 8..=512;

/// What `kael key` was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    /// `kael key`: ask for a key, check it with Jev and save it.
    Set,
    /// `kael key status`: say whether a key is set and where it comes from.
    Status,
    /// `kael key remove [--yes]`: take the key out of the key file.
    Remove { yes: bool },
}

/// What someone typed or pasted when asked for a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Enter alone: leave things as they are.
    Skip,
    /// A key to check and save.
    Key(String),
    /// Not something a key can be; the reason says why.
    Invalid(&'static str),
}

impl Answer {
    /// Read a typed or pasted answer. A whole `JEV_API_KEY=...` line, an `export` in front and
    /// one layer of quotes are taken off, since people paste what their old file or the
    /// console shows. What is left cannot hold spaces, quotes or control characters, because
    /// the key file keeps one `NAME=value` per line.
    pub fn parse(input: &str) -> Self {
        let mut key = input.trim();
        key = key.strip_prefix("export ").map(str::trim_start).unwrap_or(key);
        if let Some((name, value)) = key.split_once('=') {
            if KEY_NAMES.contains(&name.trim()) {
                key = value.trim();
            }
        }
        for quote in ['"', '\''] {
            if key.len() >= 2 && key.starts_with(quote) && key.ends_with(quote) {
                key = &key[1..key.len() - 1];
            }
        }
        if key.is_empty() {
            return Self::Skip;
        }
        if key.contains(['\r', '\n']) {
            return Self::Invalid("it's more than one line, so paste only the key");
        }
        if key.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '\'') {
            return Self::Invalid("a key has no spaces or quotes");
        }
        if key.chars().count() < *KEY_LENGTH.start() {
            return Self::Invalid("it's too short");
        }
        if key.chars().count() > *KEY_LENGTH.end() {
            return Self::Invalid("it's too long");
        }
        Self::Key(key.to_string())
    }
}

/// Whether the first start should ask for a key: only in an interactive session, when no key is
/// set anywhere, there is no key file yet, the question was not answered before, and at least
/// one provider CLI is installed.
pub fn should_ask(interactive: bool, key_set: bool, key_file_exists: bool, asked_before: bool, provider_installed: bool) -> bool {
    interactive && !key_set && !key_file_exists && !asked_before && provider_installed
}

fn any_provider_installed() -> bool {
    let bins = [
        ("CLAUDE_BIN", "claude"),
        ("CODEX_BIN", "codex"),
        ("AGY_BIN", "agy"),
        ("GEMINI_BIN", "gemini"),
        ("GROK_BIN", "grok"),
        ("DSH_BIN", "dsh"),
    ];
    bins.iter().any(|(env_name, default)| {
        let bin = env_file::lookup(env_name).filter(|s| !s.is_empty()).unwrap_or_else(|| (*default).into());
        kael_providers::infrastructure::probe_host::installed_for_real(&bin)
    })
}

/// The last characters of `key`, enough to tell two keys apart without showing either. A key
/// too short to keep most of it hidden shows none of it.
pub fn ending(key: &str) -> String {
    if key.chars().count() < 12 {
        return "…".into();
    }
    let tail: String = key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("…{tail}")
}

/// Where the key that is in use comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// The shell sets it, under this name; it is read before the key file.
    Shell(&'static str),
    /// The key file, under this name.
    File(&'static str),
}

/// The key in use and where it comes from, read in the order the Jev client reads it.
fn current() -> Option<(String, Source)> {
    KEY_NAMES
        .iter()
        .find_map(|n| env_file::from_env(n).map(|k| (k, Source::Shell(n))))
        .or_else(|| KEY_NAMES.iter().find_map(|n| file_key(n).map(|k| (k, Source::File(n)))))
}

/// `name`'s value in the key file, if it has one.
fn file_key(name: &str) -> Option<String> {
    let text = std::fs::read_to_string(env_file::key_file()?).ok()?;
    env_file::parse(&text, name)
}

/// The name this program was started as (`kael` or `jev-code`), for the commands it suggests.
pub fn program_name() -> String {
    std::env::args()
        .next()
        .and_then(|a| Path::new(&a).file_stem().map(|s| s.to_string_lossy().into_owned()))
        .filter(|n| n == "kael" || n == "jev-code")
        .unwrap_or_else(|| "kael".into())
}

/// The `/config` value for the key: `not set`, or `set` with its ending.
pub fn config_value() -> String {
    match current() {
        Some((key, _)) if ending(&key).chars().count() > 1 => format!("set ({})", ending(&key)),
        Some(_) => "set".into(),
        None => "not set".into(),
    }
}

/// What the first start came to, for the session to show once its screen is up.
static STARTUP_NOTE: std::sync::Mutex<Option<StartupNote>> = std::sync::Mutex::new(None);

/// The first start's outcome as rows for the session's opening lines, once.
pub fn startup_note(width: usize, lk: &Look) -> Vec<String> {
    let note = STARTUP_NOTE.lock().ok().and_then(|mut slot| slot.take());
    note.map(|n| n.rows(&program_name(), width, lk)).unwrap_or_default()
}

fn leave_startup_note(note: StartupNote) {
    if let Ok(mut slot) = STARTUP_NOTE.lock() {
        *slot = Some(note);
    }
}

fn marker() -> Option<PathBuf> {
    kael_shared::infrastructure::jsonl_log::state_dir().map(|d| d.join(ASKED_MARKER))
}

/// The key file as the person would write it: `~` for the home folder.
fn shown(path: &Path) -> String {
    let text = path.display().to_string();
    match std::env::var("HOME").ok().filter(|h| !h.is_empty()) {
        Some(home) if text.starts_with(&home) => format!("~{}", &text[home.len()..]),
        _ => text,
    }
}

fn key_file_shown() -> String {
    env_file::key_file().as_deref().map(shown).unwrap_or_else(|| "the key file".into())
}

/// How asking for a key ended.
enum Outcome {
    /// Saved. `unchecked` is why Jev could not be asked about it, when it could not.
    Saved { path: PathBuf, key: String, unchecked: Option<String>, private: bool },
    /// Enter alone (or Esc at the first start): nothing changed.
    Skipped,
    /// Esc or Ctrl-C: nothing changed.
    Cancelled,
    /// Nothing saved, for this reason; the exit code says what kind.
    Failed { why: String, code: i32 },
}

/// Save `key` in the key file, replacing any Jev key there (under either name, since an older
/// `TYPESAFE_API_KEY` line would be read first). Says whether only its owner can read it.
fn save(key: &str) -> Result<(PathBuf, bool), String> {
    let path = env_file::key_file().ok_or("Couldn't find your home folder, so there is nowhere to save the key.")?;
    let private = env_file::update_settings(&path, |text| env_file::set_line(&env_file::remove_settings(text, &["TYPESAFE_API_KEY"]), KEY_NAME, key))
        .map_err(|e| format!("Couldn't save the key in {}: {e}. Nothing was changed.", shown(&path)))?;
    Ok((path, private))
}

/// The shell variable that would be read before the key file, if one is set.
fn shell_key(current: Option<&(String, Source)>) -> Option<&'static str> {
    match current {
        Some((_, Source::Shell(name))) => Some(name),
        _ => None,
    }
}

/// One run of asking at the terminal: what the screens show, and how keys behave.
struct Ask<'a> {
    ctx: &'a Ctx<'a>,
    motion: Motion,
    /// The cursor can move, so rows are redrawn in place.
    redraw: bool,
    /// The first start: Esc skips rather than cancels, and Ctrl-C quits Kael.
    first_start: bool,
    /// A key is set already, so Enter alone keeps it.
    has_key: bool,
}

impl Ask<'_> {
    /// The keys that work at the input, for what has been typed. Where rows cannot be redrawn
    /// the row is printed once, so it shows the keys for a typed key from the start.
    fn hints(&self, typed: usize) -> Vec<(&'static str, &'static str)> {
        let typed = if self.redraw { typed } else { 1 };
        match (typed, self.first_start) {
            (0, true) => vec![(cap::ENTER, "skip"), (cap::CTRL_C, "quit")],
            (0, false) => vec![(cap::ENTER, if self.has_key { "keep the current key" } else { "leave it unset" }), (cap::ESC, "cancel")],
            (_, first) => vec![(cap::ENTER, "check and save"), (cap::CTRL_U, "clear"), (cap::ESC, if first { "skip" } else { "cancel" })],
        }
    }

    fn typing(&self, typed: &str, note: Option<&(Mark, String)>, width: usize) -> prompt::Frame {
        let n = typed.chars().count();
        let (rows, cursor) = self.ctx.typing(n, note, &self.hints(n), self.redraw, width);
        prompt::Frame { rows, cursor: Some(cursor) }
    }

    fn checking(&self, typed: usize, took: Duration, width: usize) -> prompt::Frame {
        if !self.redraw {
            return prompt::Frame { rows: card::checking(self.motion.pulse(took), Duration::ZERO, width, self.ctx.lk), cursor: None };
        }
        prompt::Frame { rows: self.ctx.checking(typed, self.motion.pulse(took), took, width), cursor: None }
    }
}

/// Ask for a key at the terminal, check it with Jev while the pulse moves, and save it. A key
/// that is not a key, or that Jev turns down, is asked for again with the reason above the
/// input; one Jev cannot be reached to check is saved, and the screen after says so.
async fn ask_in_terminal(surface: &mut dyn Surface, ask: &Ask<'_>) -> Outcome {
    let _raw = match prompt::Raw::start() {
        Ok(raw) => raw,
        Err(e) => return Outcome::Failed { why: format!("Couldn't read from the terminal: {e}. Nothing was saved."), code: 1 },
    };
    let mut note: Option<(Mark, String)> = None;
    loop {
        let typed = match prompt::read_typed(surface, &|typed, width| ask.typing(typed, note.as_ref(), width)) {
            Ok(typed) => typed,
            Err(e) => return Outcome::Failed { why: format!("Couldn't read from the terminal: {e}. Nothing was saved."), code: 1 },
        };
        let text = match typed {
            Typed::Esc if ask.first_start => return Outcome::Skipped,
            Typed::Esc | Typed::Quit => return Outcome::Cancelled,
            Typed::Enter(text) => text,
        };
        let key = match Answer::parse(&text) {
            Answer::Skip => return Outcome::Skipped,
            Answer::Invalid(why) => {
                note = Some((Mark::Failed, format!("That doesn't look like a Jev key: {why}. Paste it again.")));
                continue;
            }
            Answer::Key(key) => key,
        };
        let typed = text.chars().count();
        let unchecked = match prompt::wait_with_pulse(surface, ask.motion, check_key(&key), &|took, width| ask.checking(typed, took, width)).await {
            None => {
                note = Some((Mark::Off, "Stopped the check, so nothing was saved. Paste the key again to try once more.".into()));
                continue;
            }
            Some(KeyCheck::Refused) => {
                note = Some((Mark::Failed, "Jev turned that key down. Check it at console.typesafe.ai and paste it again.".into()));
                continue;
            }
            Some(KeyCheck::Works) => None,
            Some(KeyCheck::Unreachable(why)) => Some(why),
        };
        return match save(&key) {
            Ok((path, private)) => Outcome::Saved { path, key, unchecked, private },
            Err(why) => Outcome::Failed { why, code: 1 },
        };
    }
}

/// One key from a pipe, so a script can run `echo "$KEY" | kael key`: checked once, and not
/// saved if it is not a key or Jev turns it down.
async fn ask_from_pipe(ctx: &Ctx<'_>, width: usize) -> Outcome {
    let mut line = String::new();
    if let Err(e) = std::io::stdin().read_line(&mut line) {
        return Outcome::Failed { why: format!("Couldn't read the key: {e}. Nothing was saved."), code: 1 };
    }
    let key = match Answer::parse(&line) {
        Answer::Skip => return Outcome::Failed { why: "No key came in on standard input, so nothing was saved.".into(), code: 2 },
        Answer::Invalid(why) => return Outcome::Failed { why: format!("That doesn't look like a Jev key: {why}. Nothing was saved."), code: 2 },
        Answer::Key(key) => key,
    };
    prompt::print_rows(&card::checking(crate::render::look::Role::Ink, Duration::ZERO, width, ctx.lk));
    let unchecked = match check_key(&key).await {
        KeyCheck::Works => None,
        KeyCheck::Refused => return Outcome::Failed { why: "Jev turned that key down, so nothing was saved. Check it at console.typesafe.ai.".into(), code: 2 },
        KeyCheck::Unreachable(why) => Some(why),
    };
    match save(&key) {
        Ok((path, private)) => Outcome::Saved { path, key, unchecked, private },
        Err(why) => Outcome::Failed { why, code: 1 },
    }
}

/// `kael key`, `kael key status` and `kael key remove`.
pub async fn key_command(action: KeyAction, no_color: bool) -> i32 {
    let at_terminal = std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && std::io::stdout().is_terminal();
    crate::tty::background_query::resolve_background(at_terminal && !no_color && action != KeyAction::Status);
    match action {
        KeyAction::Set => set_command(no_color).await,
        KeyAction::Status => status_command(no_color),
        KeyAction::Remove { yes } => remove_command(yes, no_color),
    }
}

fn card_width() -> usize {
    prompt::columns().min(card::MAX_WIDTH)
}

async fn set_command(no_color: bool) -> i32 {
    let lk = prompt::err_look(no_color);
    let (name, file) = (program_name(), key_file_shown());
    let ctx = Ctx { lk: &lk, name: &name, file: &file };
    let current = current();
    let width = card_width();
    let interactive = std::io::stdin().is_terminal();
    let mut receipt = false;
    let outcome = if interactive {
        let now = Now::of(current.as_ref());
        let ask = Ask { ctx: &ctx, motion: Motion::for_style(lk.style), redraw: prompt::can_redraw(), first_start: false, has_key: current.is_some() };
        let mut inline = Inline::with_card(width, |w| ctx.set_head(&now, w), 6).unwrap_or_else(|| Inline::new(width));
        let outcome = ask_in_terminal(&mut inline, &ask).await;
        inline.clear();
        receipt = inline.holds_card();
        outcome
    } else {
        ask_from_pipe(&ctx, width).await
    };
    let (rows, code) = match outcome {
        Outcome::Saved { key, unchecked, private, .. } => (ctx.saved(&ending(&key), unchecked.as_deref(), private, shell_key(current.as_ref()), width), 0),
        Outcome::Skipped if current.is_some() => (ctx.ended(Mark::Off, "Kept the key you have. Nothing changed.", width), 0),
        Outcome::Skipped => (ctx.ended(Mark::Off, "No key saved. Nothing changed.", width), 0),
        Outcome::Cancelled => (ctx.ended(Mark::Off, "Cancelled. Nothing changed.", width), 130),
        Outcome::Failed { why, code } => (ctx.ended(Mark::Failed, &why, width), code),
    };
    prompt::print_rows(&if receipt { ctx.receipt(rows, width) } else { rows });
    if interactive {
        prompt::print_rows(&[]);
    }
    code
}

fn status_command(no_color: bool) -> i32 {
    let tty = crate::render::stdout_is_tty();
    let lk = Look::new(if no_color { Style::off() } else { Style::detect(tty) });
    let (name, file) = (program_name(), key_file_shown());
    let ctx = Ctx { lk: &lk, name: &name, file: &file };
    let current = current();
    let width = if tty { card_width() } else { card::MAX_WIDTH };
    let rows = ctx.status(&Now::of(current.as_ref()), width);
    if tty {
        println!("\n{}\n", rows.join("\n"));
    } else {
        println!("{}", rows.join("\n"));
    }
    i32::from(current.is_none())
}

fn remove_command(yes: bool, no_color: bool) -> i32 {
    let lk = prompt::err_look(no_color);
    let (name, file) = (program_name(), key_file_shown());
    let ctx = Ctx { lk: &lk, name: &name, file: &file };
    let width = card_width();
    let shell = shell_key(current().as_ref());
    let Some(path) = env_file::key_file() else {
        prompt::print_rows(&ctx.ended(Mark::Failed, "Couldn't find your home folder, so there is no key file to change.", width));
        return 1;
    };
    let Some(key) = KEY_NAMES.iter().find_map(|n| file_key(n)) else {
        let mut rows = ctx.ended(Mark::Off, &format!("There's no Jev key in {file}, so nothing changed."), width);
        if let Some(var) = shell {
            rows.extend(card::line(Mark::Decide, &format!("Your shell sets {var}. Remove it from your shell's startup file to stop using that key."), card::Tone::Secondary, width, &lk));
        }
        prompt::print_rows(&rows);
        return 0;
    };
    if !yes {
        if !std::io::stdin().is_terminal() {
            prompt::print_rows(&ctx.ended(Mark::Failed, "Add --yes to remove the key without being asked. Nothing changed.", width));
            return 2;
        }
        let end = ending(&key);
        let mut inline = Inline::with_card(width, |w| ctx.remove_head(&end, w), 4).unwrap_or_else(|| Inline::new(width));
        let answer = prompt::Raw::start().and_then(|_raw| prompt::read_yes(&mut inline, &|w| prompt::Frame { rows: ctx.remove_question(w), cursor: None }));
        inline.clear();
        let receipt = |rows: Vec<String>| if inline.holds_card() { ctx.receipt(rows, width) } else { rows };
        if !answer.unwrap_or(false) {
            prompt::print_rows(&[receipt(ctx.ended(Mark::Off, "Kept the key. Nothing changed.", width)), vec![String::new()]].concat());
            return 0;
        }
        if let Err(e) = env_file::update_settings(&path, |text| env_file::remove_settings(text, &KEY_NAMES)) {
            prompt::print_rows(&[receipt(ctx.ended(Mark::Failed, &format!("Couldn't change {file}: {e}. Nothing was changed."), width)), vec![String::new()]].concat());
            return 1;
        }
        prompt::print_rows(&[receipt(ctx.removed(shell, width)), vec![String::new()]].concat());
        return 0;
    }
    if let Err(e) = env_file::update_settings(&path, |text| env_file::remove_settings(text, &KEY_NAMES)) {
        prompt::print_rows(&ctx.ended(Mark::Failed, &format!("Couldn't change {file}: {e}. Nothing was changed."), width));
        return 1;
    }
    prompt::print_rows(&ctx.removed(shell, width));
    0
}

/// On the first interactive start with no key and no key file, ask once for the key, on a
/// screen of its own in Kael's look. Enter alone or Esc skips, and the answer is remembered in
/// the state folder, so the question never comes back; `kael key` adds a key later. Ctrl-C
/// quits, with this exit code, and asks again next time. How it ended is shown once the
/// session's screen is up.
pub async fn first_start(interactive: bool, style: Style) -> Option<i32> {
    let marker = marker();
    let file_exists = env_file::key_file().is_some_and(|p| std::fs::symlink_metadata(p).is_ok());
    let asked = marker.as_ref().is_some_and(|m| m.exists());
    let interactive = interactive && std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    if !should_ask(interactive, current().is_some(), file_exists, asked, any_provider_installed()) {
        return None;
    }
    let lk = Look::new(style);
    let (name, file) = (program_name(), key_file_shown());
    let ctx = Ctx { lk: &lk, name: &name, file: &file };
    let redraw = prompt::can_redraw();
    let ask = Ask { ctx: &ctx, motion: Motion::for_style(style), redraw, first_start: true, has_key: false };
    let outcome = if redraw {
        let mut screen = Screen::open(|cols| look::header("kael", &["first start"], "", cols, &lk), |width| ctx.welcome_head(width));
        let outcome = ask_in_terminal(&mut screen, &ask).await;
        if let Outcome::Saved { unchecked, .. } = &outcome {
            let width = screen.width();
            let rows = match unchecked {
                None => ctx.ended(Mark::Done, &format!("Jev accepted the key. Saved in {file}."), width),
                Some(why) => ctx.ended(Mark::Off, &format!("Saved in {file}, not checked yet: {why}."), width),
            };
            screen.show(&prompt::Frame { rows, cursor: None });
            tokio::time::sleep(Duration::from_millis(900)).await;
        }
        screen.clear();
        outcome
    } else {
        let width = card_width();
        prompt::print_rows(&ctx.welcome_head(width));
        let mut inline = Inline::new(width);
        let outcome = ask_in_terminal(&mut inline, &ask).await;
        inline.clear();
        outcome
    };
    let remember = || {
        if let Some(m) = &marker {
            let _ = m.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(m, b"");
        }
    };
    match outcome {
        Outcome::Saved { path, unchecked, .. } => {
            remember();
            leave_startup_note(StartupNote::Saved { file: shown(&path), unchecked });
        }
        Outcome::Skipped => {
            remember();
            leave_startup_note(StartupNote::Skipped);
        }
        Outcome::Cancelled => {
            prompt::print_rows(&ctx.ended(Mark::Off, &format!("Stopped. Kael asks again next time, and `{name} key` adds a key any time."), card_width()));
            return Some(130);
        }
        Outcome::Failed { why, .. } => leave_startup_note(StartupNote::Failed(why)),
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_a_skip_a_key_or_not_a_key() {
        assert_eq!(Answer::parse(""), Answer::Skip);
        assert_eq!(Answer::parse("  \n"), Answer::Skip);
        assert_eq!(Answer::parse("  ts_abc123=\n"), Answer::Key("ts_abc123=".into()));
        assert!(matches!(Answer::parse("two words here"), Answer::Invalid(_)));
        assert!(matches!(Answer::parse("ts_a\"b_long"), Answer::Invalid(_)));
        assert!(matches!(Answer::parse("ts_ab\u{1b}cdefg"), Answer::Invalid(_)));
        assert_eq!(Answer::parse("short"), Answer::Invalid("it's too short"));
        let two_lines = Answer::parse("JEV_API_KEY=ts_demo_key_1\nDEEPSEEK_API_KEY=sk-other-secret\n");
        assert_eq!(two_lines, Answer::Invalid("it's more than one line, so paste only the key"), "two pasted lines are never joined into one key");
        assert_eq!(Answer::parse(&"k".repeat(600)), Answer::Invalid("it's too long"));
    }

    #[test]
    fn a_pasted_setting_line_or_quoted_key_is_taken_as_the_key() {
        let key = Answer::Key("ts_abc12345".into());
        assert_eq!(Answer::parse("JEV_API_KEY=ts_abc12345"), key);
        assert_eq!(Answer::parse("export TYPESAFE_API_KEY=\"ts_abc12345\"\n"), key);
        assert_eq!(Answer::parse("'ts_abc12345'"), key);
        assert_eq!(Answer::parse("OTHER=ts_abc12345"), Answer::Key("OTHER=ts_abc12345".into()), "only the Jev key's own names are taken off");
        assert_eq!(Answer::parse("JEV_API_KEY="), Answer::Skip);
    }

    #[test]
    fn a_key_is_shown_only_by_its_last_four_characters() {
        assert_eq!(ending("ts_demo_not_a_real_key"), "…_key");
        assert_eq!(ending("test"), "…", "a short key shows nothing of itself");
        assert_eq!(ending("ts_key_ünïcødé"), "…cødé", "characters, not bytes");
    }

    #[test]
    fn the_first_start_asks_only_once_and_only_when_nothing_is_set_up() {
        assert!(should_ask(true, false, false, false, true));
        assert!(!should_ask(false, false, false, false, true), "a script or the editor bridge is never asked");
        assert!(!should_ask(true, true, false, false, true), "a key in the environment is enough");
        assert!(!should_ask(true, false, true, false, true), "a key file means it is set up already");
        assert!(!should_ask(true, false, false, true, true), "a skip is remembered");
        assert!(!should_ask(true, false, false, false, false), "provider setup comes before the optional Jev key");
    }
}
