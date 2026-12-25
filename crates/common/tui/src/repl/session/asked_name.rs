//! `/rename` alone: a model names the session from the whole chat. A copy of the session asks it
//! ([`Repl::ask_for_a_name`]), and the session takes the answer ([`Repl::take_asked_name`]).

use kael_turn::application::engine::{AskedName, NewName, NoName};

use crate::console::terminal_ui::Console;
use crate::render::{clean, Notice};
use crate::repl::session::{Io, Repl};

/// Most characters shown of what a model failed with.
const FAILURE_CHARS: usize = 120;

impl Repl {
    /// `/rename` alone. In the terminal the screen has a copy ask, so the session is free at once;
    /// elsewhere the next line waits for the name.
    pub(super) async fn rename_from_chat(&mut self, io: &mut Io<'_>) {
        if self.console.front().is_some() {
            self.rename_asked = true;
            return;
        }
        let mut copy = self.beside();
        let asked = tokio::select! {
            asked = copy.ask_for_a_name() => Some(asked),
            () = io.interrupt.wait() => None,
        };
        self.engine.take_naming_spend(&copy.engine);
        match asked {
            Some(asked) => {
                self.take_asked_name(&copy, asked);
            }
            None => self.console.out(&format!("  {}", self.out_style().dim("Stopped: the name stays as it was."))),
        }
    }

    /// On a copy: ask a model for a name from the whole chat, and say so once one is asked.
    pub async fn ask_for_a_name(&mut self) -> AskedName {
        let console = self.console.clone();
        self.engine.ask_for_a_name(|| say_naming(&console)).await
    }

    /// Say that a name is on its way.
    pub fn say_naming(&self) {
        say_naming(&self.console);
    }

    /// Take the name that `copy` asked for, and say what the session is called now, or why it
    /// keeps its name. `None` when there is none to take.
    pub fn take_asked_name(&mut self, copy: &Self, asked: AskedName) -> Option<NewName> {
        let style = self.out_style();
        let name = match asked {
            AskedName::Written(name) => name,
            AskedName::None(why) => {
                if self.engine.conversation_key() == copy.engine.conversation_key() {
                    say_no_name(&self.console, self.engine.sessions.name(), &why);
                }
                return None;
            }
        };
        let taken = self.engine.take_asked_name(&copy.engine, &name);
        match &taken {
            NewName::Taken { was } => {
                let was = was.as_ref().map(|was| format!(" (it was \u{201c}{}\u{201d})", clean(was))).unwrap_or_default();
                self.console.out(&format!("{} this session is now called \u{201c}{}\u{201d}{}", Notice::Done.paint(style), clean(&name), style.dim(&was)));
            }
            NewName::Same => self.console.out(&format!("  {}", style.dim(&format!("\u{201c}{}\u{201d} still fits this session, so the name stays.", clean(&name))))),
            NewName::NamedMeanwhile | NewName::Elsewhere => {}
        }
        Some(taken)
    }
}

fn say_naming(console: &Console) {
    console.out(&format!("  {}", console.out_style().dim("naming this session from the whole chat\u{2026}")));
}

/// Say why there is no new name for the session, which is called `name`.
pub fn say_no_name(console: &Console, name: Option<&str>, why: &NoName) {
    let why = match why {
        NoName::NothingAnswered => "there is no answer yet to name it from".to_string(),
        NoName::Uncensored => "part of the chat ran on the uncensored model, and no other model is shown that".to_string(),
        NoName::Private(rule) => format!("the privacy rules keep the chat from the models that write names ({}; see /privacy)", clean(rule)),
        NoName::NoModel => "no model that writes names is ready (see /providers)".to_string(),
        NoName::Failed(failure) => {
            let failure = clean(failure).split_whitespace().collect::<Vec<_>>().join(" ");
            let shown: String = failure.chars().take(FAILURE_CHARS).collect();
            let more = if shown.len() < failure.len() { "\u{2026}" } else { "" };
            format!("no model wrote one ({shown}{more})")
        }
    };
    let text = match name {
        Some(name) => format!("The name stays \u{201c}{}\u{201d}: {why}. /rename <name> sets your own.", clean(name)),
        None => format!("This session has no name yet: {why}. /rename <name> sets your own."),
    };
    console.out(&format!("  {}", console.out_style().dim(&text)));
}
