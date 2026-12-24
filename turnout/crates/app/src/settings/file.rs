//! Turnout's settings on file: a small JSON object beside jev-code's config. Every window writes
//! only what was changed in it over what is there by then, and leaves alone what it doesn't know: a
//! newer Turnout's, or a note of the person's own.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use turnout_core::domain::motion::Motion;
use turnout_core::infrastructure::engine::now_ms;

use crate::theme::{TextSize, Theme, Type};

/// How long a write waits for another window's.
const LOCK_WAIT: Duration = Duration::from_secs(1);

/// What a file with one JSON object in it holds.
#[derive(Debug, PartialEq)]
enum Held {
    /// There is none yet, or an empty one.
    Nothing,
    All(Map<String, Value>),
    /// Something that isn't one.
    Broken,
}

fn held(file: &Path) -> std::io::Result<Held> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Held::Nothing),
        Err(e) => return Err(e),
    };
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Held::Nothing);
    }
    Ok(serde_json::from_slice(&bytes).map_or(Held::Broken, Held::All))
}

/// What `file` holds; nothing when it can't be read.
pub(crate) fn read(file: &Path) -> Map<String, Value> {
    match held(file) {
        Ok(Held::All(all)) => all,
        _ => Map::new(),
    }
}

/// Waits for `lock`, a moment only: another window holds it no longer than a write takes.
fn wait_for(lock: &std::fs::File) -> std::io::Result<()> {
    let until = Instant::now() + LOCK_WAIT;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(5));
            }
            // A disk without locks. Two windows may still undo each other there, as anywhere before.
            Err(std::fs::TryLockError::Error(e)) if e.kind() == std::io::ErrorKind::Unsupported => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    }
}

/// Puts `changes` in what `file` holds by now. One that holds something else than settings is put
/// aside first, as it is: gives back where.
///
/// # Errors
/// Why they aren't remembered. The file is as it was then.
pub(crate) fn change(file: &Path, changes: &[(&str, Value)]) -> std::io::Result<Option<PathBuf>> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let lock = std::fs::File::create(file.with_extension("lock"))?;
    wait_for(&lock)?;
    let beside = |ending: &str| file.with_extension(ending);
    let (new, aside) = (beside("new"), beside(&format!("broken-{}.json", now_ms())));
    let was = held(file)?;
    let broken = was == Held::Broken;
    let mut all = match was {
        Held::All(all) => all,
        Held::Nothing | Held::Broken => Map::new(),
    };
    for (name, value) in changes {
        all.insert((*name).to_owned(), value.clone());
    }
    let text = serde_json::to_string_pretty(&all)? + "\n";
    let aside = broken.then_some(aside);
    let wrote = std::fs::write(&new, &text).and_then(|()| match &aside {
        Some(aside) => std::fs::copy(file, aside).map(drop),
        None => Ok(()),
    });
    // One that is a link to the person's own copy, as with dotfiles, stays a link: that copy may be
    // on another disk, or in a folder that nothing else can be put in.
    let is_link = std::fs::symlink_metadata(file).is_ok_and(|f| f.is_symlink());
    let wrote = wrote.and_then(|()| match is_link {
        true => std::fs::write(file, &text).and_then(|()| std::fs::remove_file(&new)),
        false => std::fs::rename(&new, file),
    });
    if let Err(e) = wrote {
        let _ = std::fs::remove_file(new);
        if let Some(aside) = aside {
            let _ = std::fs::remove_file(aside);
        }
        return Err(e);
    }
    Ok(aside)
}

fn file() -> Option<PathBuf> {
    Some(super::folder()?.join("settings.json"))
}

/// Whether Turnout has never been opened here: no settings file yet.
pub fn first_run() -> bool {
    file().is_some_and(|f| !f.exists())
}

/// The saved look, else the defaults.
pub fn load() -> Type {
    file().map(|f| look(&read(&f))).unwrap_or_default()
}

/// The check of the person's own that they used last.
pub(crate) fn own_check() -> Option<String> {
    Some(read(&file()?).get(OWN_CHECK)?.as_str()?.to_owned())
}

/// Remembers the check of the person's own. Gives back what to say of a file that was put aside
/// for it.
pub(crate) fn keep_own_check(command: &str) -> std::io::Result<Option<String>> {
    let Some(file) = file() else {
        return Ok(None);
    };
    Ok(change(&file, &[(OWN_CHECK, command.into())])?.as_deref().map(put_aside))
}

/// What to say of a file that was put aside.
fn put_aside(aside: &Path) -> String {
    format!("Your old settings file had a mistake in it. It is kept as {}.", aside.display())
}

const OWN_CHECK: &str = "own_check";

/// What to say of a settings file that can't be used, as it is found when Turnout starts.
pub(crate) fn problem() -> Option<String> {
    let file = file()?;
    let why = match held(&file) {
        Ok(Held::Broken) => "has a mistake in it",
        Ok(Held::All(all)) => return unknown(&all).map(|why| format!("{why} It is in {}.", file.display())),
        Ok(Held::Nothing) => return None,
        Err(_) => "can\u{2019}t be read",
    };
    Some(format!(
        "Your settings file {why}, so Turnout uses its standard look. Nothing in it is lost: {}",
        file.display()
    ))
}

/// What to say of a setting whose value isn't one that Turnout has, so that it counts for nothing.
fn unknown(saved: &Map<String, Value>) -> Option<String> {
    let used = words(look(saved));
    let (name, value, _) = used.iter().find_map(|(name, used)| {
        let said = saved.get(*name).filter(|said| *said != used)?;
        Some((*name, said, used))
    })?;
    Some(format!("The setting {name} is {value}, which Turnout doesn\u{2019}t know, so it uses its standard."))
}

fn look(saved: &Map<String, Value>) -> Type {
    let get = |k: &str| saved.get(k).and_then(Value::as_str).unwrap_or_default();
    let size = |name: &str| TextSize::ALL.into_iter().find(|s| s.label() == name);
    Type {
        size: size(get("text_size")).unwrap_or_default(),
        code: size(get("code_text")),
        theme: Theme::ALL
            .into_iter()
            .find(|th| th.label() == get("theme"))
            .unwrap_or_default(),
        compact: get("spacing") == "Compact",
        motion: Motion::ALL
            .into_iter()
            .find(|m| m.label() == get("motion"))
            .unwrap_or_default(),
    }
}

fn words(t: Type) -> [(&'static str, Value); 5] {
    [
        ("text_size", t.size.label().into()),
        ("code_text", t.code.map(TextSize::label).into()),
        ("theme", t.theme.label().into()),
        ("spacing", if t.compact { "Compact" } else { "Comfortable" }.into()),
        ("motion", t.motion.label().into()),
    ]
}

/// What `now` changes of the look `was`, which is on file; all of it with nothing on file.
fn news(was: Option<Type>, now: Type) -> Vec<(&'static str, Value)> {
    let was = was.map(words);
    let same = |word: &(&str, Value)| was.as_ref().is_some_and(|was| was.contains(word));
    words(now).into_iter().filter(|word| !same(word)).collect()
}

/// Saves for the next time what `now` changes of the look `was`. Gives back what to say of a file
/// that was put aside for it.
///
/// # Errors
/// Why it isn't saved.
pub(crate) fn save(was: Option<Type>, now: Type) -> std::io::Result<Option<String>> {
    let news = news(was.filter(|_| !first_run()), now);
    let Some(file) = file().filter(|_| !news.is_empty()) else {
        return Ok(None);
    };
    Ok(change(&file, &news)?.as_deref().map(put_aside))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(text: &str) -> Map<String, Value> {
        serde_json::from_str(text).unwrap_or_default()
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("turnout-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let _ = std::fs::create_dir_all(&folder);
        folder
    }

    #[test]
    fn reads_a_saved_size_and_ignores_junk() {
        assert_eq!(look(&saved(r#"{"text_size":"Large"}"#)).size, TextSize::Large);
        assert_eq!(look(&Map::new()), Type::default());
        assert_eq!(look(&saved(r#"{"text_size":"Huge"}"#)), Type::default());
        let t = look(&saved(r#"{"code_text":"Small","theme":"Light","spacing":"Compact"}"#));
        assert_eq!(t.code, Some(TextSize::Small));
        assert_eq!(t.theme, Theme::Light);
        assert!(t.compact);
        assert_eq!(t.motion, Motion::System);
        assert_eq!(look(&saved(r#"{"motion":"Reduced"}"#)).motion, Motion::Reduced);
        assert_eq!(look(&saved(r#"{"motion":"Full"}"#)).motion, Motion::Full);
    }

    #[test]
    fn a_value_that_counts_for_nothing_is_said() {
        let says = |text: &str| unknown(&saved(text));
        assert!(says(r#"{"text_size":"Large","theme":"light"}"#).is_some_and(|s| s.contains("theme is \"light\"")));
        assert_eq!(says(r#"{"text_size":"Large","code_text":null,"theme":"Light","mine":3}"#), None);
        assert_eq!(says("{}"), None);
    }

    #[test]
    fn two_windows_keep_each_others_changes_and_what_neither_knows() -> std::io::Result<()> {
        let folder = folder("two");
        let file = folder.join("settings.json");
        std::fs::write(&file, r#"{"text_size":"Large","theme":"Dark","mine":[1]}"#)?;
        let was = look(&read(&file));
        // Both windows started from that; each changes one thing.
        change(&file, &news(Some(was), Type { theme: Theme::Light, ..was }))?;
        change(&file, &news(Some(was), Type { compact: true, ..was }))?;
        let now = read(&file);
        assert_eq!(look(&now), Type { theme: Theme::Light, compact: true, ..was });
        assert_eq!(now.get("mine"), Some(&serde_json::json!([1])));
        // Going back to following the text size is a change too.
        let own = Type { code: Some(TextSize::Small), ..look(&now) };
        change(&file, &news(Some(look(&now)), own))?;
        assert_eq!(look(&read(&file)), own);
        change(&file, &news(Some(own), Type { code: None, ..own }))?;
        assert_eq!(look(&read(&file)).code, None);
        std::fs::remove_dir_all(folder)
    }

    #[test]
    fn a_file_with_a_mistake_in_it_is_put_aside_whole() -> std::io::Result<()> {
        let folder = folder("broken");
        let file = folder.join("settings.json");
        for broken in ["{\"theme\":\"Light\",}", "[]", "\u{feff}{}", "3"] {
            std::fs::write(&file, broken)?;
            assert_eq!(held(&file)?, Held::Broken, "{broken}");
            let aside = change(&file, &[("theme", "Dark".into())])?;
            let kept = aside.map(std::fs::read_to_string).transpose()?;
            assert_eq!(kept.as_deref(), Some(broken));
            assert_eq!(read(&file).get("theme"), Some(&"Dark".into()));
        }
        std::fs::write(&file, " \n")?;
        assert_eq!(change(&file, &[("theme", "Dark".into())])?, None, "an empty one holds nothing");
        std::fs::remove_dir_all(folder)
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_persons_own_copy_stays_one() -> std::io::Result<()> {
        let folder = folder("link");
        let (own, file) = (folder.join("dotfiles.json"), folder.join("settings.json"));
        std::fs::write(&own, "{}")?;
        std::os::unix::fs::symlink(&own, &file)?;
        change(&file, &[("theme", "Light".into())])?;
        assert!(std::fs::symlink_metadata(&file)?.is_symlink());
        assert_eq!(read(&own).get("theme"), Some(&"Light".into()));
        std::fs::remove_dir_all(folder)
    }
}
