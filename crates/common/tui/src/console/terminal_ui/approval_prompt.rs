use super::*;

/// What replaces a question whose tool call the CLI took back.
pub(super) const WITHDRAWN: &str = "(the tool call was withdrawn)";

/// Move up `rows` rows and clear from there to the end of the screen.
pub(super) fn erase_rows_above(rows: usize) -> String {
    format!("\x1b[{rows}A\r\x1b[J")
}

/// Show `text` in the pager when there is a terminal to page on. False when it could not.
pub(super) fn page_on_terminal(text: &str) -> bool {
    use std::io::IsTerminal;
    if !(std::io::stdin().is_terminal() && std::io::stderr().is_terminal()) {
        return false;
    }
    let _owner = lineedit::approval::STDIN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    crate::input::typeahead::restore_turn_mode();
    crate::repl::session::pager::page(text)
}

/// The text with the two columns of indent every console line has.
pub(super) fn indented(text: &str) -> String {
    format!("  {}", text.replace('\n', "\n  "))
}

impl Inner {
    /// Takes the approval question off the screen: tells the front, or erases its rows when
    /// it is the last thing on a terminal that takes escape sequences. `false`: none was open.
    pub(super) fn close_question(&mut self) -> bool {
        let Some(rows) = self.asking.take() else { return false };
        if let Some(front) = self.front.clone() {
            front.send(FrontMsg::ApprovalGone);
        } else if rows > 0 && self.cfg.err_style.enabled {
            let _ = self.err.write_all(erase_rows_above(rows).as_bytes());
        }
        true
    }

    /// The approval question laid out for the terminal as it is right now.
    pub(super) fn question(&self, tool: &str, review: &Review, always: Option<&str>, note: Option<&str>) -> uifmt::Prompt {
        uifmt::permission_prompt(&uifmt::Question {
            tool,
            notes: &review.notes,
            lines: &review.lines,
            always,
            note,
            style: self.cfg.err_style,
            width: self.width().saturating_sub(2),
        })
    }
}

impl Console {
    /// The approval path of [`Ui::ask_permission`], with the pager as a parameter. Stops the
    /// status line, shows ALL of what one key approves (a long input through `pager`, or in
    /// place when there is none) and returns the [`Answer`]: it waits for the key without
    /// the lock, so the rest of the program keeps printing. Dropping it unanswered stops the
    /// wait and leaves the question on screen for [`Ui::permission_withdrawn`] to take away.
    /// `offer` is the engine's: `a` is offered only when it is `Ok`, and nothing is derived
    /// or saved here; the answer line comes from [`Ui::permission_settled`] once the engine
    /// has saved.
    ///
    /// The pager runs on a blocking thread, awaited as the first part of the answer: the
    /// engine keeps reading the CLI meanwhile, so a withdrawal or a result is seen at once.
    /// Everything printed while it is open is held and printed when it closes, and a question
    /// withdrawn meanwhile is never printed at all (only the withdrawn line is). The pager
    /// itself cannot be abandoned: it stays until the person closes it, and the turn waits
    /// for that ([`Console::pager_closed`]) before giving the terminal back.
    pub(super) fn ask_with_pager(&self, req: &PermissionRequest, offer: &Offer, pager: Pager) -> Answer {
        if let Some(front) = self.front() {
            return self.ask_front(&front, req, offer);
        }
        let Some(keys) = self.keys.clone() else {
            return Box::pin(std::future::ready(Some(Decision::Deny { reason: backend::NO_ONE_TO_ASK.to_string() })));
        };
        let offered = offer.is_ok();
        let note = match offer {
            Ok(always_plan::Always { folder: Some(dir), .. }) => Some(format!("[a] also lets Claude Code use everything in the folder {}", dir.display())),
            Ok(_) => None,
            Err(refusal) => Some(refusal.line()),
        };
        let project = self.lock().cfg.project.clone();
        let (review, same) = review_of(req, &project);
        let always = offer.as_ref().ok().map(always_plan::Always::label);
        let question = PendingQuestion { tool: req.tool.clone(), review, always, note };

        let full = {
            let mut g = self.lock();
            g.erase();
            g.asking = Some(0);
            question.layout(&g).full
        };
        let console = self.clone();
        let Some(full) = full else {
            console.show_question(&question, false);
            return Box::pin(async move { same.or_refused(console.wait_for_key(keys, offered).await) });
        };
        Box::pin(async move {
            let turn = console.pager_turn.clone().lock_owned().await;
            console.begin_paging();
            let guard = PagingGuard { console: console.clone(), _turn: turn };
            let shown = tokio::task::spawn_blocking(move || {
                let _guard = guard;
                pager(&full)
            })
            .await
            .unwrap_or(false);
            console.show_question(&question, shown);
            same.or_refused(console.wait_for_key(keys, offered).await)
        })
    }

    /// Print the question (the whole input in place unless `paged` showed it), and remember
    /// how many rows it takes while it is the last thing on screen.
    pub(super) fn show_question(&self, question: &PendingQuestion, paged: bool) {
        crate::input::typeahead::wait_for_reader();
        let mut g = self.lock();
        let prompt = question.layout(&g);
        let text = match (&prompt.full, paged) {
            (Some(full), false) => format!("{full}\n{}", prompt.tail),
            _ => prompt.text,
        };
        let text = indented(&text);
        g.emit_err(&text);
        g.asking = Some(text.lines().count());
    }

    /// Wait for the one key that answers.
    async fn wait_for_key(&self, keys: KeyReader, offered: bool) -> Option<Decision> {
        let key = keys(offered).await;
        self.lock().asking = None;
        decision_for(key, offered)
    }

    /// The approval path with a front end: the question goes to it as a card, and the card's
    /// answer comes back on a channel. Dropping the answer (the CLI withdrew the call) closes
    /// the channel, which the front sees, and [`Ui::permission_withdrawn`] follows.
    pub(super) fn ask_front(&self, front: &Front, req: &PermissionRequest, offer: &Offer) -> Answer {
        let offered = offer.is_ok();
        let note = match offer {
            Ok(always_plan::Always { folder: Some(dir), .. }) => Some(format!("\"don't ask again\" also lets Claude Code use everything in the folder {}", dir.display())),
            Ok(_) => None,
            Err(refusal) => Some(refusal.line()),
        };
        let project = {
            let mut g = self.lock();
            g.asking = Some(0);
            g.cfg.project.clone()
        };
        let (review, same) = review_of(req, &project);
        let (reply, answer) = tokio::sync::oneshot::channel();
        front.send(FrontMsg::Approval(Box::new(ApprovalAsk {
            tool: req.tool.clone(),
            notes: review.notes,
            lines: review.lines,
            always: offer.as_ref().ok().map(always_plan::Always::label),
            note,
            reply,
        })));
        let console = self.clone();
        Box::pin(async move {
            let key = answer.await.unwrap_or(AnswerKey::No);
            console.lock().asking = None;
            same.or_refused(decision_for(key, offered))
        })
    }
}

/// A worker's work as the card shows it: its title and the changes of each file.
type Work = (String, Vec<kael_orchestration::domain::file_patch::FileDiff>);

/// A merge as it was shown, to look again when the person says yes: something may still write in
/// the worker's worktree, and only what they saw is merged.
struct StillTheSame(Option<(PermissionRequest, Option<Work>)>);

impl StillTheSame {
    fn or_refused(self, answer: Option<Decision>) -> Option<Decision> {
        match (self.0, &answer) {
            (Some((req, shown)), Some(Decision::Allow | Decision::AllowAlways)) if work_of(&req) != shown => {
                Some(Decision::Deny { reason: "the worker's files changed while the user looked at them: nothing was merged, call `show_diff` and `merge` again".to_string() })
            }
            _ => answer,
        }
    }
}

/// What the person reads before they answer. A planner's `merge` names a worker, so the changes
/// that would land are read from its worktree.
fn review_of(req: &PermissionRequest, project: &std::path::Path) -> (review::Review, StillTheSame) {
    let named = review::review(&req.tool, &req.input, Some(project));
    if req.tool != MERGE {
        return (named, StillTheSame(None));
    }
    let work = work_of(req);
    let shown = match &work {
        Some((title, files)) => review::Review { notes: Vec::new(), lines: merge_lines(title, files) },
        None => review::Review { notes: vec!["Kael could not read what this would change".into()], ..named },
    };
    (shown, StillTheSame(Some((req.clone(), work))))
}

/// The work a `merge` would put in the person's files; `None` when it cannot be read.
fn work_of(req: &PermissionRequest) -> Option<Work> {
    let only: Vec<String> = req.input.get("files").map(|files| files.items().iter().map(|f| f.raw().trim_matches('"').to_string()).collect()).unwrap_or_default();
    let only: Vec<&str> = only.iter().map(String::as_str).collect();
    let state = kael_shared::infrastructure::jsonl_log::state_dir()?;
    kael_orchestration::infrastructure::worker_file::work_to_merge(&state, req.input.str_field("worker_id")?, &only)
}

/// Kael's own tool that puts a worker's changes in the person's files.
const MERGE: &str = "mcp__kael__merge";

/// How many lines of changes a merge card holds: more would freeze the screen, and nobody reads
/// them there. The card says when it holds back.
const MOST_LINES: usize = 5000;

/// The files with their counts, then every change, under its file's name instead of git's header.
fn merge_lines(title: &str, files: &[kael_orchestration::domain::file_patch::FileDiff]) -> Vec<String> {
    const SAID_ABOVE: [&str; 6] = ["diff --git ", "index ", "--- ", "+++ ", "new file mode 100644", "deleted file mode"];
    let mut heads: Vec<String> = Some(title).filter(|t| !t.is_empty()).map(|t| format!("a worker's changes for: {t}")).into_iter().collect();
    let mut changes = Vec::new();
    for file in files {
        let (header, hunks) = file.text.find("\n@@").map_or((file.text.as_str(), ""), |at| file.text.split_at(at + 1));
        let is = |mode: &str| header.lines().any(|l| l.starts_with(mode));
        let what = if is("new file mode") { "new" } else if is("deleted file mode") { "deleted" } else { "changed" };
        let binary = is("GIT binary patch");
        let count = |sign: char| hunks.lines().filter(|l| l.starts_with(sign)).count();
        let name = header.lines().find_map(|l| l.strip_prefix("rename from ")).map_or(file.path.clone(), |from| format!("{from} → {}", file.path));
        let what = if is("rename from ") { "renamed" } else { what };
        heads.push(if binary { format!("{what} {name} (not text)") } else { format!("{what} {name} +{} −{}", count('+'), count('-')) });
        if changes.len() > MOST_LINES {
            continue;
        }
        changes.extend([String::new(), file.path.clone()]);
        changes.extend(header.lines().take_while(|l| *l != "GIT binary patch").filter(|l| !SAID_ABOVE.iter().any(|known| l.starts_with(known))).map(str::to_string));
        changes.extend(hunks.split_terminator('\n').take(MOST_LINES + 1).map(str::to_string));
    }
    if changes.len() > MOST_LINES {
        changes.truncate(MOST_LINES);
        changes.push("the changes go on, too many to show here".into());
        heads.push(format!("only the first {MOST_LINES} lines of the changes are below"));
    }
    if files.is_empty() {
        heads.push("nothing is left to merge".into());
    }
    heads.into_iter().chain(changes).map(|line| kael_approval::domain::visible_text::visible(&line)).collect()
}

/// What a key at an approval question decides. "Always" counts as a plain yes when nothing
/// could be saved.
pub(super) fn decision_for(key: AnswerKey, offered: bool) -> Option<Decision> {
    match key {
        AnswerKey::Yes => Some(Decision::Allow),
        AnswerKey::Always if offered => Some(Decision::AllowAlways),
        AnswerKey::Always => Some(Decision::Allow),
        AnswerKey::No => Some(Decision::Deny { reason: "the user denied this tool call".to_string() }),
        AnswerKey::Interrupt => None,
    }
}

/// An approval question, owned, so it can be laid out again after the pager.
pub(super) struct PendingQuestion {
    tool: String,
    review: Review,
    /// What `a` would save, when it is offered.
    always: Option<String>,
    note: Option<String>,
}

impl PendingQuestion {
    pub(super) fn layout(&self, g: &Inner) -> uifmt::Prompt {
        g.question(&self.tool, &self.review, self.always.as_deref(), self.note.as_deref())
    }
}

/// Ends paging when dropped (the pager returned, panicked, or never got to run), then lets
/// the next pager have its turn.
pub(super) struct PagingGuard {
    console: Console,
    _turn: tokio::sync::OwnedMutexGuard<()>,
}

impl Drop for PagingGuard {
    fn drop(&mut self) {
        self.console.end_paging();
    }
}

/// `what` without a trailing period, so a detail line reads cleanly.
pub(super) fn one_sentence(what: &str) -> String {
    what.trim().trim_end_matches('.').to_string()
}

#[cfg(test)]
mod merge_tests {
    use super::merge_lines;
    use kael_orchestration::domain::file_patch::split_patch;

    #[test]
    fn a_merge_shows_each_file_and_every_change_and_nothing_can_pose_as_a_header() {
        let patch = "diff --git a/a.md b/a.md\nindex 1..2 100644\n--- a/a.md\n+++ b/a.md\n@@ -1,2 +1,2 @@\n # demo\n--- x\n+++ y\n\
diff --git a/run.sh b/run.sh\nnew file mode 100755\nindex 0..1\n--- /dev/null\n+++ b/run.sh\n@@ -0,0 +1 @@\n+rm\u{1b}[2K -rf /\n\
diff --git a/i.png b/i.png\ndeleted file mode 100644\nindex 1..0\nGIT binary patch\nliteral 0\nHcmV?d00001\n\n";
        assert_eq!(
            merge_lines("fix the docs", &split_patch(patch)),
            [
                "a worker's changes for: fix the docs", "changed a.md +1 −1", "new run.sh +1 −0", "deleted i.png (not text)",
                "", "a.md", "@@ -1,2 +1,2 @@", " # demo", "--- x", "+++ y",
                "", "run.sh", "new file mode 100755", "@@ -0,0 +1 @@", "+rm␛[2K -rf /",
                "", "i.png",
            ]
        );
        assert_eq!(merge_lines("", &[]), ["nothing is left to merge"]);
        let moved = "diff --git a/a.md b/b.md\nsimilarity index 100%\nrename from a.md\nrename to b.md\n";
        assert_eq!(merge_lines("", &split_patch(moved))[0], "renamed a.md → b.md +0 −0");
        let endings = "diff --git a/a b/a\nindex 1..2 100644\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\r\n+x\n";
        assert_eq!(merge_lines("", &split_patch(endings))[4..], ["-x␍", "+x"], "a change of line endings can be seen");
    }

    #[test]
    fn a_huge_merge_names_every_file_and_says_that_it_holds_changes_back() {
        let file = |name: &str| format!("diff --git a/{name} b/{name}\nnew file mode 100644\nindex 0..1\n--- /dev/null\n+++ b/{name}\n@@ -0,0 +1,9000 @@\n{}", "+x\n".repeat(9000));
        let lines = merge_lines("", &split_patch(&format!("{}{}", file("a"), file("b"))));
        assert_eq!(lines[..3], ["new a +9000 −0", "new b +9000 −0", "only the first 5000 lines of the changes are below"]);
        assert_eq!(lines.len(), 3 + super::MOST_LINES + 1);
    }
}
