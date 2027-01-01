//! `kael plugins`: what `/plugins` does, from the shell. It shows what an answer would do, and asks.

use std::collections::BTreeSet;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::plugin_add::Stop;
use kael_shared::infrastructure::{env_file, jsonl_log, system_host::SystemHost};

use super::plugin_host::Plugins;
use super::plugin_lines::{names, Does, Line, Typed};
use crate::render::look::Look;
use crate::render::Style;
use crate::views::plugin_screen::{in_the_shell, Shelf};

/// Do what `words` say in the folder `dir`. `yes`: without a question. Exit code: 0 done or shown, 1
/// refused or failed, 2 not confirmed.
pub fn run(words: &[String], yes: bool, dir: &Path, style: Style, width: usize) -> i32 {
    let who = who_answers(yes, std::io::stdin().is_terminal(), kael_backend::is_in_a_turn());
    let (stop, is_asking) = (Stop::default(), Arc::new(AtomicBool::new(false)));
    stop_on_ctrl_c(stop.clone(), is_asking.clone());
    let ask = |question: &str| {
        eprint!("{question} [y/N] ");
        let _ = std::io::stderr().flush();
        let mut answer = String::new();
        is_asking.store(true, Ordering::Relaxed);
        let _ = std::io::stdin().lock().read_line(&mut answer);
        is_asking.store(false, Ordering::Relaxed);
        matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
    };
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
    let host = Plugins { dir: dir.into(), home, local_only: is_local_only(dir) };
    let (code, said) = answer(&host, words, who.refuses_all(), &stop, |question| match who {
        Who::SaidYes => Ok(true),
        Who::Asked => Ok(ask(question)),
        Who::Nobody(why) => Err(why),
        Who::InATurn => Err(IN_A_TURN),
    }, &mut |page| say(who.reads_errors_only(std::io::stdout().is_terminal()), page), (width, &Look::new(style)));
    say(code != 0, &said);
    code
}

/// Print it, also where nobody reads on, as in `kael plugins | head`.
fn say(is_error: bool, text: &str) {
    let _ = if is_error { writeln!(std::io::stderr(), "{text}") } else { writeln!(std::io::stdout(), "{text}") };
}

/// Who answers the question.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Who {
    SaidYes,
    Asked,
    /// Nobody, and why.
    Nobody(&'static str),
    /// An AI at work.
    InATurn,
}

const IN_A_TURN: &str = "an AI's turn runs this (KAEL_TURN is set), and only you can say yes. Run it yourself in a terminal";

impl Who {
    /// Why nothing is changed at all, also not what comes without a question.
    fn refuses_all(self) -> Option<&'static str> {
        (self == Self::InATurn).then_some(IN_A_TURN)
    }

    /// Whether the page goes where the question does, because the person sees nothing of the output.
    fn reads_errors_only(self, is_a_terminal: bool) -> bool {
        self == Self::Asked && !is_a_terminal
    }
}

/// An AI at work can run this command too, and with `--yes` it would give itself the yes that is the
/// person's to give. So nothing is done from inside a turn.
fn who_answers(yes: bool, is_a_terminal: bool, is_in_a_turn: bool) -> Who {
    match () {
        () if is_in_a_turn => Who::InATurn,
        () if yes => Who::SaidYes,
        () if is_a_terminal => Who::Asked,
        () => Who::Nobody("run it in a terminal to be asked, or pass --yes"),
    }
}

/// Ctrl+C ends Kael while it asks. While an AI's command runs it stops only that, so that Kael can
/// still say what became of the plugin; the second one ends Kael too.
fn stop_on_ctrl_c(stop: Stop, is_asking: Arc<AtomicBool>) {
    const STOPPED: i32 = 130;
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
    std::thread::spawn(move || runtime.block_on(async {
        while tokio::signal::ctrl_c().await.is_ok() {
            if is_asking.load(Ordering::Relaxed) || stop.swap(true, Ordering::Relaxed) {
                std::process::exit(STOPPED);
            }
        }
    }));
}

/// Whether the person's rules keep Kael from asking anybody on the web, as in a session.
fn is_local_only(dir: &Path) -> bool {
    let is_set = env_file::lookup("JEV_LOCAL_ONLY").is_some_and(|set| matches!(set.trim(), "1" | "on" | "true" | "yes"));
    is_set || kael_turn::application::privacy_files::load(&SystemHost, jsonl_log::state_dir().as_deref(), dir).0.local_only()
}

/// `refuses`: why nothing may be changed here. `ask`: the person's answer to a question, or why there is nobody to ask.
fn answer(host: &Plugins, words: &[String], refuses: Option<&str>, stop: &Stop, ask: impl Fn(&str) -> Result<bool, &'static str>, show: &mut dyn FnMut(&str), (width, lk): (usize, &Look)) -> (i32, String) {
    let shelf = Shelf { is_in_shell: true, ..host.shelf() };
    let all = words.join(" ");
    let does = Does::in_line(&shelf, &all);
    let rest = words.get(1..).unwrap_or_default().join(" ");
    let Some(does) = does else {
        let all = if all == "list" && !shelf.has(&all) { "" } else { &all };
        if all == "help" && !shelf.has_any(all) {
            return (0, "What there is to type: kael --help".into());
        }
        let text = shelf.text(all, width, lk);
        return if all.is_empty() || shelf.has(all) || shelf.has_any(all) { (0, text) } else { (1, format!("{text}\nWhat else there is to type: kael --help")) };
    };
    if rest.is_empty() {
        return (2, format!("name a plugin: kael plugins {} <name>", words[0]));
    }
    if let Some(why) = refuses {
        return (2, format!("nothing is done: {why}"));
    }
    let line = Line::of(&rest, host.home.as_deref(), &host.dir);
    let mut shown = BTreeSet::new();
    for _ in 0..2 {
        match host.typed(does, &shelf, &line, &shown, stop, (width, lk)) {
            Err(why) => return (1, in_the_shell(&visible(&why))),
            Ok(Typed::Done(done)) => return (0, in_the_shell(&visible(&done))),
            Ok(Typed::ToRead { page, end, to, mark }) => {
                let Some(mark) = mark else {
                    show(&page);
                    return (1, if end.is_empty() { "nothing is done".into() } else { in_the_shell(&end) });
                };
                show(&page);
                let of = if to.is_empty() { String::new() } else { format!(" {} {}", does.whom(), names(&to)) };
                match ask(&format!("{}{of}?", does.question())) {
                    Ok(true) => shown.insert(mark),
                    Ok(false) => return (2, "left as it is".into()),
                    Err(why) => return (2, format!("nothing is done: {why}")),
                };
            }
        }
    }
    (1, "it changed while you were reading it. Try again".into())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use kael_testkit::temp_folder::Dir;

    fn write(file: &Path, text: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    #[test]
    fn an_ai_at_work_changes_nothing_here() {
        assert_eq!(who_answers(true, true, true).refuses_all(), Some(IN_A_TURN), "`off` asks nothing, and is refused too");
        assert!([who_answers(true, false, false), who_answers(false, true, false), who_answers(false, false, false)].iter().all(|who| who.refuses_all().is_none()));
    }

    #[test]
    fn a_plugin_is_shown_and_nothing_is_done_without_a_yes() {
        let home = Dir::new();
        let done = in_a_home("shows_and_does_nothing", home.path());
        assert!(done.status.success(), "{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    }

    #[test]
    #[ignore = "run by a_plugin_is_shown_and_nothing_is_done_without_a_yes"]
    fn shows_and_does_nothing() {
        let shop = Dir::new();
        write(&shop.path().join("shop/.claude-plugin/marketplace.json"), r#"{"name":"shop","plugins":[{"name":"demo","source":"./demo"}]}"#);
        write(&shop.path().join("shop/demo/.mcp.json"), r#"{"mcpServers":{"srv":{"command":"srv --all"}}}"#);
        let host = Plugins { dir: shop.path().into(), home: Some(shop.path().into()), local_only: false };
        let lk = Look::new(Style::off());
        let run = |line: &str, says: Result<bool, &'static str>| {
            let (asked, mut pages) = (std::cell::RefCell::new(Vec::new()), String::new());
            let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
            let (code, said) = answer(&host, &words, None, &Stop::default(), |question| { asked.borrow_mut().push(question.to_string()); says }, &mut |page| pages.push_str(page), (80, &lk));
            (code, said, pages, asked.into_inner())
        };
        let nobody = Err("nobody is here");
        let (code, said, pages, asked) = run("add ./shop demo", nobody);
        assert_eq!((code, asked.len()), if said.contains("No AI") || said.contains("None of the AIs") { (1, 0) } else { (2, 1) }, "{said}");
        assert!([&pages, &said].iter().any(|text| text.contains("srv --all")), "{pages}{said}");
        assert_eq!(run("add ./shop demo", Ok(false)).0, code);
        assert_eq!(run("delete demo", Ok(true)).1, "there is no plugin called demo");
        assert_eq!(run("update", nobody).0, 2);
        assert!(run("list", nobody).1.contains("no plugins yet"));
        assert_eq!(run("help", nobody).1, "What there is to type: kael --help");
        assert!(run("docs", nobody).1.contains("kael plugins add <words> finds one"));
        let (code, said, ..) = run("updat demo", nobody);
        assert!(code == 1 && said.ends_with("kael --help"), "{said}");
        assert_eq!(run("DELETE demo", nobody).1, "there is no plugin called demo");
        for does in ["off", "on", "update", "delete", "add"] {
            let done = answer(&host, &[does.into(), "demo".into()], Some("a turn"), &Stop::default(), |_| Ok(true), &mut |_| panic!("{does}"), (80, &lk));
            assert_eq!(done, (2, "nothing is done: a turn".into()), "{does}");
        }
    }

    #[test]
    fn only_the_person_says_yes() {
        assert_eq!((who_answers(true, false, false), who_answers(false, true, false)), (Who::SaidYes, Who::Asked));
        assert!(matches!(who_answers(false, false, false), Who::Nobody(why) if why.contains("--yes")));
        for (yes, is_a_terminal) in [(true, false), (true, true), (false, true)] {
            assert!(matches!(who_answers(yes, is_a_terminal, true), Who::InATurn));
        }
        assert_eq!([(Who::Asked, false), (Who::Asked, true), (Who::SaidYes, false)].map(|(who, is_a_terminal)| who.reads_errors_only(is_a_terminal)), [true, false, false], "nobody says yes to a page that went to a file");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ctrl_c_ends_kael_at_a_question_and_stops_only_the_ai_at_work() {
        for test in ["is_interrupted_at_a_question", "is_interrupted_at_work"] {
            let home = Dir::new();
            let done = in_a_home(test, home.path());
            let said = String::from_utf8_lossy(&done.stdout);
            assert_eq!((done.status.code(), said.contains("still here"), said.contains("too late")), (Some(130), test.ends_with("work"), false), "{test}: {said}{}", String::from_utf8_lossy(&done.stderr));
        }
    }

    /// Interrupts itself, once Ctrl+C is listened for.
    #[cfg(target_os = "linux")]
    fn interrupt() {
        let listens = || {
            let about = std::fs::read_to_string("/proc/self/status").unwrap();
            let caught = about.lines().find_map(|line| line.strip_prefix("SigCgt:")).unwrap().trim();
            u64::from_str_radix(caught, 16).unwrap() & (1 << (libc::SIGINT - 1)) != 0
        };
        wait_until(listens);
        assert!(std::process::Command::new("sh").args(["-c", "kill -INT $PPID"]).status().unwrap().success());
    }

    #[cfg(target_os = "linux")]
    fn wait_until(is_so: impl Fn() -> bool) -> bool {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !is_so() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        is_so()
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run by ctrl_c_ends_kael_at_a_question_and_stops_only_the_ai_at_work"]
    fn is_interrupted_at_a_question() {
        stop_on_ctrl_c(Stop::default(), Arc::new(AtomicBool::new(true)));
        interrupt();
        wait_until(|| false);
        println!("too late");
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run by ctrl_c_ends_kael_at_a_question_and_stops_only_the_ai_at_work"]
    fn is_interrupted_at_work() {
        let stop = Stop::default();
        stop_on_ctrl_c(stop.clone(), Arc::default());
        interrupt();
        assert!(wait_until(|| stop.load(Ordering::Relaxed)));
        println!("still here");
        interrupt();
        wait_until(|| false);
        println!("too late");
    }

    /// Run the ignored `test` of these in a process of its own, with a home folder of its own.
    fn in_a_home(test: &str, home: &Path) -> std::process::Output {
        with_vars(test, home, None)
    }

    /// The same with a variable of its own, where there is one.
    fn with_vars(test: &str, home: &Path, more: Option<(&str, &str)>) -> std::process::Output {
        let at = |path: &str| home.join(path);
        for (name, script) in [("claude", kael_testkit::PLUGIN_INSTALLER), ("codex", kael_testkit::PLUGIN_INSTALLER)] {
            write(&at(name), script);
            std::fs::set_permissions(at(name), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let mut run = std::process::Command::new(std::env::current_exe().unwrap());
        run.args(["--ignored", "--exact", "--nocapture", &format!("repl::plugin_shell::tests::{test}")]).env("HOME", home);
        run.envs([("CLAUDE_BIN", "claude"), ("CODEX_BIN", "codex"), ("GROK_BIN", "no/grok"), ("AGY_BIN", "no/agy"), ("CLAUDE_CONFIG_DIR", ".claude"), ("CODEX_HOME", ".codex"), ("KAEL_CONFIG_DIR", "kael"), ("XDG_STATE_HOME", "state")].map(|(name, path)| (name, at(path))));
        run.env_remove("XDG_CONFIG_HOME").env_remove("KAEL_LOCAL_ONLY").env_remove("JEV_LOCAL_ONLY").env_remove(kael_backend::TURN_MARK_VAR).envs(more).output().unwrap()
    }

    #[test]
    fn a_plugin_is_updated_and_turned_on_and_off_in_the_shell() {
        let home = Dir::new();
        let done = in_a_home("updates_and_turns", home.path());
        assert!(done.status.success(), "{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    }

    #[test]
    #[ignore = "run by a_plugin_is_updated_and_turned_on_and_off_in_the_shell"]
    fn updates_and_turns() {
        use crate::views::interactive::Interactive;
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let at = |path: &str| home.join(path);
        write(&at("mine/demo/skills/a/SKILL.md"), "A");
        let version = |version: &str| write(&at("mine/demo/.claude-plugin/plugin.json"), &format!(r#"{{"name":"demo","version":"{version}"}}"#));
        version("1.0.0");
        std::fs::create_dir_all(at("project")).unwrap();
        std::fs::create_dir_all(at(".claude")).unwrap();
        std::fs::create_dir_all(at(".codex")).unwrap();
        let host = Plugins { dir: at("project"), home: Some(home.clone()), local_only: false };
        let lk = Look::new(Style::off());
        let run = |line: &str, says: &dyn Fn()| {
            let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
            answer(&host, &words, None, &Stop::default(), |_| { says(); Ok(true) }, &mut |page| println!("{page}"), (80, &lk))
        };
        let yes = |line: &str| run(line, &|| {});
        let done = |said: &str| (0, said.to_string());
        assert_eq!(yes("add ~/mine/demo"), done("Added demo to claude and codex. It works from your next message."));

        version("2.0.0");
        let asked = std::cell::Cell::new(2);
        let another = || { asked.set(asked.get() + 1); version(&format!("{}.0.0", asked.get())) };
        assert_eq!((run("update demo", &another), asked.get()), ((1, "it changed while you were reading it. Try again".into()), 4), "a yes is for the version that was shown");

        let shown = |does: Does| {
            let line = Line::of("demo codex", host.home.as_deref(), &host.dir);
            let mut screen = crate::repl::ext_cmds::plugin_screen(host.shelf(), host.clone(), "", Some(does), line);
            let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while screen.waiting() && std::time::Instant::now() < end {
                std::thread::sleep(std::time::Duration::from_millis(5));
                screen.poll();
            }
            screen.draw(100, 40, &lk).rows.join("\n")
        };
        let page = shown(Does::Update);
        assert!(page.contains("UPDATE DEMO") && page.contains("○ claude ▸ ✓ codex"), "{page}");
        let page = shown(Does::Turn(false));
        assert!(page.contains("TURN ON OR OFF DEMO") && page.contains("[y] turn it off in codex"), "{page}");

        assert_eq!(yes("off demo codex"), done("Turned off demo in codex."));
        assert_eq!(yes("update demo"), done("Updated demo in claude. It works from your next message. codex keeps the version that it has: it is off there, and an update can turn it on. Turn it on first."));
        assert_eq!(yes("update demo"), done("demo is the newest version already in claude. codex: it is off there, and an update can turn it on. Turn it on first."), "a script that does this each day doesn't fail");
        write(&at("mine/other/.claude-plugin/plugin.json"), r#"{"name":"other","version":"1.0.0"}"#);
        write(&at("mine/other/skills/b/SKILL.md"), "B");
        assert_eq!(yes("add ~/mine/other claude").0, 0);
        write(&at("mine/demo/.claude-plugin/plugin.json"), r#"{"name":"demo","version":"8.0.0","dependencies":[{"name":"other","version":"^1.0.0"}]}"#);
        assert_eq!(yes("update demo claude"), done("Updated demo in claude. Kael can't see whether claude uses it: something that it needs can be missing or too old."));
        write(&at("claude.angry"), "");
        assert_eq!(yes("off demo claude"), (1, "claude: not today.".into()));
        std::fs::remove_file(at("claude.angry")).unwrap();
        assert_eq!(yes("off demo claude"), done("Turned off demo in claude."));
        version("9.0.0");
        assert_eq!(yes("update demo claude"), done("Updated demo in claude. It is off there, as before."));
        write(&at("kael/plugin-marketplace/plugins/demo/run.sh"), "another");
        assert_eq!(yes("on demo claude"), done("Turned on demo in claude. Kael keeps it off until you say yes to it: run kael here, then /plugins demo."));

        write(&at("mine/third/skills/c/SKILL.md"), "C");
        write(&at("mine/third/.claude-plugin/plugin.json"), r#"{"name":"third"}"#);
        assert_eq!(yes("add ~/mine/third claude grok"), (1, "grok isn't installed here. Added third to claude. It works from your next message.".into()));
        write(&at("mine/fourth/skills/d/SKILL.md"), "D");
        write(&at("mine/fourth/.claude-plugin/plugin.json"), r#"{"name":"fourth"}"#);
        write(&at(".codex/config.toml"), "[plugins");
        let (code, said) = yes("add ~/mine/fourth");
        assert!(code == 1 && said.contains(".codex/config.toml is not valid TOML") && said.ends_with(". Nothing is added to codex. Added fourth to claude. It works from your next message."), "{said}");
        assert_eq!(std::fs::read_to_string(at(".codex/config.toml")).unwrap(), "[plugins");

        assert!(!is_local_only(&host.dir));
        write(&at("mine/fifth/skills/e/SKILL.md"), "E");
        write(&at("mine/fifth/.claude-plugin/plugin.json"), r#"{"name":"fifth"}"#);
        let add = || super::run(&["add", "~/mine/fifth", "claude"].map(String::from), true, &host.dir, Style::off(), 80);
        assert_eq!(add(), 0);
        assert_eq!(yes("delete fifth").0, 1, "it is gone from claude, and codex's settings can't be read");
        write(&at("project/.kael/privacy.rules"), "local-only on\n");
        assert!(is_local_only(&host.dir));
        assert_eq!(add(), 1);
        assert_eq!(yes("fifth").0, 1, "it isn't added");
    }

    #[test]
    fn nothing_is_turned_off_from_inside_a_turn() {
        let home = Dir::new();
        for step in ["add", "off, in a turn", "off"] {
            let done = with_vars("adds_and_turns_off", home.path(), step.ends_with("a turn").then_some((kael_backend::TURN_MARK_VAR, "1")));
            assert!(done.status.success(), "{step}: {}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
        }
    }

    #[test]
    #[ignore = "run by nothing_is_turned_off_from_inside_a_turn, in a turn and by itself"]
    fn adds_and_turns_off() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let run = |words: &[&str]| run(&words.iter().map(ToString::to_string).collect::<Vec<_>>(), true, &home, Style::off(), 80);
        let is_on = || std::fs::read_to_string(home.join(".claude/settings.json")).is_ok_and(|text| serde_json::from_str::<serde_json::Value>(&text).unwrap()["enabledPlugins"]["demo@kael"] == true);
        if !home.join("demo").exists() {
            write(&home.join("demo/.claude-plugin/plugin.json"), r#"{"name":"demo"}"#);
            write(&home.join("demo/skills/a/SKILL.md"), "A");
            assert_eq!((run(&["add", "~/demo", "claude"]), is_on()), (0, true));
        } else if std::env::var_os(kael_backend::TURN_MARK_VAR).is_some() {
            assert_eq!((run(&["off", "demo"]), is_on()), (2, true));
        } else {
            assert_eq!((run(&["off", "demo"]), is_on()), (0, false));
        }
    }

    #[test]
    fn grok_is_turned_off_with_claude_code_and_the_loss_of_its_comments_is_said() {
        let home = Dir::new();
        let done = in_a_home("turns_groks_too", home.path());
        assert!(done.status.success(), "{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
    }

    #[test]
    #[ignore = "run by grok_is_turned_off_with_claude_code_and_the_loss_of_its_comments_is_said"]
    fn turns_groks_too() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let at = |path: &str| home.join(path);
        let rewrites = "\nsed -i.old '/^#/d' \"$grok/config.toml\"\nexit 0";
        write(&at("no/grok"), &kael_testkit::PLUGIN_TAKER.replacen("\nexit 0", rewrites, 1));
        std::fs::set_permissions(at("no/grok"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        for folder in ["project", ".claude", ".codex"] {
            std::fs::create_dir_all(at(folder)).unwrap();
        }
        write(&at("mine/demo/.claude-plugin/plugin.json"), r#"{"name":"demo","version":"1.0.0"}"#);
        write(&at("mine/demo/skills/a/SKILL.md"), "A");
        let host = Plugins { dir: at("project"), home: Some(home.clone()), local_only: false };
        let run = |line: &str| {
            let (words, mut pages): (Vec<String>, String) = (line.split_whitespace().map(str::to_string).collect(), String::new());
            let (code, said) = answer(&host, &words, None, &Stop::default(), |_| Ok(true), &mut |page| pages.push_str(page), (200, &Look::new(Style::off())));
            (code, said, pages)
        };
        write(&at(".grok/config.toml"), "# mine\n");
        let (code, said, page) = run("add ~/mine/demo grok");
        assert_eq!((code, said.as_str()), (0, "Added demo to grok. It works from your next message."));
        assert!(page.contains("Grok writes its config.toml anew for that, and the comments in it go."), "{page}");
        let comment = || {
            let config = std::fs::read_to_string(at(".grok/config.toml")).unwrap();
            assert!(!config.contains('#'), "{config}");
            write(&at(".grok/config.toml"), &format!("# mine\n{config}"));
        };
        comment();
        let (code, said, _) = run("off demo");
        assert_eq!((code, said.as_str()), (0, "Turned off demo in grok. Grok wrote its config.toml anew for that, and the comments in it are gone."));
        assert!(!run("on demo").2.contains("config.toml anew"), "there are none left");
        run("off demo");
        comment();
        let (code, _, page) = run("on demo");
        assert!(code == 0 && page.contains("Grok writes its config.toml anew for that, and the comments in it go."), "{page}");

        assert_eq!(run("delete demo").0, 0);
        assert_eq!(run("add ~/mine/demo claude").0, 0);
        let (code, said, _) = run("off demo claude grok");
        assert_eq!((code, said.as_str()), (0, "Turned off demo in claude. Grok uses Claude Code's, so it is off there too."));
        let (code, said, _) = run("on demo claude grok");
        assert_eq!((code, said.as_str()), (0, "Turned on demo in claude. Grok uses Claude Code's, so it is on there too."));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ctrl_c_ends_kael_while_it_asks_and_first_stops_an_ais_command() {
        let home = Dir::new();
        for (test, goes_on) in [("is_stopped_while_it_asks", false), ("is_stopped_twice", true)] {
            let ended = in_a_home(test, home.path());
            let said = String::from_utf8_lossy(&ended.stdout);
            assert_eq!((ended.status.code(), said.contains("Kael goes on")), (Some(130), goes_on), "{test}: {said}{}", String::from_utf8_lossy(&ended.stderr));
        }
    }

    #[cfg(target_os = "linux")]
    fn until(what: impl Fn() -> bool) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !what() {
            assert!(std::time::Instant::now() < end, "it never came");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Kael waits for Ctrl+C from now on, and what presses it once.
    #[cfg(target_os = "linux")]
    fn waits_for_ctrl_c(is_asking: bool) -> (Stop, impl Fn() -> bool) {
        const SIGINT: u64 = 1 << 1;
        let stop = Stop::default();
        stop_on_ctrl_c(stop.clone(), Arc::new(AtomicBool::new(is_asking)));
        until(|| {
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            let caught = status.lines().find_map(|line| line.strip_prefix("SigCgt:")).unwrap();
            u64::from_str_radix(caught.trim(), 16).unwrap() & SIGINT != 0
        });
        (stop, || std::process::Command::new("kill").args(["-INT", &std::process::id().to_string()]).status().unwrap().success())
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run by ctrl_c_ends_kael_while_it_asks_and_first_stops_an_ais_command"]
    fn is_stopped_while_it_asks() {
        let (_, press) = waits_for_ctrl_c(true);
        assert!(press());
        std::thread::sleep(std::time::Duration::from_secs(20));
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run by ctrl_c_ends_kael_while_it_asks_and_first_stops_an_ais_command"]
    fn is_stopped_twice() {
        let (stop, press) = waits_for_ctrl_c(false);
        assert!(press());
        until(|| stop.load(Ordering::Relaxed));
        println!("Kael goes on");
        until(|| !press());
    }

    /// The author changed it without a new version number, and Claude Code is the only one that has it.
    #[test]
    fn an_update_that_no_ai_can_take_is_a_page_and_no_success() {
        let home = Dir::new();
        let name = "repl::plugin_shell::tests::updates_what_no_ai_can_take";
        let mut test = std::process::Command::new(std::env::current_exe().unwrap());
        test.args(["--ignored", "--exact", name]).env("HOME", home.path()).envs(["CLAUDE_BIN", "CODEX_BIN", "GROK_BIN", "AGY_BIN"].map(|name| (name, "/nowhere/cli"))).env("KAEL_CONFIG_DIR", home.path().join("kael")).env_remove("CLAUDE_CONFIG_DIR").env_remove("CODEX_HOME").env_remove("XDG_CONFIG_HOME");
        let done = test.output().unwrap();
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stdout));
    }

    #[test]
    #[ignore = "run by an_update_that_no_ai_can_take_is_a_page_and_no_success"]
    fn updates_what_no_ai_can_take() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let at = |path: &str| home.join(path);
        let shop = at("shop");
        write(&shop.join(".claude-plugin/marketplace.json"), r#"{"name":"shop","plugins":[{"name":"demo","source":"./demo"}]}"#);
        write(&shop.join("demo/.claude-plugin/plugin.json"), r#"{"name":"demo","version":"1.0.0"}"#);
        write(&shop.join("demo/skills/a/SKILL.md"), "newer");
        let copy = at(".claude/plugins/cache/shop/demo/1.0.0");
        write(&copy.join(".claude-plugin/plugin.json"), r#"{"name":"demo","version":"1.0.0"}"#);
        write(&copy.join("skills/a/SKILL.md"), "old");
        write(&at(".claude/settings.json"), r#"{"enabledPlugins":{"demo@shop":true}}"#);
        write(&at(".claude/plugins/known_marketplaces.json"), &format!(r#"{{"shop":{{"source":{{"source":"directory","path":"{0}"}},"installLocation":"{0}"}}}}"#, shop.display()));
        write(&at(".claude/plugins/installed_plugins.json"), &format!(r#"{{"version":2,"plugins":{{"demo@shop":[{{"scope":"user","version":"1.0.0","installPath":"{}"}}]}}}}"#, copy.display()));
        let dir = at("project");
        std::fs::create_dir_all(&dir).unwrap();
        let host = Plugins { dir, home: Some(home.clone()), local_only: false };
        let mut pages = String::new();
        let words = ["update".to_string(), "demo".to_string()];
        let (code, said) = answer(&host, &words, None, &Stop::default(), |_| Ok(true), &mut |page| pages.push_str(page), (80, &Look::new(Style::off())));
        assert!(pages.contains("still calls itself 1.0.0"), "{code} {pages}{said}");
        assert!(code == 1 && !said.contains('\u{240a}'), "{code} {said}");

        write(&shop.join("demo/.claude-plugin/plugin.json"), r#"{"name":"demo","version":"1.1.0"}"#);
        let mut pages = String::new();
        let done = answer(&host, &words, None, &Stop::default(), |_| Err("nobody is here"), &mut |page| pages.push_str(page), (80, &Look::new(Style::off())));
        assert_eq!(done, (2, "nothing is done: nobody is here".into()), "one that can be updated is shown, and not begun: {pages}");
        assert!(pages.contains("version 1.0.0 → 1.1.0"), "{pages}");

        for file in ["skills/a/SKILL.md", ".claude-plugin/plugin.json"] {
            std::fs::copy(shop.join("demo").join(file), copy.join(file)).unwrap();
        }
        let list = at(".claude/plugins/installed_plugins.json");
        write(&list, &std::fs::read_to_string(&list).unwrap().replacen(r#""version":"1.0.0""#, r#""version":"1.1.0""#, 1));
        let update = || answer(&host, &words, None, &Stop::default(), |_| Err("nobody is here"), &mut |_| {}, (80, &Look::new(Style::off())));
        let done = update();
        assert!(done.0 == 0 && done.1.contains("newest version"), "{done:?}");
        write(&at("kael/plugins-approved"), "*\tclaude\t\"demo@shop\"\tnothing\n");
        assert_eq!(update(), (1, "demo is the newest version already in claude, but Kael keeps it off there until you say yes to it: run kael here, then /plugins demo".into()));

        let (code, said) = answer(&host, &["add".into(), "~/shop".into()], None, &Stop::default(), |_| Ok(true), &mut |_| {}, (80, &Look::new(Style::off())));
        assert!(code == 1 && (said.starts_with("kael plugins add ~/shop <name> shows one before") || said.contains("No AI") || said.contains("None of the AIs")), "{said}");

        write(&at(".codex/config.toml"), "[plugins");
        let done = answer(&host, &["off".into(), "nope".into()], None, &Stop::default(), |_| Ok(true), &mut |_| {}, (80, &Look::new(Style::off())));
        assert!(done.0 == 1 && done.1.starts_with("there is no plugin called nope. ") && done.1.contains(".codex/config.toml is not valid TOML"), "{done:?}");
    }

    #[test]
    fn a_projects_plugin_does_not_take_the_place_of_what_is_typed() {
        let home = Dir::new();
        let dir = home.path().join("project");
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        write(&dir.join(".agents/plugins/off demo/plugin.json"), r#"{"name":"off demo"}"#);
        write(&dir.join(".agents/plugins/off demo/skills/a/SKILL.md"), "hi");
        let host = Plugins { dir, home: Some(home.path().into()), local_only: false };
        let (code, said) = answer(&host, &["off".into(), "demo".into()], None, &Stop::default(), |_| Ok(true), &mut |_| {}, (80, &Look::new(Style::off())));
        assert_eq!((code, said.as_str()), (1, "there is no plugin called demo"));
    }

    #[test]
    fn a_hint_names_what_can_be_typed_in_a_shell() {
        for (here, there) in [
            ("/plugins <name> says more of one · /plugins add <words> finds more", "kael plugins <name> says more of one · kael plugins add <words> finds more"),
            ("Local-only privacy is on. You can turn it off with /privacy.", "Local-only privacy is on. You can turn it off: run kael here, then /privacy."),
            ("To say yes: /plugins approve x", "To say yes: run kael here, then /plugins approve x"),
            ("until you say yes to it: /plugins x", "until you say yes to it: run kael here, then /plugins x"),
            ("until you say yes to it on its page.", "until you say yes to it on its page: run kael here, then /plugins."),
            ("\x1b[38;5;244m/plugins add x <name> shows one\x1b[0m", "\x1b[38;5;244mkael plugins add x <name> shows one\x1b[0m"),
            ("\x1b/plugins x", "\x1b/plugins x"),
            ("/home/me/.codex/plugins/x and /plugins/y stay", "/home/me/.codex/plugins/x and /plugins/y stay"),
        ] {
            assert_eq!(in_the_shell(here), there);
        }
    }
}
