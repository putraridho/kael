//! Scenarios: the session commands (/new, /sessions, /project, /profile, /copy, /export, /replay,
//! /edit, /terminal-setup). Each asserts what the command did, not just that it printed.

use super::prelude::*;
use std::os::unix::fs::PermissionsExt;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(new_starts_a_session_without_the_old_title),
    scenario!(sessions_lists_the_saved_session_with_its_turns),
    scenario!(project_reports_the_folder_it_has_no_checks_for_and_keeps_a_note),
    scenario!(profile_switches_the_mode_and_the_choice_is_shown),
    scenario!(copy_puts_the_last_answer_on_the_clipboard),
    scenario!(export_saves_the_session_as_markdown_with_the_answer),
    scenario!(replay_reads_a_saved_session_back),
    scenario!(edit_sends_what_the_editor_wrote),
    scenario!(terminal_setup_names_the_terminal_and_the_snippet),
];

/// Start Kael, run one turn, hand the live Pty to `then`, quit.
fn one_turn(w: &World, name: &str, then: impl FnOnce(&mut Pty) -> R) -> R {
    let mut p = Pty::new(w, &[&w.repo], name)?;
    prompt_ready(&mut p, 15)?;
    ask(&mut p, "explain quick")?;
    then(&mut p)?;
    quit_with_ctrl_d(&mut p)
}

/// The header rows (`KAEL ──`) printed since `mark`; the last must be the new session's, with no title.
fn expect_untitled_header(p: &Pty, mark: usize, command: &str) -> R {
    let headers: Vec<String> = splitlines(&p.printed_since(mark)).into_iter().filter(|l| l.starts_with("KAEL ──")).collect();
    if headers.last().is_none_or(|h| h.contains("Explain quick")) {
        fail!("the header after {command} should be the new session's, with no title: {headers:?}");
    }
    Ok(())
}

fn new_starts_a_session_without_the_old_title(w: &World) -> R {
    one_turn(w, "new", |p| {
        let mark = p.raw.len();
        p.send("/new\r")?;
        p.expect("✓ new session", 10, "the confirmation")?;
        wait_prompt(p, 5, "the prompt")?;
        expect_untitled_header(p, mark, "/new")
    })
}

fn sessions_lists_the_saved_session_with_its_turns(w: &World) -> R {
    one_turn(w, "sessions", |p| {
        p.send("/sessions\r")?;
        p.expect("SESSIONS", 10, "the sessions sheet")?;
        p.expect("Explain quick", 10, "the saved session's title")?;
        p.expect("1 turn", 10, "its turn count")?;
        Ok(())
    })
}

fn project_reports_the_folder_it_has_no_checks_for_and_keeps_a_note(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "project")?;
    prompt_ready(&mut p, 15)?;
    p.send("/project\r")?;
    p.expect("PROJECT", 10, "the project sheet")?;
    p.expect("no checks to run", 10, "the missing checks")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/project note use tabs here\r")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/project\r")?;
    p.expect("1 note", 10, "the note count after adding one")?;
    quit_with_ctrl_d(&mut p)
}

fn profile_switches_the_mode_and_the_choice_is_shown(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "profile")?;
    prompt_ready(&mut p, 15)?;
    p.send("/profile\r")?;
    p.expect("▸ standard", 10, "the current profile marked")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/profile careful\r")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/profile\r")?;
    p.expect("▸ careful", 10, "the switched profile marked")?;
    quit_with_ctrl_d(&mut p)
}

/// Standard base64 of `bytes`.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn copy_puts_the_last_answer_on_the_clipboard(w: &World) -> R {
    one_turn(w, "copy", |p| {
        let mark = p.raw.len();
        p.send("/copy\r")?;
        p.expect("✓ sent the last answer", 10, "the confirmation")?;
        wait_prompt(p, 5, "the prompt")?;
        let want = format!("\x1b]52;c;{}", base64(ANSWER.as_bytes()));
        if !p.raw[mark..].windows(want.len()).any(|win| win == want.as_bytes()) {
            fail!("the terminal clipboard (OSC 52) should receive the answer {ANSWER:?}");
        }
        Ok(())
    })
}

fn export_saves_the_session_as_markdown_with_the_answer(w: &World) -> R {
    one_turn(w, "export", |p| {
        p.send("/export\r")?;
        p.expect("✓ saved 1 turns to", 10, "the confirmation")?;
        wait_prompt(p, 5, "the prompt")?;
        Ok(())
    })?;
    let files: Vec<String> = std::fs::read_dir(&w.repo)?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("kael-session-") && n.ends_with(".md"))
        .collect();
    if files.len() != 1 {
        fail!("/export should write one Markdown file in the project: {files:?}");
    }
    let body = read(&path_in(&w.repo, &files[0]))?;
    if !body.to_lowercase().contains("explain quick") || !body.contains(ANSWER) {
        fail!("the export should hold the question and the answer:\n{body}");
    }
    Ok(())
}

fn replay_reads_a_saved_session_back(w: &World) -> R {
    one_turn(w, "replay-1", |_| Ok(()))?;
    let mut p = Pty::new(w, &[&w.repo], "replay-2")?;
    prompt_ready(&mut p, 15)?;
    p.send("/replay 1\r")?;
    p.expect(ANSWER, 10, "the saved answer read back")?;
    quit_with_ctrl_d(&mut p)
}

/// Write an executable script into the world's bin folder.
pub(super) fn write_editor(w: &World, script: &str) -> R<String> {
    let editor = path_in(&w.bin, "fake-editor");
    std::fs::write(&editor, script)?;
    std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755))?;
    Ok(editor)
}

fn edit_sends_what_the_editor_wrote(w: &World) -> R {
    let editor = write_editor(w, "#!/bin/sh\nprintf \"explain quick\" > \"$1\"\n")?;
    let mut p = Pty::start(w, &[&w.repo], "edit", Some(w.env(&[("EDITOR", Some(&editor))])), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    p.send("/edit\r")?;
    p.expect(ANSWER, 20, "the answer to the message the editor wrote")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn terminal_setup_names_the_terminal_and_the_snippet(w: &World) -> R {
    let mut r = Pty::start(w, &[&w.repo], "termsetup", Some(w.env(&[("TERM_PROGRAM", Some("ghostty"))])), 100, 30)?;
    prompt_ready(&mut r, 15)?;
    r.send("/terminal-setup\r")?;
    r.expect("Shift-Enter for a new line", 10, "the explanation")?;
    quit_with_ctrl_d(&mut r)
}
