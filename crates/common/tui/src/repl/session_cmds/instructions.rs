//! `/init`: the project's instructions, which every CLI reads. A project without any gets them
//! written by the model at once. Where there are some, the person chooses between editing them
//! and having the model update them, so nothing is sent before that.

use crate::app::host;
use crate::render::look::Look;
use crate::render::picker::{Choice, Picker};
use crate::render::Notice;
use crate::repl::session::{Flow, Io, Repl};
use std::io::IsTerminal;
use std::path::Path;

use super::pickers::keys;

/// The instruction files the CLIs read; the first one there is the one `/init` opens.
const FILES: [&str; 3] = ["AGENTS.md", "CLAUDE.md", "GEMINI.md"];

/// `/init [edit|update]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitCmd {
    /// `/init`: written by the model where there are none, else the choice.
    WriteOrChoose,
    /// `/memory`, its old name for editing them: always the choice, for it never asked a model.
    Choose,
    /// `/init edit`: open them in `$EDITOR`.
    Edit,
    /// `/init update`: the model writes them, or brings them up to date.
    Update,
}

impl InitCmd {
    /// Whether this asks the model at once in `project`, without a choice before it.
    pub fn asks_the_model(self, project: &Path) -> bool {
        match self {
            InitCmd::Update => true,
            InitCmd::WriteOrChoose => existing(project).is_none(),
            InitCmd::Choose | InitCmd::Edit => false,
        }
    }
}

/// The project's instructions file, or `None` when it has none yet.
fn existing(dir: &Path) -> Option<&'static str> {
    FILES.into_iter().find(|f| dir.join(f).is_file())
}

/// What the model is asked to do.
const PROMPT: &str = "Write the project instructions file for coding agents. Look at this repository first: its \
purpose, layout, languages, how to build, run, lint and test it, the conventions the code follows, and anything a new \
contributor would trip over. Then create AGENTS.md at the project root (or update it if it exists, keeping what is still \
true), short and concrete: commands in code blocks, no generic advice. Add a short 'Workflow' section to AGENTS.md: when you are corrected, add a deterministic check (a lint, test or script) or make the mistake impossible, and use prose only if neither works; for a UI change, show the run's output as proof. Also create docs/features.md (or update it): a table of the project's user-facing features, how a user reaches each, and how to prove each works (a command, a test, or `—` for unproven). Different coding CLIs read different files, so \
make each one point at AGENTS.md: if CLAUDE.md does not exist, create it with the single line `@AGENTS.md`; if GEMINI.md \
does not exist, create it with the single line `@AGENTS.md`. Do not change any existing CLAUDE.md or GEMINI.md beyond \
adding that line when it is missing. Finish with a two-line summary of what you wrote.";

/// The model's part also turns on the deterministic checks Kael ships (`kael check comments`,
/// `kael check feature-map`) by listing them in the project's `.kael/checks` (or the
/// `.jev/checks` an older project has); a list the project already has is kept. Returns a
/// summary of what happened.
fn scaffold_checks(dir: &Path) -> String {
    let file = kael_checks::infrastructure::project_files::opt_in_file(dir);
    match kael_checks::infrastructure::project_files::write_opt_in(dir) {
        Ok(Some(file)) => format!("wrote {file}"),
        Ok(None) => format!("kept {file}"),
        Err(e) => format!("could not write {file}: {e}"),
    }
}

/// The choice for a project whose instructions are in `file`, or that has none yet.
fn choice(file: Option<&str>, lk: &Look) -> Picker {
    let (edit, by_hand, update, by_model) = match file {
        Some(file @ "AGENTS.md") => ("Edit them yourself", format!("opens {file} in your editor"), "Have the AI update them", format!("it looks at the project and updates {file}")),
        Some(file) => ("Edit them yourself", format!("opens {file} in your editor"), "Have the AI update them", format!("it writes AGENTS.md and points {file} at it")),
        None => ("Write them yourself", "opens a new AGENTS.md in your editor".into(), "Have the AI write them", "it looks at the project and writes AGENTS.md".into()),
    };
    Picker {
        title: "project instructions".into(),
        right: "/init".into(),
        choices: vec![Choice::new(edit, by_hand, false).runs("/init edit"), Choice::new(update, by_model, false).runs("/init update")],
        detail: vec![lk.faint("The AIs read them before they work in this project.")],
        enter: "choose".into(),
        esc: "close".into(),
        numbers: true,
        printed_keys: keys(&[("/init edit", "yourself"), ("/init update", "the AI")]),
        ..Picker::default()
    }
}

impl Repl {
    /// `/init` in all its forms.
    pub(in crate::repl) async fn init(&mut self, cmd: InitCmd, io: &mut Io<'_>) -> Flow {
        let file = existing(self.engine.dir());
        if cmd.asks_the_model(self.engine.dir()) {
            if self.hands_over("/init update") {
                return Flow::Continue;
            }
            let wrote = scaffold_checks(self.engine.dir());
            self.console.out(&format!("  {}", self.out_style().dim(&wrote)));
            return self.canned(PROMPT, "/init", None, io).await;
        }
        if cmd == InitCmd::Edit {
            self.edit_instructions(file.unwrap_or(FILES[0]));
        } else {
            self.offer(choice(file, &self.sheet_look()));
        }
        Flow::Continue
    }

    /// Open `file` in the editor. From a pipe there is none to type in, and `vi` would take the
    /// lines that follow for its own commands.
    fn edit_instructions(&mut self, file: &str) {
        let style = self.out_style();
        if self.console.front().is_none() && !std::io::stdin().is_terminal() {
            return self.console.out(&format!("{} Not opened: an editor needs a terminal. The file is {file}.", Notice::NeedsYou.paint(style)));
        }
        let path = self.engine.dir().join(file);
        self.console.out(&format!(
            "  {}",
            style.dim("Codex reads AGENTS.md, Claude CLAUDE.md, Gemini GEMINI.md; /init update writes AGENTS.md and points the others at it.")
        ));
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

    fn lines(picker: &Picker) -> Vec<Option<&PickAction>> {
        picker.choices.iter().map(|c| c.action(PickKey::Enter)).collect()
    }

    #[test]
    fn the_first_instructions_file_there_is_the_projects() {
        let dir = kael_testkit::scratch_dir::unique_scratch_dir("instructions", "first");
        assert_eq!(existing(&dir), None);
        for (file, first) in [("GEMINI.md", "GEMINI.md"), ("CLAUDE.md", "CLAUDE.md"), ("AGENTS.md", "AGENTS.md")] {
            std::fs::write(dir.join(file), "rules").unwrap();
            assert_eq!(existing(&dir), Some(first));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_choice_names_the_file_and_says_what_the_model_would_do_to_it() {
        let lk = Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK);
        for (file, wants) in [
            (Some("AGENTS.md"), ["opens AGENTS.md in your editor", "updates AGENTS.md"]),
            (Some("CLAUDE.md"), ["opens CLAUDE.md in your editor", "writes AGENTS.md and points CLAUDE.md at it"]),
            (None, ["opens a new AGENTS.md", "writes AGENTS.md"]),
        ] {
            let picker = choice(file, &lk);
            let sheet = picker.printed(80, &lk);
            for want in wants.into_iter().chain(["/init edit", "/init update"]) {
                assert!(sheet.contains(want), "{file:?} wants {want:?}:\n{sheet}");
            }
            let run = |line: &str| PickAction::Run(line.into());
            assert_eq!(lines(&picker), [Some(&run("/init edit")), Some(&run("/init update"))]);
        }
    }

    #[test]
    fn the_prompt_names_the_file_and_the_pointer_to_it() {
        assert!(PROMPT.contains("AGENTS.md") && PROMPT.contains("`@AGENTS.md`"));
    }

    #[test]
    fn scaffold_turns_on_the_shipped_checks_once() {
        let dir = std::env::temp_dir().join(format!("jev-scaffold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(scaffold_checks(&dir), "wrote .kael/checks");
        let list = std::fs::read_to_string(dir.join(".kael").join("checks")).unwrap();
        assert!(list.contains("\ncomments\n") && list.contains("\nfeature-map\n"), "{list}");
        assert!(!dir.join("scripts").exists(), "no scripts are copied any more");
        assert_eq!(scaffold_checks(&dir), "kept .kael/checks");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
