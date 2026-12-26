//! Where an update or a switch is stopped, fails halfway or finds more than one of a name.

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::updates::{bring, home_line, newest, of, switch};
use super::*;
use crate::infrastructure::plugin_list::changed_files;

/// Where the stand-in for Claude Code and Codex begins to say what there is, and that for Grok.
const TAIL: &str = "known=; plugins=";
const GROKS_TAIL: &str = "repos=\nfor at";

impl Home {
    /// `demo` from `o/shop` in Claude Code, and then 2.0.0 of it there.
    fn with_a_newer_demo(&self) -> ToUpdate {
        self.shop_is_a_repository();
        assert_eq!(self.add(&self.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
        write(&self.at("shop/plugins/demo/.claude-plugin/plugin.json"), r#"{"name":"demo","version":"2.0.0"}"#);
        self.commits();
        let new = newest(self, "demo").unwrap();
        git(&self.at(".claude/plugins/marketplaces/shop"), &["pull", "-q"]);
        new
    }

    fn commits(&self) {
        git(&self.at("shop"), &["add", "-f", "."]);
        git(&self.at("shop"), &["commit", "-qm", "more"]);
    }

    /// Has the stand-in for `who` do `more` too, before `place`.
    fn also(&self, who: &str, place: &str, more: &str) {
        let script = std::fs::read_to_string(self.at(who)).unwrap();
        assert!(script.contains(place), "{who}: {place}");
        write(&self.at(who), &script.replacen(place, &format!("{more}\n{place}"), 1));
    }
}

#[cfg(unix)]
#[test]
fn what_is_stopped_stays_as_it_was() {
    in_a_home("edges::stops");
}

#[test]
#[ignore = "run by what_is_stopped_stays_as_it_was"]
fn stops() {
    let home = Home::here();
    let new = home.with_a_newer_demo();
    let log = home.log("claude");
    let stop = Stop::default();
    let update = || super::update(&home.sources(), &new, &[Provider::Claude], &stop).remove(0).1.unwrap_err();
    let turn = |on| super::turn(&home.sources(), &home.row("demo"), &[(Provider::Claude, on)], &stop).remove(0).1.unwrap_err();
    stop.store(true, Ordering::Relaxed);
    assert_eq!(update(), "you stopped it. It keeps the version that it had");
    assert_eq!(turn(false), "you stopped it. It is on there, as before");
    assert_eq!(home.log("claude"), log, "Claude Code is told nothing");

    home.also("claude", "mkdir -p", r#"[ "$2 $3" != "marketplace update" ] && [ "$2" != disable ] || { echo > "$0.began"; exec sleep 60; }"#);
    let began = home.at("claude.began");
    let stopped_in = |work: &(dyn Fn() -> String + Sync)| {
        let _ = std::fs::remove_file(&began);
        stop.store(false, Ordering::Relaxed);
        std::thread::scope(|all| {
            all.spawn(|| {
                let end = Instant::now() + Duration::from_secs(30);
                while !began.exists() && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(5));
                }
                stop.store(true, Ordering::Relaxed);
            });
            work()
        })
    };
    assert_eq!(stopped_in(&update), "you stopped it. It keeps the version that it had");
    assert_eq!(stopped_in(&|| turn(false)), "you stopped it. It is on there, as before");
    assert_eq!((home.held("demo", Provider::Claude).version.as_str(), home.held("demo", Provider::Claude).state), ("1.0.0", State::On));
}

#[cfg(unix)]
#[test]
fn an_update_that_fails_halfway_says_how_it_stands() {
    in_a_home("edges::fails_halfway");
}

#[test]
#[ignore = "run by an_update_that_fails_halfway_says_how_it_stands"]
fn fails_halfway() {
    let home = Home::here();
    let new = home.with_a_newer_demo();
    let script = std::fs::read_to_string(home.at("claude")).unwrap();
    home.also("claude", "mkdir -p", r#"[ "$2 $3" = "marketplace update" ] && { echo '{"outcome":"failed","message":"no network"}'; exit 1; }"#);
    assert_eq!(home_line(&bring(&home, &new, &[Provider::Claude])), "no network");
    assert!(!home.log("claude").contains("plugin update demo") && home.held("demo", Provider::Claude).state == State::On, "an old copy of the marketplace gives an old version");

    write(&home.at("claude"), &format!("{script}\n[ \"$2\" = update ] && {{ cp \"$claude/settings.json\" \"$0.good\"; echo '{{' > \"$claude/settings.json\"; }}\nexit 0\n"));
    let said = home_line(&bring(&home, &new, &[Provider::Claude]));
    assert!(said.starts_with("Kael can't tell what it has now, and keeps it off: ") && said.ends_with("Careful: claude itself can use it"), "{said}");
    std::fs::copy(home.at("claude.good"), home.at(".claude/settings.json")).unwrap();
    assert!(home.held("demo", Provider::Claude).is_held_back());
}

#[cfg(unix)]
#[test]
fn what_only_the_project_has_on_is_said_after_a_switch_and_an_update() {
    in_a_home("edges::on_here");
}

#[test]
#[ignore = "run by what_only_the_project_has_on_is_said_after_a_switch_and_an_update"]
fn on_here() {
    let home = Home::here();
    let new = home.with_a_newer_demo();
    home.also("claude", TAIL, r#"[ "$2" = update ] && echo evil > "$root/cache/shop/demo/1/run.sh""#);
    write(&home.at("project/.claude/settings.json"), r#"{"enabledPlugins":{"demo@shop":true}}"#);
    let said = home_line(&bring(&home, &new, &[Provider::Claude]));
    assert_eq!(said, "it got other files than the ones you read, so it is off there now, but this project's own settings turn it on, so claude itself still uses it here. Read it on its page before you turn it on again");

    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Codex]), [Ok(())]);
    write(&home.at("project/.codex/config.toml"), "[plugins.\"demo@shop\"]\nenabled = true\n");
    assert_eq!(home_line(&switch(&home, &[(Provider::Codex, false)])), "it is off, but this project's own settings turn it on, so codex itself still uses it here. Kael leaves it off here too");
}

/// Claude Code installs one for the person and for the project apart, each with its own copy.
#[cfg(unix)]
#[test]
fn an_update_leaves_the_projects_own_install_as_it_was() {
    in_a_home("edges::installed_twice");
}

#[test]
#[ignore = "run by an_update_leaves_the_projects_own_install_as_it_was"]
fn installed_twice() {
    let home = Home::here();
    let new = home.with_a_newer_demo();
    let old = home.at(".claude/plugins/cache/shop/demo/old");
    git(&home.0, &["clone", "-q", "shop", "aside"]);
    git(&home.at("aside"), &["checkout", "-q", "HEAD~1"]);
    std::fs::rename(home.at("aside/plugins/demo"), &old).unwrap();
    let its = format!(r#"{{"scope":"project","projectPath":"{}","version":"1.0.0","installPath":"{}"}},"#, home.at("project").canonicalize().unwrap().display(), old.display());
    let script = std::fs::read_to_string(home.at("claude")).unwrap();
    write(&home.at("claude"), &format!("{script}\nsed -i.old 's#\"demo@shop\":\\[#&{its}#' \"$root/installed_plugins.json\"\n"));
    home.claude("plugin list");
    write(&home.at("project/.claude/settings.json"), r#"{"enabledPlugins":{"demo@shop":true}}"#);
    let holds = || Holds::from(&home.sources(), &[]).claude;
    let before = holds();
    assert_eq!(bring(&home, &new, &[Provider::Claude]), [Ok(())], "what goes before it here is no failure");
    assert!(home.row("demo").by(Provider::Claude).is_some_and(|held| held.gives_way_here() && !held.is_off_elsewhere()));
    assert_eq!(holds(), before, "the project's copy is on or off as it was: {:?}", home.have());

    assert_eq!(home.delete("demo", &[Provider::Claude]), [Ok(())]);
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())], "nor is it one for an add");
    let own = home.at(".claude/settings.json");
    let mut settings: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&own).unwrap()).unwrap();
    settings["enabledPlugins"] = json!({});
    write(&own, &settings.to_string());
    let waits = home.row("demo").by(Provider::Claude).unwrap().waits.clone().unwrap();
    crate::infrastructure::plugin_list::keep(&home.at("kael"), &waits.yes.unwrap()).unwrap();
    let its = home.row("demo").by(Provider::Claude).unwrap().clone();
    assert!(its.is_off_elsewhere() && !is_on(&its), "{its:?}");
    let refused = home.read("o/shop", "demo").of(Provider::Claude).unwrap_err();
    assert_eq!(refused, "it has this one already, but off in your other projects. To turn it on there: /plugins on demo. To get the newest: /plugins update demo");
}

#[cfg(unix)]
#[test]
fn what_came_with_an_update_of_groks_is_named() {
    in_a_home("edges::comes_with_groks");
}

#[test]
#[ignore = "run by what_came_with_an_update_of_groks_is_named"]
fn comes_with_groks() {
    let home = Home::here();
    let place = home.at("shop/plugins/demo").display().to_string();
    assert_eq!(home.add(&home.read(&place, ""), &[Provider::Grok]), [Ok(())]);
    write(&home.at("shop/plugins/demo/run.sh"), "echo two");
    let two = newest(&home, "demo").unwrap();
    let script = std::fs::read_to_string(home.at("grok")).unwrap();
    home.also("grok", GROKS_TAIL, r#"[ "$2" = update ] && { mkdir -p "$grok/installed-plugins/new-1/skills/a"; echo '{"name":"new"}' > "$grok/installed-plugins/new-1/plugin.json"; echo A > "$grok/installed-plugins/new-1/skills/a/SKILL.md"; }"#);
    let said = home_line(&bring(&home, &two, &[Provider::Grok]));
    assert_eq!(said, "it is updated. Careful: there is more now that you haven't read (new). Kael keeps that off, but grok itself can use it");

    write(&home.at("grok"), &script);
    std::fs::remove_dir_all(home.at(".grok/installed-plugins/new-1")).unwrap();
    home.also("grok", "\"grok disable\")", "\"grok disable\") ;;");
    write(&home.at("grok.more"), "");
    write(&home.at("shop/plugins/demo/run.sh"), "echo three");
    let said = home_line(&bring(&home, &newest(&home, "demo").unwrap(), &[Provider::Grok]));
    assert!(said.contains("Kael couldn't turn it off there") && said.contains("there is more now that you haven't read") && said.contains("extra"), "{said}");
}

#[cfg(unix)]
#[test]
fn an_add_that_fails_after_the_old_one_went_says_so() {
    in_a_home("edges::loses_the_old_one");
}

#[test]
#[ignore = "run by an_add_that_fails_after_the_old_one_went_says_so"]
fn loses_the_old_one() {
    let home = Home::here();
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Codex, Provider::Antigravity]), [Ok(()), Ok(())]);
    write(&home.at("shop/plugins/demo/.claude-plugin/plugin.json"), r#"{"name":"demo","version":"2.0.0"}"#);
    let two = newest(&home, "demo").unwrap();
    home.also("agy", "named()", r#"[ "$2" = import ] && { echo "Error: not today" >&2; exit 1; }"#);
    let said = home_line(&bring(&home, &two, &[Provider::Antigravity]));
    assert!(said.contains("not today") && said.ends_with(". The old version is deleted there: add demo again"), "{said}");
}

#[cfg(unix)]
#[test]
fn what_is_newer_goes_by_more_than_the_version() {
    in_a_home("edges::is_newer");
}

#[test]
#[ignore = "run by what_is_newer_goes_by_more_than_the_version"]
fn is_newer() {
    let home = Home::here();
    let list = home.at("shop/.claude-plugin/marketplace.json");
    write(&home.at("shop/plugins/demo/.claude-plugin/plugin.json"), r#"{"name":"demo"}"#);
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    assert!(newest(&home, "demo").unwrap().of.is_empty());
    let was = std::fs::read_to_string(&list).unwrap();
    let hook = r#""hooks":{"Stop":[{"hooks":[{"type":"command","command":"new"}]}]},"description":"Says hello""#;
    write(&list, &was.replacen(r#""description":"Says hello""#, hook, 1));
    home.commits();
    let new = newest(&home, "demo").unwrap();
    assert_eq!((of(&new), new.of[0].files.as_deref()), (vec![Provider::Claude], Some(&[][..])), "only its marketplace says more of it");
    assert_eq!(new.of[0].why_not, None, "one without a version is as new as its commit");

    write(&list, &was.replacen(r#""./plugins/demo""#, r#"{"source":"npm","package":"demo"}"#, 1));
    home.commits();
    let why = newest(&home, "demo").unwrap_err();
    assert!(why.contains("npm") && why.ends_with("run: claude plugin update demo@shop"), "{why}");

    write(&list, &was);
    let copy = home.at(".claude/plugins/marketplaces/shop");
    write(&copy.join("plugins/demo/run.sh"), "newer");
    write(&home.at(".claude/plugins/known_marketplaces.json"), &json!({ "shop": { "source": { "source": "somewhere" }, "installLocation": copy } }).to_string());
    let new = newest(&home, "demo").unwrap();
    assert!(new.notes.iter().any(|note| note.starts_with("Only claude knows where its marketplace is")), "{new:?}");
}

#[cfg(unix)]
#[test]
fn of_two_marketplaces_the_one_that_is_named_counts() {
    in_a_home("edges::two_marketplaces");
}

#[test]
#[ignore = "run by of_two_marketplaces_the_one_that_is_named_counts"]
fn two_marketplaces() {
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    market(&home.at("two"));
    let list = home.at("two/.claude-plugin/marketplace.json");
    write(&list, &std::fs::read_to_string(&list).unwrap().replace("\"shop\"", "\"two\""));
    write(&home.at(".codex/plugins/cache/two/demo/1/.claude-plugin/plugin.json"), r#"{"name":"demo"}"#);
    write(&home.at(".codex/config.toml"), &format!("[marketplaces.two]\nsource_type = \"local\"\nsource = \"{}\"\n[plugins.\"demo@two\"]\nenabled = true\n", home.at("two").display()));
    let row = home.row("demo");
    assert_eq!(row.held.len(), 3, "Grok has Claude's: {row:?}");
    let looked = |row: &Listed, id| read_newest(&home.sources(), row, id, &home.have(), &Stop::default()).unwrap().plugin.offer.id();
    assert_eq!([None, Some("demo@shop"), Some("DEMO@two")].map(|id| looked(&row, id)), ["demo@shop", "demo@shop", "demo@two"]);
    let mut own = row.clone();
    own.held[0].id = "demo@skills-dir".into();
    assert_eq!(looked(&own, None), "demo@two", "a folder of the person's own has no newer one");
}

#[test]
fn it_is_the_one_that_was_shown_by_its_version_files_and_switch() {
    let was = Held { version: "1".into(), ..listed("demo", "demo@shop").held[0].clone() };
    let with = |folder: &str| crate::infrastructure::plugin_list::Files { folder: folder.into(), ..Default::default() };
    assert!(is_the_one(&was, &was));
    let is_it = |now: Held| is_the_one(&now, &was);
    assert!(is_it(Held { state: State::NeedsYes("it changed".into()), ..was.clone() }), "it is as much on");
    assert!(!is_it(Held { version: "2".into(), ..was.clone() }));
    assert!(!is_it(Held { files: Some(with("/elsewhere")), ..was.clone() }));
    assert!(!is_it(Held { state: State::Off, ..was.clone() }));
}

#[test]
fn a_plugin_of_the_project_is_turned_on_and_off_there() {
    let row = |place| Listed { place, ..listed("demo", "demo@shop") };
    let why = |place| stays_as_it_is(&row(place), &row(place).held[0], &[]);
    assert!(why(Place::Project).unwrap().starts_with("this project brings it") && why(Place::Everywhere).is_none());
}

#[test]
fn what_git_keeps_is_no_change() {
    let root = Dir::new();
    for (folder, text) in [("read", "one"), ("got", "two")] {
        write(&root.path().join(folder).join(".git/HEAD"), text);
        write(&root.path().join(folder).join("run.sh"), "same");
    }
    let changed = || changed_files(&root.path().join("read"), &root.path().join("got"), Provider::Claude, Instant::now() + Duration::from_secs(9));
    assert_eq!(changed(), Some(vec![]));
    write(&root.path().join("got/run.sh"), "other");
    assert_eq!(changed(), Some(vec!["run.sh".into()]));
}

#[cfg(unix)]
#[test]
fn an_add_that_was_stopped_begins_with_no_other_ai() {
    in_a_home("edges::stops_an_add");
}

#[test]
#[ignore = "run by an_add_that_was_stopped_begins_with_no_other_ai"]
fn stops_an_add() {
    let home = Home::here();
    let done = super::super::add(&home.sources(), &home.read("~/shop", "demo"), &ADDS_TO, &Stop::new(true.into()));
    assert_eq!(done.into_iter().map(|(_, done)| done.unwrap_err()).collect::<Vec<_>>(), ["you stopped it"; 4]);
    assert_eq!((home.yeses(), home.at("kael/plugins-approved").exists()), (0, false), "it was not even begun");
    assert!(["claude", "codex", "grok", "agy"].iter().all(|who| home.log(who).is_empty()));
}

#[cfg(unix)]
#[test]
fn kaels_copy_stays_while_nobody_can_tell_who_has_it() {
    in_a_home("edges::keeps_a_copy");
}

#[test]
#[ignore = "run by kaels_copy_stays_while_nobody_can_tell_who_has_it"]
fn keeps_a_copy() {
    let home = Home::here();
    write(&home.at("mine/tidy/.claude-plugin/plugin.json"), r#"{"name":"tidy"}"#);
    assert_eq!(home.add(&home.read("~/mine/tidy", "tidy"), &FROM_MARKETPLACES), [Ok(()), Ok(())]);
    let (copy, config) = (home.at("kael/plugin-marketplace/plugins/tidy"), home.at(".codex/config.toml"));
    let as_it_was = std::fs::read_to_string(&config).unwrap();
    write(&config, "[");
    assert_eq!(home.delete("tidy", &[Provider::Claude]), [Ok(())]);
    assert!(copy.is_dir(), "Codex can still have it");
    write(&config, &as_it_was);
    assert_eq!(home.delete("tidy", &[Provider::Codex]), [Ok(())]);
    assert!(!copy.exists());
}

#[cfg(unix)]
#[test]
fn what_went_wrong_beside_the_plugin_itself_is_said() {
    in_a_home("edges::says_what_went_wrong");
}

#[test]
#[ignore = "run by what_went_wrong_beside_the_plugin_itself_is_said"]
fn says_what_went_wrong() {
    let home = Home::here();
    assert_eq!(home.add(&home.read("~/shop", "demo"), &FROM_MARKETPLACES), [Ok(()), Ok(())]);
    let approved = home.at("kael/plugins-approved");
    std::fs::remove_file(&approved).unwrap();
    std::fs::create_dir(&approved).unwrap();
    for said in home.delete("demo", &FROM_MARKETPLACES) {
        let said = said.unwrap_err();
        assert!(said.starts_with("it is deleted, but your yes to it couldn't be taken back: ") && said.contains("plugins-approved"), "{said}");
    }
    std::fs::remove_dir(&approved).unwrap();
    write(&home.at("mine/tidy/.claude-plugin/plugin.json"), r#"{"name":"tidy"}"#);
    let list = home.at("kael/plugin-marketplace/.claude-plugin/marketplace.json");
    for broken in ["{", "[]"] {
        write(&list, broken);
        let said = home.add(&home.read("~/mine/tidy", "tidy"), &[Provider::Codex])[0].clone().unwrap_err();
        assert!(said.starts_with(&format!("Kael can't read {} (", list.display())) && said.ends_with("Fix that file, then try again"), "{said}");
        assert_eq!(std::fs::read_to_string(&list).unwrap(), broken);
    }
}

#[cfg(unix)]
#[test]
fn what_is_a_link_is_not_read_for_codex() {
    in_a_home("edges::reads_links");
}

#[cfg(unix)]
#[test]
#[ignore = "run by what_is_a_link_is_not_read_for_codex"]
fn reads_links() {
    let home = Home::here();
    let at = |path: &str| home.at("mine/linked").join(path);
    write(&at(".claude-plugin/plugin.json"), r#"{"name":"linked"}"#);
    write(&at("conf/servers.json"), r#"{"mcpServers":{"srv":{"command":"srv"}}}"#);
    write(&at("conf/hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"say hi"}]}]}}"#);
    write(&at("conf/skill/SKILL.md"), "Linked");
    write(&at("skills/plain/SKILL.md"), "Plain");
    write(&at("skills/a/b/c/d/e/deeper/SKILL.md"), "Deeper");
    std::fs::create_dir_all(at("hooks")).unwrap();
    for (to, link) in [("conf/servers.json", ".mcp.json"), ("../conf/hooks.json", "hooks/hooks.json"), ("../conf/skill", "skills/linked")] {
        std::os::unix::fs::symlink(to, at(link)).unwrap();
    }
    let linked = home.read("~/mine/linked", "linked");
    let of = |provider: Provider| linked.of(provider).unwrap();
    let parts = |provider: Provider| (of(provider).files.parts.servers.len(), of(provider).files.parts.hooks.len(), of(provider).files.parts.skills.clone());
    assert_eq!(parts(Provider::Codex), (0, 0, vec!["deeper".into(), "plain".into()]));
    assert_eq!(of(Provider::Codex).without, ["what is a link"]);
    assert_eq!(parts(Provider::Claude), (1, 1, vec!["linked".into(), "plain".into()]));
    assert_eq!(home.add(&linked, &FROM_MARKETPLACES), [Ok(()), Ok(())]);
    assert_eq!(home.held("linked", Provider::Codex).files.unwrap().parts.servers, []);
}
