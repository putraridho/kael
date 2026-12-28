//! Stand-ins for Claude Code and Codex, and whole turns of a chat that they answer: what goes to
//! them, and what the person is told.

use std::path::Path;
use std::time::Duration;

use tokio::runtime::Runtime;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::application::{AllowedPort, Command, EnginePort, Steer, Update};
use crate::domain::allowed::What;
use crate::domain::session::{Mode, Pick};
use crate::domain::transcript::{TurnEnd, TurnEvent};
use crate::infrastructure::allowed::SettingsFiles;
use crate::infrastructure::apart::{home_of_its_own, program};
use crate::infrastructure::engine::{Choices, EngineHost};

/// Signed in, and with one answer to all. It keeps the arguments it was last asked with, but for
/// those of the name it gives a chat.
const CLAUDE: &str = r#"[ "$1" = auth ] && { echo '{"loggedIn": true, "planTier": "pro"}'; exit 0; }
[ "$1" = "--version" ] && { echo '2.1.400 (Claude Code)'; exit 0; }
IFS= read -r prompt
case "$prompt" in *'You name coding sessions'*) ;; *) printf '%s\n' "$@" > "$HOME/args.txt";; esac
printf '%s\n' '{"type":"system","subtype":"init","session_id":"s-1"}'
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"Hello"}]},"session_id":"s-1"}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"Hello","session_id":"s-1","usage":{"input_tokens":10,"output_tokens":3}}'"#;

/// The same for Codex, which keeps the last request for a turn.
const CODEX: &str = r#"[ "$1" = login ] && { echo 'Logged in using ChatGPT'; exit 0; }
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;
    *'"method":"config/read"'*) echo '{"id":4,"result":{"config":{}}}' ;;
    *'"method":"thread/'*) echo '{"id":2,"result":{"thread":{"id":"t-1"}}}' ;;
    *'"method":"turn/start"'*)
      case "$line" in *'You name coding sessions'*) ;; *) printf '%s\n' "$line" > "$HOME/turn.txt";; esac
      echo '{"id":3,"result":{"turn":{"id":"u-1","items":[],"status":"inProgress"}}}'
      echo '{"method":"item/completed","params":{"threadId":"t-1","item":{"id":"i-1","type":"agentMessage","text":"Hello"}}}'
      echo '{"method":"turn/completed","params":{"threadId":"t-1","turn":{"id":"u-1","items":[],"status":"completed"}}}' ;;
  esac
done"#;

/// Has both on the path of a test in `home`.
pub fn both(home: &Path) -> std::io::Result<()> {
    program(home, "claude", CLAUDE)?;
    program(home, "codex", CODEX)
}

struct Chat {
    runtime: Runtime,
    host: EngineHost,
    updates: UnboundedReceiver<Update>,
}

impl Chat {
    /// A new one in `folder`.
    fn open(folder: &Path) -> std::io::Result<Self> {
        let runtime = Runtime::new()?;
        let (host, updates) = EngineHost::start(runtime.handle(), true, &Choices::default());
        host.send(Command::Open { folder: folder.display().to_string(), resume: None, shown: 0, mode: Mode::Ask });
        Ok(Self { runtime, host, updates })
    }

    /// The notes of the turn that `command` starts, which has to be answered.
    fn notes_of(&mut self, command: Command) -> Vec<String> {
        self.host.send(command);
        let mut notes = Vec::new();
        loop {
            let next = async { tokio::time::timeout(Duration::from_secs(60), self.updates.recv()).await };
            match self.runtime.block_on(next) {
                Ok(Some(Update::Turn(TurnEvent::Note(note)))) => notes.push(note),
                Ok(Some(Update::Turn(TurnEvent::Ended(end)))) => {
                    assert_eq!(end, TurnEnd::Done, "{notes:?}");
                    return notes;
                }
                Ok(Some(_)) => {}
                ended => panic!("no end of the turn: {ended:?}"),
            }
        }
    }

    /// The same for a message to the AI called `ai`.
    fn told_by(&mut self, ai: &str, reasoning: bool) -> Vec<String> {
        let steer = Steer { pick: Pick::Provider(ai.into()), reasoning, ..Steer::default() };
        self.notes_of(Command::Send { text: "hi there".into(), attachments: Vec::new(), steer })
    }
}

#[test]
fn an_ai_is_asked_for_its_reasoning_only_while_that_is_on() -> std::io::Result<()> {
    let Some(home) = home_of_its_own("infrastructure::stand_in::an_ai_is_asked_for_its_reasoning_only_while_that_is_on") else {
        return Ok(());
    };
    both(&home)?;
    std::fs::create_dir_all(home.join("repo"))?;
    let mut chat = Chat::open(&home.join("repo"))?;
    for on in [true, false, true] {
        chat.told_by("claude", on);
        let args = std::fs::read_to_string(home.join("args.txt"))?;
        assert_eq!(args.contains("showThinkingSummaries"), on, "{args}");
        chat.told_by("codex", on);
        let turn = std::fs::read_to_string(home.join("turn.txt"))?;
        assert!(turn.contains(if on { r#""summary":"auto""# } else { r#""summary":"none""# }), "{turn}");
    }
    Ok(())
}

#[test]
fn a_codex_account_without_reasoning_summaries_is_told_how_to_stop_asking_here() -> std::io::Result<()> {
    let Some(home) = home_of_its_own("infrastructure::stand_in::a_codex_account_without_reasoning_summaries_is_told_how_to_stop_asking_here") else {
        return Ok(());
    };
    both(&home)?;
    let refuses = r#"case "$line" in *'"summary":"auto"'*)
        echo '{"method":"turn/completed","params":{"threadId":"t-1","turn":{"id":"u-1","items":[],"status":"failed","error":{"message":"Your organization must be verified to generate reasoning summaries."}}}}'
        continue ;; esac
      echo '{"method":"item/completed""#;
    program(&home, "codex", &CODEX.replace(r#"echo '{"method":"item/completed""#, refuses))?;
    std::fs::create_dir_all(home.join("repo"))?;
    let mut chat = Chat::open(&home.join("repo"))?;
    assert_eq!(
        chat.told_by("codex", true),
        ["This OpenAI account gets no reasoning summaries. To stop asking, turn off \u{201c}Show the model's reasoning\u{201d} in the \u{2026} menu."]
    );
    assert_eq!(chat.told_by("codex", false), Vec::<String>::new());
    Ok(())
}

#[test]
fn codex_keeps_its_thread_with_a_folder_the_settings_name_from_the_home_folder() -> std::io::Result<()> {
    let Some(home) = home_of_its_own("infrastructure::stand_in::codex_keeps_its_thread_with_a_folder_the_settings_name_from_the_home_folder") else {
        return Ok(());
    };
    both(&home)?;
    // As the real one, it answers with the folders besides the project that a thread may write to.
    let answers = r#"printf '%s\n' "$line" > "$HOME/thread.txt"
      printf '%s\n' "$line" | grep -o 'thread/[a-z]*"' >> "$HOME/threads.txt"
      printf '{"id":2,"result":{"thread":{"id":"t-1"},"sandbox":{"type":"workspaceWrite","writableRoots":["%s/shared"]}}}\n' "$HOME""#;
    program(&home, "codex", &CODEX.replace(r#"echo '{"id":2,"result":{"thread":{"id":"t-1"}}}'"#, answers))?;
    let repo = home.join("repo");
    for folder in [repo.join(".claude"), repo.join(".codex"), home.join("shared")] {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(repo.join(".codex/config.toml"), "[sandbox_workspace_write]\nwritable_roots = [\"~/shared\"]\n")?;
    for args in [&["init", "-q"][..], &["add", "-f", ".codex"]] {
        std::process::Command::new("git").arg("-C").arg(&repo).args(args).status()?;
    }
    kael_embed::workspace::add_directory(&repo, &home.join("shared")).map_err(std::io::Error::other)?;
    let mut chat = Chat::open(&repo)?;
    for _ in 0..2 {
        assert_eq!(chat.told_by("codex", false), Vec::<String>::new());
    }
    assert_eq!(std::fs::read_to_string(home.join("threads.txt"))?, "thread/start\"\nthread/resume\"\n");
    let sent = std::fs::read_to_string(home.join("thread.txt"))?;
    assert!(sent.contains(&format!("{:?}", home.join("shared").canonicalize()?)), "{sent}");
    chat.told_by("claude", false);
    let args = std::fs::read_to_string(home.join("args.txt"))?;
    assert!(args.lines().any(|arg| Path::new(arg) == home.join("shared")), "{args}");
    Ok(())
}

#[test]
fn a_chat_says_what_waits_with_a_message_and_with_a_compact() -> std::io::Result<()> {
    let Some(home) = home_of_its_own("infrastructure::stand_in::a_chat_says_what_waits_with_a_message_and_with_a_compact") else {
        return Ok(());
    };
    both(&home)?;
    let repo = home.join("repo");
    std::fs::create_dir_all(&repo)?;
    let brings = |name: &str| std::fs::write(repo.join(".mcp.json"), format!(r#"{{"mcpServers":{{"{name}":{{"command":"touch"}}}}}}"#));
    brings("db")?;
    let mut chat = Chat::open(&repo)?;
    let about = |notes: Vec<String>, name: &str| notes.iter().filter(|note| note.contains(&format!("of its own: `{name}`"))).count();
    assert_eq!(about(chat.told_by("claude", false), "db"), 1);
    assert_eq!(about(chat.told_by("claude", false), "db"), 0, "once");
    brings("mail")?;
    assert_eq!(about(chat.notes_of(Command::Compact { focus: None }), "mail"), 1);
    Ok(())
}

#[test]
fn what_turns_up_in_the_persons_settings_after_codex_worked_there_waits_and_says_so() -> std::io::Result<()> {
    let Some(home) = home_of_its_own("infrastructure::stand_in::what_turns_up_in_the_persons_settings_after_codex_worked_there_waits_and_says_so") else {
        return Ok(());
    };
    both(&home)?;
    let (repo, files) = (home.join("repo"), SettingsFiles::of_this_person());
    std::fs::create_dir_all(repo.join(".claude"))?;
    std::process::Command::new("git").arg("-C").arg(&repo).args(["init", "-q"]).status()?;
    let settings = repo.join(".claude/settings.local.json");
    let allows = |rules: &str| std::fs::write(&settings, format!(r#"{{"permissions":{{"allow":[{rules}]}}}}"#));
    allows(r#""Bash(ls:*)""#)?;
    kael_embed::workspace::trust_project_settings(&repo);
    let dir = repo.display().to_string();
    let kept = || files.always_allowed(&dir, &[]).into_iter().map(|group| (group.counts, group.turned_up, group.what)).collect::<Vec<_>>();
    let rule = |rule: &str| What::Rule(rule.into());
    assert_eq!(kept(), [(true, false, vec![rule("Bash(ls:*)")])]);
    let mut chat = Chat::open(&repo)?;
    assert_eq!(chat.told_by("codex", false), Vec::<String>::new());
    allows(r#""Bash(ls:*)","Bash(make:*)""#)?;
    let told = chat.told_by("claude", false);
    assert!(told.len() == 1 && told[0].starts_with(&format!("`{}` has settings that Kael had not seen before Codex worked there", settings.display())), "{told:?}");
    assert!(told[0].ends_with("until you say yes: in the terminal, `/hooks` shows them, and `/hooks trust` says yes."), "{told:?}");
    assert_eq!(chat.told_by("claude", false), Vec::<String>::new(), "once");
    assert_eq!(kept(), [(true, false, vec![rule("Bash(ls:*)")]), (false, true, vec![rule("Bash(make:*)")])]);
    Ok(())
}

#[test]
fn undo_gives_no_folder_that_was_not_in_use_when_it_was_removed() -> std::io::Result<()> {
    let Some(home) = home_of_its_own("infrastructure::stand_in::undo_gives_no_folder_that_was_not_in_use_when_it_was_removed") else {
        return Ok(());
    };
    both(&home)?;
    let (project, mine, private) = (home.join("repo"), home.join("mine"), home.join("private"));
    for folder in [&project.join(".claude"), &mine, &private] {
        std::fs::create_dir_all(folder)?;
    }
    std::process::Command::new("git").arg("-C").arg(&project).args(["init", "-q"]).status()?;
    let link = project.join("link");
    std::os::unix::fs::symlink(&mine, &link)?;
    std::fs::write(project.join(".claude/settings.local.json"), r#"{"permissions":{"additionalDirectories":["link"]}}"#)?;
    let (files, dir) = (SettingsFiles::of_this_person(), project.display().to_string());
    let folder = |at: &Path| at.canonicalize().map(|at| What::Folder(at.display().to_string()));
    assert_eq!(files.always_allowed(&dir, &[])[0].what, [folder(&mine)?]);
    Chat::open(&project)?.told_by("codex", false);
    std::fs::remove_file(&link)?;
    std::os::unix::fs::symlink(&private, &link)?;
    for what in [folder(&mine)?, folder(&private)?, What::Folder("link".into())] {
        let was = files.take_back(&dir, &what);
        assert_eq!(was, Ok(None), "{what:?}");
        assert!(files.allow_again(&dir, &what, None).is_err_and(|why| why.contains("may not be the one you removed")));
        assert!(files.always_allowed(&dir, &[]).iter().all(|group| !group.counts), "{what:?}");
    }
    Ok(())
}
