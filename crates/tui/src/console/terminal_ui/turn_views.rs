//! The views a turn's session laid out when the turn started (`/status`, `/cost`, `/model`, …;
//! see [`crate::command::while_working::TURN_VIEWS`]), so the screen shows them at once while the
//! turn holds the session. The session lays each one out as it always does; the console keeps
//! what it would have shown instead of showing it.

use super::*;
use crate::command::Command;

/// One thing a command showed: a line, a sheet, or a picker with its printed sheet.
#[derive(Debug, Clone)]
pub enum Shown {
    Print(String),
    Sheet(String),
    Pick(Box<crate::render::picker::Picker>, String),
}

impl Shown {
    /// Command output as [`crate::repl::session::Repl::page_out`] shows it: a sheet when it
    /// opens under a sheet's rule, else lines followed by a blank one.
    pub fn page(text: &str) -> Vec<Self> {
        if crate::render::sheet::opens_sheet(text) {
            vec![Self::Sheet(text.strip_suffix('\n').unwrap_or(text).to_string())]
        } else {
            vec![Self::Print(text.strip_suffix('\n').unwrap_or(text).to_string()), Self::Print(String::new())]
        }
    }

    /// What the front is told to show it.
    pub fn message(self) -> FrontMsg {
        match self {
            Self::Print(text) => FrontMsg::Print(text),
            Self::Sheet(text) => FrontMsg::Sheet(text),
            Self::Pick(picker, text) => FrontMsg::Pick { picker, text },
        }
    }
}

/// What commands showed on one thread while it was being kept, and the views kept for the
/// running turn.
#[derive(Default)]
pub(super) struct Kept {
    capture: Option<(std::thread::ThreadId, Vec<Shown>)>,
    views: Vec<(Command, Vec<Shown>)>,
}

impl Inner {
    /// Whether what this thread shows is being kept for a view instead of shown.
    pub(super) fn keeps(&self) -> bool {
        self.kept.capture.as_ref().is_some_and(|(thread, _)| *thread == std::thread::current().id())
    }

    /// Keep `shown` for the view being laid out (see [`Inner::keeps`]).
    pub(super) fn keep(&mut self, shown: Shown) {
        if let Some((_, kept)) = self.kept.capture.as_mut() {
            kept.push(shown);
        }
    }
}

impl Console {
    /// Show what a command shows: a line, a sheet, or a picker (its sheet without a front).
    pub fn show(&self, shown: Shown) {
        match shown {
            Shown::Print(text) => self.out(&text),
            Shown::Sheet(text) => self.sheet(&text),
            Shown::Pick(picker, text) => {
                if !self.pick(*picker, &text) {
                    self.sheet(&text);
                }
            }
        }
    }

    /// Lay out `commands` with `show` (the session running each one) and keep what they show,
    /// for the turn about to start, instead of showing it. Output from other threads meanwhile
    /// is shown as usual.
    pub fn keep_turn_views(&self, commands: &[Command], mut show: impl FnMut(&Command)) {
        let mut views = Vec::with_capacity(commands.len());
        for cmd in commands {
            self.lock().kept.capture = Some((std::thread::current().id(), Vec::new()));
            show(cmd);
            let shown = self.lock().kept.capture.take().map(|(_, shown)| shown).unwrap_or_default();
            views.push((cmd.clone(), shown));
        }
        self.lock().kept.views = views;
    }

    /// What `cmd` showed when the running turn started; `None` when it was not laid out.
    pub fn turn_view(&self, cmd: &Command) -> Option<Vec<Shown>> {
        self.lock().kept.views.iter().find(|(c, _)| c == cmd).map(|(_, shown)| shown.clone())
    }

    /// The turn is over: its views are out of date.
    pub fn drop_turn_views(&self) {
        self.lock().kept.views.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console() -> Console {
        let cfg = ConsoleConfig { out_style: Style::off(), err_style: Style::off(), width: 80, live: false, project: PathBuf::from("/p"), stream_answers: false };
        Console::new(Box::new(std::io::sink()), Box::new(std::io::sink()), cfg)
    }

    #[test]
    fn views_are_kept_for_the_turn_instead_of_shown_and_dropped_after_it() {
        let (front, mut rx) = Front::channel();
        let c = console().with_front(front);
        c.keep_turn_views(&[Command::Status, Command::Cost], |cmd| match cmd {
            Command::Status => c.sheet("STATUS"),
            _ => c.out("cost line"),
        });
        assert!(rx.try_recv().is_err(), "nothing was shown while the views were laid out");
        assert!(matches!(c.turn_view(&Command::Status).as_deref(), Some([Shown::Sheet(t)]) if t == "STATUS"));
        assert!(matches!(c.turn_view(&Command::Cost).as_deref(), Some([Shown::Print(t)]) if t == "cost line"));
        assert!(c.turn_view(&Command::Why).is_none());
        c.out("after");
        assert!(matches!(rx.try_recv(), Ok(FrontMsg::Print(t)) if t == "after"));
        c.drop_turn_views();
        assert!(c.turn_view(&Command::Status).is_none());
    }

    #[test]
    fn another_thread_still_shows_what_it_prints_while_views_are_laid_out() {
        let (front, mut rx) = Front::channel();
        let c = console().with_front(front);
        c.keep_turn_views(&[Command::Status], |_| {
            let other = c.clone();
            std::thread::spawn(move || other.out("from elsewhere")).join().unwrap();
            c.out("status");
        });
        assert!(matches!(rx.try_recv(), Ok(FrontMsg::Print(t)) if t == "from elsewhere"));
        assert!(matches!(c.turn_view(&Command::Status).as_deref(), Some([Shown::Print(t)]) if t == "status"));
    }
}
