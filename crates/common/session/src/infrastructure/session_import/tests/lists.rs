//! Which chats a list shows: this project's, of the person's own, by the name they have.

use super::*;

pub(super) const TYPED: &str = "{\"type\":\"user\",\"entrypoint\":\"cli\",\"message\":{\"role\":\"user\",\"content\":\"hello  there\"}}\n";

pub(super) fn all(homes: &Homes, project: &Path) -> Vec<Found> {
    discover(homes, project, &Source::ALL, &HashSet::new())
}

pub(super) fn titles(found: &[Found]) -> Vec<&str> {
    let mut titles: Vec<&str> = found.iter().map(|f| f.title.as_str()).collect();
    titles.sort_unstable();
    titles
}

/// A Codex thread of `project`; `more` is what else its first line says.
pub(super) fn codex_thread(homes: &Homes, project: &Path, id: &str, more: &str) {
    let meta = format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":{}{more}}}}}\n", json(project));
    let typed = format!("{{\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"text\":\"ask {id}\"}}]}}}}\n");
    write(&homes.codex.join(format!("sessions/2026/11/17/rollout-1-{id}.jsonl")), &(meta + &typed));
}

fn grok_chat(group: &Path, id: &str, summary: &str) {
    write(&group.join(id).join("summary.json"), summary);
    let update = format!("{{\"params\":{{\"update\":{{\"sessionUpdate\":\"user_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"ask {id}\"}}}}}}}}\n");
    write(&group.join(id).join("updates.jsonl"), &update);
}

#[test]
fn a_list_has_this_projects_chats_from_every_app() {
    let (homes, project) = home("discover");
    let claude = claude_project_dir(&homes.claude, &project);
    assert!(claude.to_string_lossy().ends_with("-work-my-app"), "{claude:?}");
    write(&claude.join("a.jsonl"), CLAUDE);
    write(&claude.join("notes.txt"), "no");
    write(&claude.join("agent-b.jsonl"), CLAUDE);
    codex_thread(&homes, &project, "mine", "");
    codex_thread(&homes, &project.join("elsewhere"), "other", "");
    let group = homes.grok.join("sessions/a-name-too-long");
    write(&group.join(".cwd"), &session_file::project_key(&project));
    grok_chat(&group, "g1", "{}");
    grok_chat(&homes.grok.join("sessions/%2Felsewhere"), "g2", "{}");
    let typed = |id: &str, folder: &Path| format!("{{\"display\":\"hi\",\"workspace\":{},\"conversationId\":\"{id}\"}}\n", json(folder));
    write(&homes.antigravity.join("history.jsonl"), &[typed("c-1", &project), typed("c-1", &project), typed("../out", &project), typed("c-2", &homes.claude)].concat());
    for id in ["c-1", "c-2"] {
        write(&homes.antigravity.join(format!("brain/{id}/.system_generated/logs/transcript.jsonl")), "{\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"content\":\"ask agy\"}\n");
    }
    let found = all(&homes, &project);
    assert_eq!(titles(&found), ["ask agy", "ask g1", "ask mine", "fix the parser"]);
    let codex = found.iter().find(|f| f.source == Source::Codex).unwrap();
    assert_eq!((codex.id.as_str(), codex.named), ("mine", false));
    assert_eq!(load(codex.source, &codex.path).unwrap().len(), 1);
    assert_eq!(titles(&discover(&homes, &project, &[Source::Grok], &HashSet::new())), ["ask g1"]);
}

#[test]
fn chats_that_a_program_had_are_not_the_persons() {
    let (homes, project) = home("programs");
    let claude = claude_project_dir(&homes.claude, &project);
    write(&claude.join("typed.jsonl"), TYPED);
    write(&claude.join("print.jsonl"), &TYPED.replace("\"cli\"", "\"sdk-cli\""));
    write(&claude.join("kael.jsonl"), &TYPED.replace("hello  there", "hi\\n\\n(kael: a note"));
    codex_thread(&homes, &project, "tui", ",\"originator\":\"codex-tui\",\"source\":\"cli\"");
    codex_thread(&homes, &project, "kael", ",\"originator\":\"kael\",\"source\":\"vscode\"");
    codex_thread(&homes, &project, "exec", ",\"source\":\"exec\"");
    codex_thread(&homes, &project, "helper", ",\"source\":{\"subagent\":\"review\"}");
    let group = homes.grok.join("sessions").join(session_file::project_key(&project).bytes().map(|b| format!("%{b:02X}")).collect::<String>());
    grok_chat(&group, "g-typed", "{\"generated_title\":\"\",\"session_summary\":\"Greets\"}");
    grok_chat(&group, "g-copy", "{\"session_kind\":\"fork\"}");
    grok_chat(&group, "g-print", "{\"session_kind\":\"headless\"}");
    assert_eq!(titles(&all(&homes, &project)), ["Greets", "ask g-copy", "ask tui", "hello there"]);
}

#[test]
fn a_copy_kael_made_is_not_listed_whatever_its_file_says() {
    let (homes, project) = home("kaels");
    codex_thread(&homes, &project, "one", ",\"originator\":\"codex-tui\"");
    codex_thread(&homes, &project, "two", ",\"originator\":\"codex-tui\"");
    let kaels = HashSet::from(["two".to_string()]);
    assert_eq!(titles(&discover(&homes, &project, &Source::ALL, &kaels)), ["ask one"]);
}

#[test]
fn what_a_stopped_message_left_of_a_copy_is_not_listed() {
    let (homes, project) = home("left");
    codex_thread(&homes, &project, "orig", "");
    let base = ",\"originator\":\"codex-tui\",\"history_base\":{\"thread_id\":\"orig\",\"end_byte_offset\":9}";
    codex_thread(&homes, &project, "copy", base);
    let of = |id: &str| homes.codex.join(format!("sessions/2026/11/17/rollout-1-{id}.jsonl"));
    let first_line = |id: &str| std::fs::read_to_string(of(id)).unwrap().lines().next().unwrap().to_string() + "\n";
    write(&of("unused"), &first_line("copy").replace("\"copy\"", "\"unused\""));
    codex_thread(&homes, &project, "note\\n\\n(kael: x", base);
    let group = homes.grok.join("sessions/here");
    write(&group.join(".cwd"), &session_file::project_key(&project));
    let copied = |used: &str| format!("{{\"session_kind\":\"fork\",\"forked_at\":\"2026-12-26T12:31:56.2Z\",\"last_active_at\":\"2026-12-26T12:{used}.0Z\"}}");
    grok_chat(&group, "g-unused", &copied("30:00"));
    grok_chat(&group, "g-used", &copied("40:00"));
    grok_chat(&group, "g-kaels", &copied("40:00"));
    let update = group.join("g-kaels/updates.jsonl");
    let first = std::fs::read_to_string(&update).unwrap();
    let answer = "{\"params\":{\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"ok\"}}}}\n";
    write(&update, &format!("{first}{answer}{}", first.replace("ask g-kaels", "more\\n\\n(kael: a note")));
    assert_eq!(titles(&all(&homes, &project)), ["ask copy", "ask g-used", "ask orig"]);
}

#[test]
fn a_name_given_in_the_app_is_the_title() {
    let (homes, project) = home("names");
    let claude = claude_project_dir(&homes.claude, &project);
    let named = |ai: &str| format!("{TYPED}{{\"type\":\"custom-title\",\"customTitle\":\"My name\"}}\n{{\"type\":\"ai-title\",\"aiTitle\":\"{ai}\"}}\n");
    write(&claude.join("a.jsonl"), &named("Greeting"));
    codex_thread(&homes, &project, "t", "");
    write(&homes.codex.join("session_index.jsonl"), "{\"id\":\"t\",\"thread_name\":\"old\"}\nnot json\n{\"id\":\"t\",\"thread_name\":\"new\"}\n");
    let found = all(&homes, &project);
    assert_eq!(titles(&found), ["My name", "new"]);
    assert!(found.iter().all(|f| f.named));
}

#[test]
fn folders_whose_names_come_out_the_same_keep_their_chats_apart() {
    let (homes, project) = home("twins");
    let twin = project.with_file_name("my-app");
    std::fs::create_dir_all(twin.join("src")).unwrap();
    std::fs::create_dir_all(project.join("src")).unwrap();
    let dir = claude_project_dir(&homes.claude, &project);
    assert_eq!(dir, claude_project_dir(&homes.claude, &twin));
    let of = |folder: &Path, prompt: &str| TYPED.replace("\"entrypoint\"", &format!("\"cwd\":{},\"entrypoint\"", json(folder))).replace("hello  there", prompt);
    write(&dir.join("a.jsonl"), &of(&project.join("src"), "mine"));
    write(&dir.join("b.jsonl"), &of(&twin, "the twin's"));
    write(&dir.join("c.jsonl"), &of(Path::new("/gone/since"), "from a folder that is gone"));
    assert_eq!(titles(&all(&homes, &project)), ["from a folder that is gone", "mine"]);
}

#[test]
fn a_folder_with_a_long_name_is_found_by_its_beginning() {
    let (homes, project) = home("long");
    let deep = project.join("d".repeat(120)).join("e".repeat(120));
    std::fs::create_dir_all(&deep).unwrap();
    let whole = claude_project_dir(&homes.claude, &deep);
    let name = whole.file_name().unwrap().to_str().unwrap();
    write(&whole.with_file_name(format!("{}-1x2y3z", &name[..CLAUDE_NAME])).join("a.jsonl"), TYPED);
    write(&whole.with_file_name(format!("{}Q", &name[..CLAUDE_NAME])).join("b.jsonl"), TYPED);
    assert_eq!(all(&homes, &deep).len(), 1);
}

#[test]
fn a_folder_is_named_as_claude_code_names_it() {
    assert_eq!(claude_name("/home/me/my.app"), "-home-me-my-app");
    assert_eq!(claude_name(r"\\?\C:\work\app"), "C--work-app", "not in the long form of a path");
    assert_eq!(claude_name("/é/🚀"), "-----", "an emoji is two characters there");
}

#[test]
fn a_chat_that_begins_with_a_big_picture_is_listed() {
    let (homes, project) = home("picture");
    let blocks = format!("[{{\"type\":\"image\",\"data\":\"{}\"}},{{\"type\":\"text\",\"text\":\"what is this\"}}]", "x".repeat(5 * 1024 * 1024));
    write(&claude_project_dir(&homes.claude, &project).join("a.jsonl"), &TYPED.replace("\"hello  there\"", &blocks));
    assert_eq!(titles(&all(&homes, &project)), ["what is this"]);
}

#[test]
fn many_chats_of_one_app_leave_room_for_the_others() {
    let (homes, project) = home("many");
    write(&claude_project_dir(&homes.claude, &project).join("old.jsonl"), TYPED);
    std::thread::sleep(std::time::Duration::from_millis(20));
    for n in 0..MAX_FOUND + 5 {
        codex_thread(&homes, &project, &format!("t{n}"), "");
    }
    let found = all(&homes, &project);
    assert_eq!(found.iter().filter(|f| f.source == Source::Codex).count(), MAX_FOUND);
    assert_eq!(found.last().map(|f| f.source), Some(Source::ClaudeCode));
}

#[test]
fn the_newest_chat_comes_first() {
    let (homes, project) = home("order");
    for (id, secs) in [("old", 100), ("new", 300), ("mid", 200)] {
        codex_thread(&homes, &project, id, "");
        let file = std::fs::File::options().append(true).open(homes.codex.join(format!("sessions/2026/11/17/rollout-1-{id}.jsonl"))).unwrap();
        file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
    }
    let found = all(&homes, &project);
    assert_eq!(found.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["new", "mid", "old"]);
}

#[test]
fn an_app_can_keep_its_files_elsewhere() {
    let env = |name: &str| match name {
        "CODEX_HOME" => Some("/else/codex".to_string()),
        "GROK_HOME" => Some(String::new()),
        _ => None,
    };
    let homes = Homes::of(Path::new("/me"), &env);
    assert_eq!((homes.codex, homes.grok, homes.claude), ("/else/codex".into(), "/me/.grok".into(), "/me/.claude".into()));
}

#[test]
fn a_chat_is_read_again_as_it_is_now() {
    let (homes, project) = home("now");
    codex_thread(&homes, &project, "t", "");
    let path = all(&homes, &project)[0].path.clone();
    let chat = |path: &Path| OwnChat { provider: ProviderId::Codex, thread: "t".into(), path: path.to_path_buf(), turns: 1 };
    assert_eq!(chat_now(&chat(&path)).unwrap().turns.len(), 1);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(chat_now(&chat(&path)), None);
}
