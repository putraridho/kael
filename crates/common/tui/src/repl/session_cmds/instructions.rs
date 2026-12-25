//! `/init`: the project's instructions for the AIs. A project without any gets them written by the
//! model at once. Where there are some, the person chooses between editing them and having the
//! model update them, so nothing is sent before that.

use crate::app::host;
use crate::render::look::Look;
use crate::render::picker::{Choice, Picker};
use crate::render::Notice;
use crate::repl::session::{Flow, Io, Repl};
use kael_approval::domain::mode::Mode;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use super::pickers::keys;

/// The instruction files, in the order `/init` looks for them, and who reads each.
const FILES: [(&str, &str); 3] = [("AGENTS.md", "Codex"), ("CLAUDE.md", "Claude"), ("GEMINI.md", "Gemini")];

/// `/init [edit|update]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitCmd {
    /// `/init`: written by the model where there are none, else the choice.
    WriteOrChoose,
    /// `/init` that waited in the queue. The person may be typing by now, so the choice is only
    /// printed: an open one would take their keys.
    Waited,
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
        self.asks(existing(project).as_ref())
    }

    fn asks(self, found: Option<&Found>) -> bool {
        match self {
            InitCmd::Update => true,
            InitCmd::WriteOrChoose | InitCmd::Waited => found.is_none(),
            InitCmd::Choose | InitCmd::Edit => false,
        }
    }
}

/// The instructions that count in a folder.
#[derive(Debug, PartialEq, Eq)]
struct Found {
    file: &'static str,
    folder: PathBuf,
    /// How many folders above the one Kael works in.
    up: usize,
}

impl Found {
    /// As seen from the folder Kael works in: `../AGENTS.md`.
    fn shown(&self) -> String {
        format!("{}{}", "../".repeat(self.up), self.file)
    }
}

/// The instructions nearest to `dir`: its own, else those of a folder above it in the same
/// repository. `None` when there are none yet.
fn existing(dir: &Path) -> Option<Found> {
    let root = dir.ancestors().position(|folder| folder.join(".git").exists()).unwrap_or(0);
    dir.ancestors().take(root + 1).enumerate().find_map(|(up, folder)| {
        let (file, _) = FILES.into_iter().find(|(file, _)| folder.join(file).is_file())?;
        Some(Found { file, folder: folder.to_path_buf(), up })
    })
}

/// What the model is asked to do in `dir`. It may only be allowed to write there, so instructions
/// `above` it stay as they are.
fn prompt(dir: &Path, above: Option<&Found>) -> String {
    let above = above.map(|found| format!(" The instructions in {} are for the whole repository: read them, leave that file as it is, and write down only what this folder adds.", found.shown())).unwrap_or_default();
    format!(
        "Write the project instructions file for coding agents. It is for the folder `{}`: every file named below goes in that folder, also when it is part of a larger repository.{above} \
Look at the project first: its purpose, layout, languages, how to build, run, lint and test it, the conventions the code follows, and anything a new \
contributor would trip over. Then create AGENTS.md in that folder (or update it if it exists, keeping what is still \
true), short and concrete: commands in code blocks, no generic advice. Add a short 'Workflow' section to AGENTS.md: when you are corrected, add a deterministic check (a lint, test or script) or make the mistake impossible, and use prose only if neither works; for a UI change, show the run's output as proof. Also create docs/features.md (or update it): a table of the project's user-facing features, how a user reaches each, and how to prove each works (a command, a test, or `—` for unproven). Different coding CLIs read different files, so \
make each one point at AGENTS.md: if CLAUDE.md does not exist, create it with the single line `@AGENTS.md`; if GEMINI.md \
does not exist, create it with the single line `@AGENTS.md`. Do not change any existing CLAUDE.md or GEMINI.md beyond \
adding that line when it is missing. Finish with a two-line summary of what you wrote.",
        dir.display()
    )
}

/// The model's part also turns on the deterministic checks Kael ships (`kael check comments`,
/// `kael check feature-map`) by listing them in the project's `.kael/checks` (or the
/// `.jev/checks` an older project has); a list the project already has is kept, and plan mode
/// writes none. Returns a summary of what happened.
fn scaffold_checks(dir: &Path, mode: Mode) -> String {
    let file = kael_checks::infrastructure::project_files::opt_in_file(dir);
    if mode == Mode::Plan && !dir.join(file).exists() {
        return format!("plan mode changes no files, so {file} was not written; /init update in another mode writes it");
    }
    match kael_checks::infrastructure::project_files::write_opt_in(dir) {
        Ok(Some(file)) => format!("wrote {file}"),
        Ok(None) => format!("kept {file}"),
        Err(e) => format!("could not write {file}: {e}"),
    }
}

/// What `/init edit` and `/init update` do with the instructions that were `found`.
fn effects(found: Option<&Found>) -> [String; 2] {
    match found {
        None => ["opens a new AGENTS.md in your editor".into(), "writes AGENTS.md and docs/features.md".into()],
        Some(found) => {
            let update = match found {
                Found { up: 1.., .. } => "writes a new AGENTS.md for this folder".into(),
                Found { file: "AGENTS.md", .. } => "updates AGENTS.md and docs/features.md".into(),
                Found { file, .. } => format!("writes AGENTS.md and points {file} at it"),
            };
            [format!("opens {} in your editor", found.shown()), update]
        }
    }
}

/// The choice for a project with the instructions `found`, or with none yet.
fn choice(found: Option<&Found>, lk: &Look) -> Picker {
    let above = found.filter(|f| f.up > 0);
    let [edit, update] = match (found, above) {
        (None, _) => ["Write them yourself", "Have the AI write them"],
        (_, None) => ["Edit them yourself", "Have the AI update them"],
        (_, Some(_)) => ["Edit them yourself", "Have the AI write new ones"],
    };
    let [by_hand, by_model] = effects(found);
    let mut detail = vec![
        "Codex reads AGENTS.md, Claude reads CLAUDE.md and Gemini reads GEMINI.md.".to_string(),
        "The AI also brings docs/features.md up to date and points the other files".into(),
        "at AGENTS.md. Kael turns on its own checks for this folder.".into(),
    ];
    if let Some(above) = above {
        detail.extend([format!("The AI is told to leave {} alone.", above.shown()), "To have it updated, start Kael in its folder.".into()]);
    }
    Picker {
        title: "project instructions".into(),
        right: "/init".into(),
        choices: vec![Choice::new(edit, by_hand, false).runs("/init edit"), Choice::new(update, by_model, false).runs("/init update")],
        detail: detail.iter().map(|line| lk.faint(line)).collect(),
        enter: "choose".into(),
        esc: "close".into(),
        numbers: true,
        printed_keys: keys(&[("/init edit", "by hand"), ("/init update", "with the AI")]),
        ..Picker::default()
    }
}

/// Who does not read `file`, just written in `folder`, since the file they read is not there.
fn not_read_by(folder: &Path, file: &str) -> Option<String> {
    let missing: Vec<(&str, &str)> = FILES.into_iter().filter(|(other, _)| *other != file && !folder.join(other).is_file()).collect();
    match missing[..] {
        [] => None,
        [(theirs, who)] => Some(format!("{who} does not read it yet: there is no {theirs}.")),
        [(one, a), (two, b), ..] => Some(format!("{a} and {b} do not read it yet: there is no {one} and no {two}.")),
    }
}

impl Repl {
    /// `/init` in all its forms.
    pub(in crate::repl) async fn init(&mut self, cmd: InitCmd, io: &mut Io<'_>) -> Flow {
        let dir = self.engine.dir().to_path_buf();
        let found = existing(&dir);
        if cmd.asks(found.as_ref()) {
            if self.hands_over(if cmd == InitCmd::Update { "/init update" } else { "/init" }) {
                return Flow::Continue;
            }
            let wrote = scaffold_checks(&dir, self.engine.mode());
            self.console.out(&format!("  {}", self.out_style().dim(&wrote)));
            return self.canned(&prompt(&dir, found.as_ref().filter(|f| f.up > 0)), "/init", None, io).await;
        }
        match (cmd, &found) {
            (InitCmd::Edit, _) => self.edit_instructions(found),
            (InitCmd::Waited, Some(there)) => {
                let [edit, update] = effects(Some(there));
                let said = format!("{} is there now, so nothing was sent to the AI.", there.shown());
                self.console.out(&crate::render::notice(Notice::NeedsYou, &said, self.out_style()));
                self.console.out(&format!("  /init edit    {edit}\n  /init update  {update}, with the AI\n"));
            }
            _ => self.offer(choice(found.as_ref(), &self.sheet_look())),
        }
        Flow::Continue
    }

    /// Open the instructions in the editor. From a pipe there is none to type in, and `vi` would
    /// take the lines that follow for its own commands.
    fn edit_instructions(&mut self, found: Option<Found>) {
        let style = self.out_style();
        if self.console.front().is_none() && !std::io::stdin().is_terminal() {
            let which = found.map_or("There are no instructions yet.".to_string(), |f| format!("The file is {}.", f.shown()));
            return self.console.out(&format!("{} Not opened: an editor needs a terminal. {which}", Notice::NeedsYou.paint(style)));
        }
        let found = found.unwrap_or_else(|| Found { file: FILES[0].0, folder: self.engine.dir().to_path_buf(), up: 0 });
        let (file, path) = (found.shown(), found.folder.join(found.file));
        match self.console.with_terminal(|| host::editor::edit_file(&path)) {
            Ok(()) if path.is_file() => {
                self.console.out(&format!("{} {file} saved; it counts from the next turn", Notice::Done.paint(style)));
                if let Some(text) = not_read_by(&found.folder, found.file) {
                    let adds = if found.up == 0 { " /init update adds what is missing." } else { "" };
                    self.console.out(&format!("  {}", style.dim(&format!("{text}{adds}"))));
                }
            }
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

    fn found(file: &'static str, up: usize) -> Found {
        Found { file, folder: PathBuf::new(), up }
    }

    #[test]
    fn the_nearest_instructions_up_to_the_top_of_the_repository_count() {
        let outside = unique_scratch_dir("instructions", "nearest");
        let (repo, deep) = (outside.join("repo"), outside.join("repo/sub/deep"));
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(outside.join("AGENTS.md"), "someone else's").unwrap();
        std::fs::write(repo.join("AGENTS.md"), "rules").unwrap();
        let shown = |dir: &Path| existing(dir).map(|f| (f.shown(), f.folder));
        assert_eq!(shown(&deep), None, "without a repository only the folder itself counts");
        std::fs::create_dir(repo.join(".git")).unwrap();
        assert_eq!(shown(&deep), Some(("../../AGENTS.md".into(), repo.clone())));
        std::fs::remove_file(repo.join("AGENTS.md")).unwrap();
        assert_eq!((shown(&repo), shown(&deep)), (None, None), "nothing above the repository counts");
        for (at, file, wants) in [("repo/sub", "GEMINI.md", "../GEMINI.md"), ("repo/sub", "CLAUDE.md", "../CLAUDE.md"), ("repo/sub", "AGENTS.md", "../AGENTS.md"), ("repo/sub/deep", "GEMINI.md", "GEMINI.md")] {
            std::fs::write(outside.join(at).join(file), "rules").unwrap();
            assert_eq!(shown(&deep), Some((wants.into(), outside.join(at))));
        }
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn the_choice_names_the_file_and_says_what_the_model_would_do() {
        let lk = Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK);
        for (at, wants) in [
            (Some(found("AGENTS.md", 0)), ["Edit them yourself", "opens AGENTS.md in your editor", "Have the AI update them", "updates AGENTS.md and docs/features.md"]),
            (Some(found("CLAUDE.md", 0)), ["Edit them yourself", "opens CLAUDE.md in your editor", "Have the AI update them", "writes AGENTS.md and points CLAUDE.md at it"]),
            (Some(found("AGENTS.md", 2)), ["opens ../../AGENTS.md in your editor", "Have the AI write new ones", "writes a new AGENTS.md for this folder", "told to leave ../../AGENTS.md alone"]),
            (None, ["Write them yourself", "opens a new AGENTS.md", "Have the AI write them", "writes AGENTS.md and docs/features.md"]),
        ] {
            let picker = choice(at.as_ref(), &lk);
            let sheet = picker.printed(80, &lk);
            for want in wants.into_iter().chain(["/init edit by hand   /init update with the AI", "Kael turns on its own checks"]) {
                assert!(sheet.contains(want), "{at:?} wants {want:?}:\n{sheet}");
            }
            assert!(!sheet.contains('…'), "every line fits:\n{sheet}");
            let run = |line: &str| PickAction::Run(line.into());
            let enters: Vec<_> = picker.choices.iter().map(|c| c.action(PickKey::Enter)).collect();
            assert_eq!(enters, [Some(&run("/init edit")), Some(&run("/init update"))]);
        }
    }

    #[test]
    fn the_prompt_names_the_folder_the_files_go_in_and_leaves_those_above_alone() {
        let own = prompt(Path::new("/work/repo"), None);
        assert!(own.contains("for the folder `/work/repo`") && own.contains("AGENTS.md in that folder") && own.contains("`@AGENTS.md`"), "{own}");
        assert!(!own.contains("whole repository"), "{own}");
        let sub = prompt(Path::new("/work/repo/sub"), Some(&found("CLAUDE.md", 1)));
        assert!(sub.contains("for the folder `/work/repo/sub`") && sub.contains("in ../CLAUDE.md are for the whole repository: read them, leave that file as it is"), "{sub}");
    }

    #[test]
    fn after_an_edit_it_says_who_does_not_read_the_file() {
        let dir = unique_scratch_dir("instructions", "readers");
        std::fs::write(dir.join("AGENTS.md"), "rules").unwrap();
        assert_eq!(not_read_by(&dir, "AGENTS.md").as_deref(), Some("Claude and Gemini do not read it yet: there is no CLAUDE.md and no GEMINI.md."));
        std::fs::write(dir.join("CLAUDE.md"), "@AGENTS.md").unwrap();
        assert_eq!(not_read_by(&dir, "AGENTS.md").as_deref(), Some("Gemini does not read it yet: there is no GEMINI.md."));
        std::fs::write(dir.join("GEMINI.md"), "@AGENTS.md").unwrap();
        assert_eq!(not_read_by(&dir, "AGENTS.md"), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scaffold_turns_on_the_shipped_checks_once_and_not_in_plan_mode() {
        let dir = unique_scratch_dir("instructions", "scaffold");
        assert!(scaffold_checks(&dir, Mode::Plan).contains(".kael/checks was not written"));
        assert!(!dir.join(".kael").exists(), "plan mode changes no files");
        assert_eq!(scaffold_checks(&dir, Mode::Edit), "wrote .kael/checks");
        let list = std::fs::read_to_string(dir.join(".kael").join("checks")).unwrap();
        assert!(list.contains("\ncomments\n") && list.contains("\nfeature-map\n"), "{list}");
        assert!(!dir.join("scripts").exists(), "no scripts are copied any more");
        assert_eq!(scaffold_checks(&dir, Mode::Edit), "kept .kael/checks");
        assert_eq!(scaffold_checks(&dir, Mode::Plan), "kept .kael/checks");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
