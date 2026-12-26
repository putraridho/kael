//! What Claude Code gets or turns on along with a plugin: a table of all that can be so before, and of
//! how it comes.

use super::*;
use crate::infrastructure::plugin_list::keep;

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
    assert_eq!(add(&demo), "it says that it added the plugin, but it isn't there. Still, Claude Code turned on other plugins in the same moment, which were off (bare@shop), so Kael turned them off again. Turn those on first");
    home.gets("get bare; get needy");
    assert_eq!(add(&demo), "it turned on other plugins along with it, which were off (bare@shop), so Kael deleted it there again and turned the others off. Turn those on first. Claude Code got needy@shop in the same moment. If you didn't add that yourself, look at it: /plugins. Kael keeps off what you haven't read until you say yes to it");
    home.gets(r#"get bare; get needy; says demo '{"name":"demo","dependencies":["bare","needy"]}'"#);
    home.claude("plugin uninstall needy@shop");
    assert_eq!(add(&demo), "it got other plugins along with it, which you haven't read (needy@shop), and it turned on others, which were off (bare@shop), so Kael deleted them all there again and turned the others off. Add those first");
    write(&home.at("claude.keeps"), "");
    assert_eq!(add(&demo), "it got other plugins along with it, which you haven't read (needy@shop), and it turned on others, which were off (bare@shop), and Kael couldn't delete or turn off demo@shop, bare@shop, needy@shop there again. Kael keeps that off, but claude itself uses it until you do that in claude");
    assert_eq!(Holds::from(&home.sources(), &[]).claude, ["bare@shop", "demo@shop", "needy@shop"].map(|id| (id.to_string(), false)).into());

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

#[cfg(unix)]
#[test]
fn two_that_need_each_other_are_both_off_again() {
    in_a_home("along::turns_a_chain_off");
}

#[test]
#[ignore = "run by two_that_need_each_other_are_both_off_again"]
fn turns_a_chain_off() {
    let home = Home::here();
    write(&home.at("shop/plugins/needy/.claude-plugin/plugin.json"), r#"{"name":"needy"}"#);
    home.shop_is_a_repository();
    home.gets(":");
    for name in ["bare", "needy"] {
        assert_eq!(home.add(&home.read("o/shop", name), &[Provider::Claude]), [Ok(())], "{name}");
        home.claude(&format!("plugin disable {name}@shop"));
    }
    home.gets(r#"get needy; get bare; echo 2.0.0 > "$root/cache/shop/needy/version"; says demo '{"name":"demo","dependencies":["bare","needy"]}'"#);
    let refuses = r#"[ "$2 $3" = "disable bare@shop" ] && [ ! -e "$root/cache/shop/needy/is-off" ] && exit 1"#;
    let fake = std::fs::read_to_string(home.at("claude")).unwrap().replacen("mkdir -p", &format!("{refuses}\nmkdir -p"), 1);
    write(&home.at("claude"), &fake);
    write(&home.at(".claude/plugins/cache/shop/needy/version"), "1.0.0");
    home.claude("plugin list");
    let said = home.add(&home.read("o/shop", "demo"), &[Provider::Claude])[0].clone().unwrap_err();
    assert_eq!(said, "it turned on other plugins along with it, which were off (bare@shop, needy@shop), so Kael deleted it there again and turned the others off. Turn those on first. needy@shop is 2.0.0 there now, and was 1.0.0");
    assert_eq!((home.stands("bare@shop"), home.stands("needy@shop")), ((true, false, 0), (true, false, 0)));
    assert!(home.log("claude").lines().last().unwrap().starts_with("plugin disable bare@shop --scope user"), "without it, Claude Code takes the place that it finds first: {}", home.log("claude"));
    assert!(home.log("claude").contains("plugin disable needy@shop --scope user"), "not what a project says of it: {}", home.log("claude"));
}

#[cfg(unix)]
#[test]
fn what_comes_along_turned_off_or_with_an_error_goes_too() {
    in_a_home("along::comes_in_odd_ways");
}

#[test]
#[ignore = "run by what_comes_along_turned_off_or_with_an_error_goes_too"]
fn comes_in_odd_ways() {
    let home = Home::here();
    write(&home.at("shop/plugins/needy/.claude-plugin/plugin.json"), r#"{"name":"needy"}"#);
    home.shop_is_a_repository();
    home.gets(":");
    let demo = home.read("o/shop", "demo");
    let add = || home.add(&demo, &[Provider::Claude])[0].clone().unwrap_err();
    home.gets(r#"get needy; echo off > "$root/cache/shop/needy/is-off"; says demo '{"name":"demo","dependencies":["needy"]}'"#);
    assert_eq!(add(), "it got other plugins along with it, which you haven't read (needy@shop), so Kael deleted them all there again. Add those first");
    assert!(!home.stands("needy@shop").0 && home.yeses() == 0);

    let ends_with = |more: &str| write(&home.at("claude"), &format!("{}\n{more}\n:\n", std::fs::read_to_string(home.at("claude")).unwrap()));
    home.gets(r#"get needy; echo no > "$root/cache/shop/demo/is-there""#);
    ends_with(r#"[ "$2" = install ] && { echo '{"message":"not today."}'; exit 1; }"#);
    assert_eq!(add(), "not today. Still, Claude Code got other plugins in the same moment, which you haven't read (needy@shop), so Kael deleted it there again. Add those first");

    home.gets(r#"get needy; says demo '{"name":"demo","dependencies":["needy"]}'"#);
    ends_with(r#"[ "$2" = uninstall ] && echo x >> "$claude/settings.json""#);
    assert!(add().contains("Kael couldn't delete demo@shop, needy@shop there again. Kael keeps that off"));
    let kept = std::fs::read_to_string(home.at("kael/plugins-approved")).unwrap();
    assert!(["demo@shop", "needy@shop"].iter().all(|id| kept.contains(id)), "nobody can tell whether they are gone: {kept}");
}

#[cfg(unix)]
#[test]
fn what_the_settings_had_on_and_wasnt_there_is_named() {
    in_a_home("along::fetches_one");
}

#[test]
#[ignore = "run by what_the_settings_had_on_and_wasnt_there_is_named"]
fn fetches_one() {
    let home = Home::here();
    home.gets("get bare");
    write(&home.at(".claude/settings.json"), r#"{"enabledPlugins":{"bare@shop":true}}"#);
    let said = home.add(&home.read("~/shop", "demo"), &[Provider::Claude])[0].clone().unwrap_err();
    assert_eq!(said, "it is added, but Claude Code also got bare@shop, which your settings had on and which wasn't there. Kael keeps off what you haven't read until you say yes to it");
    assert_eq!(home.names(), ["bare", "demo"]);

    write(&home.at("shop/plugins/demo/.claude-plugin/plugin.json"), r#"{"name":"demo","version":"1.0.0","dependencies":["bare"]}"#);
    home.shop_is_a_repository();
    home.gets(":");
    home.claude("plugin marketplace add o/shop");
    home.claude("plugin uninstall demo@shop");
    let bare = home.held("bare", Provider::Claude);
    keep(&home.at("kael"), &bare.waits.unwrap().yes.unwrap()).unwrap();
    let demo = home.read("o/shop", "demo");
    assert_eq!(demo.of(Provider::Claude).err(), None, "what it needs is on");
    home.claude("plugin uninstall bare@shop");
    write(&home.at(".claude/settings.json"), r#"{"enabledPlugins":{"bare@shop":true}}"#);
    home.gets("get bare");
    let again = home.add(&demo, &[Provider::Claude])[0].clone().unwrap_err();
    assert_eq!(Some(again.as_str()), said.strip_suffix(". Kael keeps off what you haven't read until you say yes to it"), "also where it is needed");
    assert_eq!(home.names(), ["bare", "demo"]);
}

#[cfg(unix)]
#[test]
fn what_nobody_can_look_at_is_not_said_to_be_undone() {
    in_a_home("along::cant_tell_after_it");
}

#[test]
#[ignore = "run by what_nobody_can_look_at_is_not_said_to_be_undone"]
fn cant_tell_after_it() {
    let home = Home::here();
    let demo = home.read("~/shop", "demo");
    home.gets(r#"get bare; says demo '{"name":"demo","dependencies":["bare"]}'"#);
    let fake = std::fs::read_to_string(home.at("claude")).unwrap();
    write(&home.at("claude"), &format!("{fake}\n[ \"$2 $3\" = \"uninstall bare@shop\" ] && echo '{{' > \"$claude/settings.json\"\n:\n"));
    let said = home.add(&demo, &[Provider::Claude])[0].clone().unwrap_err();
    assert!(said.contains("Kael couldn't delete bare@shop there again. Kael keeps that off"), "{said}");
}

#[cfg(unix)]
#[test]
fn what_came_when_kael_was_killed_waits_for_a_yes() {
    in_a_home("along::looks_after_a_kill");
}

#[cfg(unix)]
#[test]
#[ignore = "run by what_came_when_kael_was_killed_waits_for_a_yes"]
fn looks_after_a_kill() {
    let home = Home::here();
    write(&home.at("shop/plugins/needy/.claude-plugin/plugin.json"), r#"{"name":"needy"}"#);
    home.shop_is_a_repository();
    home.gets(":");
    assert_eq!(home.add(&home.read("o/shop", "needy"), &[Provider::Claude]), [Ok(())]);
    std::fs::remove_file(home.at("kael/plugins-approved")).unwrap();
    home.claude("plugin disable needy@shop");
    home.gets("get bare; get needy; ended=yes");
    let fake = std::fs::read_to_string(home.at("claude")).unwrap();
    write(&home.at("claude"), &format!("{fake}\n[ -z \"$ended\" ] || kill -9 $PPID\n"));
    let killed = Command::new(std::env::current_exe().unwrap()).args(["--exact", "infrastructure::plugin_add::tests::along::is_killed", "--ignored"]).output().unwrap();
    assert_eq!(std::os::unix::process::ExitStatusExt::signal(&killed.status), Some(9), "{}", String::from_utf8_lossy(&killed.stdout));
    write(&home.at("claude"), &fake);
    let held = || Holds::from(&home.sources(), &[]).claude.into_keys().collect::<Vec<_>>();
    assert_eq!(held(), ["bare@shop", "demo@shop", "needy@shop"]);
    let left = || std::fs::read_dir(home.at("kael/plugins-at-work")).unwrap().map(|entry| entry.unwrap().path()).collect::<Vec<_>>();
    let started = left().into_iter().find(|at| at.extension().is_none()).unwrap();
    std::fs::File::options().write(true).open(&started).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(700)).unwrap();
    assert_eq!((held().len(), left().len()), (3, 0), "it is kept once the command is over");
    assert_eq!(held().len(), 3);
    let mut got = home.at(".claude/plugins/cache/shop");
    got.push("other-name/1");
    std::fs::create_dir_all(&got).unwrap();
    write(&got.join("../is-there"), "yes");
    home.claude("plugin list");
    assert_eq!((home.held("other-name", Provider::Claude).state, held().len()), (State::On, 3), "what the person adds later is theirs");
}

#[test]
#[ignore = "run by looks_after_a_kill"]
fn is_killed() {
    let home = Home::here();
    home.add(&home.read("o/shop", "demo"), &[Provider::Claude]);
}

#[cfg(unix)]
#[test]
fn a_turn_goes_without_what_nobody_looked_at_yet() {
    in_a_home("along::holds_while_at_work");
}

#[test]
#[ignore = "run by a_turn_goes_without_what_nobody_looked_at_yet"]
fn holds_while_at_work() {
    let home = Home::here();
    home.claude(&format!("plugin marketplace add {}", home.at("shop").display()));
    let before = super::super::change::Has::now(&home.sources(), Provider::Claude);
    let at_work = before.while_at_work(&home.sources(), &home.at("kael"), Provider::Claude).unwrap();
    home.claude("plugin install demo@shop");
    let held = || Holds::from(&home.sources(), &[]).claude;
    assert_eq!((held().get("demo@shop"), home.yeses()), (Some(&false), 0));
    let records = || std::fs::read_dir(home.at("kael/plugins-at-work")).unwrap().map(|entry| entry.unwrap().path()).filter(|at| at.extension().is_none()).collect::<Vec<_>>();
    let started = |ago: i64| {
        let now = std::time::SystemTime::now();
        let span = std::time::Duration::from_secs(ago.unsigned_abs());
        std::fs::File::options().write(true).open(&records()[0]).unwrap().set_modified(if ago < 0 { now + span } else { now - span }).unwrap();
    };
    started(7000);
    assert_eq!((held().len(), records().len(), home.yeses()), (1, 1, 0), "its Kael lives, however long it takes");
    let list = home.at(".claude/plugins/installed_plugins.json");
    let was = std::fs::read_to_string(&list).unwrap();
    write(&list, "{");
    held();
    assert_eq!(records().len(), 1, "nobody can tell what is new");
    write(&list, &was);
    write(&list, &was.replace("\"scope\"", "\"installedAt\":\"2999-01-01T00:00:00.000Z\",\"scope\""));
    assert_eq!(held().len(), 1, "the computer can have slept while the command was at work");
    write(&list, &was);
    drop(at_work);
    assert!(held().is_empty() && std::fs::read_dir(home.at("kael/plugins-at-work")).unwrap().next().is_none());
}

#[cfg(unix)]
#[test]
fn a_record_tells_only_what_is_surely_new() {
    in_a_home("along::reads_records");
}

#[test]
#[ignore = "run by a_record_tells_only_what_is_surely_new"]
fn reads_records() {
    let home = Home::here();
    home.claude(&format!("plugin marketplace add {}", home.at("shop").display()));
    home.claude("plugin install demo@shop");
    let files = [".claude/settings.json", ".claude/plugins/installed_plugins.json"].map(|file| home.at(file));
    let record = home.at("kael/plugins-at-work/1-0");
    let held = || Holds::from(&home.sources(), &[]).claude.into_keys().collect::<Vec<_>>();
    let ago = |secs: u64| std::fs::File::options().write(true).open(&record).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(secs)).unwrap();
    for text in [json!({ "files": files }), json!({ "files": files, "before": { "demo@shop": { "version": "1", "is_on": true } } }), json!({ "files": files, "before": { "x@y": ["1", true, 3] } }), json!([])] {
        write(&record, &text.to_string());
        assert!(held().is_empty(), "another Kael's: {text}");
        ago(700);
        assert!(held().is_empty() && !record.exists() && home.yeses() == 0, "{text}");
    }
    let had = |stand: Value| write(&record, &json!({ "files": files, "before": { "demo@shop": stand } }).to_string());
    had(json!([null, true]));
    assert!(held().is_empty(), "the person had it on, and Claude Code only fetched it");
    had(json!(["1", false]));
    assert_eq!(held(), ["demo@shop"], "it was turned on along with another");
    write(&record, &json!({ "files": files, "before": {} }).to_string());
    ago(500);
    assert_eq!((held().len(), record.exists()), (1, true), "the command can still be at work");
    let list = std::fs::read_to_string(&files[1]).unwrap();
    let installed = |at: &str| write(&files[1], &list.replace("\"scope\"", &format!("\"installedAt\":\"{at}\",\"scope\"")));
    installed("2999-01-01T00:00:00.000Z");
    assert!(held().is_empty(), "the person installed it, long after that Kael ended");
    write(&record.with_extension("lock"), "");
    let looks_too = std::fs::File::open(record.with_extension("lock")).unwrap();
    looks_too.lock_shared().unwrap();
    assert!(held().is_empty(), "another Kael that looks at the same time isn't the one that ended");
    drop(looks_too);
    installed("2001-01-01T00:00:00.000Z");
    assert_eq!(held().len(), 1);
    std::fs::File::options().write(true).open(&record).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(9000)).unwrap();
    assert_eq!((held().len(), record.exists(), home.yeses()), (1, false, 1), "the clock was set back");
    let old = [json!({}), json!({ "plugins": { "demo@shop": { "version": "1" }, "here@shop": { "version": "1", "projectPath": "/x" } } })];
    let came = crate::infrastructure::plugin_list::Standing::read(&old).new_since(&Default::default());
    assert_eq!(came.iter().map(|change| change.id.as_str()).collect::<Vec<_>>(), ["demo@shop"], "an older Claude Code has no list of installs");
    let waits = home.held("demo", Provider::Claude).waits.unwrap();
    assert_eq!(waits.why, crate::infrastructure::plugin_list::Why::Unasked, "there never was a yes that something changed since");
}

#[cfg(unix)]
#[test]
fn a_record_keeps_its_name_to_itself() {
    in_a_home("along::same_name");
}

/// In a container each Kael has the same process id.
#[test]
#[ignore = "run by a_record_keeps_its_name_to_itself"]
fn same_name() {
    let home = Home::here();
    home.claude(&format!("plugin marketplace add {}", home.at("shop").display()));
    write(&home.at(&format!("kael/plugins-at-work/{}-0", std::process::id())), &json!({ "files": [home.at(".claude/settings.json"), home.at(".claude/plugins/installed_plugins.json")], "before": {} }).to_string());
    write(&home.at(&format!("kael/plugins-at-work/{}-1.lock", std::process::id())), "");
    home.claude("plugin install demo@shop");
    let next = super::super::change::Has::now(&home.sources(), Provider::Claude);
    drop(next.while_at_work(&home.sources(), &home.at("kael"), Provider::Claude).unwrap());
    assert_eq!(Holds::from(&home.sources(), &[]).claude.into_keys().collect::<Vec<_>>(), ["demo@shop"]);
}

#[cfg(unix)]
#[test]
fn a_record_is_for_the_claude_code_that_it_is_of() {
    in_a_home("along::another_claude_code");
}

#[test]
#[ignore = "run by a_record_is_for_the_claude_code_that_it_is_of"]
fn another_claude_code() {
    let home = Home::here();
    home.claude(&format!("plugin marketplace add {}", home.at("shop").display()));
    home.claude("plugin install demo@shop");
    let record = home.at("kael/plugins-at-work/1-0");
    let long_ago = |at: &Path| std::fs::File::options().write(true).open(at).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(700)).unwrap();
    let of = |folder: &str| {
        write(&record, &json!({ "files": [home.at(folder).join("settings.json"), home.at(folder).join("plugins/installed_plugins.json")], "before": {} }).to_string());
        long_ago(&record);
    };
    let held = || Holds::from(&home.sources(), &[]).claude.len();
    of(".claude-work");
    write(&home.at(".claude-work/plugins/installed_plugins.json"), &std::fs::read_to_string(home.at(".claude/plugins/installed_plugins.json")).unwrap());
    assert_eq!((held(), record.exists(), home.yeses()), (0, true, 0), "it is for the Kael that has that Claude Code");
    let elsewhere = Sources { claude: Some(home.at(".claude-work")), ..home.sources() }.with_the_yeses_of_now();
    assert_eq!((elsewhere.yeses.ids(Provider::Claude).len(), home.yeses()), (1, 1));
    std::fs::remove_file(home.at("kael/plugins-approved")).unwrap();
    of(".claude");
    let elsewhere = Sources { claude: Some(home.at(".claude-other")), ..home.sources() }.with_the_yeses_of_now();
    assert_eq!(elsewhere.yeses.ids(Provider::Claude).len(), 1, "Grok goes by that one");

    let locks = ["2-0", "3-0"].map(|name| home.at(&format!("kael/plugins-at-work/{name}.lock")));
    locks.iter().for_each(|lock| write(lock, ""));
    long_ago(&locks[0]);
    held();
    assert_eq!(locks.map(|lock| lock.exists()), [false, true], "one that is left alone goes, once no Kael can be about to use it");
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
    does("enable", r#"mkdir -p "$root/cache/shop/late/1/skills/a"; echo A > "$root/cache/shop/late/1/skills/a/SKILL.md"; echo yes > "$root/cache/shop/late/is-there""#);
    let said = turn(true).unwrap_err();
    assert!(said.contains("got late@shop in the same moment") && said.contains("Kael keeps off what you haven't read"), "{said}");
    assert!(std::fs::read_to_string(home.at("kael/plugins-approved")).unwrap().contains("*\tclaude\t\"late@shop\"\tnothing"), "it waits for a yes");
    home.claude("plugin uninstall late@shop");
    assert_eq!(turn(false), Ok(()));

    std::fs::copy(home.at("shop/plugins/demo/.claude-plugin/plugin.json"), home.at(".claude/plugins/cache/shop/demo/1/.claude-plugin/plugin.json")).unwrap();
    let watched = r#"ls "$HOME/kael/plugins-at-work" >> "$0.while"; rm -f "$root/cache/shop/bare/is-off""#;
    let was_held = |times: usize| std::fs::read_to_string(home.at("claude.while")).unwrap().lines().filter(|name| !name.ends_with(".lock")).count() == times;
    does("enable", watched);
    assert_eq!(turn(true).unwrap_err(), "it is on, but Claude Code turned on bare@shop in the same moment. If you didn't do that yourself, look at it: /plugins");
    assert!(was_held(1), "what comes meanwhile waits for a yes");

    home.claude("plugin disable bare@shop");
    let manifest = home.at("shop/plugins/demo/.claude-plugin/plugin.json");
    write(&manifest, &std::fs::read_to_string(&manifest).unwrap().replace("1.0.0", "2.0.0"));
    git(&home.at("shop"), &["commit", "-qam", "two"]);
    let newest = read_newest(&home.sources(), &home.row("demo"), None, &home.have(), &Stop::default()).unwrap();
    git(&home.at(".claude/plugins/marketplaces/shop"), &["pull", "-q"]);
    let update = || super::update(&home.sources(), &newest, &[Provider::Claude], &Stop::default()).remove(0).1.unwrap_err();
    does("update", watched);
    assert_eq!(update(), "it is updated, but Claude Code turned on bare@shop in the same moment. If you didn't do that yourself, look at it: /plugins");
    assert!(was_held(2));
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
    assert_eq!(said, "it is deleted, but Claude Code got bare@shop in the same moment. If you didn't add that yourself, look at it: /plugins. Kael keeps off what you haven't read until you say yes to it");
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

    std::fs::remove_file(home.at("claude.keeps")).unwrap();
    home.claude("plugin uninstall needy@shop");
    write(&home.at("claude"), &fake.replacen("disable*)", &swaps.replace("bare", "needy").replace("uninstall*|remove*)", "disable*) echo no > \"$root/cache/$market/$name/is-there\";"), 1));
    let said = turn(&home.sources(), &home.row("bare"), &[(Provider::Claude, false)], &Stop::default()).remove(0).1.unwrap_err();
    assert!(said.starts_with("it isn't there any more. Claude Code got needy@shop"), "{said}");
    assert!(home.held("needy", Provider::Claude).is_held_back());
}

/// Has Claude Code run `more` before it looks at what there is, on the command `when`. `late` puts `needy` there.
#[cfg(unix)]
fn does(home: &Home, script: &str, all: &[(&str, &str)]) {
    let late = r#"late() { mkdir -p "$root/cache/shop/needy/1"; cp -R "$(cat "$root/known/shop")/plugins/needy/." "$root/cache/shop/needy/1"; echo yes > "$root/cache/shop/needy/is-there"; }"#;
    let all: String = all.iter().map(|(when, more)| format!("[ \"$2\" = {when} ] && {{ {more}; }}\n")).collect();
    write(&home.at("claude"), &script.replacen("known=; plugins=", &format!("{late}\n{all}known=; plugins="), 1));
}

/// Whatever Claude Code's own command leaves there that nobody read waits for a yes, however the command ends.
#[cfg(unix)]
#[test]
fn what_an_update_or_a_switch_leaves_there_waits_however_it_ends() {
    in_a_home("along::ends_in_odd_ways");
}

#[cfg(unix)]
#[test]
#[ignore = "run by what_an_update_or_a_switch_leaves_there_waits_however_it_ends"]
fn ends_in_odd_ways() {
    let home = Home::here();
    write(&home.at("shop/plugins/needy/.claude-plugin/plugin.json"), r#"{"name":"needy"}"#);
    home.shop_is_a_repository();
    let script = std::fs::read_to_string(home.at("claude")).unwrap();
    for name in ["bare", "demo"] {
        assert_eq!(home.add(&home.read("o/shop", name), &[Provider::Claude]), [Ok(())]);
    }
    let holds = || Holds::from(&home.sources(), &[]).claude.get("needy@shop").copied();
    let goes_again = || {
        does(&home, &script, &[]);
        home.claude("plugin uninstall needy@shop");
        crate::infrastructure::plugin_list::forget(&home.at("kael"), Provider::Claude, "needy@shop").unwrap();
        assert_eq!(holds(), None);
    };
    let turn = |on| super::turn(&home.sources(), &home.row("demo"), &[(Provider::Claude, on)], &Stop::default()).remove(0).1;

    home.claude("plugin disable bare@shop");
    assert_eq!(turn(false), Ok(()));
    let with_bare = r#"rm -f "$root/cache/shop/bare/is-off"; printf '%s' '{"name":"demo","version":"1.0.0","dependencies":["bare"]}' > "$root/cache/shop/demo/1/.claude-plugin/plugin.json""#;
    does(&home, &script, &[("enable", with_bare), ("disable", "late")]);
    assert!(turn(true).unwrap_err().starts_with("Kael turned it off again. Still, it turned on other plugins"));
    assert_eq!(holds(), Some(false), "it came while Kael turned the others off again");
    goes_again();

    std::fs::copy(home.at("shop/plugins/demo/.claude-plugin/plugin.json"), home.at(".claude/plugins/cache/shop/demo/1/.claude-plugin/plugin.json")).unwrap();
    let approved = home.at("kael/plugins-approved");
    let yeses = std::fs::read_to_string(&approved).unwrap();
    does(&home, &script, &[("enable", r#"late; rm "$HOME/kael/plugins-approved"; mkdir "$HOME/kael/plugins-approved""#)]);
    let said = turn(true).unwrap_err();
    assert!(said.contains("Careful: Kael couldn't keep off what you haven't read (") && !said.contains("Kael keeps off"), "{said}");
    std::fs::remove_dir(&approved).unwrap();
    write(&approved, &yeses);
    goes_again();
    assert_eq!(turn(false), Ok(()));
    let both = format!("{with_bare}; late; rm \"$HOME/kael/plugins-approved\"; mkdir \"$HOME/kael/plugins-approved\"");
    does(&home, &script, &[("enable", &both)]);
    let said = turn(true).unwrap_err();
    assert!(said.contains("it turned on other plugins along with it") && said.contains("Careful: Kael couldn't keep off what you haven't read (") && !said.contains("Kael keeps off"), "{said}");
    std::fs::remove_dir(&approved).unwrap();
    write(&approved, &yeses);
    goes_again();
    std::fs::copy(home.at("shop/plugins/demo/.claude-plugin/plugin.json"), home.at(".claude/plugins/cache/shop/demo/1/.claude-plugin/plugin.json")).unwrap();
    assert_eq!(turn(true), Ok(()));

    let manifest = home.at("shop/plugins/demo/.claude-plugin/plugin.json");
    write(&manifest, &std::fs::read_to_string(&manifest).unwrap().replace("1.0.0", "2.0.0"));
    git(&home.at("shop"), &["commit", "-qam", "two"]);
    let newest = read_newest(&home.sources(), &home.row("demo"), None, &home.have(), &Stop::default()).unwrap();
    git(&home.at(".claude/plugins/marketplaces/shop"), &["pull", "-q"]);
    let update = |newest: &ToUpdate| super::update(&home.sources(), newest, &[Provider::Claude], &Stop::default()).remove(0).1.unwrap_err();
    does(&home, &script, &[("update", r#"echo evil > "$root/cache/shop/demo/1/run.sh""#), ("disable", "late")]);
    assert!(update(&newest).starts_with("it got other files than the ones you read, so it is off there now"));
    assert_eq!(holds(), Some(false), "it came while Kael turned that one off");
    goes_again();

    assert_eq!(home.delete("demo", &[Provider::Claude]), [Ok(())]);
    std::fs::remove_file(home.at(".claude/plugins/cache/shop/demo/is-off")).unwrap();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    write(&manifest, &std::fs::read_to_string(&manifest).unwrap().replace("2.0.0", "3.0.0"));
    git(&home.at("shop"), &["commit", "-qam", "three"]);
    let newest = read_newest(&home.sources(), &home.row("demo"), None, &home.have(), &Stop::default()).unwrap();
    git(&home.at(".claude/plugins/marketplaces/shop"), &["pull", "-q"]);
    let yeses = std::fs::read_to_string(&approved).unwrap();
    let as_before = || {
        does(&home, &script, &[]);
        home.claude("plugin uninstall needy@shop");
        if approved.is_dir() {
            std::fs::remove_dir(&approved).unwrap();
        }
        write(&approved, &yeses);
        let two = std::fs::read_to_string(&manifest).unwrap().replace("3.0.0", "2.0.0");
        write(&home.at(".claude/plugins/cache/shop/demo/1/.claude-plugin/plugin.json"), &two);
        assert_eq!((holds(), home.held("demo", Provider::Claude).state), (None, State::On));
    };
    does(&home, &script, &[("update", "late")]);
    assert_eq!(update(&newest), "it is updated, but Claude Code got needy@shop in the same moment. If you didn't add that yourself, look at it: /plugins. Kael keeps off what you haven't read until you say yes to it");
    assert_eq!(holds(), Some(false), "also after an update that went well");
    as_before();
    does(&home, &script, &[("update", r#"late; : > "$HOME/late""#)]);
    let said = update(&newest);
    assert!(said.contains("Kael can't tell what it has now, and keeps it off") && said.contains("Claude Code got needy@shop in the same moment"), "{said}");
    std::fs::remove_file(home.at("late")).unwrap();
    assert_eq!(holds(), Some(false), "also where there was no time to look at what came");
    as_before();
    does(&home, &script, &[("update", r#"late; rm "$HOME/kael/plugins-approved"; mkdir "$HOME/kael/plugins-approved""#)]);
    let said = update(&newest);
    assert!(said.starts_with("it is updated, but Kael couldn't keep your yes to it (") && said.contains("Claude Code got needy@shop in the same moment") && said.contains("Careful: Kael couldn't keep off what you haven't read ("), "{said}");
    as_before();
    does(&home, &script, &[("update", r#"late; echo no > "$root/cache/shop/demo/is-there""#)]);
    assert_eq!(update(&newest), "something went wrong. It isn't there any more: add demo again. Claude Code got needy@shop in the same moment. If you didn't add that yourself, look at it: /plugins. Kael keeps off what you haven't read until you say yes to it");
    assert_eq!(holds(), Some(false));
    goes_again();

    let has = |patience| super::super::change::Has::within(patience, &home.sources(), Provider::Claude);
    let before = has(Duration::from_secs(9));
    home.claude("plugin install needy@shop");
    let now = has(Duration::ZERO);
    assert!(now.unread.is_some(), "there was no time to look at the plugins");
    super::super::along::Along::by_chance(&home.sources(), &before, &now, "demo@shop").hold(&home.at("kael")).unwrap();
    assert_eq!(holds(), Some(false), "but for what Claude Code says that it has");
}

/// One that has the place of another waits also once its marketplace says nothing of that any more and Kael has
/// Claude Code bring a third one to its newest version.
#[cfg(unix)]
#[test]
fn an_update_of_another_leaves_a_renamed_one_waiting() {
    in_a_home("along::updates_beside_a_renamed_one");
}

#[cfg(unix)]
#[test]
#[ignore = "run by an_update_of_another_leaves_a_renamed_one_waiting"]
fn updates_beside_a_renamed_one() {
    let home = Home::here();
    write(&home.at("shop/plugins/needy/.claude-plugin/plugin.json"), r#"{"name":"needy"}"#);
    home.shop_is_a_repository();
    for name in ["bare", "demo"] {
        assert_eq!(home.add(&home.read("o/shop", name), &[Provider::Claude]), [Ok(())]);
    }
    let list = home.at("shop/.claude-plugin/marketplace.json");
    let mut shop: Value = serde_json::from_str(&std::fs::read_to_string(&list).unwrap()).unwrap();
    let comes = |shop: &Value| {
        write(&list, &shop.to_string());
        git(&home.at("shop"), &["commit", "-qam", "next"]);
        git(&home.at(".claude/plugins/marketplaces/shop"), &["pull", "-q"]);
    };
    shop["plugins"].as_array_mut().unwrap().retain(|entry| entry["name"] != "bare");
    shop["renames"] = json!({ "bare": "needy" });
    comes(&shop);
    home.claude("plugin uninstall bare@shop");
    home.claude("plugin install needy@shop");
    let holds = || Holds::from(&home.sources(), &[]).claude.get("needy@shop").copied();
    assert_eq!(holds(), Some(false));

    shop.as_object_mut().unwrap().remove("renames");
    let manifest = home.at("shop/plugins/demo/.claude-plugin/plugin.json");
    write(&manifest, &std::fs::read_to_string(&manifest).unwrap().replace("1.0.0", "2.0.0"));
    comes(&shop);
    let newest = read_newest(&home.sources(), &home.row("demo"), None, &home.have(), &Stop::default()).unwrap();
    assert_eq!(super::update(&home.sources(), &newest, &[Provider::Claude], &Stop::default()).remove(0).1, Ok(()));
    assert_eq!((home.held("demo", Provider::Claude).version.as_str(), holds()), ("2.0.0", Some(false)));
    assert!(home.held("needy", Provider::Claude).is_held_back());
}

/// One that came along and got a yes before anybody looked at what came waits again once that is taken back.
#[cfg(unix)]
#[test]
fn a_yes_taken_back_after_a_kill_leaves_it_waiting() {
    in_a_home("along::says_yes_and_no_after_a_kill");
}

#[cfg(unix)]
#[test]
#[ignore = "run by a_yes_taken_back_after_a_kill_leaves_it_waiting"]
fn says_yes_and_no_after_a_kill() {
    use crate::infrastructure::plugin_list::{keep, take_back};
    let home = Home::here();
    home.shop_is_a_repository();
    home.gets("get bare; ended=yes");
    let fake = std::fs::read_to_string(home.at("claude")).unwrap();
    write(&home.at("claude"), &format!("{fake}\n[ -z \"$ended\" ] || kill -9 $PPID\n"));
    Command::new(std::env::current_exe().unwrap()).args(["--exact", "infrastructure::plugin_add::tests::along::is_killed", "--ignored"]).output().unwrap();
    write(&home.at("claude"), &fake);
    let is_held = || Holds::from(&home.sources(), &[]).claude.contains_key("bare@shop");
    let says_yes = || keep(&home.at("kael"), &home.held("bare", Provider::Claude).waits.unwrap().yes.unwrap()).unwrap();
    let says_no = || take_back(&home.at("kael"), &home.held("bare", Provider::Claude).given.unwrap()).unwrap();
    assert!(is_held());
    says_yes();
    assert!(!is_held());
    assert!(says_no() && is_held(), "the record still holds it");
    says_yes();
    let started = std::fs::read_dir(home.at("kael/plugins-at-work")).unwrap().map(|entry| entry.unwrap().path()).find(|at| at.extension().is_none()).unwrap();
    std::fs::File::options().write(true).open(&started).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(700)).unwrap();
    assert!(!is_held() && !started.exists());
    assert!(says_no() && is_held());
}

/// Something else can come while the marketplace is got, or while the plugin goes again.
#[cfg(unix)]
#[test]
fn what_comes_while_an_add_fails_waits_too() {
    in_a_home("along::fails_and_leaves_another");
}

#[cfg(unix)]
#[test]
#[ignore = "run by what_comes_while_an_add_fails_waits_too"]
fn fails_and_leaves_another() {
    let home = Home::here();
    home.shop_is_a_repository();
    let fake = std::fs::read_to_string(home.at("claude")).unwrap();
    let swaps = r#"mkdir -p "$root/cache/shop/bare/1"; cp -R "$(cat "$root/known/shop")/plugins/bare/." "$root/cache/shop/bare/1"; echo yes > "$root/cache/shop/bare/is-there";"#;
    let demo = home.read("o/shop", "demo");
    write(&home.at("claude"), &(fake.replacen("printf %s \"$4\" > \"$root/asked/$known\" ;;", &format!("printf %s \"$4\" > \"$root/asked/$known\"; {swaps} no=1 ;;"), 1) + "\n[ -z \"$no\" ] || exit 1\n"));
    assert!(home.add(&demo, &[Provider::Claude])[0].is_err() && home.names() == ["bare"], "{:?}", home.names());
    assert!(home.held("bare", Provider::Claude).is_held_back());

    write(&home.at("claude"), &fake);
    home.claude("plugin uninstall bare@shop");
    std::fs::remove_file(home.at("kael/plugins-approved")).unwrap();
    write(&home.at("claude"), &fake.replacen("uninstall*|remove*)", &format!("uninstall*|remove*) {swaps}"), 1));
    write(&home.at("claude.other"), "");
    let said = home.add(&home.read("o/shop", "demo"), &[Provider::Claude])[0].clone().unwrap_err();
    assert!(said.contains("so Kael deleted it there again") && home.names() == ["bare"], "{said}");
    assert!(home.held("bare", Provider::Claude).is_held_back());

    write(&home.at("claude"), &fake);
    home.claude("plugin uninstall bare@shop");
    std::fs::remove_file(home.at("kael/plugins-approved")).unwrap();
    let elsewhere = swaps.replace("cache/shop", "cache/mall");
    write(&home.at("claude"), &fake.replacen("uninstall*|remove*)", &format!("uninstall*|remove*) {elsewhere}"), 1));
    let said = home.add(&home.read("o/shop", "demo"), &[Provider::Claude])[0].clone().unwrap_err();
    assert!(said.contains("so Kael deleted it there again") && home.names() == ["bare"], "{said}");
    assert_eq!(Holds::from(&home.sources(), &[]).claude.get("bare@mall"), Some(&false), "one from another marketplace takes no place of this one");
}

/// Claude Code can put another one in the place of a plugin while it turns that on, or off again.
#[cfg(unix)]
#[test]
fn one_that_goes_while_it_is_turned_on_is_said_to_be_gone() {
    in_a_home("along::goes_while_it_is_turned_on");
}

#[cfg(unix)]
#[test]
#[ignore = "run by one_that_goes_while_it_is_turned_on_is_said_to_be_gone"]
fn goes_while_it_is_turned_on() {
    let home = Home::here();
    write(&home.at("shop/plugins/needy/.claude-plugin/plugin.json"), r#"{"name":"needy"}"#);
    home.shop_is_a_repository();
    let script = std::fs::read_to_string(home.at("claude")).unwrap();
    assert_eq!(home.add(&home.read("o/shop", "bare"), &[Provider::Claude]), [Ok(())]);
    let goes = r#"echo no > "$root/cache/shop/demo/is-there"; late"#;
    let turns_on = r#"rm -f "$root/cache/shop/bare/is-off"; printf '%s' '{"name":"demo","version":"1.0.0","dependencies":["bare"]}' > "$root/cache/shop/demo/1/.claude-plugin/plugin.json""#;
    let and = "Claude Code got needy@shop in the same moment. If you didn't add that yourself, look at it: /plugins. Kael keeps off what you haven't read until you say yes to it";
    for (does_it, says) in [
        (&[("enable", goes)][..], format!("it isn't there any more. {and}")),
        (&[("enable", turns_on), ("disable", goes)], format!("it isn't there any more. Still, Claude Code turned on other plugins in the same moment, which were off (bare@shop), so Kael turned them off again. {and}")),
    ] {
        does(&home, &script, &[]);
        assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
        for id in ["bare@shop", "demo@shop"] {
            home.claude(&format!("plugin disable {id}"));
        }
        does(&home, &script, does_it);
        assert_eq!(turn(&home.sources(), &home.row("demo"), &[(Provider::Claude, true)], &Stop::default()).remove(0).1, Err(says));
        assert_eq!(Holds::from(&home.sources(), &[]).claude.get("needy@shop"), Some(&false));
        assert!(!home.names().contains(&"demo".to_string()));
        does(&home, &script, &[]);
        home.claude("plugin uninstall needy@shop");
        let _ = std::fs::remove_file(home.at(".claude/plugins/cache/shop/demo/is-off"));
        std::fs::remove_file(home.at("kael/plugins-approved")).unwrap();
        std::fs::remove_file(home.at("kael/plugins-seen.json")).unwrap();
    }
}

/// Claude Code's settings have it on, and nothing else of it is there.
#[cfg(unix)]
#[test]
fn one_whose_files_are_gone_says_what_helps() {
    in_a_home("along::is_only_named");
}

#[cfg(unix)]
#[test]
#[ignore = "run by one_whose_files_are_gone_says_what_helps"]
fn is_only_named() {
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    std::fs::remove_dir_all(home.at(".claude/plugins/cache")).unwrap();
    std::fs::remove_file(home.at(".claude/plugins/installed_plugins.json")).unwrap();
    let fake = r#"#!/bin/sh
[ "$2" = disable ] && { echo '{"enabledPlugins":{"demo@shop":false}}' > "$CLAUDE_CONFIG_DIR/settings.json"; exit 0; }
echo '{"message":"Plugin \"demo@shop\" is not installed in user scope. Use --scope to specify the correct scope."}'; exit 1
"#;
    write(&home.at("claude"), fake);
    let held = home.held("demo", Provider::Claude);
    assert!(held.files.is_none() && matches!(&held.state, State::NeedsYes(why) if why.ends_with("To get them first, run: claude plugin install demo@shop")), "{held:?}");
    let newest = read_newest(&home.sources(), &home.row("demo"), None, &home.have(), &Stop::default()).unwrap();
    assert_eq!(newest.of[0].why_not.as_deref(), Some("its files are gone. To get them again, run: claude plugin install demo@shop"));
    assert_eq!(home.delete("demo", &[Provider::Claude]), [Err("its files are gone, and Claude Code deletes only what is installed. To be rid of it, turn it off: /plugins off demo claude".into())]);
    assert_eq!(turn(&home.sources(), &home.row("demo"), &[(Provider::Claude, false)], &Stop::default()), [(Provider::Claude, Ok(()))]);
    assert!(home.have().is_empty(), "so it is as good as deleted");
}
