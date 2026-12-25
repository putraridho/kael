//! `/init`: the project's instructions for the AIs. A project without any gets them written by the
//! model at once. Where there are some, the person chooses between editing them and having the
//! model update them, so nothing is sent before that.

use crate::app::host;
use crate::render::look::Look;
use crate::render::picker::{Choice, Picker};
use crate::render::Notice;
use crate::repl::session::{Flow, Io, Repl};
use kael_approval::domain::mode::Mode;
use std::path::Path;

use super::pickers::keys;
use super::{scaffold_checks, INIT_PROMPT};

/// The instruction files the CLIs read, in the order `/init` looks for them.
const FILES: [&str; 3] = ["AGENTS.md", "CLAUDE.md", "GEMINI.md"];

/// `/init [edit|update]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitCmd {
    /// `/init`: written by the model where there are none, else the choice.
    WriteOrChoose,
    /// `/init` that waited for something else. The person may be typing by now, so the choice is
    /// only printed: an open one would take their keys.
    Waited,
    /// `/init edit`: open them in `$EDITOR`.
    Edit,
    /// `/init update`: the model writes them, or brings them up to date.
    Update,
}

/// The instructions nearest to `dir`, as seen from it (`../AGENTS.md`): its own, else those of a
/// folder above it in the same repository.
fn existing(dir: &Path) -> Option<String> {
    let root = dir.ancestors().position(|folder| folder.join(".git").exists()).unwrap_or(0);
    (0..=root).flat_map(|up| FILES.map(|file| "../".repeat(up) + file)).find(|file| dir.join(file).is_file())
}

fn is_above(file: &str) -> bool {
    file.starts_with("../")
}

/// What the model is asked to do where the instructions `found` are. It may only be allowed to
/// write in the folder, so those above it stay as they are. The folder's path is left out: routing
/// and `/privacy` read these words.
fn prompt(found: Option<&str>) -> String {
    let mut prompt = INIT_PROMPT.to_string();
    if found.is_some() {
        prompt += " The project is the folder you are working in now: every file named above goes in that folder, also when it is part of a larger repository.";
    }
    if let Some(above) = found.filter(|file| is_above(file)) {
        prompt += &format!(" The instructions in {above} also count here: read them, leave that file as it is, and write down only what this folder adds.");
    }
    prompt
}

/// Which AI reads the `file` that opens. `/init update` leaves one above the folder alone.
fn readers(file: &str) -> &'static str {
    match is_above(file) {
        true => "Codex reads AGENTS.md, Claude CLAUDE.md, Gemini GEMINI.md.",
        false => "Codex reads AGENTS.md, Claude CLAUDE.md, Gemini GEMINI.md; /init update asks the AI to point the others at AGENTS.md.",
    }
}

/// The choice for a project with the instructions `found`.
fn choice(found: &str, lk: &Look) -> Picker {
    let mut detail = vec![
        "Codex reads AGENTS.md, Claude reads CLAUDE.md and Gemini reads GEMINI.md.".to_string(),
        "The AI is also asked to point the other files at AGENTS.md, and for".into(),
        "docs/features.md, a list of what the project does.".into(),
    ];
    let (update, asks) = if is_above(found) {
        detail.push(format!("It is told to leave {found} alone."));
        ("Have the AI write new ones", "asks it to write an AGENTS.md for this folder")
    } else {
        ("Have the AI update them", "asks it to write or update AGENTS.md")
    };
    Picker {
        title: "project instructions".into(),
        right: "/init".into(),
        choices: vec![Choice::new("Edit them yourself", format!("opens {found} in your editor"), false).runs("/init edit"), Choice::new(update, asks, false).runs("/init update")],
        detail: detail.iter().map(|line| lk.faint(line)).collect(),
        enter: "choose".into(),
        esc: "close".into(),
        numbers: true,
        printed_keys: keys(&[("/init edit", "by hand"), ("/init update", "with the AI")]),
        ..Picker::default()
    }
}

impl Repl {
    /// `/init` in all its forms.
    pub(in crate::repl) async fn init(&mut self, cmd: InitCmd, io: &mut Io<'_>) -> Flow {
        let found = existing(self.engine.dir());
        match (cmd, &found) {
            (InitCmd::Edit, _) => self.edit_instructions(found.as_deref().unwrap_or(FILES[0])),
            (InitCmd::WriteOrChoose, Some(file)) => self.offer(choice(file, &self.sheet_look())),
            (InitCmd::Waited, Some(file)) => self.console.out(&choice(file, &self.sheet_look()).printed(self.console.width(), &self.sheet_look())),
            _ => {
                if self.engine.mode() != Mode::Plan {
                    let wrote = scaffold_checks(self.engine.dir());
                    self.console.out(&format!("  {}", self.out_style().dim(&wrote)));
                }
                return self.canned(&prompt(found.as_deref()), "/init", None, io).await;
            }
        }
        Flow::Continue
    }

    fn edit_instructions(&mut self, file: &str) {
        let style = self.out_style();
        let path = self.engine.dir().join(file);
        self.console.out(&format!("  {}", style.dim(readers(file))));
        match self.console.with_terminal(|| host::editor::edit_file(&path)) {
            Ok(()) if path.is_file() => self.console.out(&format!("{} {file} saved; it counts from the next turn", Notice::Done.paint(style))),
            Ok(()) => self.console.out(&format!("  {}", style.dim(&format!("{file} was not created.")))),
            Err(e) => self.console.out(&format!("{} {e}", Notice::Failed.paint(style))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::picker::{PickAction, PickKey};
    use crate::render::{ColorDepth, Style};
    use kael_testkit::scratch_dir::unique_scratch_dir;

    #[test]
    fn the_nearest_instructions_up_to_the_top_of_the_repository_count() {
        let outside = unique_scratch_dir("instructions", "nearest");
        let (repo, deep) = (outside.join("repo"), outside.join("repo/sub/deep"));
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(outside.join("AGENTS.md"), "someone else's").unwrap();
        std::fs::write(repo.join("AGENTS.md"), "rules").unwrap();
        assert_eq!(existing(&deep), None, "without a repository only the folder itself counts");
        std::fs::create_dir(repo.join(".git")).unwrap();
        assert_eq!(existing(&deep).as_deref(), Some("../../AGENTS.md"));
        std::fs::remove_file(repo.join("AGENTS.md")).unwrap();
        assert_eq!((existing(&repo), existing(&deep)), (None, None), "nothing above the repository counts");
        for (at, file, wants) in [("sub", "GEMINI.md", "../GEMINI.md"), ("sub", "CLAUDE.md", "../CLAUDE.md"), ("sub", "AGENTS.md", "../AGENTS.md"), ("sub/deep", "GEMINI.md", "GEMINI.md")] {
            std::fs::write(repo.join(at).join(file), "rules").unwrap();
            assert_eq!(existing(&deep).as_deref(), Some(wants));
        }
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn the_choice_names_the_file_and_says_what_the_model_is_asked_for() {
        let lk = Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK);
        for (found, wants) in [
            ("CLAUDE.md", ["opens CLAUDE.md in your editor", "Have the AI update them", "asks it to write or update AGENTS.md"]),
            ("../../AGENTS.md", ["opens ../../AGENTS.md in your editor", "Have the AI write new ones", "told to leave ../../AGENTS.md alone"]),
        ] {
            let picker = choice(found, &lk);
            let sheet = picker.printed(80, &lk);
            for want in wants.into_iter().chain(["/init edit by hand   /init update with the AI", "docs/features.md"]) {
                assert!(sheet.contains(want), "{found} wants {want:?}:\n{sheet}");
            }
            assert!(!sheet.contains('…'), "every line fits:\n{sheet}");
            let run = |line: &str| PickAction::Run(line.into());
            let enters: Vec<_> = picker.choices.iter().map(|c| c.action(PickKey::Enter)).collect();
            assert_eq!(enters, [Some(&run("/init edit")), Some(&run("/init update"))]);
        }
    }

    #[test]
    fn only_the_folders_own_file_is_said_to_be_brought_up_to_date() {
        assert!(readers("CLAUDE.md").contains("/init update") && !readers("../AGENTS.md").contains("/init update"));
    }

    #[test]
    fn the_prompt_says_which_folder_only_where_there_are_instructions() {
        assert_eq!(prompt(None), INIT_PROMPT);
        let own = prompt(Some("CLAUDE.md"));
        assert!(own.starts_with(INIT_PROMPT) && own.contains("the folder you are working in now") && !own.contains("also count here"), "{own}");
        let above = prompt(Some("../AGENTS.md"));
        assert!(above.starts_with(&own) && above.contains("The instructions in ../AGENTS.md also count here: read them, leave that file as it is"), "{above}");
    }
}
