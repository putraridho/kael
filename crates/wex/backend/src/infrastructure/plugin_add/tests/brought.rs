//! The plugins of a marketplace that Codex brings along when one of it is added.

use super::super::change::Has;
use super::super::others::Others;
use super::*;
use crate::infrastructure::plugin_hold::News;
use crate::infrastructure::plugin_list::Why;

#[cfg(unix)]
#[test]
fn what_codex_brings_along_waits_where_it_changed_and_only_there() {
    in_a_home("brought::brought_along");
}

/// More in a plugin than Kael looks at.
fn is_very_big(home: &Home, name: &str) {
    let folder = home.held(name, Provider::Codex).files.unwrap().folder;
    std::fs::File::create(folder.join("data.bin")).unwrap().set_len(130 << 20).unwrap();
}

#[cfg(unix)]
#[test]
fn only_what_can_come_along_has_a_yes_meanwhile() {
    in_a_home("brought::known_meanwhile");
}

#[test]
#[ignore = "run by only_what_can_come_along_has_a_yes_meanwhile"]
fn known_meanwhile() {
    let home = Home::here();
    let plugins = [("one@shop", true), ("two@shop", true), ("off@shop", false), ("one@else", true), ("shop", true)];
    write(&home.at(".codex/config.toml"), &plugins.map(|(id, is_on)| format!("[plugins.\"{id}\"]\nenabled = {is_on}\n")).concat());
    for (name, market) in plugins.iter().filter_map(|(id, _)| id.split_once('@')) {
        write(&home.at(&format!(".codex/plugins/cache/{market}/{name}/1/.codex-plugin/plugin.json")), &json!({ "name": name }).to_string());
    }
    let had = Has::now(&home.sources(), Provider::Codex);
    let known = |provider: Provider, origin: &Origin| {
        Others::known(&home.sources(), &home.at("kael"), provider, &had, ("two@shop", origin)).unwrap();
        let kept = std::fs::read_to_string(home.at("kael/plugins-approved")).unwrap_or_default();
        ["one@shop", "two@shop", "off@shop", "one@else"].into_iter().filter(|id| kept.contains(id)).collect::<Vec<_>>()
    };
    let repo = Origin::Repo(Repo::read("o/shop").unwrap());
    assert!(known(Provider::Codex, &Origin::Folder(home.at("shop"))).is_empty(), "Codex reads a folder as it is");
    assert!(known(Provider::Claude, &repo).is_empty());
    assert_eq!(known(Provider::Codex, &repo), ["one@shop"], "nothing comes from another marketplace, and what is off stays off");
}

/// `solo` and `kept` have a yes; the others were there before Kael.
#[test]
#[ignore = "run by what_codex_brings_along_waits_where_it_changed_and_only_there"]
fn brought_along() {
    let home = Home::here();
    let server = |name: &str, command: &str| write(&home.at(&format!("shop/plugins/{name}/.mcp.json")), &json!({ "srv": { "command": command } }).to_string());
    let names = ["own", "same", "off", "solo", "kept", "big", "grown", "swapped", "script"];
    let list = home.at("shop/.claude-plugin/marketplace.json");
    let mut shop: Value = serde_json::from_str(&std::fs::read_to_string(&list).unwrap()).unwrap();
    for name in names {
        write(&home.at(&format!("shop/plugins/{name}/.claude-plugin/plugin.json")), &json!({ "name": name, "version": "1.0.0" }).to_string());
        server(name, "read");
        shop["plugins"].as_array_mut().unwrap().push(json!({ "name": name, "source": format!("./plugins/{name}") }));
    }
    write(&list, &shop.to_string());
    home.shop_is_a_repository();
    write(&home.at("codex"), &PLUGIN_INSTALLER.replacen("echo", &format!("FAKE_MARKET={}\necho", home.at("shop").display()), 1));
    let codex = |words: &[&str]| assert!(Command::new(home.at("codex")).arg("plugin").args(words).status().unwrap().success());
    codex(&["marketplace", "add", "o/shop"]);
    ["own@shop", "same@shop", "off@shop", "big@shop", "grown@shop", "swapped@shop", "script@shop"].iter().for_each(|id| codex(&["add", id]));
    codex(&["disable", "off@shop"]);
    ["big", "grown", "swapped", "script"].iter().for_each(|name| is_very_big(&home, name));
    ["solo", "kept"].iter().for_each(|name| assert_eq!(home.add(&home.read("o/shop", name), &[Provider::Codex]), [Ok(())]));
    assert_eq!(names.map(|name| home.held(name, Provider::Codex).is_held_back()), [false; 9]);
    assert_eq!(home.yeses(), 2, "nothing changed, so only those that were added have a yes");
    write(&home.at("shop/plugins/grown/data.bin"), "small now");
    write(&home.at("shop/plugins/script/run.js"), "what a server runs");
    git(&home.at("shop"), &["add", "-f", "."]);
    ["own", "off", "solo", "swapped"].iter().for_each(|name| server(name, "unread"));
    git(&home.at("shop"), &["commit", "-qam", "two"]);

    let its_note = home.held("same", Provider::Codex).files.unwrap().folder.join(".codex-marketplace-install.json");
    write(&home.at("codex"), &format!("{}\nprintf '{{\"revision\":\"2\"}}' > '{}'\n", std::fs::read_to_string(home.at("codex")).unwrap(), its_note.display()));

    let demo = home.read("o/shop", "demo");
    let notes = demo.notes(&[Provider::Codex]);
    let note = notes.iter().find(|note| note.starts_with("Codex brings all")).unwrap();
    assert!(note.contains("own") && note.contains("same") && note.contains("solo") && !note.contains("off,"), "{note}");
    assert_eq!(home.add(&demo, &[Provider::Codex]), [Ok(())]);
    assert_eq!(names.map(|name| home.held(name, Provider::Codex).is_held_back()), [true, false, false, true, false, false, true, true, true], "{names:?}");
    assert_eq!(home.held("off", Provider::Codex).state, State::Off);
    assert_eq!(Holds::from(&home.sources(), &[]).codex.into_iter().collect::<Vec<_>>(), ["grown@shop", "own@shop", "script@shop", "solo@shop", "swapped@shop"].map(|id| (id.to_string(), false)));
    assert_eq!(home.yeses(), 7, "same and big go on without one: demo, own, solo, kept, grown, swapped and script");
    let why = |name: &str| home.held(name, Provider::Codex).waits.map(|waits| waits.why);
    assert_eq!(["own", "grown", "solo"].map(why), [Some(Why::Unasked), Some(Why::Unasked), Some(Why::Changed)], "only solo had a yes of the person's");
    let news = crate::infrastructure::plugin_hold::news(&home.at("project"), &[]);
    assert_eq!(news, [(News::Changed, "solo"), (News::Unasked, "grown"), (News::Unasked, "own"), (News::Unclear, "script"), (News::Unclear, "swapped")].map(|(news, name)| (news, name.to_string())));
    assert!(its_note.is_file(), "that is Codex's own note, and no change");

    server("demo", "newer");
    git(&home.at("shop"), &["add", "-A"]);
    git(&home.at("shop"), &["commit", "-qm", "three"]);
    let newest = read_newest(&home.sources(), &home.row("demo"), None, &home.have(), &Stop::default()).unwrap();
    let notes = [newest.notes.clone(), newest.plugin.notes(&[Provider::Codex])].concat();
    assert_eq!(notes.iter().filter(|note| note.starts_with("Codex brings all")).count(), 1, "{notes:?}");
}

#[cfg(unix)]
#[test]
fn a_very_big_plugin_beside_the_one_that_is_added_stays_on() {
    in_a_home("brought::very_big");
}

/// Codex reads a folder as it is, so that nothing comes along.
#[test]
#[ignore = "run by a_very_big_plugin_beside_the_one_that_is_added_stays_on"]
fn very_big() {
    let home = Home::here();
    let codex = |words: &[&str]| assert!(Command::new(home.at("codex")).arg("plugin").args(words).status().unwrap().success());
    codex(&["marketplace", "add", &home.at("shop").display().to_string()]);
    codex(&["add", "bare@shop"]);
    is_very_big(&home, "bare");
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Codex]), [Ok(())]);
    assert_eq!((home.held("bare", Provider::Codex).is_held_back(), home.yeses()), (false, 1), "nobody could say yes to it");
}

#[cfg(unix)]
#[test]
fn what_may_have_come_along_waits_while_kael_cant_tell() {
    in_a_home("brought::cant_tell");
}

#[test]
#[ignore = "run by what_may_have_come_along_waits_while_kael_cant_tell"]
fn cant_tell() {
    let home = Home::here();
    home.shop_is_a_repository();
    write(&home.at("codex"), &PLUGIN_INSTALLER.replacen("echo", &format!("FAKE_MARKET={}\necho", home.at("shop").display()), 1));
    let codex = |words: &[&str]| assert!(Command::new(home.at("codex")).arg("plugin").args(words).status().unwrap().success());
    codex(&["marketplace", "add", "o/shop"]);
    codex(&["add", "bare@shop"]);
    let demo = home.read("o/shop", "demo");
    let config = std::fs::read_to_string(home.at(".codex/config.toml")).unwrap();
    write(&home.at("codex"), &format!("{}\nprintf '\\n[' >> \"$codex/config.toml\"\n", std::fs::read_to_string(home.at("codex")).unwrap()));
    assert!(home.add(&demo, &[Provider::Codex])[0].is_err());
    write(&home.at(".codex/config.toml"), &config);
    assert_eq!(home.yeses(), 2, "the one to bare as it was, and that to nothing for demo");
}

#[cfg(unix)]
#[test]
fn a_marketplace_that_cant_be_had_leaves_the_others_as_they_are() {
    in_a_home("brought::left_as_they_are");
}

#[test]
#[ignore = "run by a_marketplace_that_cant_be_had_leaves_the_others_as_they_are"]
fn left_as_they_are() {
    let home = Home::here();
    let codex = |words: &[&str]| assert!(Command::new(home.at("codex")).arg("plugin").args(words).status().unwrap().success());
    write(&home.at("other/.claude-plugin/marketplace.json"), &std::fs::read_to_string(home.at("shop/.claude-plugin/marketplace.json")).unwrap());
    write(&home.at("other/plugins/demo/.claude-plugin/plugin.json"), r#"{"name":"demo"}"#);
    let demo = home.read("~/other", "demo");
    codex(&["marketplace", "add", &home.at("shop").display().to_string()]);
    codex(&["add", "bare@shop"]);
    assert!(home.add(&demo, &[Provider::Codex])[0].as_ref().unwrap_err().contains("another marketplace called shop"));
    assert_eq!((home.held("bare", Provider::Codex).is_held_back(), home.yeses()), (false, 0));
}

#[cfg(unix)]
#[test]
fn asking_for_the_limits_leaves_the_versions_as_they_are() {
    in_a_home("brought::asks_for_the_limits");
}

#[test]
#[ignore = "run by asking_for_the_limits_leaves_the_versions_as_they_are"]
fn asks_for_the_limits() {
    let home = Home::here();
    let asked = || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(crate::infrastructure::codex::codex_plan::fetch(&home.at("codex").display().to_string()));
        home.log("codex").lines().last().unwrap().to_string()
    };
    assert_eq!(asked(), "app-server");
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Codex]), [Ok(())]);
    assert_eq!(asked(), "app-server --disable plugins");
}
