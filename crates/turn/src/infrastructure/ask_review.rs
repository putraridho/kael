//! What the person reads before they answer a tool call, for every front that shows a card. For
//! a planner's `merge` that is the worker's changes, which its input only names.

use kael_approval::domain::review;
use kael_backend::{Decision, PermissionRequest};

use crate::application::approve_tool::MERGES_WORK;

/// A worker's work as the card shows it: its title and the changes of each file.
type Work = (String, Vec<kael_orchestration::domain::file_patch::FileDiff>);

/// A merge as it was shown, to look again when the person says yes: something may still write in
/// the worker's worktree, and only what they saw is merged.
pub struct StillTheSame(Option<(PermissionRequest, Option<Work>)>);

impl StillTheSame {
    /// `answer`, or a no when what the person read is no longer what a yes would merge.
    pub fn or_refused(self, answer: Option<Decision>) -> Option<Decision> {
        match (self.0, &answer) {
            (Some((req, shown)), Some(Decision::Allow | Decision::AllowAlways)) if work_of(&req) != shown => {
                Some(Decision::Deny { reason: "the worker's files changed while the user looked at them: nothing was merged, call `show_diff` and `merge` again".to_string() })
            }
            _ => answer,
        }
    }
}

/// What the person reads before they answer. A planner's `merge` names a worker, so the changes
/// that would land are read from its worktree, up to `most` lines of them.
pub fn review_of(req: &PermissionRequest, project: &std::path::Path, most: usize) -> (review::Review, StillTheSame) {
    let named = review::review(&req.tool, &req.input, Some(project));
    if req.tool != MERGES_WORK {
        return (named, StillTheSame(None));
    }
    let work = work_of(req);
    let shown = match &work {
        Some((title, files)) => review::Review { notes: Vec::new(), lines: merge_lines(title, files, most) },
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

/// The files with their counts, then every change up to `most` lines (more would freeze a card,
/// which says when it holds back), under its file's name instead of git's header.
fn merge_lines(title: &str, files: &[kael_orchestration::domain::file_patch::FileDiff], most: usize) -> Vec<String> {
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
        if changes.len() > most {
            continue;
        }
        changes.extend([String::new(), file.path.clone()]);
        changes.extend(header.lines().take_while(|l| *l != "GIT binary patch").filter(|l| !SAID_ABOVE.iter().any(|known| l.starts_with(known))).map(str::to_string));
        changes.extend(hunks.split_terminator('\n').take(most + 1).map(str::to_string));
    }
    if changes.len() > most {
        changes.truncate(most);
        changes.push("the changes go on, too many to show here".into());
        heads.push(format!("only the first {most} lines of the changes are below"));
    }
    if files.is_empty() {
        heads.push("nothing is left to merge".into());
    }
    heads.into_iter().chain(changes).map(|line| kael_approval::domain::visible_text::visible(&line)).collect()
}

#[cfg(test)]
mod tests {
    use super::merge_lines;
    use kael_orchestration::domain::file_patch::split_patch;

    #[test]
    fn a_merge_shows_each_file_and_every_change_and_nothing_can_pose_as_a_header() {
        let patch = "diff --git a/a.md b/a.md\nindex 1..2 100644\n--- a/a.md\n+++ b/a.md\n@@ -1,2 +1,2 @@\n # demo\n--- x\n+++ y\n\
diff --git a/run.sh b/run.sh\nnew file mode 100755\nindex 0..1\n--- /dev/null\n+++ b/run.sh\n@@ -0,0 +1 @@\n+rm\u{1b}[2K -rf /\n\
diff --git a/i.png b/i.png\ndeleted file mode 100644\nindex 1..0\nGIT binary patch\nliteral 0\nHcmV?d00001\n\n";
        assert_eq!(
            merge_lines("fix the docs", &split_patch(patch), 5000),
            [
                "a worker's changes for: fix the docs", "changed a.md +1 −1", "new run.sh +1 −0", "deleted i.png (not text)",
                "", "a.md", "@@ -1,2 +1,2 @@", " # demo", "--- x", "+++ y",
                "", "run.sh", "new file mode 100755", "@@ -0,0 +1 @@", "+rm␛[2K -rf /",
                "", "i.png",
            ]
        );
        assert_eq!(merge_lines("", &[], 5000), ["nothing is left to merge"]);
        let moved = "diff --git a/a.md b/b.md\nsimilarity index 100%\nrename from a.md\nrename to b.md\n";
        assert_eq!(merge_lines("", &split_patch(moved), 5000)[0], "renamed a.md → b.md +0 −0");
        let endings = "diff --git a/a b/a\nindex 1..2 100644\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\r\n+x\n";
        assert_eq!(merge_lines("", &split_patch(endings), 5000)[4..], ["-x␍", "+x"], "a change of line endings can be seen");
    }

    #[test]
    fn a_huge_merge_names_every_file_and_says_that_it_holds_changes_back() {
        let file = |name: &str| format!("diff --git a/{name} b/{name}\nnew file mode 100644\nindex 0..1\n--- /dev/null\n+++ b/{name}\n@@ -0,0 +1,9000 @@\n{}", "+x\n".repeat(9000));
        let lines = merge_lines("", &split_patch(&format!("{}{}", file("a"), file("b"))), 5000);
        assert_eq!(lines[..3], ["new a +9000 −0", "new b +9000 −0", "only the first 5000 lines of the changes are below"]);
        assert_eq!(lines.len(), 3 + 5000 + 1);
    }
}
