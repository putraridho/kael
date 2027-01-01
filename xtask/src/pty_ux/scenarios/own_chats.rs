//! Scenarios: a chat that was started in Claude Code itself, in `/resume`: opening it only shows
//! it, and the first message goes on in a copy.

use super::prelude::*;
use super::screen::{full_screen, on_screen, turn_over};

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(a_claude_code_chat_opens_to_read_and_the_first_message_copies_it),
    scenario!(the_resume_list_previews_a_claude_code_chat_and_reads_it),
];

const CHAT: &str = r#"{"type":"user","entrypoint":"cli","message":{"role":"user","content":"why is the build slow"}}
{"type":"assistant","message":{"content":[{"type":"text","text":"It links twice."}]}}
"#;

/// Leave a chat of Claude Code's own for the repository, as chat `theirs`; the path of its file.
fn seed_chat(w: &World) -> R<String> {
    let repo = std::fs::canonicalize(&w.repo)?.to_string_lossy().into_owned();
    let folder: String = repo.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let dir = path_in(&w.home, &format!(".claude/projects/{folder}"));
    std::fs::create_dir_all(&dir)?;
    let file = path_in(&dir, "theirs.jsonl");
    std::fs::write(&file, CHAT)?;
    Ok(file)
}

/// The chat is as it was, and no turn was started for it.
fn still_only_read(w: &World, file: &str) -> R {
    if std::fs::read_to_string(file)? != CHAT {
        fail!("the chat's own file was changed");
    }
    if exists(&path_in(&w.pids, "args.txt")) {
        fail!("opening a chat must start no model");
    }
    Ok(())
}

/// The arguments the CLI got for the last turn, one a line.
fn arguments(w: &World) -> R<String> {
    Ok(std::fs::read_to_string(path_in(&w.pids, "args.txt"))?)
}

fn a_claude_code_chat_opens_to_read_and_the_first_message_copies_it(w: &World) -> R {
    let file = seed_chat(w)?;
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "own-chat")?;
    prompt_ready(&mut p, 15)?;
    p.send("/resume 1\r")?;
    p.expect("It links twice.", 10, "the chat")?;
    p.expect("reading a chat from Claude Code", 5, "whose chat it is")?;
    p.expect("Nothing is copied yet.", 5, "what a message will do")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    still_only_read(w, &file)?;
    ask(&mut p, "make it link once quick")?;
    if !arguments(w)?.contains("--resume\ntheirs\n--fork-session\n") {
        fail!("the first message should copy the chat: {}", arguments(w)?);
    }
    ask(&mut p, "and the tests quick")?;
    let second = arguments(w)?;
    if second.contains("--fork-session") || !second.contains("--resume\nsess-1\n") {
        fail!("the next one goes on in the copy: {second}");
    }
    if std::fs::read_to_string(&file)? != CHAT {
        fail!("the chat's own file was changed");
    }
    p.send("/new\r")?;
    p.expect("✓ new session", 10, "the confirmation")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/resume\r")?;
    p.expect("3 turns", 10, "the copy, which is Kael's")?;
    p.expect("from Claude Code", 5, "the chat it was made of")?;
    p.send("\x1b")?;
    p.expect("Resume cancelled.", 5, "the list, closed")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn the_resume_list_previews_a_claude_code_chat_and_reads_it(w: &World) -> R {
    let file = seed_chat(w)?;
    let mut p = full_screen(w, "own-chat-list", 140, 40)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("/resume\r")?;
    on_screen(&mut p, "started in Claude Code", 10, "the preview, with the app")?;
    on_screen(&mut p, "It links twice.", 5, "the preview of the chat")?;
    on_screen(&mut p, if cfg!(target_os = "macos") { "return  read" } else { "enter  read" }, 5, "what Enter does")?;
    p.send("\r")?;
    on_screen(&mut p, "reading a chat from Claude Code", 10, "the chat, open")?;
    still_only_read(w, &file)?;
    p.send("explain quick\r")?;
    turn_over(&mut p)?;
    if !arguments(w)?.contains("--resume\ntheirs\n--fork-session\n") {
        fail!("the first message should copy the chat: {}", arguments(w)?);
    }
    p.send("\x15\x04")?;
    match p.wait_exit(10)? {
        0 => Ok(()),
        code => fail!("Ctrl-D should exit with 0, got {code}"),
    }
}
