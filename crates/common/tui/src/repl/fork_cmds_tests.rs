use super::*;
use crate::render::{strip_ansi, Style};
use crate::repl::session::tests::{rig, run, Rig};

/// A session that is saved, after `sent` were asked and answered.
async fn chat(name: &str, sent: &[&str]) -> Rig {
    let mut r = rig(name, "printf 'FIN:done\\n'");
    let state = r.dir.join(".git/state");
    r.repl.engine = r.repl.engine.with_persistence(Some(state));
    for line in sent {
        run(&mut r, line).await;
    }
    if !sent.is_empty() {
        run(&mut r, "/rename Sort the list").await;
    }
    r.out.clear();
    r
}

fn asked(r: &Rig) -> Vec<String> {
    r.repl.engine.sessions.asked_messages().into_iter().map(|m| m.text).collect()
}

#[tokio::test]
async fn fork_goes_on_in_a_copy_and_the_first_chat_is_there_to_resume() {
    let mut r = chat("fork-up-to", &["sort the list", "name the file", "write the docs"]).await;
    let (first, name) = (r.repl.engine.conversation_key(), r.repl.engine.sessions.name().map(String::from));
    run(&mut r, "/fork 2").await;
    let text = r.out.text();
    assert_eq!(asked(&r), ["sort the list", "name the file"]);
    assert_ne!(r.repl.engine.conversation_key(), first);
    assert!(text.contains("You are now in \u{201c}Sort the list (fork)\u{201d}, a copy up to message 2 of 3."), "{text}");
    assert!(text.contains("name the file") && !text.contains("write the docs"), "the copy is shown, without what it left out: {text}");
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("is unchanged: /resume goes back to it. Your files stay as they are now"), "{text}");
    assert_eq!(r.repl.log.turns().len(), 2, "what /export and /copy go by");

    let saved = r.repl.engine.resumable().unwrap();
    assert_eq!(saved.iter().map(|e| Some(e.title.clone())).collect::<Vec<_>>(), [name]);
    run(&mut r, "/resume 1").await;
    assert_eq!(asked(&r), ["sort the list", "name the file", "write the docs"]);
    assert_eq!(r.repl.engine.conversation_key(), first);
}

#[tokio::test]
async fn the_whole_chat_goes_with_what_waits_for_the_next_message() {
    let mut r = chat("fork-whole", &["sort the list", "name the file"]).await;
    r.repl.carry.push("I ran `ls` in the shell; it exited 0.".into());
    run(&mut r, "/fork 2").await;
    let text = r.out.text();
    assert!(text.contains("a copy of the whole chat.") && !text.contains("you    "), "nothing is shown twice: {text}");
    assert_eq!((asked(&r).len(), r.repl.carry.len()), (2, 1));

    run(&mut r, "/fork 1").await;
    assert_eq!((asked(&r).len(), r.repl.carry.len()), (1, 0), "the note was for the message after the second");
    assert!(r.out.text().contains("Sort the list (fork 2)"), "{}", r.out.text());
}

#[tokio::test]
async fn fork_alone_lists_the_messages_and_what_cannot_be_forked_says_why() {
    let mut r = chat("fork-list", &["sort the list", "name the file\nand the folder"]).await;
    run(&mut r, "/fork").await;
    let list = r.out.text();
    let at = |words: &str| list.find(words).unwrap_or_else(|| panic!("no {words:?} in {list}"));
    assert!(at("message 2  name the file  (whole chat)") < at("message 1  sort the list") && list.contains("/fork <number>"), "{list}");
    assert!(list.contains("so do your files"), "{list}");
    r.out.clear();
    run(&mut r, "/fork 3").await;
    assert!(r.out.text().contains("There is no message 3: this chat has 2"), "{}", r.out.text());
    assert_eq!(asked(&r).len(), 2);

    let mut empty = chat("fork-empty", &[]).await;
    run(&mut empty, "/fork").await;
    assert!(empty.out.text().contains("Nothing to fork yet"), "{}", empty.out.text());

    let mut unsaved = rig("fork-unsaved", "printf 'FIN:ok\\n'");
    run(&mut unsaved, "sort the list").await;
    unsaved.out.clear();
    run(&mut unsaved, "/fork 1").await;
    assert!(unsaved.out.text().contains("not being saved"), "{}", unsaved.out.text());
    assert_eq!(asked(&unsaved).len(), 1);
}

#[test]
fn the_picker_starts_at_the_whole_chat_and_says_what_each_copy_leaves_out() {
    let asked: Vec<AskedMessage> = ["one", "", "three"].iter().enumerate().map(|(i, t)| AskedMessage { text: t.to_string(), end: i + 1 }).collect();
    let picker = fork_picker(&asked);
    let row = |i: usize| (picker.choices[i].name.as_str(), picker.choices[i].about.as_str(), picker.choices[i].detail[0].as_str());
    assert_eq!(row(0), ("● message 3", "three", "Copies the whole chat. This chat stays as it is, and so do your files."));
    assert_eq!(row(1), ("● message 2", "(no text)", "Leaves out the message after it. This chat stays as it is, and so do your files."));
    assert!(row(2).2.starts_with("Leaves out the 2 messages after it."));
}

#[test]
fn a_long_chat_and_a_narrow_terminal_fit() {
    let asked: Vec<AskedMessage> = (0..30).map(|i| AskedMessage { text: "word ".repeat(30), end: i + 1 }).collect();
    let sheet = strip_ansi(&fork_sheet(&asked, 50, &Look::new(Style::off())));
    assert!(sheet.lines().all(|l| crate::render::display_width(l) <= 50), "{sheet}");
    assert!(sheet.contains("… 10 earlier") && sheet.contains("(whole chat)"), "{sheet}");
    let said = forked_lines("a (fork)", &"a long title ".repeat(10), 1, 2, 50, &Look::new(Style::off()));
    assert!(said.lines().all(|l| crate::render::display_width(l) <= 50), "{said}");
}
