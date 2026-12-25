//! What the person's local settings hold besides folders: the allow rules, and the rest (hooks,
//! `env`, other rules). Codex's commands can write there without a question, so what turns up
//! after Codex began to work there counts only once the person says yes to it (`/hooks trust`).
//! Kael has what it knew before in [`Kept::known`]: each rule, and a hash of the rest.

use std::path::Path;

use kael_shared::application::host::Host;
use kael_shared::domain::sha256;
use serde_json::Value;

use super::folders::{codex_could_write, Kept};
use crate::application::extension_hooks::trust::settings_preview;
use crate::domain::listing::NewSettings;
use crate::domain::settings_document::{local_settings_path, SettingsError, LOCAL_SETTINGS};

const RULE: &str = "rule\t";
const REST: &str = "rest\t";

/// The settings in one file.
struct Contents {
    rules: Vec<String>,
    /// All but the rules and the folders, as the file has it. Nothing when there is no more.
    rest: Vec<u8>,
    is_broken: bool,
}

impl Contents {
    /// `None` without a file. One that Kael cannot make sense of is all rest: Claude Code may.
    fn read(holder: &Path) -> Option<Self> {
        let bytes = std::fs::read(local_settings_path(holder)).ok()?;
        let text = std::str::from_utf8(&bytes).unwrap_or_default();
        let Ok(mut settings) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else {
            let rest = if bytes.trim_ascii().is_empty() { Vec::new() } else { bytes };
            return Some(Self { rules: Vec::new(), is_broken: !rest.is_empty(), rest });
        };
        let mut rules = Vec::new();
        if let Some(permissions) = settings.get_mut("permissions").and_then(Value::as_object_mut) {
            for name in ["allow", "additionalDirectories"] {
                let Some(list) = permissions.get_mut(name).and_then(Value::as_array_mut) else { continue };
                if name == "allow" {
                    rules.extend(list.iter().filter_map(Value::as_str).map(String::from));
                }
                list.retain(|entry| !entry.is_string());
                if list.is_empty() {
                    permissions.remove(name);
                }
            }
            if permissions.is_empty() {
                settings.as_object_mut().map(|settings| settings.remove("permissions"));
            }
        }
        let rest = if settings.as_object().is_some_and(serde_json::Map::is_empty) { Vec::new() } else { settings.to_string().into_bytes() };
        Some(Self { rules, rest, is_broken: false })
    }

    fn rest_mark(&self) -> Option<String> {
        (!self.rest.is_empty()).then(|| format!("{REST}{}", sha256::hex(&self.rest)))
    }

    fn marks(&self) -> impl Iterator<Item = String> + '_ {
        self.rules.iter().map(|rule| format!("{RULE}{rule}")).chain(self.rest_mark())
    }
}

/// Have `known` say this of what the file holds besides folders.
fn knows(kept: &mut Kept, marks: impl Iterator<Item = String>) {
    kept.known.retain(|known| !known.starts_with(RULE) && !known.starts_with(REST));
    kept.known.extend(marks);
}

/// What is new in the person's own local settings in `holder` since Codex could write there.
/// While it could not, all of it is theirs, and Kael remembers it.
pub(super) fn new_in(host: &dyn Host, holder: &Path) -> Option<NewSettings> {
    let contents = Contents::read(holder)?;
    let (kept, _) = Kept::change(host, holder, |kept| {
        if !codex_could_write(host, kept, holder, LOCAL_SETTINGS) {
            knows(kept, contents.marks());
        }
    });
    let new: Vec<String> = contents.marks().filter(|mark| !kept.known.contains(mark)).collect();
    if new.is_empty() {
        return None;
    }
    let mut lines: Vec<(String, String)> = new.iter().filter_map(|mark| Some(("permissions.allow".into(), mark.strip_prefix(RULE)?.into()))).collect();
    let rules = lines.iter().map(|(_, rule)| rule.clone()).collect();
    if new.last().is_some_and(|mark| mark.starts_with(REST)) {
        lines.extend(settings_preview(&contents.rest));
    }
    Some(NewSettings { file: local_settings_path(holder), holder: holder.to_path_buf(), rules, lines, marks: new })
}

/// Forget the rules that were taken out since, before Codex can write to the file again. `new_in`
/// has looked at it before.
pub(super) fn remember_before_codex(host: &dyn Host, holder: &Path) {
    let contents = Contents::read(holder);
    if contents.as_ref().is_some_and(|contents| contents.is_broken) {
        return;
    }
    let now: Vec<String> = contents.iter().flat_map(Contents::marks).collect();
    let _ = Kept::change(host, holder, |kept| {
        let still: Vec<String> = kept.known.iter().filter(|known| now.contains(known)).cloned().collect();
        knows(kept, still.into_iter());
    });
}

/// Keep the person's yes to `new`, as it was then.
pub(super) fn trust(host: &dyn Host, new: &NewSettings) -> Result<(), SettingsError> {
    Kept::change(host, &new.holder, |kept| kept.known.extend(new.marks.iter().cloned())).1
}

/// Remember that the person has `rules` in the file, or has them no more. Whether one was new.
pub(super) fn wrote(host: &dyn Host, holder: &Path, rules: &[String], there: bool) -> Result<bool, SettingsError> {
    let marks: Vec<String> = rules.iter().map(|rule| format!("{RULE}{rule}")).collect();
    let kept = Kept::read(host, holder);
    let waited = there && codex_could_write(host, &kept, holder, LOCAL_SETTINGS) && marks.iter().any(|mark| !kept.known.contains(mark));
    let change = |kept: &mut Kept| {
        if there {
            kept.known.extend(marks.iter().cloned());
        } else {
            kept.known.retain(|known| !marks.contains(known));
        }
    };
    Kept::change(host, holder, change).1?;
    Ok(waited)
}

/// Run `change`, which has Kael write something else into the file. What was known stays so.
pub(super) fn while_kael_writes<T>(host: &dyn Host, holder: &Path, change: impl FnOnce() -> T) -> T {
    let was_new = new_in(host, holder).is_some_and(|new| new.marks.iter().any(|mark| mark.starts_with(REST)));
    let done = change();
    if let Some(mark) = Contents::read(holder).and_then(|contents| contents.rest_mark()).filter(|_| !was_new) {
        let _ = Kept::change(host, holder, |kept| {
            kept.known.insert(mark.clone());
        });
    }
    done
}
