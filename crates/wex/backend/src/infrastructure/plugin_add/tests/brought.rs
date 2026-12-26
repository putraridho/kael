//! The plugins of a marketplace that Codex brings along when one of it is added.

use super::*;

#[cfg(unix)]
#[test]
fn what_codex_brings_along_waits_where_it_changed_and_only_there() {
    in_a_home("brought::brought_along");
}

/// `own`, `same` and `off` were there before Kael; `solo` has a yes.
#[test]
#[ignore = "run by what_codex_brings_along_waits_where_it_changed_and_only_there"]
fn brought_along() {
    let home = Home::here();
    let server = |name: &str, command: &str| write(&home.at(&format!("shop/plugins/{name}/.mcp.json")), &json!({ "srv": { "command": command } }).to_string());
    let names = ["own", "same", "off", "solo"];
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
    ["own@shop", "same@shop", "off@shop"].iter().for_each(|id| codex(&["add", id]));
    codex(&["disable", "off@shop"]);
    assert_eq!(home.add(&home.read("o/shop", "solo"), &[Provider::Codex]), [Ok(())]);
    assert_eq!(names.map(|name| home.held(name, Provider::Codex).is_held_back()), [false; 4]);
    assert_eq!(home.yeses(), 1, "nothing changed, so only the one that was added has a yes");
    ["own", "off", "solo"].iter().for_each(|name| server(name, "unread"));
    git(&home.at("shop"), &["commit", "-qam", "two"]);

    let demo = home.read("o/shop", "demo");
    let notes = demo.notes(&[Provider::Codex]);
    let note = notes.iter().find(|note| note.starts_with("Codex brings all")).unwrap();
    assert!(note.contains("own") && note.contains("same") && note.contains("solo") && !note.contains("off,"), "{note}");
    assert_eq!(home.add(&demo, &[Provider::Codex]), [Ok(())]);
    assert_eq!(names.map(|name| home.held(name, Provider::Codex).is_held_back()), [true, false, false, true], "own, same, off, solo");
    assert_eq!(home.held("off", Provider::Codex).state, State::Off);
    assert_eq!(Holds::from(&home.sources(), &[]).codex.into_iter().collect::<Vec<_>>(), [("own@shop".to_string(), false), ("solo@shop".to_string(), false)]);
    assert_eq!(home.yeses(), 3, "same goes on without one: demo, own and solo");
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
