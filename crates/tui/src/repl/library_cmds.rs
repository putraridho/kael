//! `/sessions`: the library of saved sessions (search, marks, export, import, disk). The
//! rules live in [`kael_session::application::session_library`] and [`kael_session::infrastructure::session_import`]; this maps them onto
//! the screen.

use std::path::{Path, PathBuf};

use crate::repl::session_cmds::resolve;
use crate::repl::session::Repl;
use kael_session::infrastructure::session_file::{self, DbSessions};
use crate::repl::library_command::SessionsCmd;
use kael_session::infrastructure::session_import as sessionimport;
use kael_session::infrastructure::session_import::Found;
use kael_session::application::session_library as sessionlib;
use kael_session::application::session_library::marks::{self, Mark};
use kael_session::application::session_library::query::Query;
use kael_session::application::session_library::search as lsearch;
use kael_session::application::session_library::transfer;
use kael_session::application::session_library::upkeep::{self, human_bytes};
use kael_shared::domain::utc::utc_stamp;
use kael_shared::infrastructure::system_host::SystemHost;
use crate::views::status_facts::startup::human_ago;
use crate::render::look::{dashed, menu_top, Look};
use crate::render::truncate_to_width;

/// Most results printed at once; the rest are reachable by narrowing the search.
const SHOWN: usize = 15;

/// What `/sessions` remembers between commands: the files of the last listing, so that
/// `/sessions pin 2` means the second one shown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LibraryState {
    listing: Vec<PathBuf>,
}

impl Repl {
    pub(super) fn sessions(&mut self, cmd: SessionsCmd) {
        let lk = Look::new(self.out_style());
        let Some(state) = self.engine.state_dir().map(Path::to_path_buf) else {
            return self.console.out(&format!("  {}", lk.faint("Saving sessions is switched off, so there is no library.")));
        };
        let moved = upkeep::migrate_legacy(&DbSessions, &SystemHost, &state);
        if moved > 0 {
            self.console.out(&format!("  {}", lk.faint(&format!("Moved {moved} session(s) saved by an older version into their project folders."))));
        }
        match cmd {
            SessionsCmd::Find(query) => self.find_sessions(&state, &query),
            SessionsCmd::Mark { n, mark } => self.mark_session(&state, n, &mark),
            SessionsCmd::Export { n, file } => self.export_session(&state, n, file.as_deref()),
            SessionsCmd::ImportFile(file) => self.import_file(&state, &file),
            SessionsCmd::ImportHistory { source, pick } => self.import_history(&state, source, pick),
            SessionsCmd::Disk => self.disk(&state),
            SessionsCmd::Clean { days } => {
                let (n, bytes) = upkeep::clean(&DbSessions, &state, days, self.now());
                let text = format!("removed {n} session file(s) older than {days} days or unreadable, freeing {}; pinned sessions are never removed", human_bytes(bytes));
                self.console.out(&format!("{} {text}", lk.ink("✓")));
            }
        }
    }

    fn find_sessions(&mut self, state: &Path, query: &Query) {
        let (style, lk, width) = (self.out_style(), Look::new(self.out_style()), self.console.width());
        let now = self.now();
        let hits = lsearch::search(sessionlib::scan_all(&DbSessions, state), query, now);
        self.library.listing = hits.iter().map(|h| h.entry.path.clone()).collect();
        if hits.is_empty() {
            return self.console.out(&format!("  {}", lk.faint("No saved session matches. Filters: provider: tag: file: since: project: pinned archived all.")));
        }
        let shown = &hits[..hits.len().min(SHOWN)];
        let mut lines = vec![menu_top("sessions", &format!("{} found", hits.len()), width, &lk)];
        lines.extend(crate::views::session_hits::render_hits(shown, &query.words, now, &session_file::project_key(self.engine.dir()), style));
        if hits.len() > SHOWN {
            lines.push(lk.faint(&format!("  ... and {} more: narrow with words or filters", hits.len() - SHOWN)));
        }
        lines.push(dashed(width, &lk));
        lines.push(truncate_to_width(&lk.faint("/sessions pin|archive|tag <n> ... · /sessions export <n> · /resume continues one of this folder's"), width));
        self.page_out(&lines.iter().map(|l| truncate_to_width(l, width)).collect::<Vec<_>>().join("\n"));
    }

    /// The path of session `n` of the last listing.
    fn listed(&self, n: usize) -> Result<PathBuf, String> {
        self.library.listing.get(n - 1).cloned().ok_or_else(|| {
            if self.library.listing.is_empty() {
                "List sessions first with /sessions; the numbers refer to that list.".to_string()
            } else {
                format!("There is no session {n}; the last list had {}.", self.library.listing.len())
            }
        })
    }

    fn mark_session(&mut self, state: &Path, n: usize, mark: &Mark) {
        let lk = Look::new(self.out_style());
        let result = self.listed(n).and_then(|path| marks::mark(&DbSessions, state, &path, mark).map_err(|e| format!("could not save the mark: {e}")));
        let done = match mark {
            Mark::Pin(true) => format!("pinned session {n}: it stays at the top and is never deleted"),
            Mark::Pin(false) => format!("unpinned session {n}"),
            Mark::Archive(true) => format!("archived session {n}: /resume no longer lists it (find it with /sessions archived)"),
            Mark::Archive(false) => format!("session {n} is back in /resume"),
            Mark::Tag(t) => format!("tagged session {n} #{t}"),
            Mark::Untag(t) => format!("removed #{t} from session {n}"),
        };
        match result {
            Ok(()) => self.console.out(&format!("{} {done}", lk.ink("✓"))),
            Err(e) => self.console.out(&format!("{} {e}", lk.alert("✗"))),
        }
    }

    fn export_session(&mut self, state: &Path, n: usize, file: Option<&str>) {
        let lk = Look::new(self.out_style());
        let path = match self.listed(n) {
            Ok(p) => p,
            Err(e) => return self.console.out(&format!("{} {e}", lk.alert("✗"))),
        };
        let Some(entry) = sessionlib::scan_all(&DbSessions, state).into_iter().find(|e| e.path == path) else {
            return self.console.out(&format!("{} that session is gone from disk", lk.alert("✗")));
        };
        let dest = match file {
            Some(f) => resolve(f, self.engine.dir(), self.home.as_deref()),
            None => self.engine.dir().join(format!("kael-session-{}.json", utc_stamp(self.now()).1)),
        };
        match transfer::export_to(&DbSessions, &SystemHost, &entry, &dest) {
            Ok(()) => self.console.out(&format!("{} exported \u{201c}{}\u{201d} to {} {}", lk.ink("✓"), entry.title(), dest.display(), lk.faint("· /sessions import <file> reads it back"))),
            Err(e) => self.console.out(&format!("{} not exported: {e}", lk.alert("✗"))),
        }
    }

    fn import_file(&mut self, state: &Path, file: &str) {
        let lk = Look::new(self.out_style());
        let source = resolve(file, self.engine.dir(), self.home.as_deref());
        match transfer::import_file(&DbSessions, &SystemHost, state, self.engine.dir(), &source, self.now()) {
            Ok(_) => self.console.out(&format!("{} imported into this folder: /resume lists it", lk.ink("✓"))),
            Err(e) => self.console.out(&format!("{} not imported: {e}", lk.alert("✗"))),
        }
    }

    fn import_history(&mut self, state: &Path, source: sessionimport::Source, pick: Option<usize>) {
        let (lk, width) = (Look::new(self.out_style()), self.console.width());
        let Some(home) = self.home.as_deref().map(Path::new) else {
            return self.console.out(&format!("{} cannot find your home folder", lk.alert("✗")));
        };
        let found: Vec<Found> = sessionimport::discover(home, self.engine.dir()).into_iter().filter(|f| f.source == source).collect();
        if found.is_empty() {
            return self.console.out(&format!("  {}", lk.faint(&format!("No {} history for this folder.", source.label()))));
        }
        let now = self.now();
        let Some(n) = pick else {
            let mut lines = vec![menu_top(&format!("{} history", source.label()), &format!("{} in this folder", found.len()), width, &lk)];
            for (i, f) in found.iter().enumerate() {
                let title = sessionimport::load(f).ok().and_then(|t| t.first().map(|t| t.prompt.split_whitespace().collect::<Vec<_>>().join(" "))).unwrap_or_default();
                let title: String = title.chars().take(70).collect();
                lines.push(format!("{} {}", lk.faint(&format!("{:>3}.", i + 1)), lk.secondary(&title)));
                lines.push(format!("     {}", lk.faint(&human_ago(now.saturating_sub(f.modified_ms)))));
            }
            lines.push(dashed(width, &lk));
            lines.push(format!("{} {}", lk.faint("import one with"), lk.ink("/sessions import <claude|codex> <n>")));
            return self.page_out(&lines.iter().map(|l| truncate_to_width(l, width)).collect::<Vec<_>>().join("\n"));
        };
        let Some(chosen) = found.get(n - 1) else {
            return self.console.out(&format!("  {}", lk.faint(&format!("There is no history {n}; there are {}.", found.len()))));
        };
        let result = sessionimport::load(chosen)
            .map_err(|e| e.to_string())
            .and_then(|turns| {
                let count = turns.len();
                let saved = sessionimport::to_saved(turns, self.engine.dir(), chosen.modified_ms);
                transfer::adopt(&DbSessions, &SystemHost, state, self.engine.dir(), saved, now).map(|_| count).map_err(|e| e.to_string())
            });
        match result {
            Ok(count) => self.console.out(&format!("{} imported {count} turns from {}: /resume continues it on any provider", lk.ink("✓"), source.label())),
            Err(e) => self.console.out(&format!("{} not imported: {e}", lk.alert("✗"))),
        }
    }

    fn disk(&mut self, state: &Path) {
        let (lk, width) = (Look::new(self.out_style()), self.console.width());
        let usage = upkeep::disk_use(&sessionlib::scan_all(&DbSessions, state));
        let mut lines = vec![
            menu_top("saved sessions", &format!("{} on disk", human_bytes(usage.bytes)), width, &lk),
            lk.secondary(&format!("  {} sessions, {} on disk ({} pinned, {} archived)", usage.sessions, human_bytes(usage.bytes), usage.pinned, usage.archived)),
        ];
        for (project, n, bytes) in usage.by_project.iter().take(8) {
            lines.push(format!("  {}  {}  {}", lk.secondary(&format!("{:>9}", human_bytes(*bytes))), lk.faint(&format!("{n:>3}")), lk.ink(&lsearch::project_name(project))));
        }
        lines.push(dashed(width, &lk));
        lines.push(format!("{} {}", lk.ink("/sessions clean [days]"), lk.faint("removes older, unpinned sessions.")));
        self.page_out(&lines.iter().map(|l| truncate_to_width(l, width)).collect::<Vec<_>>().join("\n"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_session::domain::saved_session::SavedSession;
    use kael_providers::domain::availability::{Availability, State};
    use kael_backend::ProviderId;
    use kael_testkit::capture::Buf;
    use crate::console::terminal_ui::{Console, ConsoleConfig};
    use kael_session::domain::session::Sessions;
    use kael_session::domain::turn_record::TurnRecord;
    use kael_providers::application::provider_registry::Runtime;
    use kael_judgment::application::judge::Router;
    use kael_turn::application::engine::Engine;
    use kael_judgment::infrastructure::typesafe_http::TypeSafe;
    use crate::render::Style;

    struct Rig {
        repl: Repl,
        out: Buf,
        state: PathBuf,
        project: PathBuf,
    }

    fn rig(name: &str) -> Rig {
        let root = std::env::temp_dir().join(format!("jev-libcmd-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (state, project) = (root.join("state"), root.join("project"));
        std::fs::create_dir_all(&project).unwrap();
        let avail = vec![Availability { provider: ProviderId::Claude, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true }];
        let engine = Engine::new(Runtime::for_tests(avail), Router::new(TypeSafe::with_url("k", "http://127.0.0.1:1"), 1.0), project.clone(), kael_turn::infrastructure::engine_adapters::real())
            .with_turn_log(None)
            .with_persistence(Some(state.clone()));
        let out = Buf::default();
        let cfg = ConsoleConfig { out_style: Style::off(), err_style: Style::off(), width: 80, live: false, project: project.clone(), stream_answers: true };
        let console = Console::new(Box::new(out.clone()), Box::new(Buf::default()), cfg);
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        Rig { repl: Repl::new(engine, console, Some(home.to_string_lossy().into_owned()), false), out, state, project }
    }

    fn save(r: &Rig, prompt: &str, reply: &str) {
        let mut sessions = Sessions::new();
        sessions.record(TurnRecord { prompt: prompt.into(), provider: ProviderId::Codex, model: "m".into(), reply: reply.into(), tools: vec![], ok: true, shown: Default::default() });
        let now = kael_shared::infrastructure::jsonl_log::now_ms();
        let saved = SavedSession { project: session_file::project_key(&r.project), saved_ms: now, sessions, current: None, mode: None };
        let path = session_file::new_session_file(&r.state, &r.project, now + prompt.len() as u64);
        session_file::save(&r.state, &path, &saved, None).unwrap();
    }

    fn run(r: &mut Rig, line: &str) -> String {
        r.out.clear();
        match crate::command::parse(line) {
            crate::command::Command::Sessions(cmd) => r.repl.sessions(cmd),
            other => panic!("{line} parsed as {other:?}"),
        }
        r.out.text()
    }

    #[test]
    fn list_search_pin_tag_archive_and_resume_list_agree() {
        let mut r = rig("flow");
        save(&r, "fix the lexer", "done");
        save(&r, "write the docs", "written");
        let all = run(&mut r, "/sessions");
        assert!(all.contains("━━ SESSIONS ─") && all.contains(" 2 found") && all.contains("fix the lexer") && all.contains("write the docs"), "{all}");
        let found = run(&mut r, "/sessions docs");
        assert!(found.contains(" 1 found") && found.contains("write the docs") && !found.contains("lexer"), "{found}");
        assert!(run(&mut r, "/sessions pin 1").contains("pinned session 1"));
        assert!(run(&mut r, "/sessions tag 1 docs").contains("tagged session 1 #docs"));
        let tagged = run(&mut r, "/sessions tag:docs");
        assert!(tagged.contains("★") && tagged.contains("#docs"), "{tagged}");
        run(&mut r, "/sessions");
        run(&mut r, "/sessions archive 1");
        assert_eq!(r.repl.engine.resumable().unwrap().len(), 1, "archived leaves /resume");
        assert!(run(&mut r, "/sessions archived").contains("archived"));
        assert!(run(&mut r, "/sessions pin 9").contains("There is no session 9"));
    }

    #[test]
    fn a_bare_resume_shows_even_one_session_and_a_resumed_one_can_be_exported() {
        let mut r = rig("resume-one");
        save(&r, "fix the lexer", "the lexer is fixed");
        r.out.clear();
        r.repl.resume(None);
        let listed = r.out.text();
        assert!(listed.contains("fix the lexer") && listed.contains("/resume <number>") && !listed.contains("resumed"), "a bare /resume must not switch at once: {listed}");
        assert!(r.repl.log().is_empty());
        r.out.clear();
        r.repl.resume(Some("1"));
        assert!(r.out.text().contains("resumed 1 turn"), "{}", r.out.text());
        assert_eq!(r.repl.log().last_answer(), Some("the lexer is fixed"), "/copy sees the resumed answer");
        r.out.clear();
        r.repl.export(Some("resumed.md"));
        assert!(r.out.text().contains("saved 1 turn"), "{}", r.out.text());
        let md = std::fs::read_to_string(r.project.join("resumed.md")).unwrap();
        assert!(md.contains("> fix the lexer") && md.contains("the lexer is fixed"), "{md}");
    }

    #[test]
    fn numbers_need_a_listing_first() {
        let mut r = rig("nolist");
        assert!(run(&mut r, "/sessions pin 1").contains("List sessions first"));
        assert!(run(&mut r, "/sessions xyzzy").contains("No saved session matches"));
    }

    #[test]
    fn export_then_import_and_disk_and_clean() {
        let mut r = rig("portable");
        save(&r, "port me", "ok");
        run(&mut r, "/sessions");
        let exported = run(&mut r, "/sessions export 1 out.json");
        assert!(exported.contains("exported") && r.project.join("out.json").is_file(), "{exported}");
        assert!(run(&mut r, "/sessions export 1 out.json").contains("not exported"));
        assert!(run(&mut r, "/sessions import out.json").contains("imported"));
        assert_eq!(r.repl.engine.resumable().unwrap().len(), 2);
        assert!(run(&mut r, "/sessions disk").contains("2 sessions"));
        assert!(run(&mut r, "/sessions clean 365").contains("removed 0"));
    }

    #[test]
    fn history_import_lists_then_imports_from_claude_code() {
        let mut r = rig("history");
        let home = PathBuf::from(r.repl.home.clone().unwrap());
        assert!(run(&mut r, "/sessions import claude").contains("No Claude Code history"));
        let dir = sessionimport::claude_project_dir(&home, &r.project);
        std::fs::create_dir_all(&dir).unwrap();
        let line = |t: &str, body: &str| format!("{{\"type\":\"{t}\",\"message\":{body}}}\n");
        let text = line("user", "{\"role\":\"user\",\"content\":\"explain the build\"}") + &line("assistant", "{\"content\":[{\"type\":\"text\",\"text\":\"It uses cargo.\"}]}");
        std::fs::write(dir.join("one.jsonl"), text).unwrap();
        let listed = run(&mut r, "/sessions import claude");
        assert!(listed.contains("explain the build"), "{listed}");
        assert!(run(&mut r, "/sessions import claude 1").contains("imported 1 turns"));
        let resumable = r.repl.engine.resumable().unwrap();
        assert_eq!(resumable[0].title, "explain the build");
        assert!(run(&mut r, "/sessions import claude 5").contains("There is no history 5"));
    }
}
