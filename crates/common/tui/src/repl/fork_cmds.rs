//! `/fork`: go on in a copy of the conversation, whole or up to an earlier message, and leave
//! the conversation it was copied from as it is.

use kael_session::domain::forking::{fork_name, AskedMessage};
use kael_session::domain::session_log::SessionLog;

use crate::render::look::{keys, menu_top, Look};
use crate::render::picker::{Choice, Picker};
use crate::render::{truncate_to_width, wrap_to_width};
use crate::repl::session::Repl;

/// What a fork does, under the title of its list.
const ABOUT: &str = "Go on in a copy of this chat, up to a message and its answer.";
const STAYS: &str = "This chat stays as it is, and so do your files.";
/// Messages listed when the output is no full screen; the older ones go by their number.
const PRINTED: usize = 20;

impl Repl {
    /// `/fork [message]`: list the person's messages, or go on in a copy that ends with the
    /// answer to message `number`.
    pub(super) fn fork(&mut self, number: Option<usize>) {
        let asked = self.engine.sessions.asked_messages();
        if asked.is_empty() {
            return self.say_dim("Nothing to fork yet: this chat has no message.");
        }
        if self.engine.sessions.is_only_read() && !self.engine.is_beside() {
            return self.say_dim("This chat is still its own app's. Send a message, and it goes on in a copy here.");
        }
        if self.engine.state_dir().is_none() {
            return self.say_dim("Can't fork: this session is not being saved, so the chat you fork from would be lost.");
        }
        let Some(number) = number else {
            let lk = Look::new(self.out_style());
            return self.pick_out(fork_picker(&asked), &fork_sheet(&asked, self.console.width(), &lk));
        };
        let Some(message) = asked.get(number - 1) else {
            return self.say_dim(&format!("There is no message {number}: this chat has {} (see /fork).", asked.len()));
        };
        if !self.hands_over(&format!("/fork {number}")) {
            self.fork_after(message.end, number, asked.len());
        }
    }

    /// Go on in a copy of the first `end` logged turns, which end with message `number` of `of`.
    fn fork_after(&mut self, end: usize, number: usize, of: usize) {
        let style = self.out_style();
        let from = self.engine.sessions.title().unwrap_or_default();
        let mut taken: Vec<String> = self.engine.resumable().unwrap_or_default().into_iter().map(|e| e.title).collect();
        taken.push(from.clone());
        let name = fork_name(&from, &taken);
        if let Err(e) = self.engine.fork(Some(end), Some(&name)) {
            return self.console.out(&crate::render::problem_block("Not forked", &[e.to_string()], &["You are still in the same chat".to_string()], style));
        }
        self.last_summary = None;
        self.log = SessionLog::resumed(self.engine.sessions.records());
        if number < of {
            self.carry.clear();
            let history = crate::views::resumed_history::history_block(self.engine.sessions.records(), style, crate::tty::terminal_guard::width());
            self.console.out(&history);
            self.console.out("");
        }
        self.console.out(&forked_lines(&name, &from, number, of, self.console.width(), &Look::new(style)));
    }
}

/// What is said once the copy is open: which chat this is, where the other one is, and that the
/// files were not copied.
fn forked_lines(name: &str, from: &str, number: usize, of: usize, width: usize, lk: &Look) -> String {
    let (holds, files) = if number < of {
        (format!("a copy up to message {number} of {of}"), "Your files stay as they are now, with what the later messages changed.")
    } else {
        ("a copy of the whole chat".to_string(), "Your files stay as they are now.")
    };
    let room = width.saturating_sub(2).max(1);
    let mut lines = wrap_to_width(&format!("You are now in \u{201c}{name}\u{201d}, {holds}."), room);
    let from = truncate_to_width(from, 48);
    let rest = format!("The chat you forked, \u{201c}{from}\u{201d}, is unchanged: /resume goes back to it. {files}");
    lines.extend(wrap_to_width(&rest, room).iter().map(|l| lk.faint(l)));
    lines.iter().enumerate().map(|(i, l)| format!("{} {l}", if i == 0 { lk.added("✓") } else { " ".into() })).collect::<Vec<_>>().join("\n")
}

/// The first line of a message, for a row.
fn first_line(message: &AskedMessage) -> String {
    let line = message.text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("(no text)");
    crate::render::clean(line).to_string()
}

/// What a copy up to message `number` of `of` leaves out.
fn leaves_out(number: usize, of: usize) -> String {
    match of - number {
        0 => "copies the whole chat".into(),
        1 => "leaves out the message after it".into(),
        n => format!("leaves out the {n} messages after it"),
    }
}

/// `/fork` to choose from on the full screen: the person's messages, newest first; enter runs
/// `/fork <message>`.
fn fork_picker(asked: &[AskedMessage]) -> Picker {
    let of = asked.len();
    let choices = asked
        .iter()
        .enumerate()
        .rev()
        .map(|(at, message)| {
            let number = at + 1;
            let right = if number == of { "whole chat" } else { "" };
            Choice::new(format!("● message {number}"), first_line(message), false)
                .right(right)
                .runs(format!("/fork {number}"))
                .detail(vec![format!("{}. {STAYS}", capital(&leaves_out(number, of)))])
        })
        .collect();
    Picker { title: "fork".into(), about: Some(ABOUT.into()), choices, enter: "fork".into(), esc: "keep".into(), ..Picker::default() }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// The `FORK` sheet where nothing can be picked: the newest messages by number, and what to type.
fn fork_sheet(asked: &[AskedMessage], width: usize, lk: &Look) -> String {
    let of = asked.len();
    let num_w = of.to_string().len();
    let mut rows = vec![menu_top("fork", "", width, lk)];
    rows.extend([ABOUT, STAYS].iter().flat_map(|text| wrap_to_width(text, width)).map(|line| lk.secondary(&line)));
    for (at, message) in asked.iter().enumerate().rev().take(PRINTED) {
        let whole = if at + 1 == of { lk.faint("  (whole chat)") } else { String::new() };
        let room = width.saturating_sub(crate::render::display_width(&whole));
        rows.push(format!("{}{whole}", truncate_to_width(&format!("  message {:<num_w$}  {}", at + 1, first_line(message)), room)));
    }
    if of > PRINTED {
        rows.push(lk.faint(&format!("  … {} earlier", of - PRINTED)));
    }
    rows.push(keys(&[("/fork <number>", "goes on in a copy up to that message")], width, lk));
    rows.join("\n")
}

#[cfg(test)]
#[path = "fork_cmds_tests.rs"]
mod tests;
