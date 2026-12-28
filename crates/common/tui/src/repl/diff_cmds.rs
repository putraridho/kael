//! `/diff` (last turn, one earlier turn, or everything; per-hunk review; patch export)
//! and `/rewind`. The wording and layout come from [`crate::render`], the git work from [`kael_changes::application::diff_command`].

use crate::repl::session::pager::page;
use crate::repl::session::{Io, Repl};
use kael_changes::application::ports::WorkingTree;
use kael_changes::infrastructure::git_tree::GitWorkingTree;
use kael_changes::domain::undo_report::UndoError;
use kael_changes::application::diff_command as diffcmd;
use super::diff_args::{self, DiffArgs};
use kael_changes::domain::diff_parse as diffparse;
use kael_changes::domain::change_set::ChangeSummary;
use kael_changes::domain::diff_parse::FileDiff;
use crate::tty::terminal_guard as terminal;
use crate::render as uifmt;
use crate::render::diffview::{render_changes, ChangesView};
use crate::render::look::{keys, menu_top, Look};
use crate::render::{DiffOpts, Fold};
use crate::views::status_facts as views;

impl Repl {
    pub(super) fn say_dim(&self, text: &str) {
        self.console.out(&format!("  {}", Look::new(self.out_style()).faint(text)));
    }

    /// `/diff [options] [file]`. `running`: the newest changes are those of the turn that runs now.
    pub(super) fn diff(&mut self, rest: Option<&str>, running: bool, io: &mut Io<'_>) {
        let style = self.out_style();
        let args = match diff_args::parse_args(rest.unwrap_or("")) {
            Ok(a) => a,
            Err(e) => return self.console.out(&crate::render::notice(crate::render::Notice::Failed, &e.to_string(), style)),
        };
        if args.list {
            return self.page_out(&diff_args::checkpoint_list(self.engine.change_history(), self.console.width(), style));
        }
        let summary = match diffcmd::summary_for(args.scope, self.engine.last_changes(), self.engine.change_history()) {
            Ok(s) => s,
            Err(why) => return self.say_dim(&format!("No changes to show: {why}.")),
        };
        let text = GitWorkingTree.diff_text(self.engine.dir(), &summary, args.path.as_deref()).unwrap_or_default();
        let files = diffparse::parse(&text);
        if files.is_empty() {
            return match &args.path {
                Some(p) => self.say_dim(&format!("No changes to show for {p}: it was not touched (or this folder is not a git repository).")),
                None => self.say_dim("No differences to show."),
            };
        }
        if let Some(dest) = &args.export {
            return match diffcmd::export_patch(self.engine.dir(), &files, dest) {
                Ok(p) => self.console.out(&format!("{} patch written to {} (apply it with `git apply`)", Look::new(style).added("✓"), p.display())),
                Err(e) => self.console.out(&uifmt::problem_block("Patch not written", &[e], &[], style)),
            };
        }
        let opts = self.diff_opts(&args);
        if args.review {
            if self.hands_over(&format!("/diff {}", rest.unwrap_or_default())) {
                return;
            }
            let turns = self.engine.change_history().len();
            let newest_only = match args.scope {
                diffcmd::Scope::Last => true,
                diffcmd::Scope::Turn(n) => n == turns,
                diffcmd::Scope::All => turns <= 1,
            };
            return self.review_hunks(&files, &opts, newest_only, io);
        }
        let scope = match args.scope {
            diffcmd::Scope::Last if running => "this turn so far".to_string(),
            diffcmd::Scope::Last => "last turn".to_string(),
            diffcmd::Scope::Turn(n) => format!("turn {n}"),
            diffcmd::Scope::All => "this session".to_string(),
        };
        let history = self.engine.change_history();
        let turns = if args.scope == diffcmd::Scope::All && history.len() > 1 { diff_args::turn_rows(history) } else { Vec::new() };
        if self.console.full_screen() {
            let viewer = crate::views::diff_viewer::DiffViewer::new(&scope, files, turns, opts.layout);
            self.console.view(viewer);
            return;
        }
        let view = ChangesView { scope: &scope, files: &files, turns: &turns };
        let rendered = render_changes(&view, &opts, style);
        if self.paging && views::pager::should_page(&rendered, terminal::rows(), true) && self.console.with_terminal(|| page(&rendered)) {
            return;
        }
        self.console.out(&rendered);
        self.console.out("");
    }

    fn diff_opts(&self, args: &DiffArgs) -> DiffOpts {
        let mut opts = DiffOpts::new(self.console.width());
        opts.layout = args.layout;
        opts.fold = args.fold.unwrap_or(Fold::After(uifmt::FOLD_AFTER));
        opts
    }

    /// Show each hunk and ask whether to keep it; a "yes" to reverting takes it back out
    /// of the file, leaving the other hunks (per-hunk undo).
    fn review_hunks(&mut self, files: &[FileDiff], opts: &DiffOpts, newest_only: bool, io: &mut Io<'_>) {
        let style = self.out_style();
        let Some(confirm) = io.confirm.as_mut() else {
            self.console.out(&format!("{} Review needs a terminal to ask in. Run /diff --review in an interactive session.", crate::render::Notice::NeedsYou.paint(style)));
            return;
        };
        let opts = DiffOpts { fold: Fold::Open, ..*opts };
        let (mut kept, mut reverted) = (0, 0);
        for file in files {
            for index in 0..file.hunks.len() {
                let Some(view) = uifmt::render_hunk(file, index, &opts, style) else { continue };
                self.console.out(&view);
                if !confirm.confirm("Revert this hunk? [y/N] ") {
                    kept += 1;
                    continue;
                }
                match diffcmd::revert_hunk(&GitWorkingTree, self.engine.dir(), file, index) {
                    Ok(()) => {
                        reverted += 1;
                        self.console.out(&format!("{} hunk reverted", Look::new(style).added("✓")));
                    }
                    Err(e) => {
                        kept += 1;
                        self.console.out(&uifmt::problem_block("Hunk not reverted", &[e], &[], style));
                    }
                }
            }
        }
        self.console.out(&format!("{} review done: {kept} kept, {reverted} reverted", Look::new(style).added("✓")));
        if reverted > 0 {
            let adopted = self.engine.adopt_working_tree();
            if !adopted || !newest_only {
                self.say_dim("A file you reverted hunks of no longer matches how an earlier turn left it, so /undo and /rewind may refuse it.");
            }
        }
    }

    /// `/rewind [turn]`: list the turns, or undo every turn from `turn` on.
    pub(super) fn rewind(&mut self, turn: Option<usize>, io: &mut Io<'_>) {
        self.take_in_followed();
        let style = self.out_style();
        let history = self.engine.change_history();
        let width = self.console.width();
        let lk = Look::new(style);
        let Some(number) = turn else {
            if let Some(app) = self.engine.sessions.reads_from().filter(|_| history.is_empty()) {
                return self.say_dim(&format!("Kael can't take back what this chat did in {app}. /rewind is for the turns you run from here."));
            }
            if history.is_empty() {
                return self.page_out(&diff_args::checkpoint_list(history, width, style));
            }
            let sheet = rewind_sheet(history, None, None, &[("/rewind <number>", "puts the files back to before that turn")], width, &lk);
            return self.pick_out(rewind_picker(history, &lk), &sheet);
        };
        if number > history.len() {
            return self.say_dim(&format!("There is no turn {number}: this session has {} turn(s) that changed files (see /rewind).", history.len()));
        }
        if self.hands_over(&format!("/rewind {number}")) {
            return;
        }
        let files = rewound_files(history, number);
        let consequence = format!("Would undo {}", undoes(history, number));
        self.console.out(&rewind_sheet(history, Some(number), Some(&consequence), &[("y", "rewind"), ("n", "keep")], width, &lk));
        let Some(confirm) = io.confirm.as_mut() else {
            self.console.out(&format!("{} Not rewound: asking needs a terminal. Run /rewind in an interactive session.", crate::render::Notice::NeedsYou.paint(style)));
            return;
        };
        if !confirm.confirm(&format!("Rewind to before turn {number}? [y/N] ")) {
            return self.say_dim("Left as it is.");
        }
        match self.engine.rewind_to(number) {
            Ok(done) => self.console.out(&format!("{} rewound: {} turn(s) undone, {} file(s) back as they were before turn {number}", Look::new(style).added("✓"), done.len(), files.len())),
            Err((done, e)) => {
                let how_far = format!("{} turn(s) were undone before this stopped", done.len());
                let steps = ["Look at what differs: `/diff`".to_string()];
                let why = match &e {
                    UndoError::ChangedSince(changed) => format!("these files changed since the turn: {}", changed.join(", ")),
                    other => other.to_string(),
                };
                self.console.out(&uifmt::problem_block("Not fully rewound", &[why, how_far], &steps, style));
            }
        }
    }
}

/// The files rewinding to before turn `number` puts back, each once, in order.
fn rewound_files(history: &[ChangeSummary], number: usize) -> Vec<String> {
    history[number - 1..].iter().flat_map(|s| s.files.iter().map(|f| f.path.clone())).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
}

/// What rewinding to before turn `number` undoes: `2 turns: a.rs, b.rs go back`.
fn undoes(history: &[ChangeSummary], number: usize) -> String {
    let turns = history.len() - number + 1;
    let noun = if turns == 1 { "turn" } else { "turns" };
    let files = rewound_files(history, number);
    let goes = if files.len() == 1 { "goes" } else { "go" };
    format!("{turns} {noun}: {} {goes} back", files.join(", "))
}

/// `/rewind` to choose from on the full screen: the turns, newest first, what rewinding to
/// each undoes in amber below; ⏎ runs `/rewind <turn>`, which still asks before it rewinds.
fn rewind_picker(history: &[ChangeSummary], lk: &Look) -> crate::render::picker::Picker {
    use crate::render::picker::{Choice, Picker};
    let choices = diff_args::turn_rows(history)
        .into_iter()
        .map(|row| {
            let about = format!("{} {}", row.files, crate::render::changes::line_counts(row.added, row.removed, lk));
            let detail = vec![lk.decide(&format!("undoes {}", undoes(history, row.number)))];
            Choice::new(format!("● turn {}", row.number), about.trim_end(), false).runs(format!("/rewind {}", row.number)).detail(detail)
        })
        .collect();
    Picker {
        title: "rewind".into(),
        about: Some("Put the files back to before a turn.".into()),
        choices,
        enter: "rewind".into(),
        esc: "keep".into(),
        ..Picker::default()
    }
}

/// The `REWIND` sheet: the title rule, what rewinding does, the turn timeline (`selected`
/// marked), the consequence in amber when a turn is chosen, and the keys.
fn rewind_sheet(history: &[ChangeSummary], selected: Option<usize>, consequence: Option<&str>, hints: &[(&str, &str)], width: usize, lk: &Look) -> String {
    let mut rows = vec![menu_top("rewind", "", width, lk), lk.secondary("Put the files back to before a turn.")];
    rows.extend(diff_args::turn_timeline(history, selected, width, lk));
    if let Some(c) = consequence {
        rows.push(uifmt::truncate_to_width(&lk.decide(c), width));
    }
    rows.push(keys(hints, width, lk));
    rows.join("\n")
}
