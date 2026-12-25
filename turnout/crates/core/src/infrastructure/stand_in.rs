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
