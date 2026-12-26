//! `kael plugins`: what `/plugins` does, from the shell. It shows what an answer would do, and asks.

use std::collections::BTreeSet;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::plugin_add::Stop;

use super::plugin_host::Plugins;
use super::plugin_lines::{names, Does, Line, Typed};
use crate::render::look::Look;
use crate::render::Style;

/// Do what `words` say in the folder `dir`. `yes`: without a question. Exit code: 0 done or shown, 1
/// refused or failed, 2 not confirmed.
pub fn run(words: &[String], yes: bool, dir: &Path, style: Style, width: usize) -> i32 {
    let is_a_person = std::io::stdin().is_terminal();
    let ask = |question: &str| {
        eprint!("{question} [y/N] ");
        let _ = std::io::stderr().flush();
        let mut answer = String::new();
        let _ = std::io::stdin().lock().read_line(&mut answer);
        matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
    };
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
    let host = Plugins { dir: dir.into(), home, local_only: false };
    let (code, said) = answer(&host, words, |question| if yes { Some(true) } else { is_a_person.then(|| ask(question)) }, &mut |page| println!("{page}"), &Look::new(style), width);
    if code == 0 { println!("{said}") } else { eprintln!("{said}") }
    code
}

/// `ask`: the person's answer to a question, or `None` when there is nobody to ask.
fn answer(host: &Plugins, words: &[String], ask: impl Fn(&str) -> Option<bool>, show: &mut dyn FnMut(&str), lk: &Look, width: usize) -> (i32, String) {
    let shelf = host.shelf();
    let all = words.join(" ");
    let does = words.first().filter(|_| !shelf.has(&all)).and_then(|word| Does::named(word));
    let rest = words.get(1..).unwrap_or_default().join(" ");
    let Some(does) = does else { return (0, shelf.text(if all == "list" && !shelf.has(&all) { "" } else { &all }, width, lk)) };
    if rest.is_empty() {
        return (2, format!("name a plugin: kael plugins {} <name>", words[0]));
    }
    let line = Line::of(&rest, host.home.as_deref(), &host.dir);
    let mut shown = BTreeSet::new();
    for _ in 0..2 {
        match host.typed(does, &shelf, &line, &shown, &Stop::default(), (width, lk)) {
            Err(why) => return (1, visible(&why)),
            Ok(Typed::Done(done)) => return (0, visible(&done)),
            Ok(Typed::ToRead { page, end, to, mark }) => {
                let Some(mark) = mark else { return (0, [page, end].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n")) };
                show(&page);
                let of = if to.is_empty() { String::new() } else { format!(" {} {}", does.whom(), names(&to)) };
                match ask(&format!("{}{of}?", does.question())) {
                    Some(true) => shown.insert(mark),
                    Some(false) => return (2, "left as it is".into()),
                    None => return (2, "nothing is done: run it in a terminal to be asked, or pass --yes".into()),
                };
            }
        }
    }
    (1, "it changed while you were reading it. Try again".into())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use kael_testkit::temp_folder::Dir;

    fn write(file: &Path, text: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    #[test]
    fn a_plugin_is_shown_and_nothing_is_done_without_a_yes() {
        let shop = Dir::new();
        write(&shop.path().join("shop/.claude-plugin/marketplace.json"), r#"{"name":"shop","plugins":[{"name":"demo","source":"./demo"}]}"#);
        write(&shop.path().join("shop/demo/.mcp.json"), r#"{"mcpServers":{"srv":{"command":"srv --all"}}}"#);
        let host = Plugins { dir: shop.path().into(), home: Some(shop.path().into()), local_only: false };
        let lk = Look::new(Style::off());
        let run = |line: &str, says: Option<bool>| {
            let (asked, mut pages) = (std::cell::RefCell::new(Vec::new()), String::new());
            let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
            let (code, said) = answer(&host, &words, |question| { asked.borrow_mut().push(question.to_string()); says }, &mut |page| pages.push_str(page), &lk, 80);
            (code, said, pages, asked.into_inner())
        };
        let (code, said, pages, asked) = run("add ./shop demo", None);
        assert_eq!((code, asked.len()), if pages.is_empty() { (0, 0) } else { (2, 1) }, "{said}");
        assert!([&pages, &said].iter().any(|text| text.contains("srv --all")), "{pages}{said}");
        assert_eq!(run("add ./shop demo", Some(false)).0, code);
        assert_eq!(run("delete demo", Some(true)).1, "there is no plugin called demo");
        assert_eq!(run("update", None).0, 2);
        assert!(run("list", None).1.contains("no plugins yet"));
    }
}
