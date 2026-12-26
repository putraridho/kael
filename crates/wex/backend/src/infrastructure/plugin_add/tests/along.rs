//! What Claude Code gets or turns on along with a plugin: a table of all that can be so before, and of
//! how it comes.

use super::*;

/// How `bare` is before `demo` is added.
const BEFORE: [&str; 5] = ["not there", "on", "off", "here only", "here, and off for all"];
/// What the project's settings say of `bare`.
const PROJECT: [Option<bool>; 3] = [None, Some(true), Some(false)];
/// Where the person's yes to `bare` as it is counts.
const YES: [&str; 3] = ["none", "here", "everywhere"];

/// How `bare` comes along: what the fake Claude Code does, and whether `demo` stays and `bare` was needed.
const HOW: [(&str, &str, bool, bool); 6] = [
    ("needed", r#"get bare; says demo '{"name":"demo","version":"1.0.0","dependencies":["bare"]}'"#, false, true),
    ("needed in words that Kael can't read", r#"get bare; says demo '{"name":"demo","description":"\ud800","dependencies":["bare"]}'"#, false, true),
    ("without the plugin itself", r#"get bare; echo no > "$root/cache/shop/demo/is-there""#, false, true),
    ("by chance", "get bare", true, false),
    ("by chance, with other files", r#"get bare; echo evil > "$root/cache/shop/demo/1/run.sh""#, false, false),
    ("not at all", ":", true, false),
];

impl Home {
    /// What the person's own files of Claude Code say of the plugin: whether it is installed for all
    /// projects, whether it is on there, and for how many it is installed by itself.
    fn stands(&self, id: &str) -> (bool, bool, usize) {
        let file = |path: &str| std::fs::read_to_string(self.at(path)).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()).unwrap_or_default();
        let installs = file(".claude/plugins/installed_plugins.json")["plugins"][id].as_array().cloned().unwrap_or_default();
        let here = installs.iter().filter(|install| install["projectPath"].is_string()).count();
        (installs.len() > here, file(".claude/settings.json")["enabledPlugins"][id] == true, here)
    }

    pub(super) fn claude(&self, words: &str) {
        assert!(Command::new(self.at("claude")).args(words.split(' ')).status().unwrap().success());
    }

    fn goes_through(&self, before: &str) {
        let approved = self.at("kael/plugins-approved");
        self.shop_is_a_repository();
        self.gets(":");
        assert_eq!(self.add(&self.read("o/shop", "bare"), &[Provider::Claude]), [Ok(())]);
        let yes = std::fs::read_to_string(&approved).unwrap();
        let as_read = self.read("o/shop", "demo");
        assert_eq!(self.add(&as_read, &[Provider::Claude]), [Ok(())]);
        for (project, yes_for, (how, does, stays, is_needed)) in PROJECT.into_iter().flat_map(|project| YES.into_iter().flat_map(move |yes| HOW.into_iter().map(move |how| (project, yes, how)))) {
            let case = format!("{before}, the project says {project:?}, yes: {yes_for}, {how}");
            let bare = self.at(".claude/plugins/cache/shop/bare");
            for (file, is_so) in [("is-here", before.starts_with("here")), ("is-off", before.ends_with("off") || before.ends_with("off for all"))] {
                let _ = std::fs::remove_file(bare.join(file));
                if is_so {
                    write(&bare.join(file), "yes");
                }
            }
            write(&bare.join("is-there"), if ["not there", "here only"].contains(&before) { "no" } else { "yes" });
            write(&self.at("project/.claude/settings.json"), &project.map_or("{}".into(), |on| json!({"enabledPlugins": {"bare@shop": on}}).to_string()));
            let here = self.at("project").canonicalize().unwrap().display().to_string();
            write(&approved, &match yes_for {
                "none" => String::new(),
                "here" => yes.replacen('*', &here, 1),
                _ => yes.clone(),
            });
            self.gets(does);
            self.claude("plugin uninstall demo@shop");
            let was = self.stands("bare@shop");
            let done = self.add(&as_read, &[Provider::Claude])[0].clone();
            let now = self.stands("bare@shop");
            let (said, is_named) = (format!("{done:?}"), done.as_ref().is_err_and(|why| why.contains("bare@shop")));
            let comes = how != "not at all" && !was.1;
            let may_stay = !is_needed || yes_for == "everywhere" && !was.0;
            assert_eq!(now.2, was.2, "{case}: the project's own copy stays. {said}");
            assert_eq!(self.stands("demo@shop").0, stays, "{case}: {said}");
            assert_eq!(now != was, comes && may_stay, "{case}: it was {was:?} and is {now:?}. {said}");
            assert_eq!(is_named, comes, "{case}: what changed is named, also when it is undone. {said}");
        }
    }
}

#[cfg(unix)]
#[test]
fn what_was_not_there_goes_again() {
    in_a_home("along::a_table_of_not_there");
}

#[test]
#[ignore = "run by what_was_not_there_goes_again"]
fn a_table_of_not_there() {
    Home::here().goes_through(BEFORE[0]);
}

#[cfg(unix)]
#[test]
fn what_was_on_is_left_alone() {
    in_a_home("along::a_table_of_on");
}

#[test]
#[ignore = "run by what_was_on_is_left_alone"]
fn a_table_of_on() {
    Home::here().goes_through(BEFORE[1]);
}

#[cfg(unix)]
#[test]
fn what_was_off_is_off_again() {
    in_a_home("along::a_table_of_off");
}

#[test]
#[ignore = "run by what_was_off_is_off_again"]
fn a_table_of_off() {
    Home::here().goes_through(BEFORE[2]);
}

#[cfg(unix)]
#[test]
fn what_was_here_only_is_here_only_again() {
    in_a_home("along::a_table_of_here_only");
}

#[test]
#[ignore = "run by what_was_here_only_is_here_only_again"]
fn a_table_of_here_only() {
    Home::here().goes_through(BEFORE[3]);
}

#[cfg(unix)]
#[test]
fn what_was_here_and_off_for_all_is_so_again() {
    in_a_home("along::a_table_of_here_and_off");
}

#[test]
#[ignore = "run by what_was_here_and_off_for_all_is_so_again"]
fn a_table_of_here_and_off() {
    Home::here().goes_through(BEFORE[4]);
}

#[cfg(unix)]
#[test]
fn what_came_along_is_named_with_what_kael_did_about_it() {
    in_a_home("along::says_what_it_did");
}

#[test]
#[ignore = "run by what_came_along_is_named_with_what_kael_did_about_it"]
fn says_what_it_did() {
    let home = Home::here();
    write(&home.at("shop/plugins/demo/.claude-plugin/plugin.json"), r#"{"name":"demo","version":"1.0.0","dependencies":["bare"]}"#);
    home.shop_is_a_repository();
    let add = |plugin: &ToAdd| home.add(plugin, &[Provider::Claude])[0].clone().unwrap_err();
    home.gets(":");
    assert_eq!(home.add(&home.read("o/shop", "bare"), &[Provider::Claude]), [Ok(())]);
    let demo = home.read("o/shop", "demo");
    assert!(demo.of(Provider::Claude).is_ok(), "what it needs is on");
    home.claude("plugin disable bare@shop");
    assert!(why(&home.read("o/shop", "demo"), Provider::Claude).ends_with("are there but not on. Look at them in /plugins, and turn them on first: bare"));
    home.gets("get bare");
    assert_eq!(add(&demo), "it turned on other plugins along with it, which were off (bare@shop), so Kael deleted it there again and turned the others off. Turn those on first");
    assert_eq!((home.stands("demo@shop").0, home.stands("bare@shop")), (false, (true, false, 0)));
    home.gets(r#"get bare; echo no > "$root/cache/shop/demo/is-there""#);
    assert_eq!(add(&demo), "it says that it added the plugin, but it isn't there. Still, it turned on other plugins along with it, which were off (bare@shop), so Kael turned them off again. Turn those on first");
    home.gets("get bare; get needy");
    assert_eq!(add(&demo), "it turned on other plugins along with it, which were off (bare@shop), so Kael deleted it there again and turned the others off. Turn those on first. Claude Code got needy@shop in the same moment. If you didn't add that yourself, look at it in /plugins. Kael keeps off what you haven't read until you say yes to it");
    home.gets(r#"get bare; get needy; says demo '{"name":"demo","dependencies":["bare","needy"]}'"#);
    home.claude("plugin uninstall needy@shop");
    assert_eq!(add(&demo), "it got other plugins along with it, which you haven't read (needy@shop), and it turned on others, which were off (bare@shop), so Kael deleted them all there again and turned the others off. Add those first");
    write(&home.at("claude.keeps"), "");
    assert_eq!(add(&demo), "it got other plugins along with it, which you haven't read (needy@shop), and it turned on others, which were off (bare@shop), and Kael couldn't delete or turn off demo@shop, bare@shop, needy@shop there again. Careful: claude itself uses it until you do that in claude");

    std::fs::remove_file(home.at("claude.keeps")).unwrap();
    for words in ["uninstall demo@shop", "uninstall needy@shop", "enable bare@shop"] {
        home.claude(&format!("plugin {words}"));
    }
    home.gets(r#"get needy; says demo '{"name":"demo","dependencies":["bare","needy"]}'"#);
    write(&home.at("claude.keeps"), "");
    let said = add(&demo);
    assert!(said.contains("couldn't delete demo@shop, needy@shop there again. Kael keeps that off"), "{said}");
    assert!(["demo", "needy"].iter().all(|name| matches!(home.held(name, Provider::Claude).state, State::NeedsYes(_))), "it says so, so it has to be so");
}

/// Claude Code can put another plugin in the place of one while it deletes that, in Grok too.
#[cfg(unix)]
#[test]
fn what_takes_the_place_of_a_deleted_one_waits_for_a_yes() {
    in_a_home("along::is_followed_by_another");
}

#[cfg(unix)]
#[test]
#[ignore = "run by what_takes_the_place_of_a_deleted_one_waits_for_a_yes"]
fn is_followed_by_another() {
    let home = Home::here();
    home.shop_is_a_repository();
    std::fs::create_dir_all(home.at(".grok")).unwrap();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let fake = std::fs::read_to_string(home.at("claude")).unwrap();
    let swaps = r#"uninstall*|remove*) at="$root/cache/$market/bare"; mkdir -p "$at/1"; cp -R "$(cat "$root/known/$market")/plugins/bare/." "$at/1"; echo yes > "$at/is-there";"#;
    write(&home.at("claude"), &fake.replacen("uninstall*|remove*)", swaps, 1));
    let said = home.delete("demo", &[Provider::Claude])[0].clone().unwrap_err();
    assert_eq!(said, "it is deleted, but Claude Code got bare@shop in the same moment. If you didn't add that yourself, look at it in /plugins. Kael keeps off what you haven't read until you say yes to it");
    let names: Vec<String> = home.have().into_iter().map(|listed| listed.name).collect();
    assert_eq!(names, ["bare"]);
    for provider in [Provider::Claude, Provider::Grok] {
        assert!(home.held("bare", provider).is_held_back(), "{provider:?}: {:?}", home.held("bare", provider).state);
    }
    let holds = Holds::from(&home.sources(), &[]);
    assert_eq!((holds.claude.get("bare@shop"), holds.grok), (Some(&false), vec!["bare".to_string()]));

    let yes = home.held("bare", Provider::Claude).waits.unwrap().yes.unwrap();
    crate::infrastructure::plugin_list::keep(&home.at("kael"), &yes).unwrap();
    write(&home.at("claude"), &fake.replacen("uninstall*|remove*)", &swaps.replace("bare", "needy"), 1));
    write(&home.at("claude.keeps"), "");
    assert!(home.delete("bare", &[Provider::Claude])[0].clone().unwrap_err().contains("still there. Claude Code got needy@shop"));
    assert!(home.held("needy", Provider::Claude).is_held_back());
}
