//! What the person's local settings hold besides folders: the allow rules, and the rest (hooks,
//! `env`, other rules). Codex's commands can write there without a question, and outside a repository
//! the file may have come with the project. So what turns up after Codex began to work there, or is
//! in such a file, counts only once the person says yes to it (`/hooks trust`). What Kael saw there
//! goes on waiting when the file later is the person's ([`Kept::brought`]).
//! Kael has what it knew before in [`Kept::known`]: each rule, and a hash of each other setting. A yes
//! is there too, apart from what was only there.

use std::path::Path;

use kael_shared::application::file_of_anybody;
use kael_shared::application::host::Host;
use kael_shared::domain::sha256;
use serde_json::{json, Map, Value};

use super::folders::{codex_could_write, only_known_counts, Kept, IN_NO_REPOSITORY, ONLY_A_YES_COUNTS};
use crate::application::extension_hooks::trust::settings_preview;
use crate::domain::listing::{NewSettings, WhyNew};
use crate::domain::settings_document::{local_settings_path, SettingsError, LOCAL_SETTINGS};

const RULE: &str = "rule\t";
const REST: &str = "rest\t";
/// The [`rest_mark`]s of the only setting that Kael itself writes there.
const SERVERS: &str = "rest\tenabledMcpjsonServers\t";
/// Before a [`RULE`] or a [`REST`]: the person said yes to it in Kael. An earlier Kael has them without, also
/// for what came with the project.
const YES: &str = "yes\t";
/// Before a [`RULE`] or a [`REST`]: it counted while git said that the file is the person's.
const THEIRS: &str = "theirs\t";
/// Nobody could tell what the file held when Kael first saw it, so what is in it when it is back and can
/// be read waits, also when it was away in between.
const NOT_READ_YET: &str = "not read yet";

/// The settings in one file.
enum Contents {
    /// Each allow rule, and each other setting but the folders with its name, those in
    /// `permissions` as `permissions.<name>`.
    Settings { rules: Vec<String>, rest: Vec<(String, Value)> },
    /// Nobody can tell what it holds. `is_refused`: Kael didn't read it.
    Broken { is_refused: bool },
}

impl Contents {
    /// `None` without a file.
    fn read(holder: &Path) -> Option<Self> {
        let bytes = match file_of_anybody::read(&local_settings_path(holder)) {
            Err(why) if file_of_anybody::is_refused(&why) => return Some(Self::Broken { is_refused: true }),
            bytes => bytes.ok()?,
        };
        let Ok(text) = std::str::from_utf8(&bytes) else { return Some(Self::Broken { is_refused: false }) };
        let settings = match text.trim_start_matches('\u{feff}') {
            text if text.trim().is_empty() => Map::new(),
            text => match serde_json::from_str(text) {
                Ok(Value::Object(settings)) => settings,
                _ => return Some(Self::Broken { is_refused: false }),
            },
        };
        let (mut rules, mut rest) = (Vec::new(), Vec::new());
        for (name, value) in settings {
            match value {
                Value::Object(permissions) if name == "permissions" => {
                    for (name, value) in permissions {
                        let others = match (name.as_str(), value) {
                            ("allow" | "additionalDirectories", Value::Array(list)) => {
                                let (texts, others): (Vec<Value>, Vec<Value>) = list.into_iter().partition(Value::is_string);
                                if name == "allow" {
                                    rules.extend(texts.iter().filter_map(Value::as_str).map(String::from));
                                }
                                Some(Value::Array(others)).filter(|others| others.as_array().is_some_and(|others| !others.is_empty()))
                            }
                            (_, value) => Some(value),
                        };
                        rest.extend(others.map(|value| (format!("permissions.{name}"), value)));
                    }
                }
                value => rest.push((name, value)),
            }
        }
        Some(Self::Settings { rules, rest })
    }

    fn marks(&self) -> Vec<String> {
        match self {
            Self::Settings { rules, rest } => rules.iter().map(|rule| rule_mark(rule)).chain(rest.iter().map(rest_mark)).collect(),
            Self::Broken { .. } => Vec::new(),
        }
    }
}

fn rule_mark(rule: &str) -> String {
    format!("{RULE}{rule}")
}

fn rest_mark((name, value): &(String, Value)) -> String {
    format!("{REST}{name}\t{}", sha256::hex(value.to_string().as_bytes()))
}

/// Whether something in the file counted as the person's.
pub(super) fn has_theirs(kept: &Kept) -> bool {
    kept.known.iter().any(|known| known.starts_with(THEIRS))
}

/// Whether the person said yes to one of the settings.
pub(super) fn has_a_yes(kept: &Kept) -> bool {
    kept.known.iter().any(|known| known.starts_with(YES))
}

/// How [`Kept::known`] has the person's yes to what `mark` stands for.
fn yes(mark: &str) -> String {
    format!("{YES}{mark}")
}

/// The start of every [`rest_mark`] of the setting that `mark` is one of, whatever its value. In
/// [`Kept::brought`] it stands for each of them: something that came with the project can still be in
/// a setting that changed.
fn any_value(mark: &str) -> Option<String> {
    let (name, _) = mark.strip_prefix(REST)?.split_once('\t')?;
    Some(format!("{REST}{name}\t"))
}

/// Which settings count without a yes of the person's in Kael.
#[derive(Clone, Copy, PartialEq)]
enum Counts {
    /// All but those that Kael saw in the project's file.
    Theirs,
    /// Of those, the ones that were there before Codex could write to the file.
    KnownBeforeCodex,
    None,
}

impl Counts {
    fn of(host: &dyn Host, kept: &Kept, holder: &Path) -> Self {
        match only_known_counts(host, kept, holder, LOCAL_SETTINGS) {
            _ if kept.only_a_yes_counts() => Self::None,
            true => Self::KnownBeforeCodex,
            false => Self::Theirs,
        }
    }

    /// Whether what `mark` stands for waits for a yes.
    fn waits(self, kept: &Kept, mark: &str) -> bool {
        let counted = || kept.known.contains(&format!("{THEIRS}{mark}"));
        let brought = || kept.brought.contains(mark) || any_value(mark).is_some_and(|any| kept.brought.contains(&any)) && !counted();
        let counts = match self {
            Self::Theirs => !brought(),
            Self::KnownBeforeCodex => kept.known.contains(mark) && !brought(),
            Self::None => false,
        };
        !counts && !kept.known.contains(&yes(mark))
    }
}

/// Keep the person's yes to each of `marks`.
fn say_yes<'a>(kept: &mut Kept, marks: impl IntoIterator<Item = &'a String>) {
    for mark in marks {
        kept.known.insert(yes(mark));
        kept.brought.remove(mark);
        if let Some(any) = any_value(mark) {
            kept.brought.remove(&any);
        }
    }
}

/// Have those of `marks` wait, whatever the file is taken for later, that have no yes and never
/// counted as the person's. `with_any_value`: so does what else those settings hold by then.
fn bring(kept: &mut Kept, marks: &[String], with_any_value: bool) {
    let is_theirs = |mark: &String| [YES, THEIRS].iter().any(|how| kept.known.contains(&format!("{how}{mark}")));
    for mark in marks.iter().filter(|mark| !is_theirs(mark)).cloned().collect::<Vec<_>>() {
        kept.brought.extend(any_value(&mark).filter(|_| with_any_value));
        kept.brought.insert(mark);
    }
}

/// Have `known` say this of what the file holds besides folders.
fn knows(kept: &mut Kept, marks: impl IntoIterator<Item = String>) {
    kept.known.retain(|known| !known.starts_with(RULE) && !known.starts_with(REST));
    kept.known.extend(marks);
}

/// The marks of what is in the file now; none when nobody can tell.
fn marks_in(holder: &Path) -> Vec<String> {
    Contents::read(holder).map(|contents| contents.marks()).unwrap_or_default()
}

fn is_unread(holder: &Path) -> bool {
    !matches!(Contents::read(holder), Some(Contents::Settings { .. }))
}

/// See [`NOT_READ_YET`].
pub(super) fn was_not_read(kept: &Kept) -> bool {
    kept.known.contains(NOT_READ_YET)
}

/// Git did not say whose the local settings in `holder` are when Kael first saw them. When they are away at
/// the next look, that is not a look at a folder without them.
pub(super) fn saw_without_an_answer(host: &dyn Host, holder: &Path) {
    let _ = Kept::change(host, holder, |kept| {
        if !kept.has_seen(LOCAL_SETTINGS) && !kept.only_a_yes_counts() {
            kept.known.insert(NOT_READ_YET.into());
        }
    });
}

/// From now on only what the person said yes to in the local settings in `holder` counts.
/// `outside`: they are in no repository, so what is in them may have come with the project, unless it
/// turned up after Codex worked there.
pub(super) fn count_only_a_yes(host: &dyn Host, holder: &Path, outside: bool) -> Result<(), SettingsError> {
    let marks = marks_in(holder);
    let (is_there, is_unread) = (local_settings_path(holder).symlink_metadata().is_ok(), is_unread(holder));
    let change = |kept: &mut Kept| {
        let is_first = !kept.only_a_yes_counts();
        if outside && is_first {
            kept.forget_places();
        }
        if is_first || !codex_could_write(host, kept, holder, LOCAL_SETTINGS) {
            bring(kept, &marks, outside);
            if is_there && is_unread {
                kept.known.insert(NOT_READ_YET.into());
            } else if is_there {
                kept.known.remove(NOT_READ_YET);
            }
        }
        kept.known.insert(ONLY_A_YES_COUNTS.into());
        if outside {
            kept.known.insert(IN_NO_REPOSITORY.into());
        }
    };
    Kept::change(host, holder, change).1
}

/// Kael sees the local settings in `holder` for the first time, in a repository that does not have them
/// committed. What is in them waits, but for what an earlier Kael took for the person's, and what counts
/// in those of the repository that `holder` is a worktree of. It goes on with [`now_the_persons`].
pub(super) fn first_seen(host: &dyn Host, holder: &Path, repository: &Kept) -> Result<(), SettingsError> {
    let marks = marks_in(holder);
    let is_unread = is_unread(holder);
    let counts_there: Vec<&String> = repository.known.iter().filter(|known| known.starts_with(YES) || known.starts_with(THEIRS)).chain(repository.places()).collect();
    let change = |kept: &mut Kept| {
        if !kept.has_seen(LOCAL_SETTINGS) && !kept.only_a_yes_counts() {
            let counted: Vec<String> = kept.known.iter().filter(|known| known.starts_with(RULE) || known.starts_with(REST)).map(|mark| format!("{THEIRS}{mark}")).collect();
            kept.known.extend(counted.into_iter().chain(counts_there.iter().map(|known| known.to_string())));
            bring(kept, &marks, true);
            kept.known.insert(ONLY_A_YES_COUNTS.into());
            if is_unread {
                kept.known.insert(NOT_READ_YET.into());
            } else {
                kept.known.remove(NOT_READ_YET);
            }
        }
    };
    Kept::change(host, holder, change).1
}

/// Git takes the local settings in `holder` for the person's now: what they add from here on counts,
/// and what is in them without a yes goes on waiting, as does what Kael saw there before.
pub(super) fn now_the_persons(host: &dyn Host, holder: &Path) {
    let contents = Contents::read(holder);
    if matches!(contents, Some(Contents::Broken { .. })) || contents.is_none() && was_not_read(&Kept::read(host, holder)) {
        return;
    }
    let marks = contents.map(|contents| contents.marks()).unwrap_or_default();
    let _ = Kept::change(host, holder, |kept| {
        if kept.known.remove(ONLY_A_YES_COUNTS) {
            bring(kept, &marks, true);
        }
        kept.known.remove(NOT_READ_YET);
        kept.saw(LOCAL_SETTINGS);
    });
}

/// Remember all that the person's own local settings in `holder` hold, and forget a yes to what they
/// took out, while nothing else could have written there. A setting that they took out waits only when it
/// comes back as it was.
pub(super) fn remember(host: &dyn Host, holder: &Path) {
    let contents = match Contents::read(holder) {
        Some(Contents::Broken { .. }) => return,
        None if local_settings_path(holder).symlink_metadata().is_ok() => return,
        contents => contents,
    };
    let _ = Kept::change(host, holder, |kept| {
        let is_any = |brought: &String| any_value(brought).as_ref() == Some(brought);
        let Some(contents) = &contents else {
            if kept.has_seen(LOCAL_SETTINGS) {
                kept.brought.retain(|brought| !is_any(brought));
            }
            return;
        };
        if Counts::of(host, kept, holder) == Counts::Theirs {
            let theirs: Vec<String> = contents.marks().into_iter().filter(|mark| !Counts::Theirs.waits(kept, mark)).collect();
            let is_there = |known: &str| known.strip_prefix(YES).is_none_or(|mark| theirs.iter().any(|there| there == mark));
            let (known, brought) = (&mut kept.known, &kept.brought);
            let may_come_back = |known: &str| known.strip_prefix(THEIRS).is_none_or(|mark| any_value(mark).is_some_and(|any| brought.contains(&any)));
            known.retain(|known| may_come_back(known) && is_there(known));
            kept.known.extend(theirs.iter().map(|mark| format!("{THEIRS}{mark}")));
            let there: Vec<String> = contents.marks().iter().filter_map(|mark| any_value(mark)).collect();
            kept.brought.retain(|brought| !is_any(brought) || there.contains(brought));
            knows(kept, theirs);
        }
    });
}

/// The allow rules in the local settings in `holder` that count: those that the person said yes to,
/// and when the file is `theirs` all that do not wait. Read once, since something else can change the
/// file meanwhile.
pub(super) fn rules_in_use(host: &dyn Host, holder: &Path, theirs: bool) -> Vec<String> {
    let Some(Contents::Settings { rules, .. }) = Contents::read(holder) else { return Vec::new() };
    let kept = Kept::read(host, holder);
    let counts = if theirs { Counts::of(host, &kept, holder) } else { Counts::None };
    rules.into_iter().filter(|rule| !counts.waits(&kept, &rule_mark(rule))).collect()
}

/// [`NewSettings`] of the file in `holder` with nothing in them yet. The reason is for what turned up
/// there last.
pub(super) fn nothing_new(host: &dyn Host, holder: &Path, kept: &Kept) -> NewSettings {
    let reason = if codex_could_write(host, kept, holder, LOCAL_SETTINGS) { WhyNew::AfterCodex } else { WhyNew::MayHaveComeWithTheProject };
    NewSettings { holder: holder.to_path_buf(), file: local_settings_path(holder), reason, is_broken: false, rules: Vec::new(), lines: Vec::new(), marks: Vec::new(), missing: Vec::new() }
}

/// The file in `holder` counts for nothing, because Kael cannot keep that it waits.
pub(super) fn that_cannot_be_kept(host: &dyn Host, holder: &Path) -> NewSettings {
    NewSettings { reason: WhyNew::CannotBeKept, is_broken: true, marks: vec!["cannot be kept".into()], ..nothing_new(host, holder, &Kept::default()) }
}

/// What in the local settings in `holder` waits for a yes.
pub(super) fn new_in(host: &dyn Host, holder: &Path) -> Option<NewSettings> {
    let contents = Contents::read(holder)?;
    let kept = Kept::read(host, holder);
    let counts = Counts::of(host, &kept, holder);
    if counts == Counts::Theirs && kept.brought.is_empty() {
        return None;
    }
    let mut new = nothing_new(host, holder, &kept);
    let (rules, rest) = match contents {
        Contents::Settings { rules, rest } => (rules, rest),
        Contents::Broken { is_refused } => return Some(NewSettings { is_broken: true, marks: vec!["broken".into()], reason: if is_refused { WhyNew::NotRead } else { new.reason }, ..new }),
    };
    new.rules = rules.into_iter().filter(|rule| counts.waits(&kept, &rule_mark(rule))).collect();
    new.marks.extend(new.rules.iter().map(|rule| rule_mark(rule)));
    new.lines.extend(new.rules.iter().map(|rule| ("permissions.allow".to_string(), rule.clone())));
    for setting in rest.into_iter().filter(|setting| counts.waits(&kept, &rest_mark(setting))) {
        new.marks.push(rest_mark(&setting));
        let (name, value) = setting;
        let whole = match name.strip_prefix("permissions.") {
            Some(name) => json!({ "permissions": { name: value } }),
            None => json!({ name: value }),
        };
        new.lines.extend(settings_preview(whole.to_string().as_bytes()));
    }
    if new.marks.iter().any(|mark| kept.brought.contains(mark)) {
        new.reason = WhyNew::MayHaveComeWithTheProject;
    }
    (!new.marks.is_empty()).then_some(new)
}

/// Forget what was taken out since, before Codex can write to the file again.
pub(super) fn remember_before_codex(host: &dyn Host, holder: &Path) {
    let now = match Contents::read(holder) {
        Some(Contents::Broken { .. }) => return,
        contents => contents.map(|contents| contents.marks()).unwrap_or_default(),
    };
    let _ = Kept::change(host, holder, |kept| {
        let still: Vec<String> = kept.known.iter().filter(|known| now.contains(known)).cloned().collect();
        knows(kept, still);
        kept.known.retain(|known| known.strip_prefix(YES).is_none_or(|mark| now.iter().any(|now| now == mark)));
    });
}

/// Keep the person's yes to `new`, as it was then. A file that is broken gets none: it has to be
/// repaired.
pub(super) fn trust(host: &dyn Host, new: &NewSettings) -> Result<(), SettingsError> {
    if new.is_broken {
        return Ok(());
    }
    Kept::change(host, &new.holder, |kept| say_yes(kept, &new.marks)).1
}

/// Remember that the person has `rules` in the file, or has them no more. Whether one waited until
/// now. It has to be kept only where a rule does not count without it.
pub(super) fn wrote(host: &dyn Host, holder: &Path, rules: &[String], there: bool) -> Result<bool, SettingsError> {
    let marks: Vec<String> = rules.iter().map(|rule| rule_mark(rule)).collect();
    let kept = Kept::read(host, holder);
    let counts = Counts::of(host, &kept, holder);
    let waited = marks.iter().any(|mark| counts.waits(&kept, mark));
    let (_, saved) = Kept::change(host, holder, |kept| {
        if there {
            say_yes(kept, &marks);
        } else {
            kept.known.retain(|known| !marks.iter().any(|mark| known == mark || known.strip_prefix(YES) == Some(mark)));
        }
    });
    if waited || counts != Counts::Theirs {
        saved?;
    }
    Ok(there && waited)
}

/// Run `change`, which has Kael write the servers that may start into the file. What waited before goes on
/// waiting, also when `change` adds to it.
pub(super) fn while_kael_writes<T>(host: &dyn Host, holder: &Path, change: impl FnOnce() -> T) -> T {
    let before = marks_in(holder);
    let new: Vec<String> = new_in(host, holder).into_iter().flat_map(|new| new.marks).filter_map(|mark| any_value(&mark)).collect();
    let done = change();
    let written: Vec<String> = marks_in(holder).into_iter().filter(|mark| mark.starts_with(SERVERS) && !before.contains(mark) && any_value(mark).is_some_and(|any| !new.contains(&any))).collect();
    let _ = Kept::change(host, holder, |kept| say_yes(kept, &written));
    done
}
