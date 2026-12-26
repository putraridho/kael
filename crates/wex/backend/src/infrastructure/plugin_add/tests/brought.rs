//! The plugins of a marketplace that Codex brings along when one of it is added.

use super::*;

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

/// `solo` and `kept` have a yes; the others were there before Kael.
#[test]
#[ignore = "run by what_codex_brings_along_waits_where_it_changed_and_only_there"]
fn brought_along() {
    let home = Home::here();
    let server = |name: &str, command: &str| write(&home.at(&format!("shop/plugins/{name}/.mcp.json")), &json!({ "srv": { "command": command } }).to_string());
    let names = ["own", "same", "off", "solo", "kept", "big", "grown"];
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
    ["own@shop", "same@shop", "off@shop", "big@shop", "grown@shop"].iter().for_each(|id| codex(&["add", id]));
    codex(&["disable", "off@shop"]);
    ["big", "grown"].iter().for_each(|name| is_very_big(&home, name));
    ["solo", "kept"].iter().for_each(|name| assert_eq!(home.add(&home.read("o/shop", name), &[Provider::Codex]), [Ok(())]));
    assert_eq!(names.map(|name| home.held(name, Provider::Codex).is_held_back()), [false; 7]);
    assert_eq!(home.yeses(), 2, "nothing changed, so only those that were added have a yes");
    write(&home.at("shop/plugins/grown/data.bin"), "small now");
    ["own", "off", "solo"].iter().for_each(|name| server(name, "unread"));
    git(&home.at("shop"), &["commit", "-qam", "two"]);

    let demo = home.read("o/shop", "demo");
    let notes = demo.notes(&[Provider::Codex]);
    let note = notes.iter().find(|note| note.starts_with("Codex brings all")).unwrap();
    assert!(note.contains("own") && note.contains("same") && note.contains("solo") && !note.contains("off,"), "{note}");
    assert_eq!(home.add(&demo, &[Provider::Codex]), [Ok(())]);
    assert_eq!(names.map(|name| home.held(name, Provider::Codex).is_held_back()), [true, false, false, true, false, false, true], "{names:?}");
    assert_eq!(home.held("off", Provider::Codex).state, State::Off);
    assert_eq!(Holds::from(&home.sources(), &[]).codex.into_iter().collect::<Vec<_>>(), ["grown@shop", "own@shop", "solo@shop"].map(|id| (id.to_string(), false)));
    assert_eq!(home.yeses(), 5, "same and big go on without one: demo, own, solo, kept and grown");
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
