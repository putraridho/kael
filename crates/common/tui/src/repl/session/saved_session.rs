//! Commands on the session itself: `/rename <name>` and `/resume`.

use crate::render::Notice;
use kael_session::domain::saved_session::ResumeError;
use crate::render as uifmt;
use crate::repl::session::own_chats::Offered;
use kael_session::infrastructure::session_import::MAX_FOUND;
use crate::repl::session::Repl;
use crate::views::session_picker as picker;
use crate::views::status_facts as views;
use crate::tty::terminal_guard as terminal;

impl Repl {
    /// `/rename <name>`: call the session what the person says.
    pub(super) fn rename(&mut self, name: &str) {
        let style = self.out_style();
        self.engine.sessions.set_name(Some(name));
        let Some(set) = self.engine.sessions.name().map(String::from) else {
            return self.console.out(&format!("  {}", style.dim("A name needs at least one word.")));
        };
        let saved = (self.engine.sessions.turns() > 0 && !self.engine.sessions.is_only_read()) || self.engine.carries_on_saved();
        let saving = self.engine.save_name();
        self.said_if_failed(saving, "the name");
        let when = if saved || self.engine.is_beside() { "" } else { " (kept with your first message)" };
        self.console.out(&format!("{} this session is now called \u{201c}{set}\u{201d}{}", Notice::Done.paint(style), style.dim(when)));
    }

    /// `/resume [number | words]`: continue one of this folder's saved sessions, or read a chat
    /// that was started in a provider's own app (see [`super::own_chats`]). A terminal
    /// gets the list to pick from (even of one); any other output gets it numbered, and
    /// `/resume 2` takes one. A number, or words matching a single session, take it at once.
    pub(in crate::repl) fn resume(&mut self, query: Option<&str>) {
        let style = self.out_style();
        let offered = match self.offered() {
            Ok(offered) => offered,
            Err(e) => return self.resume_failed(&e),
        };
        let all = &offered.all;
        if all.is_empty() {
            return self.resume_failed(&ResumeError::NotFound);
        }
        let now = self.now();
        if let Some(entry) = query.and_then(|q| all.iter().find(|e| e.path == std::path::Path::new(q))) {
            return self.open_offered(&offered, &entry.path);
        }
        let candidates = match query.map(|q| (q, q.parse::<usize>())) {
            Some((_, Ok(n))) => match n.checked_sub(1).and_then(|i| all.get(i)) {
                Some(one) => vec![one.clone()],
                None => {
                    let text = format!("There is no session {n}; there are {}.", all.len());
                    return self.console.out(&format!("  {}", style.dim(&text)));
                }
            },
            Some((words, Err(_))) => {
                let found: Vec<_> = all.iter().filter(|e| picker::matches(e, words)).cloned().collect();
                if found.is_empty() {
                    let looked = if offered.is_cut() { format!(" Kael looks at the newest {MAX_FOUND} of each app.") } else { String::new() };
                    return self.console.out(&format!("  {}", style.dim(&format!("No chat of this folder matches \"{words}\".{looked}"))));
                }
                found
            }
            None => all.clone(),
        };
        let chosen = if candidates.len() == 1 && query.is_some() {
            Some(0)
        } else if self.console.full_screen() {
            return self.resume_in_view(&offered, candidates, now);
        } else if self.paging && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            self.console.with_terminal(|| picker::run(candidates.clone(), now, style, terminal::rows(), terminal::width()))
        } else {
            let numbers = candidates.iter().filter_map(|c| all.iter().position(|e| e.path == c.path)).map(|at| at + 1);
            let mut lines = picker::numbered(numbers.zip(&candidates), now, terminal::width(), style);
            lines.push(style.dim("  Resume one with /resume <number>, or narrow the list with /resume <words>."));
            self.console.out(&lines.join("\n"));
            return;
        };
        let Some(entry) = chosen.and_then(|i| candidates.get(i)) else {
            return self.console.out(&format!("  {}", style.dim("Resume cancelled.")));
        };
        self.open_offered(&offered, &entry.path);
    }

    /// Open one of `offered`: go on with a session, or read a chat of an app's own.
    fn open_offered(&mut self, offered: &Offered, path: &std::path::Path) {
        match offered.own(path) {
            Some(chat) => self.read_own_chat(chat),
            None => self.resume_path(path),
        }
    }

    /// The full-screen list with a preview of each session; the pins, tags and archives made
    /// there are saved whatever was chosen.
    fn resume_in_view(&mut self, offered: &Offered, candidates: Vec<kael_session::domain::saved_session::SessionEntry>, now: u64) {
        use kael_session::application::ports::SessionStore;
        use kael_session::infrastructure::session_file::DbSessions;
        let style = self.out_style();
        let state = self.engine.state_dir().map(std::path::Path::to_path_buf);
        let store = state.as_deref().map(|s| DbSessions.load_marks(s)).unwrap_or_default();
        let pinned = candidates.iter().filter(|e| store.is_pinned(&e.path)).map(|e| e.path.clone()).collect();
        let tags = candidates.iter().map(|e| (e.path.clone(), store.get(&e.path).tags)).filter(|(_, t)| !t.is_empty()).collect();
        let dir = self.engine.dir().to_path_buf();
        let own: std::collections::HashMap<_, _> = candidates.iter().filter_map(|e| offered.own(&e.path)).map(|chat| (chat.path.clone(), chat.source)).collect();
        let previews: crate::views::resume_view::Previews = Box::new(move |path| match own.get(path) {
            Some(app) => kael_session::infrastructure::session_import::last_turns(*app, path),
            None => DbSessions.load_path(&dir, path).map(|s| s.sessions.records().to_vec()).unwrap_or_default(),
        });
        let view = crate::views::resume_view::ResumeView::new(candidates, now, picker::page_for(terminal::rows()), (pinned, tags), previews);
        let out = self.console.view(view).unwrap_or_default();
        if let Some(state) = &state {
            for (path, mark) in &out.marks {
                if let Err(e) = kael_session::application::session_library::marks::mark(&DbSessions, state, path, mark) {
                    self.console.out(&format!("  {}", style.dim(&format!("could not save a mark: {e}"))));
                }
            }
        }
        match out.chosen {
            Some(path) => self.open_offered(offered, &path),
            None => self.console.out(&format!("  {}", style.dim("Resume cancelled."))),
        }
    }

    /// Continue the saved session at `path`.
    fn resume_path(&mut self, path: &std::path::Path) {
        if self.hands_over(&format!("/resume {}", path.display())) {
            return;
        }
        let style = self.out_style();
        match self.engine.resume_from(path) {
            Ok(info) => {
                self.last_summary = None;
                self.log = kael_session::domain::session_log::SessionLog::resumed(self.engine.sessions.records());
                self.carry.clear();
                let history = crate::views::resumed_history::history_block(self.engine.sessions.records(), style, terminal::width());
                if !history.is_empty() {
                    self.console.out(&history);
                }
                self.console.out(&views::startup::resumed_line(&info, self.now(), style));
                self.back_in_chat_mode();
            }
            Err(e) => self.resume_failed(&e),
        }
    }

    /// The conversation just resumed goes on in the mode it was left in, held to the repo's
    /// limit, unless `--mode` set this session's. The mode before it is kept for the next one.
    pub fn back_in_chat_mode(&mut self) {
        if self.mode_by_flag {
            return self.engine.leave_saved_mode();
        }
        let before = self.mode_before_chat.unwrap_or(self.engine.mode());
        let Some(left_in) = self.engine.chat_mode() else { return self.leave_chat_mode() };
        if self.move_to(left_in, "where you left this conversation") {
            self.mode_before_chat = Some(before);
        }
    }

    /// `mode` was picked for this conversation in another program that has it open: it counts here
    /// too, unless it lets the AI do more unasked. That takes a pick in this terminal, so `/new` stays
    /// in it as well.
    pub(crate) fn take_over_mode(&mut self, mode: kael_approval::domain::mode::Mode) {
        let now = self.engine.persons_mode();
        let mode = if mode.asks_as_much_as(now) { self.within_team_limit(mode) } else { now };
        if mode == now {
            return;
        }
        self.engine.take_over_mode(mode);
        self.say_moved(mode, "now in", "picked for this conversation in another window");
    }

    /// Another conversation: back to the mode from before one was reopened in its own.
    pub(in crate::repl) fn leave_chat_mode(&mut self) {
        if let Some(before) = self.mode_before_chat.take() {
            self.move_to(before, "as before that conversation");
        }
    }

    /// Go to `mode` without the person picking it, and say so. `false`: this is the one already.
    fn move_to(&mut self, mode: kael_approval::domain::mode::Mode, why: &str) -> bool {
        let now = self.engine.mode();
        let mode = if mode == now { now } else { self.within_team_limit(mode) };
        self.engine.set_mode(mode);
        if mode == now {
            return false;
        }
        self.say_moved(mode, "back in", why);
        true
    }

    fn say_moved(&self, mode: kael_approval::domain::mode::Mode, lead: &str, why: &str) {
        let style = self.out_style();
        self.console.out(&format!("  {}", style.dim(&format!("{lead} {mode} mode, {why} (Shift+Tab or /mode changes it)"))));
    }

    pub fn resume_failed(&self, e: &ResumeError) {
        let style = self.out_style();
        match e {
            ResumeError::NotFound | ResumeError::Disabled => {
                self.console.out(&format!("  {}", style.dim(&format!("Nothing to resume: {e}"))));
            }
            _ => {
                let steps = ["Start fresh with `/new`".to_string()];
                self.console.out(&uifmt::problem_block("The saved session can't be read", &[e.to_string()], &steps, style));
            }
        }
    }
}
