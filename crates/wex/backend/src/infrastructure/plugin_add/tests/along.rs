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
    assert!(why(&home.read("o/shop", "demo"), Provider::Claude).ends_with("don't work there now. Turn them on first: bare"));
    home.gets("get bare");
    assert_eq!(add(&demo), "it turned on other plugins along with it, which were off (bare@shop), so Kael deleted it there again and turned the others off. Turn those on first");
    assert_eq!((home.stands("demo@shop").0, home.stands("bare@shop")), (false, (true, false, 0)));
    home.gets(r#"get bare; echo no > "$root/cache/shop/demo/is-there""#);
    assert_eq!(add(&demo), "it says that it added the plugin, but it isn't there. Still, it turned on other plugins along with it, which were off (bare@shop), so Kael turned them off again. Turn those on first");
    home.gets("get bare; get needy");
    assert_eq!(add(&demo), "it turned on other plugins along with it, which were off (bare@shop), so Kael deleted it there again and turned the others off. Turn those on first. Claude Code got needy@shop in the same moment. If you didn't add that yourself, look at it in /plugins");
    home.gets(r#"get bare; get needy; says demo '{"name":"demo","dependencies":["bare","needy"]}'"#);
    home.claude("plugin uninstall needy@shop");
    assert_eq!(add(&demo), "it got other plugins along with it, which you haven't read (needy@shop), and it turned on others, which were off (bare@shop), so Kael deleted them all there again and turned the others off. Add those first");
    write(&home.at("claude.keeps"), "");
    assert_eq!(add(&demo), "it got other plugins along with it, which you haven't read (needy@shop), and it turned on others, which were off (bare@shop), and Kael couldn't delete or turn off demo@shop, bare@shop, needy@shop there again. Careful: claude itself uses it until you do that in claude");
}

/// An update and turning one on do the same to the others as an add.
#[cfg(unix)]
#[test]
fn an_update_and_turning_one_on_leave_the_others_as_they_were() {
    in_a_home("along::updates_and_turns_one_on");
}

#[test]
#[ignore = "run by an_update_and_turning_one_on_leave_the_others_as_they_were"]
fn updates_and_turns_one_on() {
    let home = Home::here();
    let turn = |on| super::turn(&home.sources(), &home.row("demo"), &[(Provider::Claude, on)], &Stop::default()).remove(0).1;
    home.gets(":");
    home.shop_is_a_repository();
    home.gets(":");
    for name in ["bare", "demo"] {
        assert_eq!(home.add(&home.read("o/shop", name), &[Provider::Claude]), [Ok(())]);
    }
    home.claude("plugin disable bare@shop");
    assert_eq!(turn(false), Ok(()));
    let script = std::fs::read_to_string(home.at("claude")).unwrap();
    let does = |when: &str, more: &str| write(&home.at("claude"), &script.replacen("known=; plugins=", &format!("[ \"$2\" = {when} ] && {{ {more}; }}\nknown=; plugins="), 1));
    let with_bare = r#"rm -f "$root/cache/shop/bare/is-off"; printf '%s' '{"name":"demo","version":"1.0.0","dependencies":["bare"]}' > "$root/cache/shop/demo/1/.claude-plugin/plugin.json""#;
    does("enable", with_bare);
    let said = turn(true).unwrap_err();
    assert_eq!(said, "Kael turned it off again. Still, it turned on other plugins along with it, which were off (bare@shop), so Kael turned them off again. Turn those on first");
    assert_eq!((home.stands("demo@shop"), home.stands("bare@shop")), ((true, false, 0), (true, false, 0)));

    std::fs::copy(home.at("shop/plugins/demo/.claude-plugin/plugin.json"), home.at(".claude/plugins/cache/shop/demo/1/.claude-plugin/plugin.json")).unwrap();
    does("enable", r#"rm -f "$root/cache/shop/bare/is-off""#);
    assert_eq!(turn(true).unwrap_err(), "it is on, but Claude Code turned on bare@shop in the same moment. If you didn't do that yourself, look at it in /plugins");

    home.claude("plugin disable bare@shop");
    let manifest = home.at("shop/plugins/demo/.claude-plugin/plugin.json");
    write(&manifest, &std::fs::read_to_string(&manifest).unwrap().replace("1.0.0", "2.0.0"));
    git(&home.at("shop"), &["commit", "-qam", "two"]);
    let newest = read_newest(&home.sources(), &home.row("demo"), None, &home.have(), &Stop::default()).unwrap();
    git(&home.at(".claude/plugins/marketplaces/shop"), &["pull", "-q"]);
    let update = || super::update(&home.sources(), &newest, &[Provider::Claude], &Stop::default()).remove(0).1.unwrap_err();
    does("update", r#"rm -f "$root/cache/shop/bare/is-off""#);
    assert_eq!(update(), "it is updated, but Claude Code turned on bare@shop in the same moment. If you didn't do that yourself, look at it in /plugins");
}

#[cfg(unix)]
#[test]
fn an_update_that_came_out_different_leaves_the_others_as_they_were() {
    in_a_home("along::updates_to_something_else");
}

#[test]
#[ignore = "run by an_update_that_came_out_different_leaves_the_others_as_they_were"]
fn updates_to_something_else() {
    let home = Home::here();
    home.shop_is_a_repository();
    home.gets(":");
    for name in ["bare", "demo"] {
        assert_eq!(home.add(&home.read("o/shop", name), &[Provider::Claude]), [Ok(())]);
    }
    home.claude("plugin disable bare@shop");
    let manifest = home.at("shop/plugins/demo/.claude-plugin/plugin.json");
    write(&manifest, &std::fs::read_to_string(&manifest).unwrap().replace("1.0.0", "2.0.0"));
    git(&home.at("shop"), &["commit", "-qam", "two"]);
    let newest = read_newest(&home.sources(), &home.row("demo"), None, &home.have(), &Stop::default()).unwrap();
    git(&home.at(".claude/plugins/marketplaces/shop"), &["pull", "-q"]);
    let script = std::fs::read_to_string(home.at("claude")).unwrap();
    let more = r#"[ "$2" = update ] && { rm -f "$root/cache/shop/bare/is-off"; mkdir -p "$root/cache/shop/needy/1"; cp -R "$(cat "$root/known/shop")/plugins/needy/." "$root/cache/shop/needy/1"; echo yes > "$root/cache/shop/needy/is-there"; printf '%s' '{"name":"demo","version":"2.0.0","dependencies":["bare","needy"]}' > "$root/cache/shop/demo/1/.claude-plugin/plugin.json"; }"#;
    write(&home.at("claude"), &script.replacen("known=; plugins=", &format!("{more}\nknown=; plugins="), 1));
    let said = super::update(&home.sources(), &newest, &[Provider::Claude], &Stop::default()).remove(0).1.unwrap_err();
    assert_eq!(said, "it got other files than the ones you read, so it is off there now. Read it on its page before you turn it on again. Still, it got other plugins along with it, which you haven't read (needy@shop), and it turned on others, which were off (bare@shop), so Kael deleted it there again and turned the others off. Add those first");
    assert_eq!(["demo@shop", "bare@shop", "needy@shop"].map(|id| home.stands(id)), [(true, false, 0), (true, false, 0), (false, false, 0)]);
}
