//! A chat saved as a file of its own, which may end up anywhere: with its keys and passwords
//! masked, and readable by nobody else on the computer.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use kael_embed::{redact, secrets_in, whole_markdown};

use crate::domain::session::title_from;
use crate::domain::transcript::{Turn, TurnEnd};

/// Where a chat was saved, and whether something in it was masked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    pub path: PathBuf,
    pub masked: bool,
}

/// Saves the chat called `title` as Markdown in `dir`, under its title and next to a file that
/// has that name already.
pub fn export<'t>(
    dir: &Path,
    title: &str,
    turns: impl Iterator<Item = &'t Turn> + Clone,
) -> std::io::Result<Exported> {
    let mut masked = false;
    let mut mask = |text: &str| {
        let safe = redact(text);
        masked |= safe != text;
        safe
    };
    let title = safe_title(title, turns.clone(), &mut mask);
    let text = markdown(&title, turns, &mut mask);
    let (path, mut file) = new_file(dir, &file_stem(&title))?;
    file.write_all(text.as_bytes())?;
    Ok(Exported { path, masked })
}

/// `title` without the secrets in it. A chat is called after its first message, cut short and
/// tidied, and half a key, or one in other capitals, no longer looks like one. So the message is
/// masked before it is cut again. Where the title is made another way, a cut one keeps only what
/// is before anything that could be a secret, and every word goes that is in a secret of the chat.
fn safe_title<'t>(
    title: &str,
    turns: impl Iterator<Item = &'t Turn> + Clone,
    mask: &mut impl FnMut(&str) -> String,
) -> String {
    const MASK: &str = "[REDACTED]";
    /// The letters of a word that says something of a secret.
    const TELLING: usize = 4;
    if let Some(first) = turns.clone().next().filter(|t| title_from(&t.prompt) == title) {
        return title_from(&mask(&first.prompt));
    }
    let title = mask(&until_a_doubt(title));
    let word = |c: char| c.is_ascii_alphanumeric();
    let secret: std::collections::HashSet<String> = turns
        .flat_map(|t| secrets_in(&t.prompt).into_iter().map(|s| t.prompt[s.range].to_ascii_lowercase()))
        .flat_map(|s| s.split(|c| !word(c)).filter(|w| w.len() >= TELLING).map(str::to_owned).collect::<Vec<_>>())
        .collect();
    // The runs of letters, and what is between them.
    let mut out = String::with_capacity(title.len());
    let mut rest = title.as_str();
    while !rest.is_empty() {
        let is_word = rest.starts_with(word);
        let end = rest.find(|c| word(c) != is_word).unwrap_or(rest.len());
        let (piece, after) = rest.split_at(end);
        if is_word && secret.contains(&piece.to_ascii_lowercase()) {
            out.push_str(MASK);
        } else {
            out.push_str(piece);
        }
        rest = after;
    }
    out
}

/// A `title` that was cut, up to where half a secret may start: an address, a path, a name with a
/// value (`password=`), a quote, or a word so long that the cut is inside it. Any other title
/// stays whole.
fn until_a_doubt(title: &str) -> String {
    /// A title from a message is cut inside a word only where the word is longer than this, and is
    /// no longer than that itself. The title of a copy, which may be longer, is cut anywhere.
    const LONG_WORD: usize = 25;
    const LONG_TITLE: usize = 48;
    let Some(cut) = title.rfind('…') else { return title.to_owned() };
    let words = title[..cut].split(' ').scan(0, |at, word| {
        let start = *at;
        *at += word.len() + 1;
        Some((start, word))
    });
    let anywhere = title[..cut].chars().count() > LONG_TITLE;
    let doubt = |start: usize, word: &str| {
        // What comes before the first letter of the run that has the mark, as in Chinese, stays.
        let mark = word.char_indices().find(|(at, c)| match c {
            ':' | '=' | '/' | '\\' | '@' | '"' | '`' => true,
            // Not the one in "don't".
            '\'' => !word[..*at].ends_with(char::is_alphanumeric),
            _ => false,
        });
        let last = start + word.len() == cut;
        let long = (word.chars().count() > LONG_WORD || last && anywhere).then_some(word.len());
        let at = mark.map(|(at, _)| at).or(long)?;
        Some(word[..at].trim_end_matches(|c: char| c.is_ascii_graphic()).len())
    };
    let keep = words.filter_map(|(start, word)| Some(start + doubt(start, word)?)).next();
    match keep {
        Some(keep) => format!("{}{}", &title[..keep], &title[cut..]),
        None => title.to_owned(),
    }
}

fn markdown<'t>(
    title: &str,
    turns: impl Iterator<Item = &'t Turn>,
    mask: &mut impl FnMut(&str) -> String,
) -> String {
    let mut out = format!("# {title}\n\n");
    for turn in turns {
        out.push_str("**You:** ");
        out.push_str(mask(&turn.prompt).trim());
        out.push_str("\n\n");
        for path in &turn.attachments {
            out.push_str(&format!("- Attached `{}`\n", mask(path)));
        }
        if !turn.attachments.is_empty() {
            out.push('\n');
        }
        let stopped = turn.end == Some(TurnEnd::Stopped);
        if !turn.answer.trim().is_empty() {
            let answer = mask(&turn.answer);
            let answer = if stopped { whole_markdown(&answer) } else { answer };
            out.push_str(answer.trim());
            out.push_str("\n\n");
        }
        if stopped {
            out.push_str("_(stopped)_\n\n");
        }
    }
    out
}

/// A file name from the title: letters, digits, spaces and dashes, no more of them than a disk
/// takes with a number and an ending after them.
fn file_stem(title: &str) -> String {
    const LONGEST: usize = 200;
    let safe = |c: char| if c.is_alphanumeric() || c == '-' { c } else { ' ' };
    let mut bytes = 0;
    let fits = |c: &char| {
        bytes += c.len_utf8();
        bytes <= LONGEST
    };
    let stem: String = title.chars().map(safe).take_while(fits).collect();
    let stem = stem.split_whitespace().collect::<Vec<_>>().join(" ");
    if stem.is_empty() { "Turnout chat".into() } else { stem }
}

/// Makes `dir/stem.md`, or `dir/stem 2.md` and on if taken, for its owner alone.
fn new_file(dir: &Path, stem: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut nth = 1;
    loop {
        let path = dir.join(if nth == 1 { format!("{stem}.md") } else { format!("{stem} {nth}.md") });
        match options.open(&path) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => nth += 1,
            made => return made.map(|file| (path, file)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789";

    fn turn(prompt: &str, answer: &str) -> Turn {
        Turn { answer: answer.into(), ..Turn::new(prompt, vec![], 1) }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("turnout-export-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_default();
        dir
    }

    /// The chat of `turns` as it is saved: the file's name, its text, and whether it was masked.
    fn saved(name: &str, title: &str, turns: &[Turn]) -> std::io::Result<(String, String, bool)> {
        let dir = folder(name);
        let Exported { path, masked } = export(&dir, title, turns.iter())?;
        let text = std::fs::read_to_string(&path)?;
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        std::fs::remove_dir_all(&dir)?;
        Ok((file, text, masked))
    }

    #[test]
    fn an_exported_chat_reads_as_before() -> std::io::Result<()> {
        let mut first = turn("why is it red?", "Because.\n");
        first.attachments = vec!["/w/shot.png".into()];
        let (file, text, masked) = saved("plain", "Why is it red?", &[first, turn("and now", "")])?;
        assert_eq!(file, "Why is it red.md");
        assert_eq!(text, "# Why is it red?\n\n**You:** why is it red?\n\n- Attached `/w/shot.png`\n\nBecause.\n\n**You:** and now\n\n");
        assert!(!masked);
        Ok(())
    }

    #[test]
    fn a_stopped_answer_says_so_and_ends_its_code() -> std::io::Result<()> {
        let stopped = |answer: &str| Turn { end: Some(TurnEnd::Stopped), ..turn("go", answer) };
        let (_, text, _) = saved("stopped", "T", &[stopped("So:\n```rust\nfn a"), stopped(""), turn("next", "Yes.")])?;
        assert_eq!(text, "# T\n\n**You:** go\n\nSo:\n```rust\nfn a\n```\n\n_(stopped)_\n\n**You:** go\n\n_(stopped)_\n\n**You:** next\n\nYes.\n\n");
        Ok(())
    }

    #[test]
    fn a_whole_answer_is_saved_as_it_was_written() -> std::io::Result<()> {
        let whole = "- ```sh\n  ls\n  ```\nDone.\n```\nshort";
        let done = Turn { end: Some(TurnEnd::Done), ..turn("go", whole) };
        assert!(saved("whole", "T", &[done])?.1.ends_with(&format!("{whole}\n\n")));
        Ok(())
    }

    #[test]
    fn no_secret_goes_into_the_file_or_its_name() -> std::io::Result<()> {
        let asked = format!("key {KEY} keep it");
        let mut second = turn("DB_PASSWORD=hunter2hunter2", &format!("I set `{KEY}` and postgres://me:hunter2hunter2@db/app"));
        second.attachments = vec!["/w/token=hunter2hunter2.txt".into()];
        let (file, text, masked) = saved("secrets", &title_from(&asked), &[turn(&asked, "ok"), second])?;
        assert_eq!(file, "key REDACTED keep it.md");
        assert!(masked);
        for leak in ["sk-ant", "abcdef", "hunter2"] {
            assert!(!text.contains(leak), "{leak}: {text}");
        }
        assert_eq!(text.matches("[REDACTED]").count(), 6, "{text}");
        Ok(())
    }

    /// What the chat called `title` is saved as, with `prompts` in it.
    fn titled(title: &str, prompts: &[&str]) -> String {
        let turns: Vec<Turn> = prompts.iter().map(|p| turn(p, "")).collect();
        safe_title(title, turns.iter(), &mut |text: &str| redact(text))
    }

    #[test]
    fn half_a_secret_in_a_title_goes_too() {
        // A made-up token, put together here: a scanner for real ones would stop at it whole.
        let jwt = format!("eyJhbGciOiJIUzI1NiJ9.{0}.{0}", "AbCdEf123".repeat(4));
        let asked = format!("use {jwt}");
        let cut = title_from(&asked);
        assert!(redact(&cut).contains("eyJhbG"), "cut, it isn't known for one: {cut}");
        assert_eq!(titled(&cut, &[&asked]), "use [REDACTED]");
        // Forked, and compacted: the first message is another then.
        assert_eq!(titled(&format!("{cut} (fork)"), &[&asked]), "use … (fork)");
        assert_eq!(titled(&cut, &["go on"]), "use …");
        let phrase = "use password=\"correct horse battery staple purple ninety elephants\" here";
        let cut = title_from(phrase);
        assert_eq!(titled(&cut, &[phrase]), "use password=\"[REDACTED]\" here");
        for prompts in [&[phrase][..], &["go on"]] {
            assert_eq!(titled(&format!("{cut} (fork)"), prompts), "use … (fork)");
        }
    }

    #[test]
    fn a_secret_that_a_title_tidied_goes_too() {
        let key = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
        assert_eq!(titled("Ghp abcdefghijklmnopqrstuvwxyz0123456789 use", &[&format!("{key} use this")]), "Ghp [REDACTED] use");
        let capitals = format!("Use {}", key.to_uppercase());
        assert_eq!(titled(&capitals, &[&format!("use {key}")]), "Use GHP_[REDACTED]");
        let url = "check http://admin:hunter2secret@localhost:3000/x";
        assert_eq!(titled("Check admin hunter2secret localhost 3000", &["hi", url]), "Check admin [REDACTED] localhost 3000");
    }

    #[test]
    fn half_an_address_in_a_title_goes_too() {
        let asked = "db postgres://administrator:Xk29sLq82mfPz71QwErT@db/app";
        let cut = title_from(asked);
        assert!(redact(&cut).contains("Xk29"), "cut, it isn't known for one: {cut}");
        for title in [cut.clone(), format!("{cut} (fork)")] {
            assert_eq!(titled(&title, &["go on"]).trim_end_matches(" (fork)"), "db …");
        }
        let password = "administrator:Xk29sLq82mfPz71QwErTy";
        for (asked, safe) in [
            // The ordinary ellipsis of Chinese, and one of the person's own.
            (format!("数据库……postgres://{password}@db/app"), "数据库………"),
            (format!("hmm… db postgres://{password}@db/app"), "hmm… db …"),
            (format!("login {password}é9Qz82 it is, isn't it"), "login …"),
            ("use password='correct horse battery staple purple ninety' here".into(), "use …"),
            ("the 'correct horse battery staple purple ninety elephants'".into(), "the …"),
            (format!("this is my password: {password}"), "this is my …"),
        ] {
            let cut = title_from(&asked);
            assert!(cut.ends_with('…'), "{cut}");
            for prompts in [&[][..], &["go on"]] {
                assert_eq!(titled(&format!("{cut} (fork)"), prompts), format!("{safe} (fork)"), "{asked}");
            }
        }
        // A long title that was cut for the name of a copy.
        let long = "please look at why the deploy job fails with ghp_AbCdEfGhIjK… (fork)";
        assert_eq!(titled(long, &["go on"]), "please look at why the deploy job fails with … (fork)");
        // One that the person gave the chat, with a key that is nowhere else.
        assert_eq!(titled("use ghp_abcdefghijklmnopqrstuvwxyz0123456789", &["hi"]), "use [REDACTED]");
    }

    #[test]
    fn other_titles_stay_as_they_are() {
        let long = "修复登录页面在输入为空时出现的错误并且为它写一个测试用例然后告诉我结果如何谢谢你的帮助请尽快完成这项工作";
        for title in ["Fix the empty input error in the parser please,…", "Fix the empty input error in the parser please…", &format!("{} (fork)", title_from(long)), "Say \"hi\" to it", "Why doesn't it stop when I press the red button…", "A \"half"] {
            assert_eq!(titled(title, &["fix it", "DB_PASSWORD=hunter2hunter2"]), title);
        }
    }

    #[test]
    fn a_long_title_still_makes_a_file() -> std::io::Result<()> {
        for title in ["word ".repeat(120), "é".repeat(300)] {
            let (file, text, _) = saved("long", &title, &[turn("hi", "")])?;
            assert!(file.len() < 210 && text.starts_with("# "), "{file}");
        }
        Ok(())
    }

    #[test]
    fn a_file_that_is_there_stays_as_it_is() -> std::io::Result<()> {
        let dir = folder("taken");
        let turns = [turn("hi", "")];
        std::fs::write(dir.join("hi.md"), "mine")?;
        let made = [export(&dir, "hi", turns.iter())?.path, export(&dir, "hi", turns.iter())?.path];
        assert_eq!(made, [dir.join("hi 2.md"), dir.join("hi 3.md")]);
        assert_eq!(std::fs::read_to_string(dir.join("hi.md"))?, "mine");
        assert!(export(&dir.join("gone"), "hi", turns.iter()).is_err());
        std::fs::remove_dir_all(&dir)
    }

    #[cfg(unix)]
    #[test]
    fn nobody_else_can_read_it() -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("private");
        let path = export(&dir, "hi", [turn("hi", "")].iter())?.path;
        assert_eq!(std::fs::metadata(path)?.permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(&dir)
    }

    #[test]
    fn titles_make_safe_file_names() {
        assert_eq!(file_stem("Empty input: error?"), "Empty input error");
        assert_eq!(file_stem("///"), "Turnout chat");
    }
}
