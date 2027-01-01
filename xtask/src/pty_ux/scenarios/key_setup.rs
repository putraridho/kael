//! Scenarios: `kael key` (add, check, show, remove) and the first start's one question.

use super::prelude::*;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(key_asks_without_showing_the_key_checks_it_and_saves_it_owner_only),
    scenario!(key_status_and_remove_say_where_the_key_is_and_take_it_out),
    scenario!(a_piped_key_is_checked_and_a_refused_one_is_not_saved),
    scenario!(the_first_start_asks_for_a_key_once_and_enter_skips_it),
    scenario!(a_plain_narrow_terminal_gets_no_colour_and_no_cursor_moves),
];

const KEY: &str = "ts_demo_not_a_real_key";

fn key_file(w: &World) -> String {
    path_in(&w.home, ".kael.env")
}

fn key_setup(p: &mut Pty, key: &str) -> R<()> {
    p.expect("paste your Jev key", 15, "the empty field")?;
    p.send(key)?;
    p.expect(&format!("{} characters", key.chars().count()), 10, "a dot for each character and a count")?;
    if p.printed().contains(key) {
        fail!("the key must never be shown:\n{}", p.screen_tail());
    }
    p.send("\r")
}

fn key_asks_without_showing_the_key_checks_it_and_saves_it_owner_only(w: &World) -> R {
    std::fs::write(key_file(w), "# my keys\nDEEPSEEK_API_KEY=d\nTYPESAFE_API_KEY=ts_old_key_0123\n")?;
    let mut p = Pty::start(w, &["key"], "key", Some(w.env(&[("JEV_API_KEY", None)])), 100, 30)?;
    p.expect("…0123", 15, "the key in use, by its last characters only")?;
    p.expect("console.typesafe.ai, under API Keys", 15, "where a key comes from")?;
    key_setup(&mut p, "ts_refused_key_1")?;
    p.expect("Jev turned that key down", 15, "a refused key is said to be refused")?;
    key_setup(&mut p, "nope")?;
    p.expect("too short", 10, "a key too short to be one is asked for again")?;
    key_setup(&mut p, KEY)?;
    p.expect("Key saved. Jev accepted it.", 15, "the key was checked with Jev")?;
    p.expect("~/.kael.env", 15, "where it went")?;
    p.expect("only you can read it", 15, "who can read it")?;
    p.expect("kael key remove", 15, "how to remove it")?;
    let code = p.wait_exit(10)?;
    let text = read(&key_file(w))?;
    if code != 0 || text != format!("# my keys\nDEEPSEEK_API_KEY=d\nJEV_API_KEY={KEY}\n") {
        fail!("exit {code}; the key file should keep the other lines, drop the old key and hold the new one:\n{text}");
    }
    if mode_of(&key_file(w))? & 0o777 != 0o600 {
        fail!("the key file should be readable by its owner only");
    }
    if p.printed().contains(KEY) || p.printed().contains("ts_refused_key_1") {
        fail!("no key may ever be printed:\n{}", p.screen_tail());
    }
    let mut s = Pty::start(w, &["key"], "key-stop", Some(w.env(&[("JEV_API_KEY", None), ("NO_COLOR", Some("1"))])), 100, 30)?;
    s.expect("keep the current key", 15, "the question when a key is set")?;
    s.send("\x1b[200~JEV_API_KEY=ts_slow_key_0001\nDEEPSEEK_API_KEY=sk-other-secret\x1b[201~\r")?;
    s.expect("more than one line", 10, "a paste of two lines is refused, never joined into one key")?;
    s.send("\x1b[200~ts_slow_key_0002\x1b[201~\r")?;
    s.expect("Checking the key with Jev", 10, "the check starts")?;
    s.send("\x1b")?;
    s.expect("Stopped the check, so nothing was saved", 10, "Esc stops the check at once, even with the pulse held still")?;
    s.send("\x1b")?;
    let code = s.wait_exit(10)?;
    if s.printed().contains("sk-other-secret") || s.printed().contains("ts_slow_key") {
        fail!("no pasted text may ever be printed:\n{}", s.screen_tail());
    }
    if code != 130 || read(&key_file(w))? != text {
        fail!("a stopped check should save nothing: exit {code}\n{}", read(&key_file(w))?);
    }
    let mut q = Pty::start(w, &["key"], "key-esc", Some(w.env(&[("JEV_API_KEY", None)])), 100, 30)?;
    q.expect("keep the current key", 15, "what Enter does when a key is set")?;
    q.send("\x1b")?;
    q.expect("Cancelled. Nothing changed.", 10, "Esc cancels")?;
    let code = q.wait_exit(10)?;
    if code != 130 || read(&key_file(w))? != text {
        fail!("Esc should leave the file as it was and exit 130, got {code}");
    }
    Ok(())
}

fn key_status_and_remove_say_where_the_key_is_and_take_it_out(w: &World) -> R {
    let env = || Some(w.env(&[("JEV_API_KEY", None)]));
    let none = run_cli_with(w, &["key", "status"], env(), None, 15)?;
    if none.code != 1 || !none.stdout.contains("○ not set") || !none.stdout.contains("console.typesafe.ai") {
        fail!("status with no key: exit {} {}", none.code, none.stdout);
    }
    std::fs::write(key_file(w), format!("A=1\nJEV_API_KEY={KEY}\n"))?;
    let set = run_cli_with(w, &["key", "status"], env(), None, 15)?;
    if set.code != 0 || !set.stdout.contains("✓ set") || !set.stdout.contains("…_key") || !set.stdout.contains("~/.kael.env") || set.stdout.contains(KEY) {
        fail!("status with a key: exit {} {}", set.code, set.stdout);
    }
    let shell = run_cli_with(w, &["key", "status"], None, None, 15)?;
    if !shell.stdout.contains("your shell (JEV_API_KEY)") {
        fail!("a key the shell sets should be named as the shell's: {}", shell.stdout);
    }
    let unasked = run_cli_with(w, &["key", "remove"], env(), Some(""), 15)?;
    if unasked.code != 2 || !read(&key_file(w))?.contains("JEV_API_KEY") {
        fail!("a remove that cannot ask should want --yes and change nothing: exit {} {}", unasked.code, unasked.stderr);
    }
    let mut p = Pty::start(w, &["key", "remove"], "key-remove", env(), 100, 30)?;
    p.expect("…_key", 15, "which key would go")?;
    p.expect("REMOVE THIS KEY?", 15, "the question before a remove")?;
    p.send("y")?;
    p.expect("Removed the key from ~/.kael.env.", 10, "what was removed")?;
    p.wait_exit(10)?;
    if read(&key_file(w))? != "A=1\n" {
        fail!("only the key line should go");
    }
    Ok(())
}

fn a_piped_key_is_checked_and_a_refused_one_is_not_saved(w: &World) -> R {
    let env = || Some(w.env(&[("JEV_API_KEY", None)]));
    let refused = run_cli_with(w, &["key"], env(), Some("ts_refused_key_2\n"), 15)?;
    if refused.code != 2 || exists(&key_file(w)) {
        fail!("a refused key should be left unsaved with exit 2: exit {} {}", refused.code, refused.stderr);
    }
    let empty = run_cli_with(w, &["key"], env(), Some(""), 15)?;
    if empty.code != 2 || exists(&key_file(w)) {
        fail!("an empty pipe should fail with exit 2 so a script stops: exit {} {}", empty.code, empty.stderr);
    }
    let piped = run_cli_with(w, &["key"], env(), Some(&format!("JEV_API_KEY={KEY}\n")), 15)?;
    if piped.code != 0 || read(&key_file(w))? != format!("JEV_API_KEY={KEY}\n") {
        fail!("a piped key, even a whole setting line, should be saved: exit {} {}", piped.code, piped.stderr);
    }
    let usage = run_cli_with(w, &["key", KEY], env(), None, 15)?;
    if usage.code != 2 || usage.stderr.contains(KEY) && !usage.stderr.contains("unexpected argument") {
        fail!("a key on the command line is refused: exit {} {}", usage.code, usage.stderr);
    }
    Ok(())
}

fn the_first_start_asks_for_a_key_once_and_enter_skips_it(w: &World) -> R {
    let env = || Some(w.env(&[("JEV_API_KEY", None)]));
    std::fs::remove_file(path_in(&w.jev_state(), "first-run-done"))?;
    let mut p = Pty::start(w, &[&w.repo], "first-key", env(), 100, 30)?;
    p.expect("WELCOME TO KAEL", 15, "the first start's own screen")?;
    p.expect("skip", 15, "how to skip it")?;
    p.send("\r")?;
    prompt_ready(&mut p, 20)?;
    p.expect("No Jev key, so Kael picks", 10, "the skip, said again once the screen is up")?;
    if !wait_until(&mut p, |p| re(r"(?m)(^|\s)(ask mode|ASK\b)").is_match(&p.printed()), 10)? {
        fail!("a first session starts in ask mode:\n{}", p.tail());
    }
    quit_with_ctrl_d(&mut p)?;
    let mut q = Pty::start(w, &[&w.repo], "second-start", env(), 100, 30)?;
    prompt_ready(&mut q, 20)?;
    if q.printed().contains("WELCOME TO KAEL") || exists(&key_file(w)) {
        fail!("a skip is remembered and writes no key file");
    }
    quit_with_ctrl_d(&mut q)
}

/// The escape sequences printed that colour text or move the cursor, as `ESC [ … final` strings.
fn painting_or_moving(raw: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = raw;
    while let Some(at) = rest.find("\x1b[") {
        let tail = &rest[at + 2..];
        let end = tail.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(tail.len());
        let seq = &tail[..(end + 1).min(tail.len())];
        if !seq.starts_with('?') {
            found.push(format!("ESC[{seq}"));
        }
        rest = &tail[end.min(tail.len())..];
    }
    found
}

fn a_plain_narrow_terminal_gets_no_colour_and_no_cursor_moves(w: &World) -> R {
    let env = Some(w.env(&[("JEV_API_KEY", None), ("NO_COLOR", Some("1")), ("TERM", Some("dumb")), ("COLUMNS", Some("60"))]));
    let mut p = Pty::start(w, &["key"], "key-plain", env, 60, 30)?;
    key_setup(&mut p, KEY)?;
    p.expect("Key saved. Jev accepted it.", 15, "the save, said in plain text")?;
    p.expect("[esc]", 1, "keys written as plain keycaps")?;
    let code = p.wait_exit(10)?;
    let raw = text(&p.raw);
    let escapes = painting_or_moving(&raw);
    if code != 0 || !escapes.is_empty() {
        fail!("exit {code}; a dumb terminal with NO_COLOR should get no colour or cursor moves, got {escapes:?}");
    }
    if let Some(wide) = strip_known_escapes(&raw).split(['\r', '\n']).find(|line| line.chars().count() > 60) {
        fail!("a line wider than the 60 columns: {wide:?}");
    }
    if read(&key_file(w))? != format!("JEV_API_KEY={KEY}\n") || raw.contains(KEY) {
        fail!("the key should be saved and never printed");
    }
    Ok(())
}
