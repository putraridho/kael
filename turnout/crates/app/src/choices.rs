//! The mode, model, effort, helpers, reasoning and check each saved chat was left with, so a chat
//! this window let go of, or one opened after a restart, comes back with its own and not with the
//! last ones picked in any chat: one left on Ask must not come back on Full auto.
//!
//! They are kept in a small file beside the panel's, shared by every Turnout window: each writes
//! only what changed in it over what is there by then.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{Context, Task};
use serde_json::{json, Value};
use turnout_core::application::Steer;
use turnout_core::domain::session::{Check, Effort, Mode, Pick};

use crate::window::Workspace;

/// How many chats are remembered, the ones used last.
const MOST: usize = 500;

/// How long the window waits, as it closes, for what is still to be written.
const AT_THE_END: Duration = Duration::from_secs(1);

/// The choices of chats by key, the chat used last at the end.
#[derive(Debug, Clone, Default, PartialEq)]
struct Kept(Vec<(String, Steer)>);

/// What happened to a chat's choices since they were last written.
#[derive(Debug, Clone, PartialEq)]
enum Change {
    /// They are these now.
    Set(Steer),
    /// They were used as they are.
    Used,
    /// The chat was deleted.
    Gone,
}

impl Kept {
    fn of(&self, key: &str) -> Option<&Steer> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, steer)| steer)
    }

    fn change(&mut self, key: &str, change: Change) {
        let at = self.0.iter().position(|(k, _)| k == key);
        let was = at.map(|at| self.0.remove(at).1);
        let now = match change {
            Change::Set(steer) => Some(steer),
            Change::Used => was,
            Change::Gone => None,
        };
        self.0.extend(now.map(|steer| (key.to_owned(), steer)));
        let over = self.0.len().saturating_sub(MOST);
        self.0.drain(..over);
    }

    /// What `text` holds. One that can't be read holds nothing, and a chat whose mode can't be
    /// is left out: any guess might run what the person wanted to be asked about.
    fn parse(text: &str) -> Self {
        let all: Value = serde_json::from_str(text).unwrap_or_default();
        let chats = all.get("chats").and_then(Value::as_array);
        let mut kept = Self::default();
        for chat in chats.into_iter().flatten() {
            let key = chat.get("key").and_then(Value::as_str);
            if let (Some(key), Some(steer)) = (key, steer_in(chat)) {
                kept.0.push((key.to_owned(), steer));
            }
        }
        kept
    }

    fn text(&self) -> String {
        let chats: Vec<Value> = self.0.iter().map(|(key, steer)| value(key, steer)).collect();
        json!({ "chats": chats }).to_string()
    }
}

/// The file's own words for the modes and efforts: what the window calls them may change.
const MODES: [(&str, Mode); 4] = [
    ("ask", Mode::Ask),
    ("edit", Mode::Edit),
    ("plan", Mode::Plan),
    ("auto", Mode::Auto),
];
const EFFORTS: [(&str, Effort); 4] = [
    ("default", Effort::Default),
    ("low", Effort::Low),
    ("medium", Effort::Medium),
    ("high", Effort::High),
];

fn word<T: PartialEq>(words: &[(&'static str, T)], of: &T) -> &'static str {
    words.iter().find(|(_, t)| t == of).map_or("", |(word, _)| word)
}

fn meant<T: Copy>(words: &[(&str, T)], said: Option<&Value>) -> Option<T> {
    let said = said?.as_str()?;
    words.iter().find(|(word, _)| *word == said).map(|(_, t)| *t)
}

/// The files' word for `mode`.
pub(crate) fn word_for(mode: &Mode) -> &'static str {
    word(&MODES, mode)
}

/// The mode a file calls `said`.
pub(crate) fn mode_called(said: Option<&Value>) -> Option<Mode> {
    meant(&MODES, said)
}

fn value(key: &str, steer: &Steer) -> Value {
    let (provider, model) = match &steer.pick {
        Pick::Auto => (None, None),
        Pick::Provider(provider) => (Some(provider), None),
        Pick::Model { provider, model } => (Some(provider), Some(model)),
    };
    json!({
        "key": key,
        "mode": word(&MODES, &steer.mode),
        "provider": provider,
        "model": model,
        "effort": word(&EFFORTS, &steer.effort),
        "helpers": steer.orchestrate,
        "reasoning": steer.reasoning,
        "check": match &steer.check {
            Check::Off => json!(false),
            Check::Auto => json!(true),
            Check::Command(command) => json!(command),
        },
    })
}

fn steer_in(chat: &Value) -> Option<Steer> {
    let text = |name: &str| chat.get(name).and_then(Value::as_str).map(str::to_owned);
    let on = |name: &str, usual: bool| chat.get(name).and_then(Value::as_bool).unwrap_or(usual);
    Some(Steer {
        mode: meant(&MODES, chat.get("mode"))?,
        pick: match (text("provider"), text("model")) {
            (Some(provider), Some(model)) => Pick::Model { provider, model },
            (Some(provider), None) => Pick::Provider(provider),
            (None, _) => Pick::Auto,
        },
        effort: meant(&EFFORTS, chat.get("effort")).unwrap_or_default(),
        orchestrate: on("helpers", true),
        reasoning: on("reasoning", false),
        check: match text("check") {
            Some(command) => Check::Command(command),
            None if on("check", true) => Check::Auto,
            None => Check::Off,
        },
    })
}

fn read(file: &Path) -> Kept {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    Kept::parse(&text)
}

/// The choices kept in `file` for the chat saved under `key`: another window may have made them.
pub(crate) fn on_file(file: Option<&Path>, key: &str) -> Option<Steer> {
    read(file?).of(key).cloned()
}

/// Makes `changes` to what `file` holds by now.
///
/// # Errors
/// Why they aren't remembered.
fn write(file: &Path, changes: &[(String, Change)]) -> std::io::Result<()> {
    let Some(folder) = file.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(folder)?;
    // One window at a time, or one would write over what another just did. Let go with the file.
    let lock = std::fs::File::create(file.with_extension("lock"));
    let _held = lock.map(|lock| lock.lock().map(|()| lock));
    let was = read(file);
    let mut kept = was.clone();
    for (key, change) in changes {
        kept.change(key, change.clone());
    }
    if kept == was {
        return Ok(());
    }
    // Put in place whole, so it is never read half written.
    let new = file.with_extension("new");
    std::fs::write(&new, kept.text())?;
    std::fs::rename(new, file)
}

/// Every saved chat's choices, as this window knows them.
pub(crate) struct Choices {
    file: Option<PathBuf>,
    /// Those of the chats opened here.
    known: Kept,
    /// What isn't written yet, in order, and what is on its way.
    due: Vec<(String, Change)>,
    going: Vec<(String, Change)>,
    writing: Option<Task<()>>,
    /// The last try to write them failed, and that was said.
    said: bool,
}

impl Choices {
    /// The ones kept in `file`; with none, they last as long as the window.
    pub(crate) fn new(file: Option<PathBuf>) -> Self {
        Self {
            file,
            known: Kept::default(),
            due: Vec::new(),
            going: Vec::new(),
            writing: None,
            said: false,
        }
    }

    /// The ones beside Turnout's settings.
    pub(crate) fn usual() -> Self {
        Self::new(crate::settings::folder().map(|folder| folder.join("chats.json")))
    }

    pub(crate) fn file(&self) -> Option<PathBuf> {
        self.file.clone()
    }

    /// The choices of the chat saved under `key`, where the file has `on_file`: that is newer than
    /// what this window knows, but for what the window hasn't written yet.
    fn of(&self, key: &str, on_file: Option<Steer>) -> Option<Steer> {
        let mut unwritten = self.due.iter().chain(&self.going).filter(|(k, _)| k == key);
        match unwritten.find(|(_, change)| *change != Change::Used) {
            Some((_, Change::Set(steer))) => Some(steer.clone()),
            Some(_) => None,
            None => on_file.or_else(|| self.known.of(key).cloned()),
        }
    }

    fn change(&mut self, key: &str, change: Change) {
        self.known.change(key, change.clone());
        let at = self.due.iter().position(|(k, _)| k == key);
        let was = at.map(|at| self.due.remove(at).1);
        let change = match (was, change) {
            (Some(was), Change::Used) => was,
            (_, change) => change,
        };
        self.due.push((key.to_owned(), change));
    }

    /// The choices of the chat about to open under `key`, `on_file` being what the file has.
    /// `None` when there are none.
    pub(crate) fn opens(&mut self, key: &str, on_file: Option<Steer>) -> Option<Steer> {
        let own = self.of(key, on_file)?;
        self.known.change(key, Change::Set(own.clone()));
        self.change(key, Change::Used);
        Some(own)
    }

    /// The chat saved under `key` has these from now on.
    pub(crate) fn set(&mut self, key: &str, steer: Steer) {
        self.change(key, Change::Set(steer));
    }

    /// Whether the chat saved under `key` has choices of its own here.
    pub(crate) fn knows(&self, key: &str) -> bool {
        self.known.of(key).is_some()
    }
}

impl Workspace {
    /// Keeps the choices of the chat in the window's fields under its key, once it has one. When
    /// they weren't `picked` just now, only if they are news: the ones another window picked for
    /// it since stay.
    pub(crate) fn keep_choices(&mut self, picked: bool, cx: &mut Context<Self>) {
        let Some(key) = self.session.key.clone() else {
            return;
        };
        let steer = self.steer();
        let choices = &mut self.chats.choices;
        if picked || choices.known.of(&key) != Some(&steer) {
            choices.set(&key, steer);
        }
        self.write_choices(cx);
    }

    /// The chats saved under `keys` were deleted, and their choices go too.
    pub(crate) fn forget_choices(&mut self, keys: &[String], cx: &mut Context<Self>) {
        for key in keys {
            self.chats.choices.change(key, Change::Gone);
        }
        self.write_choices(cx);
        self.forget_drafts(keys, cx);
    }

    /// Writes what changed, off the UI thread, one time after the other.
    pub(crate) fn write_choices(&mut self, cx: &mut Context<Self>) {
        let choices = &mut self.chats.choices;
        let Some(file) = choices.file.clone() else {
            choices.due.clear();
            return;
        };
        if choices.writing.is_some() || choices.due.is_empty() {
            return;
        }
        choices.writing = Some(cx.spawn(async move |this, cx| loop {
            let due = this.update(cx, |this, _| {
                let choices = &mut this.chats.choices;
                choices.going = std::mem::take(&mut choices.due);
                if choices.going.is_empty() {
                    choices.writing = None;
                }
                choices.going.clone()
            });
            let Some(due) = due.ok().filter(|due| !due.is_empty()) else {
                break;
            };
            let (file, picked) = (file.clone(), due.iter().any(|(_, change)| matches!(change, Change::Set(_))));
            let written = cx.background_executor().spawn(async move { write(&file, &due) }).await;
            let _ = this.update(cx, |this, cx| {
                let choices = &mut this.chats.choices;
                match written {
                    Ok(()) => choices.said = false,
                    Err(e) if picked && !choices.said && this.notice.is_none() => {
                        choices.said = true;
                        this.notice = Some(format!(
                            "Couldn't save the choices for this chat, such as its model: {e}. They last until you close Turnout."
                        ));
                        cx.notify();
                    }
                    Err(_) => {}
                }
            });
        }));
    }

    /// The window is closing: waits for what is still to be written.
    pub(crate) fn finish_choices(&mut self, cx: &mut Context<Self>) {
        let choices = &mut self.chats.choices;
        let mut left = std::mem::take(&mut choices.going);
        left.append(&mut choices.due);
        let Some(file) = choices.file.clone().filter(|_| !left.is_empty()) else {
            return;
        };
        let written = cx
            .background_executor()
            .spawn(async move { write(&file, &left) });
        let _ = cx
            .foreground_executor()
            .block_with_timeout(AT_THE_END, written);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(mode: Mode) -> Steer {
        Steer {
            mode,
            ..Steer::default()
        }
    }

    fn all_kinds() -> Vec<(String, Steer)> {
        let picks = [
            Pick::Auto,
            Pick::Provider("codex".into()),
            Pick::Model {
                provider: "claude".into(),
                model: "Opus \"5\"".into(),
            },
            Pick::Auto,
        ];
        let checks = [
            Check::Auto,
            Check::Off,
            Check::Command("cargo test".into()),
            Check::Command("off".into()),
        ];
        let each = Mode::ALL.into_iter().zip(Effort::ALL).zip(picks).zip(checks);
        each.enumerate()
            .map(|(i, (((mode, effort), pick), check))| {
                let steer = Steer {
                    mode,
                    pick,
                    effort,
                    orchestrate: i % 2 == 0,
                    reasoning: i % 2 == 1,
                    check,
                };
                (format!("/state/p/{i}"), steer)
            })
            .collect()
    }

    #[test]
    fn every_choice_comes_back_as_it_was() {
        let kept = Kept(all_kinds());
        assert_eq!(Kept::parse(&kept.text()), kept);
    }

    #[test]
    fn what_cannot_be_read_is_left_out() {
        for broken in ["", "[]", "{\"chats\": 3}", "{\"chats\": [{\"key\": \"a\", \"mode\""] {
            assert_eq!(Kept::parse(broken), Kept::default(), "{broken}");
        }
        let some = r#"{"chats": [{"key": "a"}, {"key": "b", "mode": "yolo"}, {"mode": "ask"}, 7,
            {"key": "c", "mode": "plan", "effort": 9}]}"#;
        assert_eq!(Kept::parse(some).0, [("c".to_owned(), Steer { orchestrate: true, ..on(Mode::Plan) })]);
    }

    #[test]
    fn only_the_chats_used_last_are_kept() {
        let mut kept = Kept::default();
        for i in 0..MOST {
            kept.change(&i.to_string(), Change::Set(on(Mode::Ask)));
        }
        kept.change("0", Change::Used);
        kept.change("new", Change::Set(on(Mode::Plan)));
        assert_eq!(kept.0.len(), MOST);
        assert!(kept.of("0").is_some() && kept.of("1").is_none() && kept.of("2").is_some());
        kept.change("2", Change::Gone);
        kept.change("never there", Change::Used);
        assert_eq!((kept.0.len(), kept.of("2")), (MOST - 1, None));
    }

    #[test]
    fn a_window_writes_only_what_changed_in_it() -> std::io::Result<()> {
        let folder = std::env::temp_dir().join(format!("turnout-choices-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let file = folder.join("chats.json");
        let set = |key: &str, mode| (key.to_owned(), Change::Set(on(mode)));
        write(&file, &[set("a", Mode::Ask), set("b", Mode::Ask)])?;
        write(&file, &[set("b", Mode::Auto)])?;
        // The first window comes back to both, and goes from both.
        write(&file, &[("a".into(), Change::Used), ("b".into(), Change::Used)])?;
        let mode = |key: &str| on_file(Some(&file), key).map(|s| s.mode);
        assert_eq!((mode("a"), mode("b")), (Some(Mode::Ask), Some(Mode::Auto)));
        assert!(std::fs::write(&file, "{\"chats\": [{").is_ok());
        assert_eq!(mode("a"), None);
        write(&file, &[set("a", Mode::Plan)])?;
        assert_eq!(mode("a"), Some(Mode::Plan), "a broken file is written anew");
        let _ = std::fs::remove_dir_all(&folder);
        Ok(())
    }

    #[test]
    fn what_is_not_written_yet_comes_before_the_file() {
        let mut choices = Choices::new(None);
        choices.change("a", Change::Set(on(Mode::Ask)));
        choices.going = std::mem::take(&mut choices.due);
        assert_eq!(choices.opens("a", Some(on(Mode::Auto))), Some(on(Mode::Ask)));
        choices.going.clear();
        assert_eq!(choices.opens("a", Some(on(Mode::Plan))), Some(on(Mode::Plan)), "another window's");
        assert_eq!(choices.opens("a", None), Some(on(Mode::Plan)), "with no file");
        choices.change("a", Change::Gone);
        assert_eq!(choices.opens("a", Some(on(Mode::Plan))), None);
    }
}
