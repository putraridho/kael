use super::*;

/// A folder under the OS temp dir that Claude Code would ask about because it is outside the
/// project (on Unix `/tmp/spike`, on Windows `<temp>\spike`).
fn spike_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("spike")
}

/// A request for a `touch` in [`spike_dir`], which Claude Code asked about because the path is
/// outside the allowed folders.
fn blocked_touch(command: &str) -> PermissionRequest {
    PermissionRequest { blocked_path: Some(spike_dir().join("outside.txt").to_string_lossy().into_owned()), ..request("Bash", command) }
}

fn console_in(project: &std::path::Path, key: AnswerKey) -> (Console, Buf) {
    let err = Buf::default();
    let cfg = ConsoleConfig { out_style: Style::off(), err_style: Style::off(), width: 100, live: false, project: project.to_path_buf(), stream_answers: true };
    (Console::new(Box::new(Buf::default()), Box::new(err.clone()), cfg).with_key_reader(presses(key).0), err)
}

#[test]
fn always_for_a_path_blocked_call_saves_the_folder_and_says_exactly_what_was_saved() {
    let dir = tmp_project("blocked");
    let spike = spike_dir();
    let outside = spike.join("outside.txt");
    let (mut c, err) = console_in(&dir, AnswerKey::Always);
    let d = ask(&mut c, &blocked_touch(&format!("touch {}", outside.display())));
    assert_eq!(d, Some(Decision::AllowAlways));
    let e = err.text();
    assert!(e.contains("[a] Always for Bash(touch:*)"), "{e}");
    assert!(e.contains(&format!("[a] also lets Claude Code use everything in the folder {}", spike.display())), "{e}");
    assert!(e.trim_end().ends_with(&format!("✓ allowed, and always in this project: Bash(touch:*) and folder {}", spike.display())), "{e}");
    let saved = kael_approval::infrastructure::claude_settings_file::load(&kael_approval::domain::settings_document::local_settings_path(&dir)).unwrap();
    assert_eq!(saved.list(kael_approval::domain::settings_document::List::Directories), [spike.to_string_lossy().as_ref()]);
    assert_eq!(saved.list(kael_approval::domain::settings_document::List::Allow), ["Bash(touch:*)"], "rule and folder in one write");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_folder_alone_is_offered_when_the_command_has_no_safe_rule() {
    let dir = tmp_project("blocked-alone");
    let spike = spike_dir();
    let outside = spike.join("outside.txt");
    let (c, err) = console_in(&dir, AnswerKey::Always);
    let (keys, offered) = presses(AnswerKey::Always);
    let mut c = c.with_key_reader(keys);
    let d = ask(&mut c, &blocked_touch(&format!("bash -c 'touch {}'", outside.display())));
    assert_eq!(*offered.lock().unwrap(), vec![true]);
    assert_eq!(d, Some(Decision::AllowAlways));
    assert!(err.text().trim_end().ends_with(&format!("✓ allowed, and always in this project: folder {}", spike.display())), "{}", err.text());
    let saved = kael_approval::infrastructure::claude_settings_file::load(&kael_approval::domain::settings_document::local_settings_path(&dir)).unwrap();
    assert_eq!(saved.list(kael_approval::domain::settings_document::List::Directories), [spike.to_string_lossy().as_ref()]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_plain_yes_for_a_path_blocked_call_saves_nothing_and_a_broad_folder_is_not_offered() {
    let dir = tmp_project("blocked-yes");
    let (mut c, _) = console_in(&dir, AnswerKey::Yes);
    assert_eq!(ask(&mut c, &blocked_touch("touch /tmp/spike/outside.txt")), Some(Decision::Allow));
    assert!(!kael_approval::domain::settings_document::local_settings_path(&dir).exists());
    let (c, err) = console_in(&dir, AnswerKey::Yes);
    let (keys, offered) = presses(AnswerKey::Yes);
    let mut c = c.with_key_reader(keys);
    let broad = PermissionRequest { blocked_path: Some("/etc/hosts".into()), ..request("Bash", "touch /etc/hosts") };
    ask(&mut c, &broad);
    assert_eq!(*offered.lock().unwrap(), vec![false]);
    assert!(err.text().contains("can't remember this one: the folder it touches is too broad"), "{}", err.text());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_console_saves_nothing_and_prints_the_answer_only_once_the_engine_has_settled_it() {
    let dir = tmp_project("settled");
    let (mut c, err) = console_in(&dir, AnswerKey::Always);
    let req = blocked_touch("touch /tmp/spike/outside.txt");
    let offer = offer_for(&c, &req);
    assert_eq!(wait(c.ask_permission(&req, &offer)), Some(Decision::AllowAlways));
    assert!(!err.text().contains('\u{2713}'), "no answer line before the save: {}", err.text());
    assert!(!kael_approval::domain::settings_document::local_settings_path(&dir).exists(), "the console saves nothing itself");
    c.permission_settled(&req, &Settled::NotSaved(settings_document::SettingsError("settings: cannot write it".into())));
    let e = err.text();
    assert!(e.contains("✓ allowed\n") && e.contains("nothing was saved") && !e.contains("always in this project:"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_that_cannot_be_saved_still_allows_once_and_says_so() {
    let dir = tmp_project("blocked-fail");
    std::fs::write(dir.join(".claude"), "x").unwrap();
    let (mut c, err) = console_in(&dir, AnswerKey::Always);
    let d = ask(&mut c, &blocked_touch("touch /tmp/spike/outside.txt"));
    assert_eq!(d, Some(Decision::Allow));
    let e = err.text();
    assert!(e.contains("[permissions]") && e.contains("allowed this once, nothing was saved"), "{e}");
    assert!(!e.contains("always in this project:"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}
