//! Updating a plugin, and turning it on and off.

use super::*;

const ALL: [Provider; 4] = Provider::ALL;

fn newest(home: &Home, name: &str) -> Result<ToUpdate, String> {
    read_newest(&home.sources(), &home.row(name), None, &home.have(), &Stop::default())
}

fn bring(home: &Home, newest: &ToUpdate, of: &[Provider]) -> Vec<Result<(), String>> {
    update(&home.sources(), newest, of, &Stop::default()).into_iter().map(|(_, done)| done).collect()
}

fn of(newest: &ToUpdate) -> Vec<Provider> {
    newest.of.iter().map(|one| one.was.provider).collect()
}

fn switch(home: &Home, wanted: &[(Provider, bool)]) -> Vec<Result<(), String>> {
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
    assert_eq!(bring(&home, &three, &ALL), [Ok(()), Ok(()), Ok(())]);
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
    assert!(said.contains("Kael keeps it off until you say yes"), "{said}");
}

fn home_line(done: &[Result<(), String>]) -> String {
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
    assert!(home.held("extra", Provider::Grok).is_held_back(), "what came along waits for its own yes");
    write(&home.at("shop/plugins/demo/run.sh"), "echo newest again");
    let why = look().of[0].why_not.clone().unwrap();
    assert!(why.contains("it came with extra") && why.contains("grok plugin update demo"), "{why}");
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
    let done = update(&home.sources(), &same, &[Provider::Codex], &Stop::default());
    assert_eq!(done, [(Provider::Claude, Ok(())), (Provider::Codex, Ok(()))], "they have it from one copy");
    assert!([Provider::Claude, Provider::Codex].iter().all(|provider| !home.held("demo", *provider).is_held_back()));
    write(&manifest, &text.replace("1.0.0", "2.0.0"));
    let two = newest(&home, "demo").unwrap();
    assert!(of(&two).contains(&Provider::Codex) && of(&two).contains(&Provider::Antigravity), "from the folder that it was made of: {:?}", of(&two));
    let done = bring(&home, &two, &ALL);
    assert!(done.iter().all(Result::is_ok), "{done:?}");
    assert!(newest(&home, "demo").unwrap().of.is_empty());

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
    assert!(others[0].as_ref().unwrap_err().contains("agy plugin disable demo") && others[1].as_ref().unwrap_err().contains("it uses Claude's"), "{others:?}");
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
    write(&home.at("codex.angry"), "");
    assert!(home_line(&bring(&home, &three, &[Provider::Codex])).contains("not today"));
    assert_eq!((home.held("demo", Provider::Codex).state, home.yeses()), (State::On, 0), "as it was before");
    std::fs::remove_file(home.at("codex.angry")).unwrap();
    write(&home.at("codex.sly"), "");
    assert!(home_line(&bring(&home, &three, &[Provider::Codex])).contains("Kael keeps it off"));
    assert!(home.held("demo", Provider::Codex).is_held_back());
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
    write(&registry, &text);
    assert_eq!(switch(&home, &[(Provider::Grok, false)]), [Ok(())]);
    assert_eq!(home.delete("demo", &[Provider::Grok]), [Ok(())]);
    let config = std::fs::read_to_string(home.at(".grok/config.toml")).unwrap();
    assert!(!config.contains("demo"), "the next one of that name isn't off: {config}");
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
}

/// With the plugins that Codex and Grok have in the `HOME` that it is given: each is turned off and on,
/// and brought to its newest version. Never run it in a real one.
#[test]
#[ignore = "needs a real Codex or Grok, and changes the plugins in HOME"]
fn the_real_ones_update_and_turn_off_and_on() {
    let home = Home::here();
    assert!(home.at("lab-only").is_file(), "not a HOME for this");
    for row in home.have() {
        let own: Vec<Provider> = row.held.iter().filter(|held| stays_as_it_is(&row, held).is_none()).map(|held| held.provider).collect();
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
