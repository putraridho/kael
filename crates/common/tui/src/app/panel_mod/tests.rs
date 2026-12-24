use std::path::{Path, PathBuf};

use super::found::{find, find_one, program, valid_name, PanelDef};
use super::ink::{ink_lines, paint, Span, Tone};
use crate::render::look::{Look, DARK};
use crate::render::{ColorDepth, Style};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jev-panel-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn panel(config: &Path, name: &str, manifest: &str) -> PathBuf {
    let dir = config.join("panels").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("panel.json"), manifest).unwrap();
    dir
}

fn def(dir: &Path, command: &[&str]) -> PanelDef {
    PanelDef { name: "test".into(), dir: dir.to_path_buf(), command: command.iter().map(|s| s.to_string()).collect(), about: String::new() }
}

fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

#[test]
fn panels_are_found_in_name_order_and_broken_ones_say_why() {
    let config = scratch("find");
    panel(&config, "team", r#"{ "command": ["python3", "panel.py"], "about": "Workers first\nsecond line" }"#);
    panel(&config, "alpha", r#"{ "command": ["./alpha.sh"] }"#);
    panel(&config, "empty", r#"{ "command": [] }"#);
    panel(&config, "blank", r#"{ "command": ["  "] }"#);
    panel(&config, "typo", r#"{ "comand": ["x"] }"#);
    panel(&config, "Upper", r#"{ "command": ["x"] }"#);
    panel(&config, "default", r#"{ "command": ["x"] }"#);
    std::fs::create_dir_all(config.join("panels/nofile")).unwrap();
    std::fs::create_dir_all(config.join("panels/.hidden")).unwrap();
    panel(&config, "huge", &format!(r#"{{ "command": ["x"], "about": "{}" }}"#, "a".repeat(20_000)));
    let found = find(&config);
    let names: Vec<&str> = found.panels.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["alpha", "team"]);
    assert_eq!(found.panels[1].about, "Workers first", "one line of about");
    let problems = found.problems.join("\n");
    for broken in ["Upper", "blank", "default", "empty", "huge", "nofile", "typo"] {
        assert!(problems.contains(&format!("{broken}: ")), "{broken} is reported: {problems}");
    }
    assert!(!problems.contains(".hidden"), "{problems}");
    assert!(problems.contains("unknown field"), "a misspelt key is named, not ignored: {problems}");
    assert!(find(&config.join("nothing-here")).panels.is_empty());
}

#[test]
fn one_panel_is_found_by_name_and_only_by_a_safe_one() {
    let config = scratch("find-one");
    panel(&config, "team", r#"{ "command": ["python3", "panel.py"] }"#);
    assert_eq!(find_one(&config, "team").unwrap().command, ["python3", "panel.py"]);
    assert!(find_one(&config, "gone").unwrap_err().contains("no panel named `gone`"));
    for bad in ["../team", "team/..", "/etc", "", "default", "off", "Team", "a b"] {
        assert!(find_one(&config, bad).is_err(), "{bad:?}");
        assert!(!valid_name(bad), "{bad:?}");
    }
    assert!(valid_name("my-panel_2"));
    assert!(!valid_name(&"a".repeat(33)));
}

#[test]
fn a_program_named_by_a_path_runs_from_the_panel_folder() {
    let dir = Path::new("/home/me/.config/kael/panels/team");
    assert_eq!(program(&def(dir, &["./panel.sh"])), dir.join("./panel.sh"));
    assert_eq!(program(&def(dir, &["bin/panel"])), dir.join("bin/panel"));
    assert_eq!(program(&def(dir, &["python3", "panel.py"])), Path::new("python3"));
    let absolute = std::env::temp_dir().join("panel");
    assert_eq!(program(&def(dir, &[&absolute.to_string_lossy()])), absolute);
}

#[test]
fn sgr_colours_become_the_theme_s_roles() {
    let lines = ink_lines("\x1b[1mTEAM\x1b[0m 3\n\x1b[31mfailed\x1b[39m ok \x1b[2mdim\x1b[22m\n\x1b[33;1mwait\x1b[m \x1b[32mdone\x1b[0m \x1b[36mnote\x1b[0m \x1b[90mgrey\x1b[0m", 10);
    let tones = |i: usize| lines[i].iter().map(|s| (s.text.as_str(), s.tone, s.bold)).collect::<Vec<_>>();
    assert_eq!(tones(0), [("TEAM", Tone::Ink, true), (" 3", Tone::Ink, false)]);
    assert_eq!(tones(1), [("failed", Tone::Alert, false), (" ok ", Tone::Ink, false), ("dim", Tone::Faint, false)]);
    assert_eq!(tones(2), [("wait", Tone::Decide, true), (" ", Tone::Ink, false), ("done", Tone::Added, false), (" ", Tone::Ink, false), ("note", Tone::Secondary, false), (" ", Tone::Ink, false), ("grey", Tone::Faint, false)]);
    let rich = ink_lines("\x1b[38;5;196mred256\x1b[0m \x1b[38;2;1;2;3mrgb\x1b[0m \x1b[48;5;4mbg\x1b[0m \x1b[4munder\x1b[0m", 1);
    assert_eq!(plain(&rich[0]), "red256 rgb bg under");
    assert!(rich[0].iter().all(|s| s.tone == Tone::Ink && !s.bold), "colours beyond the sixteen are dropped, not misread: {rich:?}");
}

#[test]
fn every_other_escape_and_control_is_dropped() {
    let junk = "\x1b[2J\x1b[Hclear\x1b[10;5Hmove\x1b]0;title\x07set\x1b]8;;https://x.test\x1b\\link\x1b]8;;\x1b\\ \x1bPdcs\x1b\\ok\r\x07bell\tTab\u{9b}c1\u{202e}rev\u{2066}x\x7f.";
    let lines = ink_lines(junk, 5);
    assert_eq!(lines.len(), 1);
    assert_eq!(plain(&lines[0]), "clearmovesetlink okbell Tabc1revx.");
    let painted = paint(&lines[0], 80, &Look::with(Style { enabled: true, terminal: true }, ColorDepth::TrueColor, DARK));
    let escapes: Vec<&str> = painted.split('\x1b').skip(1).collect();
    assert!(escapes.iter().all(|e| e.starts_with('[') && e.find(|c: char| c.is_ascii_alphabetic()).is_some_and(|at| e.as_bytes()[at] == b'm')), "only SGR reaches the screen: {painted:?}");
    assert!(!painted.contains('\r') && !painted.contains('\x07'));
}

#[test]
fn lines_are_limited_and_trailing_blank_ones_dropped() {
    assert_eq!(ink_lines("a\nb\n\n\n", 10).len(), 2);
    assert_eq!(ink_lines(&"x\n".repeat(1000), 7).len(), 7);
    assert!(ink_lines("", 5).is_empty());
    assert_eq!(ink_lines("a\r\nb", 5).iter().map(|l| plain(l)).collect::<Vec<_>>(), ["a", "b"], "CRLF output reads as lines");
}

#[test]
fn a_line_is_cut_to_the_panel_and_no_colour_means_no_escapes() {
    let off = Look::with(Style::off(), ColorDepth::TrueColor, DARK);
    let line = &ink_lines("\x1b[1;31mverylongword\x1b[0m and more", 1)[0];
    assert_eq!(paint(line, 8, &off), "verylon…");
    assert_eq!(paint(line, 80, &off), "verylongword and more");
    let wide = &ink_lines("界界界界", 1)[0];
    assert_eq!(crate::render::display_width(&paint(wide, 5, &off)), 5);
}

#[cfg(unix)]
mod running {
    use super::super::*;
    use super::*;
    use std::time::{Duration, Instant};
    use super::super::runner::{run_once, Outcome, OUTPUT_MOST, TIMEOUT};

    fn script(dir: &Path, name: &str, body: &str) -> PanelDef {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        def(dir, &[&format!("./{name}")])
    }

    /// Whether `pid` runs no more. One that ended is listed until its parent asks after it, which
    /// may be while this looks: where there is a `/proc`, one with no file in it is gone.
    fn gone(pid: i32) -> bool {
        // SAFETY: signal 0 only asks whether the process exists.
        if unsafe { libc::kill(pid, 0) } != 0 {
            return true;
        }
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => stat.rsplit(')').next().is_some_and(|r| r.trim_start().starts_with(['Z', 'X'])),
            Err(_) => Path::new("/proc/self/stat").exists(),
        }
    }

    #[test]
    fn it_reads_the_snapshot_in_its_folder_and_prints_lines() {
        let dir = scratch("run-ok");
        let d = script(&dir, "p.sh", "pwd; cat; echo; echo \"$KAEL_PANEL\"");
        let Outcome::Printed(out) = run_once(&d, "{\"version\":1}", TIMEOUT) else { panic!() };
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], std::fs::canonicalize(&dir).unwrap().to_string_lossy());
        assert_eq!(lines[1], "{\"version\":1}");
        assert_eq!(lines[2], "test");
    }

    #[test]
    fn a_failure_says_why_in_one_line() {
        let dir = scratch("run-fail");
        let d = script(&dir, "p.sh", "echo partial; echo 'Traceback: boom' >&2; echo more >&2; exit 3");
        assert_eq!(run_once(&d, "{}", TIMEOUT), Outcome::Failed("exited with 3: Traceback: boom".into()));
        let missing = def(&dir, &["./nope.sh"]);
        let Outcome::Failed(why) = run_once(&missing, "{}", TIMEOUT) else { panic!() };
        assert!(why.starts_with("could not start `./nope.sh`"), "{why}");
        let killed = script(&dir, "k.sh", "kill -9 $$");
        assert_eq!(run_once(&killed, "{}", TIMEOUT), Outcome::Failed("was stopped by a signal".into()));
    }

    #[test]
    fn a_panel_that_hangs_is_stopped_with_everything_it_started() {
        let dir = scratch("run-hang");
        let d = script(&dir, "p.sh", "sleep 30 & echo $! > child.pid; echo started; sleep 30");
        let at = Instant::now();
        assert_eq!(run_once(&d, "{}", Duration::from_millis(2500)), Outcome::Failed("took longer than 2.5s".into()));
        assert!(at.elapsed() < Duration::from_secs(6), "{:?}", at.elapsed());
        let child: i32 = std::fs::read_to_string(dir.join("child.pid")).unwrap().trim().parse().unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        while !gone(child) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(gone(child), "the panel's own child is stopped too");
    }

    #[test]
    fn a_panel_that_ignores_its_input_or_prints_too_much_is_still_read() {
        let dir = scratch("run-big");
        let d = script(&dir, "p.sh", "head -c 200000 /dev/zero | tr '\\0' 'x'; echo");
        let Outcome::Printed(out) = run_once(&d, &"y".repeat(500_000), TIMEOUT) else { panic!() };
        assert_eq!(out.len(), OUTPUT_MOST);
        let stdin_ignored = script(&dir, "q.sh", "echo fine");
        assert_eq!(run_once(&stdin_ignored, &"y".repeat(500_000), TIMEOUT), Outcome::Printed("fine\n".into()));
    }

    #[test]
    fn something_left_holding_its_output_does_not_hold_the_panel() {
        let dir = scratch("run-held");
        let d = script(&dir, "p.sh", "echo hi; (sleep 30) & exit 0");
        let at = Instant::now();
        assert_eq!(run_once(&d, "{}", Duration::from_millis(2500)), Outcome::Failed("something it started kept its output open".into()));
        assert!(at.elapsed() < Duration::from_secs(6), "{:?}", at.elapsed());
        let detached = script(&dir, "q.sh", "echo hi; (sleep 30 >/dev/null 2>&1 &); exit 0");
        assert_eq!(run_once(&detached, "{}", TIMEOUT), Outcome::Printed("hi\n".into()), "a child that let go of the output is no failure");
    }

    #[test]
    fn the_guide_s_example_panel_reads_a_real_snapshot() {
        if std::process::Command::new("python3").arg("--version").output().is_err() {
            eprintln!("no python3: the example panel is not tried");
            return;
        }
        use crate::app::screen_state::{Asked, ProviderChip, WorkerChip};
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/examples/panels/workers-first");
        let config = scratch("example");
        let dir = config.join("panels/workers-first");
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["panel.json", "panel.py"] {
            std::fs::copy(example.join(file), dir.join(file)).unwrap();
        }
        let d = find_one(&config, "workers-first").unwrap();
        let mut a = app();
        a.workers = vec![WorkerChip { id: "w7-1".into(), provider: "codex".into(), running: true, age_ms: 42_000, activity: Some("cargo test".into()), asks: Some(Asked { tool: "Bash".into(), detail: "ls".into(), answers_in_ms: None }), ..Default::default() }];
        a.providers = vec![ProviderChip { shared: None, name: "claude".into(), used: Some(42), window: Some("5h".into()), other: Some((18, "week".into())), cooling: None, via: None, credit: None }];
        a.context = Some(21);
        a.context_tokens = Some(41_203);
        let input = serde_json::to_string(&snapshot::snapshot(&a, 34, 30, Instant::now(), 1, true)).unwrap();
        let Outcome::Printed(out) = run_once(&d, &input, Duration::from_secs(5)) else { panic!("the example failed") };
        let shown: Vec<String> = ink_lines(&out, 50).iter().map(|l| plain(l)).collect();
        assert_eq!(shown, ["WORKERS 1", "? w1 codex  0:42", "  cargo test", "", "PLANS", "claude  42% 5h · 18% week", "", "CONTEXT  21% · 41k tokens"], "{out:?}");
        assert_eq!(ink_lines(&out, 50)[1][0].tone, Tone::Decide, "a worker that asks is in amber");
    }

    #[test]
    fn a_plan_shared_with_another_product_says_so_in_the_snapshot() {
        let mut a = app();
        a.providers = vec![crate::app::screen_state::ProviderChip { shared: Some("ChatGPT"), name: "codex".into(), used: Some(71), window: Some("5h".into()), other: None, cooling: None, via: None, credit: None }];
        let json = serde_json::to_value(snapshot::snapshot(&a, 34, 30, Instant::now(), 1, true)).unwrap();
        assert_eq!(json["plans"][0]["shared_with"], "ChatGPT");
        a.providers[0].shared = None;
        let json = serde_json::to_value(snapshot::snapshot(&a, 34, 30, Instant::now(), 1, true)).unwrap();
        assert!(json["plans"][0]["shared_with"].is_null());
    }

    fn settle(m: &mut PanelMod) {
        let until = Instant::now() + Duration::from_secs(5);
        while m.waiting() && Instant::now() < until {
            m.collect();
            std::thread::sleep(Duration::from_millis(20));
        }
        m.collect();
    }

    fn app() -> crate::app::screen_state::App {
        crate::app::screen_state::App::new(Path::new("/nonexistent").into(), crate::input::history::History::default(), kael_approval::domain::mode::Mode::Edit, "auto".into(), Vec::new())
    }

    #[test]
    fn it_runs_only_when_the_snapshot_changes_not_its_clock() {
        let dir = scratch("feed");
        let d = script(&dir, "p.sh", "echo run >> runs.log; echo '\\033[1mTEAM\\033[0m'");
        let mut m = PanelMod::start(d);
        let a = app();
        let now = Instant::now();
        m.feed(&snapshot::snapshot(&a, 34, 20, now, 1_000, true));
        settle(&mut m);
        m.feed(&snapshot::snapshot(&a, 34, 20, now, 9_000, true));
        settle(&mut m);
        let runs = || std::fs::read_to_string(dir.join("runs.log")).unwrap_or_default().lines().count();
        assert_eq!(runs(), 1, "only the clock moved");
        assert_eq!(m.shown().map(|l| plain(&l[0])), Some("TEAM".into()));
        m.feed(&snapshot::snapshot(&a, 40, 20, now, 9_000, true));
        settle(&mut m);
        assert_eq!(runs(), 2, "the panel got wider");
    }

    #[test]
    fn three_failures_in_a_row_stop_it_and_a_good_run_forgives_one() {
        let dir = scratch("give-up");
        let d = script(&dir, "p.sh", "if [ -f ok ]; then echo fine; else echo boom >&2; exit 1; fi");
        let mut m = PanelMod::start(d);
        let a = app();
        for width in [30, 31] {
            m.feed(&snapshot::snapshot(&a, width, 20, Instant::now(), 0, true));
            settle(&mut m);
        }
        assert!(!m.gave_up() && m.shown().is_none());
        assert_eq!(m.note().as_deref(), Some("panel test: exited with 1: boom"));
        std::fs::write(dir.join("ok"), "").unwrap();
        m.feed(&snapshot::snapshot(&a, 32, 20, Instant::now(), 0, true));
        settle(&mut m);
        assert!(m.note().is_none() && m.shown().is_some(), "a good run clears the failures");
        std::fs::remove_file(dir.join("ok")).unwrap();
        for width in [33, 34, 35] {
            m.feed(&snapshot::snapshot(&a, width, 20, Instant::now(), 0, true));
            settle(&mut m);
        }
        assert!(m.gave_up() && !m.waiting());
        assert_eq!(m.note().as_deref(), Some("panel test stopped: exited with 1: boom · /panel test tries again"));
        std::fs::write(dir.join("ok"), "").unwrap();
        m.feed(&snapshot::snapshot(&a, 36, 20, Instant::now(), 0, true));
        settle(&mut m);
        assert!(m.gave_up(), "a stopped panel is not run again until it is picked again");
        let runs_after = m.lines.clone();
        assert_eq!(runs_after.map(|l| plain(&l[0])), Some("fine".into()), "it kept the last good lines, but does not show them while stopped");
        assert!(m.shown().is_none());
    }
}
