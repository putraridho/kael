//! The keys of the AIs that are paid by the token, in the file Kael reads them from. A key is never
//! part of what goes wrong with it.

use std::path::PathBuf;

use engine::keys::{from_env, key_file, key_files, remove_settings, set_line, update_settings, KEY_SETTINGS};
use kael_embed as engine;

use crate::application::{KeyOf, KeysPort};

/// The file at this path.
pub struct KeyFile {
    pub path: Option<PathBuf>,
}

impl KeyFile {
    /// The file of who runs Turnout.
    pub fn of_this_person() -> Self {
        Self { path: key_file() }
    }

    /// The files a key can be in, the one that counts first: Kael still reads an older one of the
    /// person's beside the new one.
    fn files(&self) -> Vec<PathBuf> {
        let Some(path) = &self.path else { return Vec::new() };
        Some(key_files()).filter(|files| files.contains(path)).unwrap_or_else(|| vec![path.clone()])
    }
}

/// The setting that holds the key of the AI with the id `provider`.
fn setting(provider: &str) -> Result<&'static str, String> {
    let found = KEY_SETTINGS.iter().find(|(id, _)| id.to_string() == provider);
    found.map(|(_, setting)| *setting).ok_or_else(|| "this AI needs no key".into())
}

/// The key in what the person typed or pasted for `setting`: alone, in quotes, or in a whole line
/// as the file has it.
fn key_in<'a>(typed: &'a str, setting: &str) -> Result<&'a str, &'static str> {
    let typed = typed.trim();
    let line = ["export ", "$env:", "set "].iter().find_map(|start| typed.strip_prefix(start)).unwrap_or(typed);
    let names_a_setting = |name: &str| name.contains('_') && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    let mut key = match line.split_once('=').map(|(name, value)| (name.trim(), value.trim())) {
        Some((name, value)) if name.eq_ignore_ascii_case(setting) => value,
        Some((name, value)) if names_a_setting(name) && !value.is_empty() => return Err("that line is for something else, so paste only the key"),
        _ => typed,
    };
    for quote in ['"', '\''] {
        key = key.strip_prefix(quote).and_then(|key| key.strip_suffix(quote)).unwrap_or(key).trim();
    }
    if key.is_empty() {
        return Err("there is no key in it");
    }
    if key.contains(['\r', '\n']) {
        return Err("it is more than one line, so paste only the key");
    }
    if key.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
        return Err("a key has no spaces or quotes");
    }
    if !key.chars().all(|c| c.is_ascii_graphic()) {
        return Err("it has a character that no key has, so copy it again");
    }
    Ok(key)
}

/// Enough of `key` to tell it from another; nothing of one too short to hide the rest.
fn ending(key: &str) -> String {
    let hidden = key.chars().count().checked_sub(4).filter(|hidden| *hidden >= 8);
    hidden.map(|hidden| key.chars().skip(hidden).collect()).unwrap_or_default()
}

impl KeysPort for KeyFile {
    fn keys(&self) -> Vec<KeyOf> {
        let texts: Vec<String> = self.files().iter().filter_map(|file| std::fs::read_to_string(file).ok()).collect();
        let of = |(provider, setting): &(engine::ProviderId, &str)| {
            let shell = from_env(setting);
            let from_shell = shell.is_some();
            let key = shell.or_else(|| texts.iter().find_map(|text| engine::parse_env(text, setting)));
            let ending = key.as_deref().map(str::trim).filter(|key| !key.is_empty()).map(ending);
            KeyOf { provider: provider.to_string(), ending, from_shell }
        };
        KEY_SETTINGS.iter().map(of).collect()
    }

    fn keep(&self, provider: &str, key: &str) -> Result<(), String> {
        let setting = setting(provider)?;
        let key = key_in(key, setting)?;
        let file = self.path.as_ref().ok_or("there is no home folder to keep the key in")?;
        update_settings(file, |text| set_line(text, setting, key)).map(|_| ()).map_err(|why| format!("the key couldn't be kept in {}: {why}", file.display()))
    }

    /// The older file goes first: with only the key in the new one gone, the older one would count.
    fn forget(&self, provider: &str) -> Result<(), String> {
        let setting = setting(provider)?;
        let mut had = false;
        for file in self.files().iter().rev() {
            let still = |why: std::io::Error| format!("the key is still in {}: {why}", file.display());
            let text = match std::fs::read_to_string(file) {
                Err(why) if why.kind() == std::io::ErrorKind::NotFound => continue,
                read => read.map_err(still)?,
            };
            if engine::parse_env(&text, setting).is_some() {
                update_settings(file, |text| remove_settings(text, &[setting])).map_err(still)?;
                had = true;
            }
        }
        if !had && from_env(setting).is_some() {
            return Err(format!("your shell sets this key as {setting}, so it can only be taken out there"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::apart::home_of_its_own;

    const KEY: &str = "sk-0123456789abWXYZ";

    fn of(file: &KeyFile, provider: &str) -> Option<(Option<String>, bool)> {
        file.keys().into_iter().find(|key| key.provider == provider).map(|key| (key.ending, key.from_shell))
    }

    fn has(ending: &str) -> Option<(Option<String>, bool)> {
        Some((Some(ending.into()), false))
    }

    #[test]
    fn a_key_is_kept_and_forgotten_and_the_rest_of_the_file_stays() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::keys::tests::a_key_is_kept_and_forgotten_and_the_rest_of_the_file_stays") else {
            return Ok(());
        };
        let (file, path) = (KeyFile::of_this_person(), home.join(".kael.env"));
        assert_eq!(file.path.as_ref(), Some(&path));
        let ids: Vec<String> = file.keys().into_iter().map(|key| key.provider).collect();
        assert_eq!(ids, ["deepseek", "oathbreaker", "nanogpt"]);
        assert_eq!(of(&file, "deepseek"), Some((None, false)));
        std::fs::write(&path, "# mine\nJEV_API_KEY=jev\nDEEPSEEK_API_KEY=old\n")?;
        assert_eq!(of(&file, "deepseek"), has(""), "too short to show any of it");
        assert_eq!(file.keep("deepseek", KEY), Ok(()));
        assert_eq!(std::fs::read_to_string(&path)?, format!("# mine\nJEV_API_KEY=jev\nDEEPSEEK_API_KEY={KEY}\n"));
        assert_eq!(of(&file, "deepseek"), has("WXYZ"));
        assert_eq!(file.keep("nanogpt", KEY), Ok(()));
        assert_eq!(file.forget("deepseek"), Ok(()));
        assert_eq!(file.forget("deepseek"), Ok(()), "gone already");
        assert_eq!(std::fs::read_to_string(&path)?, format!("# mine\nJEV_API_KEY=jev\nNANOGPT_API_KEY={KEY}\n"));
        assert!(file.keep("claude", KEY).is_err() && file.forget("claude").is_err());
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path)?.permissions()) & 0o777, 0o600);
        Ok(())
    }

    #[test]
    fn a_key_in_the_older_file_goes_too() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::keys::tests::a_key_in_the_older_file_goes_too") else {
            return Ok(());
        };
        let (new, old) = (home.join(".kael.env"), home.join(".jev-router.env"));
        std::fs::write(&new, format!("DEEPSEEK_API_KEY={KEY}\n"))?;
        std::fs::write(&old, "# old\nDEEPSEEK_API_KEY=0123456789old\nNANOGPT_API_KEY=0123456789nano\n")?;
        let file = KeyFile::of_this_person();
        assert_eq!((of(&file, "deepseek"), of(&file, "nanogpt")), (has("WXYZ"), has("nano")));
        assert_eq!(file.forget("deepseek"), Ok(()));
        assert_eq!(of(&file, "deepseek"), Some((None, false)));
        assert_eq!(std::fs::read_to_string(&old)?, "# old\nNANOGPT_API_KEY=0123456789nano\n");
        std::fs::write(&old, b"DEEPSEEK_API_KEY=0123456789old\n\xff")?;
        std::fs::write(&new, format!("DEEPSEEK_API_KEY={KEY}\n"))?;
        let said = file.forget("deepseek");
        assert!(said.is_err_and(|said| said.contains(".jev-router.env") && !said.contains("0123456789")));
        assert_eq!(of(&file, "deepseek"), has("WXYZ"), "the older key doesn't take its place");
        Ok(())
    }

    #[test]
    fn the_shells_key_counts_first() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::keys::tests::the_shells_key_counts_first") else {
            return Ok(());
        };
        std::env::set_var("DEEPSEEK_API_KEY", "0123456789shell");
        let file = KeyFile { path: Some(home.join("keys")) };
        assert_eq!(of(&file, "deepseek"), Some((Some("hell".into()), true)));
        assert!(file.forget("deepseek").is_err_and(|said| said.contains("your shell") && !said.contains("0123")));
        assert_eq!(file.keep("deepseek", KEY), Ok(()));
        assert_eq!(of(&file, "deepseek"), Some((Some("hell".into()), true)));
        assert_eq!(file.forget("deepseek"), Ok(()));
        assert_eq!(std::fs::read_to_string(home.join("keys"))?, "");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_key_file_stays_a_link() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::keys::tests::a_linked_key_file_stays_a_link") else {
            return Ok(());
        };
        std::fs::create_dir_all(home.join("dotfiles"))?;
        std::fs::write(home.join("dotfiles/keys"), "# mine\n")?;
        std::os::unix::fs::symlink("dotfiles/keys", home.join(".kael.env"))?;
        let file = KeyFile::of_this_person();
        assert_eq!(file.keep("oathbreaker", KEY), Ok(()));
        assert_eq!(std::fs::read_to_string(home.join("dotfiles/keys"))?, format!("# mine\nOATHBREAKER_API_KEY={KEY}\n"));
        assert_eq!(file.forget("oathbreaker"), Ok(()));
        assert_eq!(std::fs::read_to_string(home.join("dotfiles/keys"))?, "# mine\n");
        assert!(home.join(".kael.env").is_symlink());
        Ok(())
    }

    #[test]
    fn a_key_is_taken_as_people_paste_it() {
        let line = format!("DEEPSEEK_API_KEY={KEY}");
        for typed in [KEY.into(), format!("  {KEY}\n"), line.clone(), format!("export {line}"), format!("DEEPSEEK_API_KEY = \"{KEY}\""), format!("'{KEY}'")] {
            assert_eq!(key_in(&typed, "DEEPSEEK_API_KEY"), Ok(KEY), "{typed}");
        }
        assert_eq!(key_in("QUJD_x==", "DEEPSEEK_API_KEY"), Ok("QUJD_x=="));
    }

    #[test]
    fn what_is_no_key_is_refused_without_repeating_it() {
        let file = KeyFile { path: None };
        for typed in ["", " \n", "\"\"", "DEEPSEEK_API_KEY=", "hush hush", "hush\nhush", "hush\u{7}hush", "hush\u{200b}hush", "\"hush", "NANOGPT_API_KEY=hush", "hush"] {
            let said = file.keep("deepseek", typed);
            assert!(said.as_ref().is_err_and(|said| !said.contains("hush")), "{typed:?}: {said:?}");
        }
    }

    #[test]
    fn a_file_that_cannot_be_written_is_said_without_the_key() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::keys::tests::a_file_that_cannot_be_written_is_said_without_the_key") else {
            return Ok(());
        };
        let file = KeyFile { path: Some(home.clone()) };
        let said = file.keep("deepseek", KEY);
        assert!(said.is_err_and(|said| said.contains(&home.display().to_string()) && !said.contains(KEY)));
        assert!(!format!("{:?}", KeyFile { path: None }.keys()).contains("sk-"));
        Ok(())
    }
}
