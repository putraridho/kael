//! `/commit` and `/pr`: the agent is asked to do the git work, with a prompt that says what
//! a good commit and a good pull request are in this repository. The prompts are pure, so
//! what they promise (never push without being told, never commit secrets) is a unit test.
//! Each opens with a [`Sheet`](crate::render::sheet::Sheet) saying what it is about to do.

use std::path::Path;

use crate::render::look::Look;
use crate::render::sheet::{self, Sheet};
use crate::render::text::count;
use crate::repl::session::{Flow, Io, Repl};
use crate::views::commit_card::CommitChoice;
use kael_approval::domain::mode::Mode;
use kael_session::domain::turn_status::TurnStatus;

use kael_shared::infrastructure::git_guard::no_repo_programs;
use std::process::{Command, Stdio};

pub use kael_turn::infrastructure::canned::{branch_slug, commit_prompt, current_branch, is_trunk, pr_prompt};

/// The paths `git status` reports as changed in `dir` (staged, unstaged or untracked); empty
/// outside a repository.
pub fn changed_files(dir: &Path) -> Vec<String> {
    let Ok(out) = Command::new("git").args(no_repo_programs(dir)).args(["status", "--porcelain", "-uall"]).current_dir(dir).stderr(Stdio::null()).output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.get(3..))
        .map(|p| p.rsplit(" -> ").next().unwrap_or(p).trim_matches('"').to_string())
        .collect()
}

/// `/commit`'s card: how many files, the person's words about the change behind the rule,
/// and the files. It runs straight away, so it offers no keys.
pub fn commit_card(files: &[String], hint: Option<&str>, width: usize, lk: &Look) -> Vec<String> {
    let right = if files.is_empty() { "nothing changed".to_string() } else { count(files.len(), "file") };
    let card = Sheet {
        title: "commit",
        right,
        about: Some("written in this repo's message style".into()),
        body: hint.map(|h| vec![h.to_string()]).unwrap_or_default(),
        files: files.to_vec(),
        ..Sheet::default()
    };
    sheet::sheet(&card, width, lk)
}

/// `/pr`'s card: where the branch goes, and the branch made first when the repository is on a
/// trunk or a detached head.
pub fn pr_card(base: Option<&str>, branch: Option<&str>, task: Option<&str>, width: usize, lk: &Look) -> Vec<String> {
    let base = base.unwrap_or("default branch");
    let first = match branch {
        Some(b) if is_trunk(b) => Some(format!("{b} cannot open a pull request: {} comes first", task.map_or_else(|| "jev/work".to_string(), branch_slug))),
        Some(_) => None,
        None => Some("detached head: a branch comes first".to_string()),
    };
    let card = Sheet {
        title: "pr",
        right: format!("{} → {base}", branch.unwrap_or("HEAD")),
        about: Some("titled and described from the branch's commits; pushed only through gh".into()),
        body: first.into_iter().collect(),
        ..Sheet::default()
    };
    sheet::sheet(&card, width, lk)
}

/// `/commit`'s proposal turn on the full screen: the model reads the changes and answers
/// with the message only; the person confirms it in a card before anything is committed.
pub fn propose_prompt(hint: Option<&str>) -> String {
    let mut prompt = "Propose a commit message for the current changes in this repository. Run `git status` and `git diff HEAD` to see \
them, and `git log -n 10 --oneline` to learn how this repository words its commit messages. Do not stage, commit or change \
anything: the person reviews the message first. Write it in the repository's own style: a short subject saying what changed, \
and a body saying why when it is not obvious. Answer with the message alone inside one ```commit fenced block."
        .to_string();
    if let Some(h) = hint {
        prompt.push_str(&format!(" The person says about the change: {h}."));
    }
    prompt
}

/// Whether a changed path looks like a secret or a key, which a commit leaves out.
pub fn looks_secret(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    name.starts_with(".env") || name.starts_with("id_rsa") || name.starts_with("id_ed25519") || name == "credentials.json" || [".pem", ".key", ".p12", ".pfx"].iter().any(|ext| name.ends_with(ext))
}

/// Stage `files` by name and commit them with `message` in `dir`. The new commit's short
/// hash, or what git said when it failed. Nothing is pushed or amended.
pub fn commit_files(dir: &Path, files: &[String], message: &str) -> Result<String, String> {
    use std::io::Write;
    let git = || {
        let mut c = Command::new("git");
        c.args(no_repo_programs(dir)).current_dir(dir);
        c
    };
    let said = |out: std::process::Output| String::from_utf8_lossy(if out.stderr.is_empty() { &out.stdout } else { &out.stderr }).trim().to_string();
    let added = git().args(["add", "--"]).args(files).output().map_err(|e| format!("could not run git: {e}"))?;
    if !added.status.success() {
        return Err(said(added));
    }
    let mut child = git().args(["commit", "-q", "-F", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("could not run git: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(message.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| format!("git did not finish: {e}"))?;
    if !out.status.success() {
        return Err(said(out));
    }
    let head = git().args(["rev-parse", "--short", "HEAD"]).output().map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&head.stdout).trim().to_string())
}

impl Repl {
    /// `/commit` on the full screen: a turn proposes the message, a card shows it, and only
    /// Enter (or `p`) commits; `e` edits it in place and Esc commits nothing.
    pub(super) async fn commit_proposed(&mut self, hint: Option<&str>, io: &mut Io<'_>) -> Flow {
        let lk = Look::new(self.out_style());
        let (files, secret): (Vec<String>, Vec<String>) = changed_files(self.engine.dir()).into_iter().partition(|f| !looks_secret(f));
        if !secret.is_empty() {
            self.console.out(&format!("  {} {}", lk.faint("left out (looks like a secret):"), lk.secondary(&secret.join("  "))));
        }
        if files.is_empty() {
            self.commit_opening(hint);
            return Flow::Continue;
        }
        let flow = self.canned(&propose_prompt(hint), "/commit", Some(Mode::Plan), io).await;
        if flow != Flow::Continue {
            return flow;
        }
        let answered = self.log.turns().last().map(|t| t.status) == Some(TurnStatus::Answered);
        let message = self.engine.last_answer().map(crate::views::commit_card::message_from_answer).unwrap_or_default();
        if !answered || message.is_empty() {
            self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary("no message was proposed; nothing committed")));
            return Flow::Continue;
        }
        let choice = self.console.view(crate::views::commit_card::CommitCard::new(files.clone(), &message)).flatten();
        let (message, then_pr) = match choice {
            Some(CommitChoice::Commit(m)) => (m, false),
            Some(CommitChoice::CommitAndPr(m)) => (m, true),
            None => {
                self.console.out(&format!("  {}", lk.faint("commit cancelled: nothing committed")));
                return Flow::Continue;
            }
        };
        match commit_files(self.engine.dir(), &files, &message) {
            Ok(hash) => {
                let subject = message.lines().next().unwrap_or_default();
                self.console.out(&format!("{} {} {}", lk.ink("✓"), lk.secondary(&format!("committed {hash}")), lk.ink(&crate::render::clean(subject))));
            }
            Err(e) => {
                self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("not committed: {e}"))));
                return Flow::Continue;
            }
        }
        if then_pr {
            return self.pr_flow(None, io).await;
        }
        Flow::Continue
    }

    /// `/pr [base]`: the card, then the agent prepares the pull request.
    pub(super) async fn pr_flow(&mut self, base: Option<&str>, io: &mut Io<'_>) -> Flow {
        let branch = current_branch(self.engine.dir());
        let task = self.engine.sessions.first_prompt();
        self.pr_opening(base, branch.as_deref(), task.as_deref());
        let prompt = pr_prompt(base, branch.as_deref(), task.as_deref());
        self.canned(&prompt, "/pr", None, io).await
    }

    /// Print a card above the turn it opens, followed by a blank line.
    pub(super) fn show_card(&self, rows: &[String]) {
        rows.iter().for_each(|r| self.console.out(r));
        self.console.out("");
    }

    /// Open `/commit` with its card.
    pub(super) fn commit_opening(&self, hint: Option<&str>) {
        let width = sheet::sheet_width(self.console.width());
        self.show_card(&commit_card(&changed_files(self.engine.dir()), hint, width, &Look::new(self.out_style())));
    }

    /// Open `/pr` with its card.
    pub(super) fn pr_opening(&self, base: Option<&str>, branch: Option<&str>, task: Option<&str>) {
        let width = sheet::sheet_width(self.console.width());
        self.show_card(&pr_card(base, branch, task, width, &Look::new(self.out_style())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_short_lowercase_words_with_a_fallback() {
        assert_eq!(branch_slug("Fix the Parser, please!"), "jev/fix-the-parser-please");
        assert_eq!(branch_slug("  ✓✓ "), "jev/work");
        assert_eq!(branch_slug(""), "jev/work");
        let long = branch_slug(&"word ".repeat(30));
        assert!(long.len() <= "jev/".len() + 40 && !long.ends_with('-'), "{long}");
        assert_eq!(branch_slug("über cool"), "jev/ber-cool", "non-ASCII letters separate words");
    }

    #[test]
    fn the_commit_prompt_never_pushes_or_rewrites_and_carries_the_hint() {
        let p = commit_prompt(Some("the parser fix"));
        assert!(p.contains("Do not push") && p.contains("do not amend") && p.contains("secret"), "{p}");
        assert!(p.ends_with("the parser fix."), "{p}");
        assert!(!commit_prompt(None).contains("The person says"));
    }

    #[test]
    fn the_proposal_changes_nothing_and_secrets_are_left_out() {
        let p = propose_prompt(Some("retries"));
        assert!(p.contains("Do not stage, commit or change") && p.contains("```commit") && p.ends_with("retries."), "{p}");
        for secret in [".env", "config/.env.local", "id_rsa", "certs/server.pem", "a/credentials.json"] {
            assert!(looks_secret(secret), "{secret}");
        }
        for fine in ["src/env.rs", "docs/keys.md", "environment.md"] {
            assert!(!looks_secret(fine), "{fine}");
        }
    }

    #[test]
    fn commit_files_stages_by_name_and_commits_the_message() {
        let dir = std::env::temp_dir().join(format!("jev-gitflow-commit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| Command::new("git").args(args).current_dir(&dir).output().is_ok_and(|o| o.status.success());
        if !git(&["init", "-q"]) {
            return;
        }
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "T"]);
        std::fs::write(dir.join("a.rs"), "a").unwrap();
        std::fs::write(dir.join("b.rs"), "b").unwrap();
        let hash = commit_files(&dir, &["a.rs".into()], "add a\n\nbecause").expect("committed");
        assert!(!hash.is_empty());
        let log = Command::new("git").args(["log", "-1", "--format=%B"]).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&log.stdout).trim(), "add a\n\nbecause");
        assert_eq!(changed_files(&dir), ["b.rs"], "only the named file was committed");
        assert!(commit_files(&dir, &["missing.rs".into()], "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_pr_prompt_branches_off_a_trunk_and_pushes_only_through_gh() {
        let on_main = pr_prompt(None, Some("main"), Some("Fix the parser"));
        assert!(on_main.contains("`git switch -c jev/fix-the-parser`"), "{on_main}");
        let on_feature = pr_prompt(Some("develop"), Some("feat/x"), None);
        assert!(on_feature.contains("against develop") && !on_feature.contains("git switch -c"), "{on_feature}");
        assert!(pr_prompt(None, None, None).contains("detached head"));
        for p in [&on_main, &on_feature] {
            assert!(p.contains("`gh pr create`") && p.contains("do not push"), "{p}");
        }
    }

    fn plain() -> Look {
        Look::with(crate::render::Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn the_commit_card_counts_files_and_carries_the_hint() {
        let files = vec!["src/importer.rs".to_string(), "tests/importer.rs".to_string()];
        assert_eq!(
            commit_card(&files, Some("retry fetches"), 40, &plain()),
            [
                "━━ COMMIT ────────────────────── 2 files",
                "written in this repo's message style",
                "┊ retry fetches",
                "src/importer.rs  tests/importer.rs",
            ]
        );
        assert!(commit_card(&[], None, 40, &plain())[0].ends_with(" nothing changed"));
    }

    #[test]
    fn the_pr_card_names_the_branch_made_first() {
        let rows = pr_card(None, Some("main"), Some("Fix the parser"), 60, &plain());
        assert!(rows[0].starts_with("━━ PR ─") && rows[0].ends_with(" main → default branch"), "{rows:?}");
        assert_eq!(rows[2], "┊ main cannot open a pull request: jev/fix-the-parser comes");
        let feature = pr_card(Some("develop"), Some("feat/x"), None, 60, &plain());
        assert!(feature[0].ends_with(" feat/x → develop") && feature.len() == 2, "{feature:?}");
        assert!(pr_card(None, None, None, 60, &plain())[2].contains("detached head"));
    }

    #[test]
    fn the_branch_of_a_real_repository_and_of_a_plain_folder() {
        let dir = std::env::temp_dir().join(format!("jev-gitflow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(current_branch(&dir), None, "not a repository");
        assert!(changed_files(&dir).is_empty());
        let ok = Command::new("git").args(["init", "-q", "-b", "trunk"]).current_dir(&dir).status().is_ok_and(|s| s.success());
        if ok {
            assert_eq!(current_branch(&dir).as_deref(), Some("trunk"));
            assert!(is_trunk("trunk") && !is_trunk("feat/x"));
            std::fs::write(dir.join("new.rs"), "x").unwrap();
            assert_eq!(changed_files(&dir), ["new.rs"]);
        }
    }
}
