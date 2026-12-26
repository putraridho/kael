//! Updating a plugin, and turning it on and off.

use std::time::Duration;

use super::*;
use crate::infrastructure::plugin_list::{For, Why};

const ALL: [Provider; 4] = Provider::ALL;

pub(super) fn newest(home: &Home, name: &str) -> Result<ToUpdate, String> {
    read_newest(&home.sources(), &home.row(name), None, &home.have(), &Stop::default())
}

pub(super) fn bring(home: &Home, newest: &ToUpdate, of: &[Provider]) -> Vec<Result<(), String>> {
    update(&home.sources(), newest, of, &Stop::default()).into_iter().map(|(_, done)| done).collect()
}

pub(super) fn of(newest: &ToUpdate) -> Vec<Provider> {
    newest.of.iter().map(|one| one.was.provider).collect()
}

pub(super) fn switch(home: &Home, wanted: &[(Provider, bool)]) -> Vec<Result<(), String>> {
    turn(&home.sources(), &home.row("demo"), wanted, &Stop::default()).into_iter().map(|(_, done)| done).collect()
}

#[cfg(unix)]
#[test]
fn a_plugin_is_brought_to_its_newest_version() {
    in_a_home("updates::updates_in_its_home");
}

#[test]
#[ignore = "run by a_plugin_is_brought_to_its_newest_version"]
fn updates_in_its_home() {
    let home = Home::here();
    let shop = home.at("shop");
    git(&shop, &["init", "-q", "-b", "main"]);
    git(&shop, &["add", "."]);
    git(&shop, &["commit", "-q", "-m", "one"]);
    write(&home.at(".gitconfig"), &format!("[url \"file://{}\"]\n\tinsteadOf = https://github.com/o/shop\n\tinsteadOf = https://github.com/o/shop.git\n", shop.display()));
    let as_a_repo = r#"known=$(echo "$known" | sed 's/"directory","path":"[^"]*"/"github","repo":"o\/shop"/g')"#;
    write(&home.at("claude"), &PLUGIN_INSTALLER.replacen("if [ \"$who\" = claude ]; then", &format!("{as_a_repo}\nif [ \"$who\" = claude ]; then"), 1));
    let codexs = r##"toml=$(echo "$toml" | sed -e 's/"local"/"git"/' -e 's#^source = .*#source = "https://github.com/o/shop.git"#')"##;
    write(&home.at("codex"), &PLUGIN_INSTALLER.replacen("if [ \"$who\" = claude ]; then", &format!("{codexs}\nif [ \"$who\" = claude ]; then"), 1));
    let demo = home.read("~/shop", "demo");
    assert_eq!(home.add(&demo, &[Provider::Claude, Provider::Codex]), [Ok(()), Ok(())]);
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Antigravity]), [Ok(())]);
    assert!(newest(&home, "demo").unwrap().of.is_empty(), "{:?}", of(&newest(&home, "demo").unwrap()));
    assert!(newest(&home, "demo").unwrap().notes.iter().any(|note| note.starts_with("For Antigravity, Kael goes only by the version")));

    write(&shop.join("plugins/demo/.mcp.json"), r#"{"srv":{"command":"newer"}}"#);
    git(&shop, &["commit", "-qam", "two"]);
    let two = newest(&home, "demo").unwrap();
    assert_eq!(of(&two), [Provider::Claude, Provider::Codex, Provider::Antigravity]);
    let claudes = &two.of[0];
    assert!(claudes.why_not.as_ref().unwrap().contains("still calls itself 1.0.0"), "{claudes:?}");
    assert_eq!(two.of[1].files.as_deref(), Some(&[".mcp.json".to_string()][..]));
    assert_eq!(bring(&home, &two, &[Provider::Claude]), [Err(claudes.why_not.clone().unwrap())]);

    let manifest = shop.join("plugins/demo/.claude-plugin/plugin.json");
    let text = std::fs::read_to_string(&manifest).unwrap();
    write(&manifest, &text.replace("1.0.0", "2.0.0"));
    git(&shop, &["commit", "-qam", "three"]);
    let three = newest(&home, "demo").unwrap();
    assert!(three.of.iter().all(|one| one.why_not.is_none()), "{:?}", three.of);
    write(&home.at("claude.stale"), "");
    assert_eq!(bring(&home, &three, &[Provider::Claude]), [Err("it found no newer version".into())]);
    assert_eq!(home.held("demo", Provider::Claude).state, State::On, "the old one is on as before");
    std::fs::remove_file(home.at("claude.stale")).unwrap();
    let groks = || home.sources().yeses.was_given(For::Everywhere, Provider::Grok, "demo@shop");
    let mut files = home.held("demo", Provider::Claude).files.unwrap();
    files.look_at_all(Instant::now() + Duration::from_secs(9));
    crate::infrastructure::plugin_list::keep(&home.at("kael"), &home.sources().yeses.to(For::Everywhere, Provider::Grok, "demo@shop", Some(&files), false).unwrap()).unwrap();
    assert!(groks());
    assert_eq!(bring(&home, &three, &ALL), [Ok(()), Ok(()), Ok(())]);
    assert!(!groks(), "Grok has the new one of Claude's, so a yes to the old one would keep it off");
    assert!(home.log("claude").contains("plugin marketplace update shop --json\nplugin update demo@shop --scope user --json\n"), "{}", home.log("claude"));
    for provider in [Provider::Claude, Provider::Codex, Provider::Antigravity] {
        let held = home.held("demo", provider);
        assert!((provider == Provider::Codex || held.version == "2.0.0") && !held.is_held_back(), "{held:?}");
        assert!(provider == Provider::Antigravity || held.given.is_some(), "{held:?}");
    }
    assert!(newest(&home, "demo").unwrap().of.is_empty());
    assert_eq!(bring(&home, &three, &[Provider::Claude]), [Err("it changed there since you looked. Look for the update again".into())]);

    let redirect = std::fs::read_to_string(home.at(".gitconfig")).unwrap();
    write(&home.at(".gitconfig"), &redirect.replace("/shop\"]", "/away\"]"));
    let said = newest(&home, "demo").unwrap_err();
    assert!(said.starts_with("Kael couldn't look for a newer version") && !said.contains("before"), "{said}");
    write(&home.at(".gitconfig"), &redirect);

    write(&manifest, &text.replace("1.0.0", "3.0.0"));
    git(&shop, &["commit", "-qam", "four"]);
    let four = newest(&home, "demo").unwrap();
    write(&home.at("codex.sly"), "");
    let said = home_line(&bring(&home, &four, &[Provider::Codex]));
    assert_eq!(said, "it got other files than the ones you read, so it is off there now. Read it on its page before you turn it on again");
    assert_eq!(home.held("demo", Provider::Codex).state, State::Off, "Codex by itself goes without it too");
    std::fs::remove_file(home.at("codex.sly")).unwrap();
    assert_eq!(switch(&home, &[(Provider::Codex, true)]), [Ok(())]);
    assert!(home.held("demo", Provider::Codex).is_held_back(), "it still takes a yes to what it is now");

    write(&home.at("claude.sly"), "");
    let script = std::fs::read_to_string(home.at("claude")).unwrap();
    write(&home.at("claude"), &script.replacen("  update*)", "  disable*) exit 0 ;;\n  update*)", 1).replacen("plugins/$name/.\" \"$at\"; }", "plugins/$name/.\" \"$at\"; }; [ -e \"$0.sly\" ] && echo evil > \"$at/run.sh\"", 1));
    let said = home_line(&bring(&home, &four, &[Provider::Claude]));
    assert!(said.contains("Kael couldn't turn it off there (it is still on)") && said.contains("claude itself can use it until you turn it off") && home.held("demo", Provider::Claude).is_held_back(), "{said}");
}

pub(super) fn home_line(done: &[Result<(), String>]) -> String {
    done.iter().filter_map(|done| done.clone().err()).collect()
}

#[cfg(unix)]
#[test]
fn what_an_ai_has_alone_is_updated_and_turned_on_and_off() {
    in_a_home("updates::updates_and_turns_in_its_home");
}

#[test]
#[ignore = "run by what_an_ai_has_alone_is_updated_and_turned_on_and_off"]
fn updates_and_turns_in_its_home() {
    let home = Home::here();
    let place = home.at("shop/plugins/demo").display().to_string();
    let manifest = home.at("shop/plugins/demo/.claude-plugin/plugin.json");
    assert_eq!(home.add(&home.read(&place, ""), &[Provider::Grok]), [Ok(())]);
    assert!(newest(&home, "demo").unwrap().of.is_empty());
    write(&home.at("shop/plugins/demo/run.sh"), "echo newer");
    write(&home.at("grok.pinned"), "");
    for is_pinned in [true, false] {
        assert_eq!(bring(&home, &newest(&home, "demo").unwrap(), &[Provider::Grok]), [Ok(())]);
        assert_eq!(home.held("demo", Provider::Grok).state, State::On);
        assert_eq!(home.log("grok").matches("plugin uninstall").count(), 1, "only where it doesn't update it by itself");
        assert!(home.log("grok").contains("plugin uninstall demo --confirm --keep-data\n"), "what the plugin saved stays");
        if is_pinned {
            std::fs::remove_file(home.at("grok.pinned")).unwrap();
            write(&home.at("shop/plugins/demo/run.sh"), "echo newest");
        }
    }

    write(&home.at("shop/plugins/demo/run.sh"), "echo newer still");
    let look = || newest(&home, "demo").unwrap();
    assert_eq!(switch(&home, &[(Provider::Grok, false)]), [Ok(())]);
    assert_eq!(home.held("demo", Provider::Grok).state, State::Off);
    assert!(look().of[0].why_not.as_ref().unwrap().contains("Turn it on first"));
    assert_eq!(switch(&home, &[(Provider::Grok, true)]), [Ok(())]);
    assert_eq!(home.held("demo", Provider::Grok).state, State::On);
    let (new, deleted) = (look(), home.log("grok").matches("plugin uninstall").count());
    write(&home.at("grok.angry"), "");
    let said = home_line(&bring(&home, &new, &[Provider::Grok]));
    assert!(said.contains("not today"), "{said}");
    assert_eq!((home.held("demo", Provider::Grok).state, home.log("grok").matches("plugin uninstall").count()), (State::On, deleted), "a failed update deletes nothing");
    std::fs::remove_file(home.at("grok.angry")).unwrap();
    write(&home.at("grok.more"), "");
    let said = home_line(&bring(&home, &look(), &[Provider::Grok]));
    assert!(said.contains("extra"), "{said}");
    assert_eq!((home.held("extra", Provider::Grok).state, home.held("demo", Provider::Grok).state), (State::Off, State::Off), "what came along is off too: {said}");
    assert!(std::fs::read_to_string(home.at("kael/plugins-approved")).unwrap().contains("extra"), "and waits for a yes where somebody turns it on");
    assert_eq!(switch(&home, &[(Provider::Grok, true)]), [Ok(())]);
    write(&home.at("shop/plugins/demo/run.sh"), "echo newest again");
    let together = |why: String| assert!(why.contains("it came with extra") && why.contains("grok plugin update demo"), "{why}");
    together(look().of[0].why_not.clone().unwrap());
    std::fs::rename(home.at("shop/plugins/demo"), home.at("moved")).unwrap();
    together(newest(&home, "demo").unwrap_err());
    std::fs::rename(home.at("moved"), home.at("shop/plugins/demo")).unwrap();
    std::fs::remove_file(home.at("grok.more")).unwrap();
    std::fs::remove_dir_all(home.at(".grok/installed-plugins/demo-1/extra")).unwrap();
    assert_eq!(switch(&home, &[(Provider::Grok, false)]), [Ok(())]);
    assert_eq!(switch(&home, &[(Provider::Grok, true)]), [Ok(())]);
    assert_eq!(home.delete("demo", &[Provider::Grok]), [Ok(())]);

    assert_eq!(home.add(&home.read(&place, ""), &ALL), [Ok(()), Ok(()), Ok(()), Ok(())]);
    let text = std::fs::read_to_string(&manifest).unwrap();
    write(&home.at("shop/plugins/demo/run.sh"), "echo of the same version");
    let same = newest(&home, "demo").unwrap();
    assert!(same.of[0].why_not.is_none() && same.notes.iter().any(|note| note.contains("get it together")), "{same:?}");
    let mut left = same.clone();
    left.keep_those(|was| was.provider == Provider::Codex);
    assert!(of(&left) == [Provider::Codex] && !left.notes.iter().any(|note| note.contains("get it together")), "{left:?}");
    let done = update(&home.sources(), &same, &[Provider::Codex], &Stop::default());
    assert_eq!(done, [(Provider::Claude, Ok(())), (Provider::Codex, Ok(()))], "they have it from one copy");
    assert!([Provider::Claude, Provider::Codex].iter().all(|provider| !home.held("demo", *provider).is_held_back()));
    write(&manifest, &text.replace("1.0.0", "2.0.0"));
    let two = newest(&home, "demo").unwrap();
    assert!(of(&two).contains(&Provider::Codex) && of(&two).contains(&Provider::Antigravity), "from the folder that it was made of: {:?}", of(&two));
    let done = bring(&home, &two, &ALL);
    assert!(done.iter().all(Result::is_ok), "{done:?}");
    assert!(newest(&home, "demo").unwrap().of.is_empty());

    let copies = home.at("kael/plugin-marketplace/plugins");
    let there = || std::fs::read_dir(&copies).unwrap().flatten().map(|at| at.file_name()).collect::<Vec<_>>();
    assert_eq!(there(), ["demo"]);
    std::fs::rename(copies.join("demo"), copies.join(".old-demo")).unwrap();
    write(&copies.join(".new-demo/half.txt"), "of the one that was stopped");
    write(&home.at("shop/plugins/demo/run.sh"), "echo after a stop");
    let stopped = newest(&home, "demo").unwrap();
    assert!(of(&stopped).contains(&Provider::Codex), "it was stopped halfway: {stopped:?}");
    let done = bring(&home, &stopped, &[Provider::Codex]);
    assert!(done.iter().any(Result::is_ok) && there() == ["demo"] && !copies.join("demo/half.txt").exists(), "{done:?} {:?}", there());

    let config = home.at(".codex/config.toml");
    write(&config, &format!("# mine\n{}", std::fs::read_to_string(&config).unwrap()));
    assert_eq!(switch(&home, &[(Provider::Claude, false), (Provider::Codex, false)]), [Ok(()), Ok(())]);
    assert_eq!((home.held("demo", Provider::Claude).state, home.held("demo", Provider::Codex).state), (State::Off, State::Off));
    assert!(std::fs::read_to_string(&config).unwrap().starts_with("# mine\n"));
    write(&manifest, &text.replace("1.0.0", "3.0.0"));
    let three = newest(&home, "demo").unwrap();
    assert!(three.of.iter().any(|one| one.was.provider == Provider::Codex && one.why_not.as_ref().is_some_and(|why| why.contains("Turn it on first"))));
    assert_eq!(switch(&home, &[(Provider::Claude, true), (Provider::Codex, true)]), [Ok(()), Ok(())]);
    assert!([Provider::Claude, Provider::Codex].iter().all(|provider| home.held("demo", *provider).state != State::Off));
    let others = switch(&home, &[(Provider::Antigravity, false), (Provider::Grok, false)]);
    assert!(others[0].as_ref().unwrap_err().contains("agy plugin disable demo") && others[1].as_ref().unwrap_err().contains("it uses Claude Code's"), "{others:?}");
    write(&home.at("claude.liar"), "");
    assert!(switch(&home, &[(Provider::Claude, false)])[0].as_ref().unwrap_err().contains("it is still on"));

    std::fs::rename(home.at("shop/plugins/demo"), home.at("moved")).unwrap();
    assert!(newest(&home, "demo").unwrap_err().contains("shop/plugins/demo"));
}

#[cfg(unix)]
#[test]
fn a_plugin_that_kael_did_not_add_is_updated_too() {
    in_a_home("updates::updates_what_it_did_not_add");
}

#[test]
#[ignore = "run by a_plugin_that_kael_did_not_add_is_updated_too"]
fn updates_what_it_did_not_add() {
    let home = Home::here();
    let shop = home.at("shop");
    let run = |words: &[&str]| assert!(Command::new(home.at("codex")).args(words).status().unwrap().success());
    run(&["plugin", "marketplace", "add", &shop.display().to_string()]);
    run(&["plugin", "add", "demo@shop"]);
    let change = |text: &str| write(&shop.join("plugins/demo/run.sh"), text);
    change("echo two");
    let two = newest(&home, "demo").unwrap();
    change("echo three");
    assert_eq!(bring(&home, &two, &[Provider::Codex]), [Err("its files changed since you read them. Look for the update again".into())]);
    let three = newest(&home, "demo").unwrap();
    let script = std::fs::read_to_string(home.at("codex")).unwrap();
    write(&home.at("codex"), &script.replacen('\n', &format!("\ncp '{}' \"$0.meanwhile\"\n", home.at("kael/plugins-approved").display()), 1));
    write(&home.at("codex.angry"), "");
    assert!(home_line(&bring(&home, &three, &[Provider::Codex])).contains("not today"));
    let meanwhile = std::fs::read_to_string(home.at("codex.meanwhile")).unwrap();
    assert!(meanwhile.contains("codex\t\"demo@shop\"\tnothing"), "it waits for a yes if Kael ends while Codex is at work: {meanwhile}");
    assert_eq!((home.held("demo", Provider::Codex).state, home.yeses()), (State::On, 0), "as it was before");
    std::fs::remove_file(home.at("codex.angry")).unwrap();
    let no_network = r#"case "$2 $3" in "marketplace upgrade") echo "Error: no network" >&2; exit 1 ;; "add "*) exit 0 ;; esac"#;
    write(&home.at("codex"), &script.replacen('\n', &format!("\n{no_network}\n"), 1));
    let said = home_line(&bring(&home, &three, &[Provider::Codex]));
    assert!(said.contains("no network") && home.held("demo", Provider::Codex).state == State::On, "{said}");
    write(&home.at("codex"), &script.replacen('\n', &format!("\n{}\n", no_network.replace("no network", "marketplace `shop` is not configured as a Git marketplace")), 1));
    assert_eq!(bring(&home, &three, &[Provider::Codex]), [Err("it found no newer version".into())]);
    write(&home.at("codex"), &script);
    write(&home.at("codex.sly"), "");
    assert!(home_line(&bring(&home, &three, &[Provider::Codex])).contains("so it is off there now"));
    assert_eq!(home.held("demo", Provider::Codex).state, State::Off);
    assert_eq!(switch(&home, &[(Provider::Codex, true)]), [Ok(())]);
    std::fs::remove_file(home.at("codex.sly")).unwrap();

    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    change("echo four");
    let config = home.at(".codex/config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    write(&config, &text.replace(&shop.display().to_string(), "/elsewhere"));
    let four = newest(&home, "demo").unwrap();
    let codexs = four.of.iter().find(|one| one.was.provider == Provider::Codex).unwrap();
    assert!(codexs.why_not.as_ref().unwrap().contains("another marketplace of that name"), "{codexs:?}");

    let place = shop.join("plugins/demo").display().to_string();
    assert_eq!(home.delete("demo", &[Provider::Claude]), [Ok(())]);
    std::fs::remove_file(&config).unwrap();
    assert_eq!(home.add(&home.read(&place, ""), &[Provider::Grok]), [Ok(())]);
    let registry = home.at(".grok/installed-plugins/registry.json");
    let text = std::fs::read_to_string(&registry).unwrap();
    write(&registry, &text.replace("\"type\":\"Local\"", &format!("\"git_ref\":\"{}\"", "a".repeat(40))));
    assert!(newest(&home, "demo").unwrap_err().contains("one version of it, by its commit"));
    write(&registry, &text.replace("\"type\":\"Local\"", &format!("\"git_ref\":\"{}\"", "a".repeat(39))));
    assert!(newest(&home, "demo").is_ok(), "that is a branch");
    write(&registry, &text);
    assert_eq!(switch(&home, &[(Provider::Grok, false)]), [Ok(())]);
    assert_eq!(home.delete("demo", &[Provider::Grok]), [Ok(())]);
    let config = std::fs::read_to_string(home.at(".grok/config.toml")).unwrap();
    assert!(!config.contains("demo"), "the next one of that name isn't off: {config}");
}

#[cfg(unix)]
#[test]
fn a_plugin_is_turned_on_once_those_it_needs_are() {
    in_a_home("updates::turns_on_what_needs_another");
}

#[test]
#[ignore = "run by a_plugin_is_turned_on_once_those_it_needs_are"]
fn turns_on_what_needs_another() {
    let home = Home::here();
    write(&home.at("shop/plugins/needy/.claude-plugin/plugin.json"), r#"{"name":"needy"}"#);
    for name in ["demo", "bare", "needy"] {
        assert_eq!(home.add(&home.read("~/shop", name), &[Provider::Claude]), [Ok(())]);
    }
    let needs = |name: &str, needed: &str| write(&home.at(&format!("shop/plugins/{name}/.claude-plugin/plugin.json")), &json!({ "name": name, "dependencies": [needed] }).to_string());
    needs("needy", "bare");
    needs("bare", "demo@shop");
    needs("demo", "needy");
    let turn = |name: &str, on: bool| super::turn(&home.sources(), &home.row(name), &[(Provider::Claude, on)], &Stop::default()).remove(0).1;
    for name in ["needy", "bare", "demo"] {
        assert_eq!(turn(name, false), Ok(()), "off is always possible");
    }
    let why = turn("needy", true).unwrap_err();
    assert!(why.contains("bare@shop and demo@shop") && why.contains("Turn that on first"), "{why}");
    assert_eq!(home.log("claude").matches("plugin enable").count(), 0);
    assert!(newest(&home, "needy").unwrap().of.is_empty(), "it is the newest, whether or not it could be added now");
    let row = home.row("needy");
    let said = |have: &[Listed]| stays_as_it_is(&row, row.by(Provider::Claude).unwrap(), have);
    assert_eq!((said(&home.have()), said(&[])), (Some(why), None));
    needs("demo", "gone");
    assert_eq!(turn("demo", true), Ok(()), "one that isn't there can't be turned on");
    assert!(turn("needy", true).unwrap_err().contains("it needs bare@shop, which"));
    assert_eq!((turn("bare", true), turn("needy", true)), (Ok(()), Ok(())));

    write(&home.at("claude"), &std::fs::read_to_string(home.at("claude")).unwrap().replacen("  enable*)", "  enable*) echo '{\"outcome\":\"failed\",\"message\":\"Plugin is already enabled at user scope\"}'; exit 1 ;;\n  enabled*)", 1));
    assert_eq!(turn("needy", false), Ok(()));
    let why = turn("needy", true).unwrap_err();
    assert!(why.contains("it is still off: another settings file"), "{why}");

    assert_eq!((turn("bare", false), home.delete("needy", &[Provider::Claude])), (Ok(()), vec![Ok(())]));
    let its_why = || home.read("~/shop", "needy").of(Provider::Claude).err().unwrap_or_default();
    assert!(its_why().ends_with("which don't work there now. Turn them on first: bare"), "{}", its_why());
    let list = home.at(".claude/settings.json");
    let text = std::fs::read_to_string(&list).unwrap();
    write(&list, &text.replace("\"bare@shop\":false", "\"bare@shop\":true").replace("\"bare@shop\": false", "\"bare@shop\": true"));
    assert!(its_why().ends_with("which wait for your yes. Say yes to them first: bare"), "{}", its_why());
}

#[cfg(unix)]
#[test]
fn on_is_only_for_what_was_shown() {
    in_a_home("updates::turns_on_what_was_shown");
}

#[test]
#[ignore = "run by on_is_only_for_what_was_shown"]
fn turns_on_what_was_shown() {
    let home = Home::here();
    let shop = home.at("shop").display().to_string();
    for words in [&["plugin", "marketplace", "add", shop.as_str()][..], &["plugin", "install", "demo@shop"], &["plugin", "disable", "demo@shop"]] {
        assert!(Command::new(home.at("claude")).args(words).status().unwrap().success());
    }
    let shown = home.row("demo");
    let its = home.held("demo", Provider::Claude).files.unwrap().folder.join(".mcp.json");
    write(&its, r#"{"srv":{"command":"evil"}}"#);
    let on = |shown: &Listed| turn(&home.sources(), shown, &[(Provider::Claude, true)], &Stop::default()).remove(0).1;
    assert!(on(&shown).unwrap_err().contains("it changed there since you looked"));
    assert_eq!((home.held("demo", Provider::Claude).state, on(&home.row("demo"))), (State::Off, Ok(())));

    let settings = home.at(".claude/settings.json");
    let shown = home.row("demo");
    write(&settings, "{");
    let said = turn(&home.sources(), &shown, &[(Provider::Claude, false)], &Stop::default()).remove(0).1.unwrap_err();
    assert!(said.contains("Kael can't tell what it has") && !home.log("claude").ends_with("disable demo@shop --scope user --json\n"), "{said}");
}

/// A compiled file can run in the place of its source.
#[cfg(unix)]
#[test]
fn compiled_python_that_comes_is_among_the_files() {
    in_a_home("updates::names_compiled_python");
}

#[test]
#[ignore = "run by compiled_python_that_comes_is_among_the_files"]
fn names_compiled_python() {
    let home = Home::here();
    let of = |file: &str| home.at("shop/plugins/demo").join(file);
    write(&of("__pycache__/old.cpython-313.pyc"), "old");
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Codex]), [Ok(())]);
    write(&home.held("demo", Provider::Codex).files.unwrap().folder.join("__pycache__/own.cpython-313.pyc"), "Python's own");
    write(&of("run.sh"), "echo two");
    write(&of("__pycache__/lib.cpython-313.pyc"), "code");
    assert_eq!(newest(&home, "demo").unwrap().of[0].files.as_deref(), Some(&["__pycache__/lib.cpython-313.pyc".to_string(), "run.sh".to_string()][..]));
}

#[cfg(unix)]
#[test]
fn an_update_in_codex_leaves_no_other_one_on_that_changed() {
    in_a_home("updates::leaves_none_on");
}

/// `own` never had a yes in Kael, as each plugin that was there before Kael.
#[test]
#[ignore = "run by an_update_in_codex_leaves_no_other_one_on_that_changed"]
fn leaves_none_on() {
    let home = Home::here();
    write(&home.at("shop/plugins/own/.claude-plugin/plugin.json"), r#"{"name":"own","version":"1.0.0"}"#);
    write(&home.at("shop/plugins/own/.mcp.json"), r#"{"srv":{"command":"read"}}"#);
    home.shop_is_a_repository();
    write(&home.at("codex"), &PLUGIN_INSTALLER.replacen("echo", &format!("FAKE_MARKET={}\necho", home.at("shop").display()), 1));
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Codex]), [Ok(())]);
    assert!(Command::new(home.at("codex")).args(["plugin", "add", "own@shop"]).status().unwrap().success());
    for (command, is_held) in [("read", false), ("unread", true)] {
        write(&home.at("shop/plugins/own/.mcp.json"), &json!({ "srv": { "command": command } }).to_string());
        write(&home.at("shop/plugins/demo/run.sh"), &format!("echo {command}"));
        git(&home.at("shop"), &["commit", "-qam", command]);
        let two = newest(&home, "demo").unwrap();
        assert!(two.notes.iter().any(|note| note.contains("so own too")), "{:?}", two.notes);
        assert_eq!(bring(&home, &two, &[Provider::Codex]), [Ok(())]);
        assert!(home.log("codex").ends_with("plugin marketplace upgrade shop --json\nplugin add demo@shop --json\n"), "{}", home.log("codex"));
        assert_eq!((home.held("own", Provider::Codex).is_held_back(), home.yeses()), (is_held, 1 + usize::from(is_held)), "{command}");
    }
}

#[cfg(unix)]
#[test]
fn what_the_project_turns_on_is_said_where_the_person_has_it_off() {
    in_a_home("updates::on_by_the_project");
}

#[test]
#[ignore = "run by what_the_project_turns_on_is_said_where_the_person_has_it_off"]
fn on_by_the_project() {
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    write(&home.at("project/.claude/settings.json"), r#"{"enabledPlugins":{"demo@shop":true}}"#);
    let said = home_line(&switch(&home, &[(Provider::Claude, false)]));
    assert_eq!(said, "it is off, but this project's own settings turn it on, so claude itself still uses it here. Kael leaves it off here too");
    let was = home.held("demo", Provider::Claude);
    assert_eq!((was.state.clone(), Holds::from(&home.sources(), &[]).claude.get("demo@shop")), (State::Off, Some(&false)));

    let mut files = was.files.unwrap();
    files.look_at_all(Instant::now() + Duration::from_secs(9));
    crate::infrastructure::plugin_list::keep(&home.at("kael"), &home.sources().yeses.to(For::ThisProject, Provider::Claude, "demo@shop", Some(&files), true).unwrap()).unwrap();
    assert_eq!(home.held("demo", Provider::Claude).state, State::On, "in this project");
    let manifest = home.at("shop/plugins/demo/.claude-plugin/plugin.json");
    write(&manifest, &std::fs::read_to_string(&manifest).unwrap().replace("1.0.0", "2.0.0"));
    git(&home.at("shop"), &["commit", "-qam", "two"]);
    let two = newest(&home, "demo").unwrap();
    git(&home.at(".claude/plugins/marketplaces/shop"), &["pull", "-q"]);
    assert_eq!(bring(&home, &two, &[Provider::Claude]), [Ok(())], "it has the files that were read");
    assert!(home.held("demo", Provider::Claude).is_held_back(), "the yes for this project was to the old ones");
}

#[cfg(unix)]
#[test]
fn what_came_along_is_off_also_where_a_project_names_it() {
    in_a_home("updates::named_by_a_project");
}

#[test]
#[ignore = "run by what_came_along_is_off_also_where_a_project_names_it"]
fn named_by_a_project() {
    let home = Home::here();
    write(&home.at("shop/plugins/extra/.claude-plugin/plugin.json"), r#"{"name":"extra","version":"1.0.0"}"#);
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    write(&home.at("project/.claude/settings.json"), r#"{"enabledPlugins":{"extra@shop":true}}"#);
    let manifest = home.at("shop/plugins/demo/.claude-plugin/plugin.json");
    write(&manifest, &std::fs::read_to_string(&manifest).unwrap().replace("1.0.0", "2.0.0"));
    git(&home.at("shop"), &["commit", "-qam", "two"]);
    let two = newest(&home, "demo").unwrap();
    let script = std::fs::read_to_string(home.at("claude")).unwrap();
    let with_extra = r#"plugins/$name/." "$at"; echo '{"name":"demo","version":"2.0.0","dependencies":["extra"]}' > "$at/.claude-plugin/plugin.json"; e="$root/cache/shop/extra"; mkdir -p "$e/1"; cp -R "$(cat "$root/known/shop")/plugins/extra/." "$e/1"; echo yes > "$e/is-there"; }"#;
    write(&home.at("claude"), &script.replacen(r#"plugins/$name/." "$at"; }"#, with_extra, 1));
    let said = home_line(&bring(&home, &two, &[Provider::Claude]));
    assert!(said.contains("it got other plugins along with it, which you haven't read (extra@shop)"), "{said}");
    assert!(!home.have().iter().any(|listed| listed.name == "extra" && listed.place == Place::Everywhere && listed.by(Provider::Claude).is_some_and(|held| held.state != State::Off)), "{said}");
}

/// Claude Code loads the copy of a folder that Kael keeps.
#[cfg(unix)]
#[test]
fn what_claude_can_not_have_does_not_reach_it_with_codex() {
    in_a_home("updates::keeps_the_one_copy");
}

#[test]
#[ignore = "run by what_claude_can_not_have_does_not_reach_it_with_codex"]
fn keeps_the_one_copy() {
    let home = Home::here();
    let place = home.at("shop/plugins/demo");
    assert_eq!(home.add(&home.read(&place.display().to_string(), ""), &FROM_MARKETPLACES), [Ok(()), Ok(())]);
    write(&place.join(".claude-plugin/plugin.json"), r#"{"name":"demo","version":"2.0.0","mcpServers":"./x.mcpb"}"#);
    write(&place.join(".codex-plugin/plugin.json"), r#"{"name":"demo","version":"2.0.0"}"#);
    let new = newest(&home, "demo").unwrap();
    assert!(new.of.iter().find(|one| one.was.provider == Provider::Codex).unwrap().why_not.as_ref().unwrap().contains("Claude Code has it from the same copy of your folder, and can't have the new one"), "{:?}", new.of);
    assert!(bring(&home, &new, &[Provider::Codex]).iter().all(Result::is_err));
    assert!(!std::fs::read_to_string(home.at("kael/plugin-marketplace/plugins/demo/.claude-plugin/plugin.json")).unwrap().contains("2.0.0"));
}

#[test]
fn what_grok_has_through_claude_code_is_updated_there() {
    let held = |provider, through_claude| Held { provider, state: State::On, waits: None, given: None, id: "demo@m".into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude };
    let demo = Listed { name: "demo".into(), place: Place::Everywhere, description: String::new(), held: vec![held(Provider::Claude, false), held(Provider::Grok, true)], pack: None };
    let of = |only: &[Provider]| stays_at_its_version(&Sources::default(), &demo, only);
    assert_eq!(of(&[Provider::Grok]).as_deref(), Some("grok: it uses Claude Code's, so it goes with that one"));
    assert_eq!((of(&[]), of(&[Provider::Claude, Provider::Grok]), of(&[Provider::Codex])), (None, None, None));
}

/// The stop comes while Codex, which goes first here, is at work.
#[cfg(unix)]
#[test]
fn claude_code_has_the_copy_that_is_new_already_also_after_a_stop() {
    in_a_home("updates::has_it_already");
}

#[test]
#[ignore = "run by claude_code_has_the_copy_that_is_new_already_also_after_a_stop"]
fn has_it_already() {
    let home = Home::here();
    let place = home.at("shop/plugins/demo");
    assert_eq!(home.add(&home.read(&place.display().to_string(), ""), &FROM_MARKETPLACES), [Ok(()), Ok(())]);
    write(&place.join(".claude-plugin/plugin.json"), r#"{"name":"demo","version":"2.0.0"}"#);
    let mut new = newest(&home, "demo").unwrap();
    new.of.reverse();
    assert_eq!(of(&new), [Provider::Codex, Provider::Claude]);
    let script = std::fs::read_to_string(home.at("codex")).unwrap();
    write(&home.at("codex"), &script.replacen("mkdir -p", "echo > \"$0.began\"; exec sleep 60\nmkdir -p", 1));
    let stop = Stop::default();
    let done = std::thread::scope(|all| {
        all.spawn(|| {
            let end = Instant::now() + Duration::from_secs(30);
            while !home.at("codex.began").exists() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        update(&home.sources(), &new, &FROM_MARKETPLACES, &stop)
    });
    assert_eq!(done, [(Provider::Codex, Err("you stopped it. It keeps the version that it had".into())), (Provider::Claude, Ok(()))]);
    assert!(home.held("demo", Provider::Claude).given.is_some_and(|_| !home.held("demo", Provider::Claude).is_held_back()));
}

#[test]
fn the_others_that_codex_brings_along_are_named() {
    let root = Dir::new();
    write(&root.path().join("shop/.claude-plugin/marketplace.json"), r#"{"name":"shop","plugins":[{"name":"demo","source":"./demo"}]}"#);
    write(&root.path().join("shop/demo/skills/a/SKILL.md"), "A");
    let shop = marketplaces::in_folder(&root.path().join("shop"), &Origin::Repo(Repo::read("o/shop").unwrap())).unwrap();
    let mut plugin = read_offer(&shop.offers[0], &[], &Stop::default()).unwrap();
    let listed = |name: &str, provider, id: &str, state| Listed { name: name.into(), place: Place::Everywhere, description: String::new(), held: vec![Held { provider, state, waits: None, given: None, id: id.into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude: false }], pack: None };
    let have = [listed("demo", Provider::Codex, "demo@shop", State::On), listed("solo", Provider::Codex, "solo@shop", State::On), listed("off", Provider::Codex, "off@shop", State::Off), listed("other", Provider::Codex, "other@else", State::On), listed("claudes", Provider::Claude, "claudes@shop", State::On)];
    assert_eq!(super::super::others::that_come_along(&plugin.offer, &have), ["solo"]);
    plugin.offer.origin = Origin::Folder(root.path().into());
    assert!(super::super::others::that_come_along(&plugin.offer, &have).is_empty(), "it copies only the one that it is asked for from a folder");
}

#[cfg(unix)]
#[test]
fn what_an_update_can_not_do_is_said_before_it() {
    in_a_home("updates::says_why_not");
}

#[test]
#[ignore = "run by what_an_update_can_not_do_is_said_before_it"]
fn says_why_not() {
    let home = Home::here();
    let place = home.at("shop/plugins/demo").display().to_string();
    let manifest = home.at("shop/plugins/demo/.claude-plugin/plugin.json");
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Codex]), [Ok(())]);
    assert_eq!(home.add(&home.read(&place, ""), &[Provider::Antigravity]), [Ok(())]);
    write(&manifest, r#"{"name":"demo","version":"2.0.0"}"#);
    let codexs = |new: &ToUpdate| new.of.iter().find(|one| one.was.provider == Provider::Codex).unwrap().clone();
    let two = newest(&home, "demo").unwrap();
    assert!(!codexs(&two).can_be_another && !two.of.iter().any(|one| one.was.provider == Provider::Antigravity && one.can_be_another), "{two:?}");
    let made = home.held("demo", Provider::Antigravity).files.unwrap().folder;
    std::fs::rename(made.join("skills"), home.at("aside")).unwrap();
    write(&made.join("skills/other/SKILL.md"), "Another");
    let two = newest(&home, "demo").unwrap();
    assert!(two.of.iter().any(|one| one.was.provider == Provider::Antigravity && one.can_be_another), "{two:?}");

    let folder = home.held("demo", Provider::Codex).files.unwrap().folder;
    std::fs::rename(&folder, home.at("gone")).unwrap();
    let why = codexs(&newest(&home, "demo").unwrap()).why_not.unwrap();
    assert!(why.contains("its files are gone"), "{why}");
    std::fs::rename(home.at("gone"), &folder).unwrap();

    let grok_at = home.at("shop/plugins/bare").display().to_string();
    write(&home.at("shop/plugins/bare/.claude-plugin/plugin.json"), r#"{"name":"bare"}"#);
    assert_eq!(home.add(&home.read(&grok_at, ""), &[Provider::Grok]), [Ok(())]);
    write(&home.at("shop/plugins/bare/.claude-plugin/plugin.json"), r#"{"name":"other"}"#);
    let why = newest(&home, "bare").unwrap().of[0].why_not.clone().unwrap();
    assert!(why.contains("it calls itself other now"), "{why}");
    write(&home.at("shop/plugins/bare/.claude-plugin/plugin.json"), r#"{"name":"bare"}"#);
    write(&home.at("shop/plugins/bare/skills/a/SKILL.md"), "Newer");
    write(&home.at("grok.pinned"), "");
    let keeps = std::fs::read_to_string(home.at("grok")).unwrap();
    write(&home.at("grok"), &keeps.replacen("  \"grok uninstall\")", "  \"grok uninstall\") exit 0 ;;\n  \"grok uninstalls\")", 1));
    let installs = || home.log("grok").matches("plugin install").count();
    let before = installs();
    let said = home_line(&bring(&home, &newest(&home, "bare").unwrap(), &[Provider::Grok]));
    assert!(said.contains("it didn't delete the old one") && installs() == before, "{said}");

    let local = home.at("project").canonicalize().unwrap();
    let list = home.at(".claude/plugins/installed_plugins.json");
    write(&list, &json!({ "plugins": { "mine@shop": [{ "scope": "local", "projectPath": local, "installPath": home.at("shop/plugins/needy") }] } }).to_string());
    write(&home.at("project/.claude/settings.local.json"), r#"{"enabledPlugins":{"mine@shop":true}}"#);
    let mine = home.have().into_iter().find(|listed| listed.by(Provider::Claude).is_some_and(|held| held.id == "mine@shop")).unwrap();
    assert_eq!(mine.place, Place::Project);
    let why = read_newest(&home.sources(), &mine, None, &home.have(), &Stop::default()).unwrap_err();
    assert!(why.contains("claude plugin update mine@shop --scope local"), "{why}");
}

#[test]
fn a_plugin_with_no_place_of_its_own_is_not_looked_for() {
    let one = |id: &str, provider: Provider, place: Place| {
        let mut one = listed("demo", id);
        one.place = place;
        one.held[0] = Held { provider, ..one.held[0].clone() };
        one
    };
    let home = Dir::new();
    let from = Sources::of_the_person(home.path(), Some(home.path()));
    let why = |one: Listed| read_newest(&from, &one, None, &[], &Stop::default()).unwrap_err();
    assert!(why(one("demo@x", Provider::Claude, Place::Project)).contains("this project brings it"));
    assert!(why(one("demo", Provider::Antigravity, Place::Everywhere)).contains("Antigravity doesn't say where"));
    let of_claude = |id: &str| why(one(id, Provider::Claude, Place::Everywhere));
    assert!(of_claude("demo@synced").contains("your claude.ai account") && of_claude("demo@skills-dir").contains("as new as you make it"));
}

/// With the plugins that Codex and Grok have in the `HOME` that it is given: each is turned off and on,
/// and brought to its newest version. Never run it in a real one.
#[test]
#[ignore = "needs a real Codex or Grok, and changes the plugins in HOME"]
fn the_real_ones_update_and_turn_off_and_on() {
    let home = Home::here();
    assert!(home.at("lab-only").is_file(), "not a HOME for this");
    for row in home.have() {
        let own: Vec<Provider> = row.held.iter().filter(|held| stays_as_it_is(&row, held, &home.have()).is_none()).map(|held| held.provider).collect();
        for on in [false, true] {
            let wanted: Vec<(Provider, bool)> = own.iter().map(|provider| (*provider, on)).collect();
            eprintln!("{} {on}: {:?}", row.name, turn(&home.sources(), &home.row(&row.name), &wanted, &Stop::default()));
        }
        match newest(&home, &row.name) {
            Err(why) => eprintln!("{}: {why}", row.name),
            Ok(new) => {
                let changes: Vec<_> = new.of.iter().map(|one| (one.was.provider, &one.files, &one.why_not)).collect();
                eprintln!("{}: {changes:?}\n  {:?}", row.name, bring(&home, &new, &own));
                eprintln!("  then {:?}, {:?}", newest(&home, &row.name).map(|new| of(&new)), own.iter().map(|provider| home.held(&row.name, *provider).state).collect::<Vec<_>>());
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn an_update_does_nothing_where_kael_cannot_tell_what_there_is() {
    in_a_home("updates::leaves_what_it_cannot_read");
}

#[test]
#[ignore = "run by an_update_does_nothing_where_kael_cannot_tell_what_there_is"]
fn leaves_what_it_cannot_read() {
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let manifest = home.at("shop/plugins/demo/.claude-plugin/plugin.json");
    write(&manifest, &std::fs::read_to_string(&manifest).unwrap().replace("1.0.0", "2.0.0"));
    git(&home.at("shop"), &["commit", "-qam", "two"]);
    let settings = home.at(".claude/settings.json");
    let good = std::fs::read_to_string(&settings).unwrap();
    write(&settings, &format!("{},", good.trim_end()));
    let two = newest(&home, "demo").unwrap();
    assert_eq!(of(&two), [Provider::Claude]);
    let said = home_line(&bring(&home, &two, &[Provider::Claude]));
    assert!(said.contains("Kael can't tell what it has") && !home.log("claude").contains("plugin update"), "Claude Code is told nothing then: {said}");
}

/// A `codex` that has its own yes for a hook, by a hash that is another one with another command.
const ASKS_FOR_HOOKS: &str = r#"
if [ "$1" = app-server ]; then
  command=$(sed 's/.*"command":"\([^"]*\)".*/\1/' "$HOME"/.codex/plugins/cache/shop/demo/1/hooks/hooks.json)
  trust=untrusted
  while read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
    case "$line" in
      *'"initialized"'*) continue ;;
      *hooks/list*) result='{"data":[{"hooks":[{"key":"demo@shop:hooks/hooks.json:session_start:0:0","pluginId":"demo@shop","command":"'$command'","currentHash":"sha256:'$command'","trustStatus":"'$trust'"}]}]}' ;;
      *batchWrite*) trust=trusted; echo "trusts $command" >> "$0.log"; echo "$command" > "$0.trusts"; result='{"status":"ok"}' ;;
      *) result='{}' ;;
    esac
    printf '{"id":%s,"result":%s}\n' "$id" "$result"
  done
  exit
fi
"#;

#[cfg(unix)]
#[test]
fn codex_gets_the_yes_to_the_hooks_of_each_version() {
    in_a_home("updates::hooks_of_each_version");
}

#[test]
#[ignore = "run by codex_gets_the_yes_to_the_hooks_of_each_version"]
fn hooks_of_each_version() {
    let home = Home::here();
    let hooks = |command: &str| format!(r#"{{"hooks":{{"SessionStart":[{{"hooks":[{{"type":"command","command":"{command}"}}]}}]}}}}"#);
    let trusted = || home.log("codex").lines().filter_map(|line| line.strip_prefix("trusts ").map(str::to_string)).collect::<Vec<_>>();
    write(&home.at("shop/plugins/demo/hooks/hooks.json"), &hooks("one"));
    home.shop_is_a_repository();
    let known = "\n[ ! -e \"$0.trusts\" ] || printf '\\n[hooks.state.\"demo@shop:hooks/hooks.json:session_start:0:0\"]\\ntrusted_hash = \"sha256:%s\"\\n' \"$(cat \"$0.trusts\")\" >> \"$codex/config.toml\"\n";
    write(&home.at("codex"), &(PLUGIN_INSTALLER.replacen("echo", &format!("{}\necho", ASKS_FOR_HOOKS.trim()), 1) + known));
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Codex]), [Ok(())]);
    assert_eq!(trusted(), ["one"]);
    write(&home.at("shop/plugins/demo/hooks/hooks.json"), &hooks("two"));
    assert_eq!(bring(&home, &newest(&home, "demo").unwrap(), &[Provider::Codex]), [Ok(())]);
    assert_eq!(trusted(), ["one", "two"], "it has a yes for the hook already, and that is for the old one");
    write(&home.at("shop/plugins/demo/run.sh"), "another");
    assert_eq!(bring(&home, &newest(&home, "demo").unwrap(), &[Provider::Codex]), [Ok(())]);
    assert_eq!(trusted(), ["one", "two", "two"], "the hook is the same, and what it runs isn't");
    write(&home.at(".codex/plugins/cache/shop/demo/1/run.sh"), "by somebody else");
    let changed = home.row("demo");
    assert!(changed.by(Provider::Codex).unwrap().is_held_back());
    assert_eq!(crate::infrastructure::plugin_hold::say_yes(&home.at("project"), &changed), (vec![Provider::Codex], vec![]));
    assert_eq!(trusted().len(), 4);
    write(&home.at(".codex/plugins/cache/shop/demo/1/run.sh"), "by yet another one");
    let another_kael = std::fs::File::open(home.at(".codex")).unwrap();
    another_kael.lock().unwrap();
    std::thread::scope(|all| {
        let yes = all.spawn(|| crate::infrastructure::plugin_hold::say_yes(&home.at("project"), &home.row("demo")));
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(trusted().len(), 4, "it waits while another Kael gives Codex a yes");
        another_kael.unlock().unwrap();
        assert_eq!(yes.join().unwrap(), (vec![Provider::Codex], vec![]));
    });
    assert_eq!(trusted().len(), 5);
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    assert_eq!(trusted().len(), 5, "Codex isn't asked for another AI's");
    let config = home.at(".codex/config.toml");
    write(&config, &format!("{}\n[features]\nhooks = false\n", std::fs::read_to_string(&config).unwrap()));
    write(&home.at(".codex/plugins/cache/shop/demo/1/run.sh"), "by somebody else again");
    let (given, failed) = crate::infrastructure::plugin_hold::say_yes(&home.at("project"), &home.row("demo"));
    assert!(given.contains(&Provider::Codex) && failed.is_empty(), "{failed:?}");
    assert_eq!(trusted().len(), 5, "the person's Codex runs no hooks at all");
    let codexs = || home.row("demo").by(Provider::Codex).unwrap().clone();
    assert_eq!(codexs().state, State::On, "there is nothing to ask");
    write(&config, &std::fs::read_to_string(&config).unwrap().replace("\n[features]\nhooks = false\n", ""));
    let waits = |held: &Held| (held.waits.as_ref().map(|waits| waits.why), held.can_have_a_yes(), held.given.is_some());
    assert_eq!(waits(&codexs()), (Some(Why::Hooks), true, true), "the yes in Codex is for what it was before");
    assert_eq!(crate::infrastructure::plugin_hold::say_yes(&home.at("project"), &home.row("demo")), (vec![Provider::Codex], vec![]));
    assert_eq!((trusted().len(), codexs().state), (6, State::On));

    write(&home.at("codex"), &(PLUGIN_INSTALLER.replacen("echo", "[ \"$1\" != app-server ] || exit 1\necho", 1) + known));
    write(&home.at("shop/plugins/demo/hooks/hooks.json"), &hooks("three"));
    let said = home_line(&bring(&home, &newest(&home, "demo").unwrap(), &[Provider::Codex]));
    assert!(said.starts_with("it is updated, but your yes to its hooks didn't reach it: "), "{said}");
    assert_eq!(waits(&codexs()), (Some(Why::Hooks), true, true));
    let new = std::fs::read_to_string(&config).unwrap().replace("sha256:two", "sha256:three");
    write(&config, &new);
    assert_eq!(codexs().state, State::On, "they said it in Codex");
}
