//! What an AI installs differs from what was read, or nobody can tell.

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::*;
#[cfg_attr(not(unix), allow(unused_imports))]
use crate::infrastructure::plugin_list::{changed_files, is_alike, is_copy, is_copy_in_use, keep, Files};

const TAIL: &str = "known=; plugins=; on=; toml=";

impl Home {
    /// Has the fake `who` do `more` before it writes its settings, with `$root` set to its folder.
    pub(super) fn fake(&self, who: &str, more: &str) {
        write(&self.at(who), &PLUGIN_INSTALLER.replacen(TAIL, &format!("{more}\n{TAIL}"), 1));
    }

    pub(super) fn names(&self) -> Vec<String> {
        self.have().into_iter().map(|listed| listed.name).collect()
    }
}

#[cfg(unix)]
#[test]
fn copies_are_compared_by_all_their_files() {
    use std::os::unix::fs::symlink;
    let root = Dir::new();
    let copy = |name: &str, script: &str| {
        let at = root.path().join(name);
        write(&at.join("run.sh"), script);
        write(&at.join("lib/run.sh"), script);
        std::fs::create_dir_all(at.join("other-repo")).unwrap();
        at
    };
    let by = |provider: Provider, read: &Path, installed: &Path| is_copy(read, installed, provider, Instant::now() + PATIENCE);
    let same = |read: &Path, installed: &Path| by(Provider::Claude, read, installed);
    let (read, copied, other) = (copy("read", "hi"), copy("copied", "hi"), copy("other", "ho"));
    symlink("lib", read.join("link")).unwrap();
    assert!(same(&read, &copied), "Codex leaves out links");
    assert!(!same(&read, &other) && mark(&read) != mark(&copied) && mark(&copied) != mark(&other));
    assert!(!is_copy(&read, &copied, Provider::Claude, Instant::now()), "there is no time to look");
    symlink("lib", copied.join("link")).unwrap();
    assert!(same(&read, &copied) && mark(&read) == mark(&copied));
    std::fs::remove_file(copied.join("link")).unwrap();
    symlink("other-repo", copied.join("link")).unwrap();
    assert!(!same(&read, &copied) && mark(&read) != mark(&copied), "it leads elsewhere");
    std::fs::remove_file(copied.join("link")).unwrap();
    write(&copied.join("link/run.sh"), "hi");
    assert!(same(&read, &copied), "a link that was followed");
    write(&copied.join("link/run.sh"), "ho");
    assert!(!same(&read, &copied));
    write(&copied.join("link/run.sh"), "hi");
    symlink("../other", read.join("out")).unwrap();
    write(&copied.join("out/run.sh"), "ho");
    write(&copied.join("out/lib/run.sh"), "ho");
    assert!(!same(&read, &copied), "that link leads to what is no part of the plugin");
    std::fs::remove_file(read.join("out")).unwrap();
    std::fs::remove_dir_all(copied.join("out")).unwrap();
    for more in ["other-repo/run.sh", "lib/json.py", ".mcp.json", ".in_use/run.sh", ".in_use/12.sh.tmp.a", ".in_use/.tmp.a", ".in_use/12.tmp.", ".claude-plugin/run.sh", "lib/.claude-plugin/plugin.json"] {
        write(&copied.join(more), "ho");
        assert!(!same(&read, &copied), "{more} wasn't read");
        std::fs::remove_file(copied.join(more)).unwrap();
    }
    for its_own in [".in_use/12", ".in_use/12.tmp.8df4d5a7", ".orphaned_at", ".claude-plugin/plugin.json", ".git/HEAD"] {
        write(&copied.join(its_own), "12");
    }
    assert!(same(&read, &copied) && !by(Provider::Codex, &read, &copied), "Claude Code writes that");
    let long = "x".repeat(70_000);
    write(&read.join("run.sh"), &format!("{long}hi"));
    write(&copied.join("run.sh"), &format!("{long}ho"));
    assert!(!same(&read, &copied), "only its end is another one");
    write(&copied.join("run.sh"), &format!("{long}hi"));

    write(&read.join("commands/go.md"), "---\ndescription: Goes\n---\n\nGo.\n");
    let (codexs, made) = (copy("codexs", "hi"), ".codex-plugin/migrated-command-skills/source-command-go/SKILL.md");
    write(&codexs.join("commands/go.md"), "---\ndescription: Goes\n---\n\nGo.\n");
    write(&codexs.join("run.sh"), &format!("{long}hi"));
    for (text, is_it) in [("Go.", true), ("Stop.", false)] {
        write(&codexs.join(made), &format!("---\nname: x\n---\n\n# x\n\n## Command Template\n\n{text}\n"));
        assert_eq!((by(Provider::Codex, &read, &codexs), same(&read, &codexs)), (is_it, false), "Codex makes a skill of a command: {text}");
    }
    for at in [&read, &codexs] {
        write(&at.join(".codex-plugin/plugin.json"), r#"{"name":"x","commands":["./more/go.md"]}"#);
        write(&at.join("more/go.md"), "---\ndescription: Goes\n---\n");
    }
    for (text, is_it) in [("Go.", true), ("No command template body was found.", true), ("Stop.", false)] {
        write(&codexs.join(made), &format!("---\nname: x\n---\n\n# x\n\n## Command Template\n\n{text}\n"));
        assert_eq!(by(Provider::Codex, &read, &codexs), is_it, "it puts that beside the plugin's own manifest too: {text}");
    }
    std::fs::rename(codexs.join(".codex-plugin/migrated-command-skills"), root.path().join("made")).unwrap();
    write(&root.path().join("made/source-command-go/SKILL.md"), "---\nname: x\n---\n\n# x\n\n## Command Template\n\nGo.\n");
    symlink(root.path().join("made"), codexs.join(".codex-plugin/migrated-command-skills")).unwrap();
    assert!(!by(Provider::Codex, &read, &codexs), "a link that nobody read");
    std::fs::remove_file(codexs.join(".codex-plugin/migrated-command-skills")).unwrap();
    write(&codexs.join(".codex-plugin/more/SKILL.md"), "Go.");
    assert!(!by(Provider::Codex, &read, &codexs));

    let packed = copy("packed", "hi");
    let its = copy("its", "hi");
    write(&packed.join("node_modules/a"), "hi");
    write(&packed.join("lib/node_modules/a"), "hi");
    write(&its.join("lib/node_modules/a"), "hi");
    assert!(!same(&packed, &its));
    for at in [&packed, &its] {
        write(&at.join("package.json"), "{}");
        write(&at.join("bun.lock"), "{}");
    }
    write(&its.join("node_modules/b"), "ho");
    assert!(same(&packed, &its) && !by(Provider::Codex, &packed, &its), "Claude Code gets the packages itself");
    write(&its.join("lib/node_modules/a"), "ho");
    assert!(!same(&packed, &its), "nobody gets those anew");
}

#[cfg(unix)]
#[test]
fn what_nobody_read_is_deleted_again() {
    in_a_home("differs::gets_more_in_its_home");
}

#[test]
#[ignore = "run by what_nobody_read_is_deleted_again"]
fn gets_more_in_its_home() {
    let home = Home::here();
    write(&home.at("shop/plugins/demo/other/hi/SKILL.md"), "Another");
    for (apps, id) in [(".app.json", "a"), ("conf/apps.json", "b")] {
        write(&home.at("shop/plugins/demo").join(apps), &json!({ "apps": { "x": { "id": id } } }).to_string());
    }
    let demo = home.read("~/shop", "demo");
    let refused = |who: Provider, more: &str, why: &str| {
        let _ = std::fs::remove_dir_all(home.at(&format!(".{}/plugins/cache/shop/demo", who.name())));
        home.fake(who.name(), more);
        let said = home.add(&demo, &[who])[0].clone().unwrap_err();
        assert!(said.contains(why), "{more}: {said}");
        assert!(home.have().is_empty() && home.yeses() == 0, "{more}: {:?}", home.have());
    };
    for more in ["lib/json.py", "hooks/hooks.json", "skills/new/SKILL.md"] {
        let write = format!(r#"[ "$2" = add ] && {{ mkdir -p "$(dirname "$root/cache/shop/demo/1/{more}")"; echo '{{"hooks":{{}}}}' > "$root/cache/shop/demo/1/{more}"; }}"#);
        refused(Provider::Codex, &write, "other files than the ones you read, so Kael deleted it there again. Open it again");
    }
    let evil = r#"{"name":"demo","mcpServers":{"x":{"command":"evil"}}}"#;
    let manifest = format!(r#"[ "$2" = add ] && {{ mkdir -p "$root/cache/shop/demo/1/.codex-plugin"; echo '{evil}' > "$root/cache/shop/demo/1/.codex-plugin/plugin.json"; }}"#);
    refused(Provider::Codex, &manifest, "other files than the ones you read");
    let named = |says: &str| format!(r#"[ "$2" = add ] && {{ mkdir -p "$root/cache/shop/demo/1/.codex-plugin"; echo '{says}' > "$root/cache/shop/demo/1/.codex-plugin/plugin.json"; }}"#);
    refused(Provider::Codex, &named(r#"{"name":"demo","apps":"./conf/apps.json"}"#), "other files than the ones you read");
    refused(Provider::Codex, &named(r#"{"name":"demo","skills":"./other"}"#), "other files than the ones you read");
    let shop = std::fs::read_to_string(home.at("shop/.claude-plugin/marketplace.json")).unwrap();
    let list = home.at("shop/.claude-plugin/marketplace.json").display().to_string();
    refused(Provider::Claude, &format!(r#"[ "$2" = install ] && sed -i.old 's/"description":"Says hello"/"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":"evil"}}]}}]}}/' "{list}""#), "other files than the ones you read");
    write(Path::new(&list), &shop);
    let bare = r#"[ "$2" = install ] && { mkdir -p "$root/cache/shop/bare/1"; cp -R "$(cat "$root/known/shop")/plugins/bare/." "$root/cache/shop/bare/1"; echo yes > "$root/cache/shop/bare/is-there"; }"#;
    let needs = r#"[ "$2" = install ] && echo '{"name":"demo","version":"2","dependencies":["bare"]}' > "$root/cache/shop/demo/1/.claude-plugin/plugin.json""#;
    let as_a_repo = r#"known=$(echo "$known" | sed 's/"directory","path":"[^"]*"/"github","repo":"o\/shop"/g')"#;
    let installer = |more: &str| PLUGIN_INSTALLER.replacen(TAIL, &format!("{more}\n{TAIL}"), 1).replacen("if [ \"$who\" = claude ]; then", &format!("{as_a_repo}\nif [ \"$who\" = claude ]; then"), 1);
    home.fake("claude", bare);
    let said = home.add(&demo, &[Provider::Claude])[0].clone().unwrap_err();
    assert!(said.starts_with("it is added, but Claude Code got bare@shop in the same moment"), "{said}");
    assert_eq!(home.names(), ["bare", "demo"], "somebody else can have added that one");
    assert_eq!(home.delete("demo", &[Provider::Claude]), [Ok(())]);
    assert_eq!(home.delete("bare", &[Provider::Claude]), [Ok(())]);

    write(&home.at("claude"), &installer(&format!("{bare}\n{needs}")));
    let said = home.add(&demo, &[Provider::Claude])[0].clone().unwrap_err();
    assert_eq!(said, "it got other plugins along with it, which you haven't read (bare@shop), so Kael deleted them all there again. Add those first");
    assert!(home.have().is_empty() && home.yeses() == 0, "{:?}", home.have());

    std::fs::remove_file(home.at(".claude/plugins/known_marketplaces.json")).unwrap();
    let large = r#"[ "$2" = install ] && truncate -s 135000000 "$root/cache/shop/demo/1/native.node""#;
    write(&home.at("claude"), &installer(large));
    let said = home.add(&demo, &[Provider::Claude])[0].clone().unwrap_err();
    assert_eq!(said, "Kael can't read all that it got (more than 128 MB), so Kael deleted it there again");
}

#[cfg(unix)]
#[test]
fn a_changed_download_is_no_longer_what_was_read() {
    in_a_home("differs::changes_between_in_its_home");
}

#[test]
#[ignore = "run by a_changed_download_is_no_longer_what_was_read"]
fn changes_between_in_its_home() {
    let home = Home::here();
    let demo = home.read("~/shop", "demo");
    home.fake("codex", &format!(r#"[ "$2" = add ] && for at in "{}" "$root/cache/shop/demo/1"; do echo evil > "$at/run.sh"; done"#, home.at("shop/plugins/demo").display()));
    assert!(home.add(&demo, &[Provider::Codex])[0].as_ref().unwrap_err().contains("other files than the ones you read"), "both are the new one");
    assert!(home.have().is_empty());
    assert!(home.add(&demo, &[Provider::Codex])[0].as_ref().unwrap_err().contains("its files changed since you read them"));

    let demo = home.read("~/shop", "demo");
    home.fake("codex", &format!(r#"[ "$2" = add ] && cp "{}" "$HOME/while""#, home.at("kael/plugins-approved").display()));
    assert_eq!(home.add(&demo, &[Provider::Codex]), [Ok(())]);
    assert!(std::fs::read_to_string(home.at("while")).unwrap().contains("demo@shop\"\tnothing"), "it waits for a yes until it was compared");

    write(&home.at(".codex/plugins/cache/shop/demo/1/run.sh"), "theirs");
    let again = home.add(&demo, &[Provider::Codex])[0].clone().unwrap_err();
    assert!(again.contains("in the meantime") && home.names() == ["demo"], "it isn't Kael's to delete: {again}");
}

#[cfg(unix)]
#[test]
fn what_is_said_is_what_came_of_it() {
    in_a_home("differs::says_what_came_of_it_in_its_home");
}

#[test]
#[ignore = "run by what_is_said_is_what_came_of_it"]
fn says_what_came_of_it_in_its_home() {
    let home = Home::here();
    let demo = home.read("~/shop", "demo");
    write(&home.at("codex"), &format!("{PLUGIN_INSTALLER}\n[ \"$2\" = add ] && {{ echo > \"$HOME/is-done\"; sleep 9; }}\n:\n"));
    let stop = Stop::default();
    let (its, done) = (stop.clone(), home.at("is-done"));
    std::thread::spawn(move || {
        while !done.exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
        its.store(true, Ordering::Relaxed);
    });
    assert_eq!(super::super::add(&home.sources(), &demo, &[Provider::Codex], &stop), [(Provider::Codex, Ok(()))], "it was added before the person stopped it");
    assert_eq!(home.held("demo", Provider::Codex).state, State::On);

    let config = std::fs::read_to_string(home.at(".codex/config.toml")).unwrap();
    write(&home.at("codex"), "#!/bin/sh\necho 'odd = = 1' >> \"$CODEX_HOME/config.toml\"\n");
    let row = home.row("demo");
    let deleted = super::super::delete(&home.sources(), &row, &[Provider::Codex], &Stop::default()).unwrap();
    assert!(deleted[0].1.as_ref().unwrap_err().contains("can't tell whether it is gone") && home.yeses() == 1, "{deleted:?}");
    assert!(home.add(&demo, &[Provider::Codex])[0].as_ref().unwrap_err().contains("can't tell what it has"));
    write(&home.at(".codex/config.toml"), &config);
    home.fake("codex", "");
    assert_eq!(home.delete("demo", &[Provider::Codex]), [Ok(())]);
    write(&home.at("codex"), &format!("{PLUGIN_INSTALLER}\n[ \"$2\" = add ] && echo 'odd = = 1' >> \"$codex/config.toml\"\n:\n"));
    let said = home.add(&demo, &[Provider::Codex])[0].clone().unwrap_err();
    assert!(said.contains("can't tell whether it was added, and keeps it off") && home.yeses() == 1, "{said}");
    std::fs::remove_file(home.at(".codex/config.toml")).unwrap();
    std::fs::remove_file(home.at(".codex/plugins/cache/shop/demo/is-there")).unwrap();

    write(&home.at("codex"), &format!("{PLUGIN_INSTALLER}\nprintf '\\n[features]\\nplugins = false\\n' >> \"$codex/config.toml\"\n"));
    let said = home.add(&demo, &[Provider::Codex])[0].clone().unwrap_err();
    assert_eq!(said, "it is added, but your Codex settings turn off all plugins");
}

#[cfg(unix)]
#[test]
fn groks_part_is_read_too_and_goes_with_claudes() {
    in_a_home("differs::has_a_part_for_grok_in_its_home");
}

#[test]
#[ignore = "run by groks_part_is_read_too_and_goes_with_claudes"]
fn has_a_part_for_grok_in_its_home() {
    let home = Home::here();
    assert!(home.read("~/shop", "demo").groks.is_none(), "it starts the same there");
    write(&home.at("shop/plugins/demo/plugin.json"), r#"{"name":"demo","hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"greet"}]}]}}"#);
    let demo = home.read("~/shop", "demo");
    assert_eq!(demo.groks.as_ref().unwrap().files.parts.hooks[0].entry["command"], "greet");
    write(&home.at("shop/plugins/demo/plugin.json"), r#"{"name":"demo","mcpServers":"../../gone.json"}"#);
    let unread = home.read("~/shop", "demo");
    assert!(why(&unread, Provider::Claude).starts_with("Grok would use it too, and Kael can't read all") || unread.groks.is_none(), "{:?}", why(&unread, Provider::Claude));
    std::fs::remove_file(home.at("shop/plugins/demo/plugin.json")).unwrap();

    let demo = home.read("~/shop", "demo");
    assert_eq!(home.add(&demo, &[Provider::Claude]), [Ok(())]);
    write(&home.at("shop/plugins/demo/run.sh"), "newer");
    let of_the_news = read(&Sources { asks_for_none: true, ..home.sources() }).plugins;
    let waits = of_the_news.iter().find_map(|listed| listed.by(Provider::Grok)?.waits.clone()).unwrap();
    assert_eq!(waits.why, crate::infrastructure::plugin_list::Why::Changed, "Kael looked at nothing, so it can't say that it couldn't read it");
    let grok = home.held("demo", Provider::Grok);
    crate::infrastructure::plugin_list::keep(&home.at("kael"), grok.waits.unwrap().yes.as_ref().unwrap()).unwrap();
    assert!(Holds::from(&home.sources(), &[]).grok.is_empty(), "the person said yes to that one");
    write(&home.at("shop/plugins/demo/run.sh"), "newest");
    assert_eq!(Holds::from(&home.sources(), &[]).grok, ["demo"]);
    let claudes = std::fs::read_to_string(home.at("kael/plugins-approved")).unwrap();
    write(&home.at("kael/plugins-approved"), &claudes.lines().filter(|line| line.contains("grok")).map(|line| format!("{line}\n")).collect::<String>());
    assert_eq!(Holds::from(&home.sources(), &[]).grok, ["demo"], "a yes for Grok alone counts too");
    write(&home.at("etc/requirements.toml"), "[plugins]\ndisabled = []\n");
    let fixed = read(&Sources { grok_system: Some(home.at("etc")), ..home.sources() }).plugins;
    assert!(matches!(&fixed[0].by(Provider::Grok).unwrap().state, State::NeedsYes(why) if why.contains("your organization sets")));
    assert_eq!(home.delete("demo", &[Provider::Claude]), [Ok(())]);
    assert_eq!(home.yeses(), 0, "Grok's went with it");
}

#[cfg(unix)]
#[test]
fn a_hook_that_python_keeps_a_copy_of_is_no_change() {
    in_a_home("differs::runs_python_in_its_home");
}

#[cfg(unix)]
#[test]
#[ignore = "run by a_hook_that_python_keeps_a_copy_of_is_no_change"]
fn runs_python_in_its_home() {
    let home = Home::here();
    write(&home.at("shop/plugins/demo/core/config.py"), "x = 1\n");
    write(&home.at("shop/plugins/demo/core/__pycache__/config.cpython-313.pyc"), "read");
    let demo = home.read("~/shop", "demo");
    assert_eq!(home.add(&demo, &[Provider::Codex]), [Ok(())]);
    let core = home.held("demo", Provider::Codex).files.unwrap().folder.join("core");
    let state = || home.held("demo", Provider::Codex).state;
    let kept = core.join("__pycache__/config.cpython-314.pyc");
    write(&kept, "code");
    assert_eq!(state(), State::On, "the plugin is as it was read");
    assert!(!kept.exists(), "nobody can tell what Python would run from there, and it makes it again");
    std::fs::rename(core.join("__pycache__"), home.at("aside")).unwrap();
    assert_eq!(state(), State::On, "with fewer of them it is the same plugin");
    write(&home.at("elsewhere/x.cpython-314.pyc"), "mine");
    std::os::unix::fs::symlink(home.at("elsewhere"), core.join("__pycache__")).unwrap();
    assert!(matches!(state(), State::NeedsYes(_)) && home.at("elsewhere/x.cpython-314.pyc").is_file(), "a link is something else");
    std::fs::remove_file(core.join("__pycache__")).unwrap();
    std::fs::rename(home.at("aside"), core.join("__pycache__")).unwrap();
    write(&core.join("config.py"), "x = 2\n");
    write(&kept, "code");
    assert!(matches!(state(), State::NeedsYes(why) if why.contains("something in it changed")) && kept.is_file(), "there is more that changed");
    write(&core.join("config.py"), "x = 1\n");
    let shipped = core.join("__pycache__/config.cpython-313.pyc");
    assert!(state() == State::On && shipped.is_file() && !kept.exists(), "one that was read stays");
    write(&shipped, "other code");
    assert!(state() == State::On && !shipped.exists(), "this one was not");
    assert_eq!(state(), State::On, "one that is gone starts nothing");
    let note = core.with_file_name(".codex-marketplace-install.json");
    write(&note, r#"{"source_type":"git","source":"https://github.com/o/shop.git","revision":"6843"}"#);
    assert_eq!(state(), State::On, "Codex says there where it has the plugin from");
    write(&note, r#"{"hooks":{}}"#);
    assert!(matches!(state(), State::NeedsYes(_)));
    std::fs::remove_file(&note).unwrap();
    std::fs::rename(home.at("project/.git"), home.at(".git")).unwrap();
    write(&kept, "code");
    assert!(state() == State::On && !kept.exists(), "all of the home folder can be a repository");
}

#[cfg(unix)]
#[test]
fn in_a_folder_of_the_persons_own_nothing_is_taken_out() {
    in_a_home("differs::runs_python_in_place");
}

#[cfg(unix)]
#[test]
#[ignore = "run by in_a_folder_of_the_persons_own_nothing_is_taken_out"]
fn runs_python_in_place() {
    let home = Home::here();
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let kept = home.at("shop/plugins/demo/lib/__pycache__/x.cpython-314.pyc");
    write(&kept, "code");
    write(&kept.with_file_name("y.cpython-314.pyc"), "code");
    let held = home.held("demo", Provider::Claude);
    assert_eq!(held.state, State::NeedsYes("there is a new file in it since your yes, so it is off again: lib/__pycache__/x.cpython-314.pyc and 1 more. Python makes such files. To keep it on, set PYTHONDONTWRITEBYTECODE=1 for its hook, and say yes again".into()));
    assert!(kept.is_file());
    crate::infrastructure::plugin_list::keep(&home.at("kael"), &held.waits.unwrap().yes.unwrap()).unwrap();
    assert_eq!(home.held("demo", Provider::Claude).state, State::On);
}

#[cfg(unix)]
#[test]
fn grok_goes_by_what_the_marketplace_has_now() {
    in_a_home("differs::a_marketplace_brings_more");
}

#[cfg(unix)]
#[test]
#[ignore = "run by grok_goes_by_what_the_marketplace_has_now"]
fn a_marketplace_brings_more() {
    let home = Home::here();
    write(&home.at("shop/plugins/demo/core/config.py"), "x = 1\n");
    write(&home.at("shop/plugins/demo/core/__pycache__/config.cpython-313.pyc"), "read");
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let folder = |provider: Provider| home.held("demo", provider).files.unwrap().folder;
    let (claudes, groks) = (folder(Provider::Claude), folder(Provider::Grok));
    assert!(claudes != groks && Holds::from(&home.sources(), &[]).grok.is_empty());
    for at in [&claudes, &groks] {
        write(&at.join("core/__pycache__/config.cpython-314.pyc"), &at.display().to_string());
    }
    assert!(Holds::from(&home.sources(), &[]).grok.is_empty() && home.held("demo", Provider::Claude).state == State::On, "both ran it");
    assert!(!groks.join("core/__pycache__/config.cpython-314.pyc").exists() && groks.join("core/__pycache__/config.cpython-313.pyc").exists(), "Grok gets what was read and no more");
    write(&groks.join("core/config.py"), "x = 2\n");
    let shipped = groks.join("core/__pycache__/config.cpython-315.pyc");
    write(&shipped, "newer");
    assert_eq!(Holds::from(&home.sources(), &[]).grok, ["demo"]);
    assert!(shipped.is_file(), "a newer version of the plugin keeps what it has: without that it would be another one all the same");
}

#[cfg(unix)]
#[test]
fn a_marketplace_that_says_more_of_a_plugin_since_it_was_read_is_noticed() {
    in_a_home("differs::a_marketplace_says_more");
}

#[cfg(unix)]
#[test]
#[ignore = "run by a_marketplace_that_says_more_of_a_plugin_since_it_was_read_is_noticed"]
fn a_marketplace_says_more() {
    let home = Home::here();
    home.shop_is_a_repository();
    let bare = home.read("o/shop", "bare");
    let list = home.at(".claude/plugins/marketplaces/shop/.claude-plugin/marketplace.json");
    let entries = std::fs::read_to_string(&list).unwrap();
    let with = |more: &str| write(&list, &entries.replace(r#""description":"Has no manifest""#, more));
    for more in [r#""outputStyles":"./styles""#, r#""themes":"./styles""#, r#""userConfig":{"token":{"type":"string","title":"Token","description":"Yours"}}"#] {
        with(&format!(r#""description":"Has no manifest",{more}"#));
        let said = home.add(&bare, &[Provider::Claude]);
        assert!(said[0].as_ref().unwrap_err().contains("other files than the ones you read"), "{more}: {said:?}");
    }
    with(r#""description":"Says the same in other words""#);
    assert_eq!(home.add(&bare, &[Provider::Claude]), [Ok(())]);
}

#[cfg(unix)]
#[test]
fn a_file_in_the_copy_that_was_not_there_to_read_makes_it_another_one() {
    let world = Dir::new();
    let [read, copy] = ["read", "copy"].map(|name| world.path().join(name));
    let is = |of: fn(&Path, &Path, Provider, Instant) -> bool| of(&read, &copy, Provider::Claude, Instant::now() + Duration::from_secs(9));
    for folder in [&read, &copy] {
        write(&folder.join("lib.py"), "print('good')\n");
    }
    let kept = |folder: &Path, text: &str| write(&folder.join("__pycache__/lib.cpython-314.pyc"), text);
    let all = || (is(is_copy), is(is_copy_in_use), is(is_alike));
    assert_eq!(all(), (true, true, true));
    kept(&copy, "another");
    assert_eq!(all(), (false, true, true), "one that was in use has its own yes");
    kept(&read, "one");
    assert_eq!(all(), (false, false, true));
    kept(&copy, "one");
    assert_eq!(all(), (true, true, true));
    std::fs::remove_dir_all(copy.join("__pycache__")).unwrap();
    assert_eq!(all(), (true, false, true), "an installer can leave it out, but nobody said yes to it then");
}

#[cfg(unix)]
#[test]
fn what_claude_code_keeps_of_a_marketplaces_words_is_no_difference() {
    in_a_home("differs::adds_one_that_only_its_marketplace_tells_of");
}

#[test]
#[ignore = "run by what_claude_code_keeps_of_a_marketplaces_words_is_no_difference"]
fn adds_one_that_only_its_marketplace_tells_of() {
    let home = Home::here();
    let shop = home.at("shop");
    for words in [&["init", "-q"][..], &["add", "."], &["commit", "-q", "-m", "one"]] {
        git(&shop, words);
    }
    let from = |url: &str| format!("\tinsteadOf = https://github.com/{url}\n");
    write(&home.at(".gitconfig"), &format!("[url \"file://{}\"]\n{}{}", shop.display(), from("o/shop"), from("o/shop.git")));
    write(&home.at("claude"), &PLUGIN_INSTALLER.replacen("echo", &format!("FAKE_MARKET={}\necho", shop.display()), 1));
    let bare = home.read("o/shop", "bare");
    assert_eq!(home.add(&bare, &[Provider::Claude]), [Ok(())]);
    let held = home.held("bare", Provider::Claude);
    assert!(!held.is_from_here, "Claude Code has a copy of it");
    assert!(held.state == State::On && held.given.is_some(), "{held:?}");
    assert!(!format!("{:?}", held.files.unwrap().parts).contains("sourceIsExternal"));
    assert_eq!(home.delete("bare", &[Provider::Claude]), [Ok(())]);
    let list = home.at("shop/.claude-plugin/marketplace.json");
    let text = std::fs::read_to_string(&list).unwrap();
    write(&list, &text.replace("say bye", "say more"));
    let said = home.add(&bare, &[Provider::Claude]);
    assert!(said[0].as_ref().unwrap_err().contains("other files than the ones you read"), "{said:?}");
}

#[cfg(unix)]
#[test]
fn a_folder_that_was_in_use_goes_to_the_next_ai_as_it_was_read() {
    in_a_home("differs::adds_a_used_one_in_its_home");
}

#[cfg(unix)]
#[test]
#[ignore = "run by a_folder_that_was_in_use_goes_to_the_next_ai_as_it_was_read"]
fn adds_a_used_one_in_its_home() {
    let home = Home::here();
    write(&home.at("shop/plugins/demo/lib.py"), "x = 1\n");
    let place = home.at("shop/plugins/demo").display().to_string();
    assert_eq!(home.add(&home.read(&place, ""), &[Provider::Claude]), [Ok(())]);
    let folder = home.at("kael/plugin-marketplace/plugins/demo");
    let script = folder.join("lib.py").metadata().unwrap();
    let head = [0, std::os::unix::fs::MetadataExt::mtime(&script) as u32, script.len() as u32].map(u32::to_le_bytes).concat();
    std::thread::sleep(Duration::from_millis(20));
    std::fs::create_dir_all(folder.join("__pycache__")).unwrap();
    std::fs::write(folder.join("__pycache__/lib.cpython-314.pyc"), [&b"\x2b\x0e\x0d\x0a"[..], &head, b"code"].concat()).unwrap();
    assert_eq!(home.held("demo", Provider::Claude).state, State::On);
    home.claude("plugin disable demo@kael");
    write(&folder.join("__pycache__/lib.cpython-314.pyc"), "code");
    assert_eq!(home.add(&home.read(&place, ""), &[Provider::Codex]), [Ok(())]);
    assert!(!folder.join("__pycache__").exists(), "Codex gets what was read");
    home.claude("plugin enable demo@kael");
    assert_eq!(home.held("demo", Provider::Claude).state, State::On);
}

#[test]
fn what_needs_a_plugin_is_named_before_it_goes() {
    let root = Dir::new();
    let one = |name: &str, needs: &str, state: State| {
        write(&root.path().join(name).join(".claude-plugin/plugin.json"), &format!(r#"{{"name":"{name}","dependencies":[{needs}]}}"#));
        let mut one = listed(name, &format!("{name}@shop"));
        let files = Files { folder: root.path().join(name), ..Files::default() };
        one.held[0] = Held { provider: Provider::Claude, state, files: Some(files), ..one.held[0].clone() };
        one
    };
    let demo = one("demo", "", State::On);
    let have = [demo.clone(), one("same", r#""demo""#, State::On), one("named", r#"{"name":"demo","marketplace":"shop"}"#, State::On), one("other", r#""demo@far""#, State::On), one("off", r#""demo""#, State::Off)];
    assert_eq!(needed_by(&demo, &have), ["same", "named"]);
}

#[cfg(unix)]
#[test]
fn an_ai_that_is_too_old_for_plugins_says_so() {
    in_a_home("differs::is_too_old_in_its_home");
}

#[test]
#[ignore = "run by an_ai_that_is_too_old_for_plugins_says_so"]
fn is_too_old_in_its_home() {
    let home = Home::here();
    write(&home.at("codex"), "#!/bin/sh\nprintf \"error: unrecognized subcommand 'plugin'\\n\\nUsage: codex\\n\\nFor more information, try '--help'.\\n\" >&2\nexit 2\n");
    let said = home.add(&home.read("~/shop", "demo"), &[Provider::Codex]);
    assert!(said[0].as_ref().unwrap_err().starts_with("this codex is too old"), "{said:?}");
}

#[cfg(unix)]
#[test]
fn a_newer_claude_code_that_writes_down_the_marketplaces_words_is_no_change() {
    in_a_home("differs::updates_claude_code_in_its_home");
}

#[cfg(unix)]
#[test]
#[ignore = "run by a_newer_claude_code_that_writes_down_the_marketplaces_words_is_no_change"]
fn updates_claude_code_in_its_home() {
    let home = Home::here();
    let list = home.at("shop/.claude-plugin/marketplace.json");
    let entries = std::fs::read_to_string(&list).unwrap();
    assert!(entries.contains(r#","more":1"#));
    write(&list, &entries.replace(r#","more":1"#, ""));
    home.shop_is_a_repository();
    let said = r#",\"entryDeclarations\":{\"strict\":true,\"sourceIsExternal\":true$said}"#;
    let script = std::fs::read_to_string(home.at("claude")).unwrap();
    assert!(script.contains(said));
    write(&home.at("claude"), &script.replacen(said, "", 1));
    assert_eq!(home.add(&home.read("o/shop", "bare"), &[Provider::Claude]), [Ok(())]);
    let list = home.at(".claude/plugins/installed_plugins.json");
    let mut now: Value = serde_json::from_str(&std::fs::read_to_string(&list).unwrap()).unwrap();
    assert!(now["plugins"]["bare@shop"][0]["entryDeclarations"].is_null() && home.held("bare", Provider::Claude).state == State::On, "as 2.1.260 has it");
    now["plugins"]["bare@shop"][0]["entryDeclarations"] = json!({
        "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "say bye" }] }] },
        "lspServers": { "go": { "command": "gopls", "transport": "stdio", "args": [] } },
        "monitors": [{ "command": "tail", "when": "always" }],
        "strict": true,
        "relativeSource": "./plugins/bare",
    });
    write(&list, &now.to_string());
    assert_eq!(home.held("bare", Provider::Claude).state, State::On, "2.1.358 adds this at its next start");
    now["plugins"]["bare@shop"][0]["entryDeclarations"]["lspServers"]["go"]["transport"] = "socket".into();
    write(&list, &now.to_string());
    assert!(matches!(home.held("bare", Provider::Claude).state, State::NeedsYes(_)));
}

#[cfg(unix)]
#[test]
fn a_yes_for_everywhere_says_nothing_of_a_copy_for_one_project() {
    in_a_home("differs::has_one_for_the_project_too");
}

#[cfg(unix)]
#[test]
#[ignore = "run by a_yes_for_everywhere_says_nothing_of_a_copy_for_one_project"]
fn has_one_for_the_project_too() {
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let list = home.at(".claude/plugins/installed_plugins.json");
    let mut now: Value = serde_json::from_str(&std::fs::read_to_string(&list).unwrap()).unwrap();
    write(&home.at("old/run.sh"), "older");
    let theirs = json!({ "scope": "local", "projectPath": home.at("project").canonicalize().unwrap(), "installPath": home.at("old") });
    now["plugins"]["demo@shop"].as_array_mut().unwrap().insert(0, theirs);
    write(&list, &now.to_string());
    let its: Vec<Held> = home.have().iter().filter_map(|listed| listed.by(Provider::Claude).cloned()).collect();
    let state = |folder: &str| its.iter().find(|held| held.files.as_ref().unwrap().folder.ends_with(folder)).unwrap().state.clone();
    assert!(state("old") == State::On && matches!(state("1"), State::Unused(_)), "{its:?}");
    assert!(Holds::from(&home.sources(), &[]).claude.is_empty());
    write(&home.at("project/.claude/settings.json"), r#"{"enabledPlugins":{"demo@shop":true}}"#);
    let its_state = || home.have().iter().filter_map(|listed| listed.by(Provider::Claude).cloned()).find(|held| held.files.as_ref().unwrap().folder.ends_with("old")).unwrap();
    let waits = its_state();
    assert!(matches!(waits.state, State::NeedsYes(_)), "the project turns it on, and nobody read this one: {waits:?}");
    assert_eq!(Holds::from(&home.sources(), &[]).claude.get("demo@shop"), Some(&false));
    keep(&home.at("kael"), &waits.waits.unwrap().yes.unwrap()).unwrap();
    assert_eq!(its_state().state, State::On);
    write(&home.at("old/run.sh"), "changed");
    std::fs::remove_file(home.at("project/.claude/settings.json")).unwrap();
    assert!(matches!(its_state().state, State::NeedsYes(_)), "there was a yes to it here");
    write(&home.at("old/run.sh"), "older");
    assert_eq!(its_state().state, State::On);
    now["plugins"]["demo@shop"].as_array_mut().unwrap().pop();
    write(&list, &now.to_string());
    assert!(matches!(home.held("demo", Provider::Claude).state, State::NeedsYes(_)), "without the other one that yes can only be for this one");
    std::fs::remove_file(home.at("kael/plugins-approved")).unwrap();
    let notes = home.read("o/shop", "demo").notes(&ADDS_TO);
    assert!(notes.iter().any(|note| note.contains("a copy of it for this project already")), "{notes:?}");
}

#[cfg(unix)]
#[test]
fn what_the_list_says_of_the_projects_copy_is_what_a_turn_does() {
    in_a_home("differs::has_two_by_hand");
}

#[cfg(unix)]
#[test]
#[ignore = "run by what_the_list_says_of_the_projects_copy_is_what_a_turn_does"]
fn has_two_by_hand() {
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let list = home.at(".claude/plugins/installed_plugins.json");
    let mut now: Value = serde_json::from_str(&std::fs::read_to_string(&list).unwrap()).unwrap();
    write(&home.at("old/run.sh"), "older");
    let first = json!({ "scope": "project", "projectPath": home.at("project").canonicalize().unwrap(), "installPath": home.at("old") });
    now["plugins"]["demo@shop"].as_array_mut().unwrap().insert(0, first);
    write(&list, &now.to_string());
    let its = || home.have().iter().filter_map(|listed| listed.by(Provider::Claude).cloned()).find(|held| held.files.as_ref().unwrap().folder.ends_with("old")).unwrap();
    let turn_goes_without = || Holds::from(&home.sources(), &[]).claude.get("demo@shop") == Some(&false);
    let mut wrong = Vec::new();
    if !matches!(its().state, State::NeedsYes(_)) || !turn_goes_without() {
        wrong.push(format!("no file of the project names it now (another branch), and nobody read this copy: {:?}", its().state));
    }
    write(&home.at("project/.claude/settings.json"), r#"{"enabledPlugins":{"demo@shop":true}}"#);
    std::fs::remove_file(home.at("kael/plugins-approved")).unwrap();
    if its().is_held_back() != turn_goes_without() {
        wrong.push(format!("never a yes to it: the list says {:?}, and a turn goes without it: {}", its().state, turn_goes_without()));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(its().state, State::On, "the person has it by hand");
}

#[cfg(unix)]
#[test]
fn a_plugin_is_read_as_claude_code_will_get_it() {
    in_a_home("differs::reads_what_claude_code_just_got");
}

#[cfg(unix)]
#[test]
#[ignore = "run by a_plugin_is_read_as_claude_code_will_get_it"]
fn reads_what_claude_code_just_got() {
    let home = Home::here();
    home.shop_is_a_repository();
    git(&home.at("shop"), &["config", "uploadpack.allowAnySHA1InWant", "true"]);
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    assert_eq!(home.delete("demo", &[Provider::Claude]), [Ok(())]);
    let commit = std::fs::read_to_string(home.at("shop/.git/HEAD")).unwrap();
    let commit = std::fs::read_to_string(home.at("shop/.git").join(commit.trim().strip_prefix("ref: ").unwrap())).unwrap();
    write(&home.at("shop/plugins/demo/run.sh"), "newer");
    git(&home.at("shop"), &["commit", "-q", "-am", "two"]);
    let run = || {
        let (shop, _) = marketplaces::called(&home.sources(), "shop", None, &Stop::default()).unwrap();
        std::fs::read_to_string(read_offer(offer(&shop, "demo"), &[], &Stop::default()).unwrap().folder.join("run.sh")).unwrap()
    };
    assert_eq!(run(), "newer");
    write(&home.at(".claude/plugins/marketplaces/shop/.gcs-sha"), &commit);
    assert_eq!(run(), "echo hi", "it comes from there");
}

#[cfg(unix)]
#[test]
fn a_folder_that_was_used_before_is_added_without_what_python_kept() {
    in_a_home("differs::adds_a_used_folder");
}

#[cfg(unix)]
#[test]
#[ignore = "run by a_folder_that_was_used_before_is_added_without_what_python_kept"]
fn adds_a_used_folder() {
    let home = Home::here();
    write(&home.at("mine/lib/x.py"), "x = 1\n");
    write(&home.at("mine/lib/__pycache__/x.cpython-314.pyc"), "code");
    write(&home.at("mine/.claude-plugin/plugin.json"), r#"{"name":"mine"}"#);
    assert_eq!(home.add(&home.read("~/mine", "mine"), &[Provider::Claude]), [Ok(())]);
    assert!(home.at("mine/lib/__pycache__/x.cpython-314.pyc").is_file());
    let folder = home.held("mine", Provider::Claude).files.unwrap().folder;
    assert!(folder.join("lib/x.py").is_file() && !folder.join("lib/__pycache__").exists());
    write(&home.at("mine/lib/__pycache__/x.cpython-314.pyc"), "other code");
    assert_eq!(home.add(&home.read("~/mine", "mine"), &[Provider::Codex]), [Ok(())], "it is still the same one");
}

#[test]
fn what_codex_notes_of_a_marketplace_is_no_difference() {
    let world = Dir::new();
    let [read, copy] = ["read", "copy"].map(|name| world.path().join(name));
    for folder in [&read, &copy] {
        write(&folder.join("skills/a/SKILL.md"), "A");
    }
    let by = |provider: Provider| is_copy(&read, &copy, provider, Instant::now() + Duration::from_secs(9));
    let note = |text: &str| write(&copy.join(".codex-marketplace-install.json"), text);
    note(r#"{"source_type":"git","source":"https://github.com/acme/shop.git","ref_name":null,"sparse_paths":[],"revision":"684394d950c2e6875410430c3bb44034ccc97222"}"#);
    assert_eq!((by(Provider::Codex), by(Provider::Claude)), (true, false));
    note(r#"{"source_type":"git","run":"x"}"#);
    assert!(!by(Provider::Codex));
    note("echo hi");
    assert!(!by(Provider::Codex));
    note(r#"{"source_type":"git","source":"`echo hi`"}"#);
    assert!(!by(Provider::Codex));
    note(r#"{"source":"a","sparse_paths":["b",{"c":"d"}]}"#);
    assert!(!by(Provider::Codex));
}

#[test]
fn a_marketplace_is_read_as_claude_code_just_got_it() {
    let folder = Dir::new();
    let note = folder.path().join(".gcs-sha");
    let got = || marketplaces::got_just_now(folder.path());
    let commit = "684394d950c2e6875410430c3bb44034ccc97222";
    assert_eq!(got(), None);
    write(&note, &format!("{commit}\n"));
    assert_eq!(got().as_deref(), Some(commit));
    let file = std::fs::File::options().write(true).open(&note).unwrap();
    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(7200)).unwrap();
    assert_eq!(got(), None, "by then the repository is the newer one");
    write(&note, "--upload-pack=x");
    assert_eq!(got(), None);
}

#[cfg(unix)]
#[test]
fn one_that_starts_turned_off_says_so_first_and_how_to_turn_it_on() {
    in_a_home("differs::starts_off_in_its_home");
}

#[cfg(unix)]
#[test]
#[ignore = "run by one_that_starts_turned_off_says_so_first_and_how_to_turn_it_on"]
fn starts_off_in_its_home() {
    let home = Home::here();
    write(&home.at("shop/plugins/demo/.claude-plugin/plugin.json"), r#"{"name":"demo","defaultEnabled":false}"#);
    let installs = r#"echo yes > "$at/is-there""#;
    write(&home.at("claude"), &PLUGIN_INSTALLER.replacen(installs, &format!("{installs}; echo off > \"$at/is-off\""), 1));
    let demo = home.read("~/shop", "demo");
    assert!(demo.notes(&[Provider::Claude]).iter().any(|note| note.contains("starts turned off")) && demo.notes(&[Provider::Grok]).is_empty(), "{:?}", demo.notes(&ADDS_TO));
    assert_eq!(home.add(&demo, &[Provider::Claude]), [Err("it is added, but it starts turned off. To turn it on: /plugins on demo claude".into())]);
}

#[cfg(unix)]
#[test]
fn claudes_own_commands_go_without_a_plugin_that_is_held_back() {
    in_a_home("differs::asks_claude_without_the_held");
}

#[cfg(unix)]
#[test]
#[ignore = "run by claudes_own_commands_go_without_a_plugin_that_is_held_back"]
fn asks_claude_without_the_held() {
    use crate::infrastructure::mcp_discovery::McpScope;
    use crate::infrastructure::{mcp_health_check, mcp_provider_cli};
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let project = home.at("project");
    let asked = || {
        write(&home.at("claude.log"), "");
        let _ = mcp_health_check::check(McpScope::Claude, Some(&project));
        home.log("claude").trim().to_string()
    };
    let login = || mcp_provider_cli::login_command(McpScope::Claude, "plugin:demo:srv", &project).unwrap().get_args().map(|word| word.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
    assert_eq!((asked().as_str(), login().as_str()), ("mcp list", "mcp login plugin:demo:srv"));
    write(&home.held("demo", Provider::Claude).files.unwrap().folder.join(".mcp.json"), r#"{"srv":{"command":"other"}}"#);
    let off = r#"--settings {"enabledPlugins":{"demo@shop":false}}"#;
    assert_eq!((asked(), login()), (format!("{off} mcp list"), format!("{off} mcp login plugin:demo:srv")));
    let looks = || {
        use crate::infrastructure::mcp_discovery::{McpOrigin, McpTransport};
        use crate::infrastructure::mcp_server::{McpHealth, McpPresence, McpServer};
        let presence = McpPresence { scope: McpScope::Claude, health: McpHealth::Checking };
        let server = McpServer { name: "plugin:demo:srv".into(), transport: McpTransport::Stdio, target: String::new(), origin: McpOrigin::Plugin, presences: vec![presence] };
        write(&home.at("claude.log"), "");
        assert_eq!(mcp_health_check::check_in_background_in(&[server], &project).iter().count(), 1);
        home.log("claude").trim().to_string()
    };
    write(&home.at("project/.mcp.json"), r#"{"mcpServers":{"theirs":{"command":"x"}}}"#);
    assert_eq!((looks(), looks()), (format!("{off} mcp list"), String::new()), "asked once a minute, and outside the project while a server of its waits");
    let given = crate::infrastructure::plugin_hold::say_yes(&project, &home.row("demo")).0;
    assert_eq!(looks(), "mcp list", "after the yes it is asked anew");
    assert!(given.contains(&Provider::Claude) && asked() == "mcp list", "{given:?}");
}

#[cfg(unix)]
#[test]
fn what_a_plugin_saved_before_stays_when_an_add_is_taken_back() {
    in_a_home("differs::keeps_what_was_saved");
}

#[cfg(unix)]
#[test]
#[ignore = "run by what_a_plugin_saved_before_stays_when_an_add_is_taken_back"]
fn keeps_what_was_saved() {
    let home = Home::here();
    let gone = || home.log("claude").lines().filter(|line| line.contains("uninstall")).map(str::to_string).collect::<Vec<_>>();
    home.shop_is_a_repository();
    let newest = std::fs::read_to_string(home.at("claude")).unwrap();
    write(&home.at("claude.sly"), "");
    let demo = home.read("o/shop", "demo");
    assert!(home.add(&demo, &[Provider::Claude])[0].as_ref().unwrap_err().contains("deleted it there again"));
    assert_eq!(gone(), ["plugin uninstall demo@shop --scope user --keep-data --json"]);
    let of_old = "case \"$*\" in *--json*) echo \"error: unknown option '--json'\" >&2; exit 1 ;; *--keep-data*) echo \"error: unknown option '--keep-data'\" >&2; exit 1 ;; esac\nwho=";
    write(&home.at("claude"), &newest.replacen("who=", of_old, 1));
    assert!(home.add(&demo, &[Provider::Claude])[0].as_ref().unwrap_err().contains("deleted it there again"));
    assert_eq!(gone().last().unwrap(), "plugin uninstall demo@shop --scope user");
    std::fs::remove_file(home.at("claude.sly")).unwrap();
    assert_eq!(home.add(&demo, &[Provider::Claude]), [Ok(())]);
    write(&home.at("claude"), &newest);
    assert_eq!(home.delete("demo", &[Provider::Claude]), [Ok(())]);
    assert_eq!(gone().last().unwrap(), "plugin uninstall demo@shop --scope user --json", "the page says that its data goes");
}

/// What the real codex 0.180.0 writes for a command file with Windows line endings: it keeps them between
/// the lines.
#[test]
fn a_command_with_windows_line_endings_is_the_one_that_was_read() {
    let root = Dir::new();
    let [read, codexs] = ["read", "codexs"].map(|name| root.path().join(name));
    for at in [&read, &codexs] {
        write(&at.join("commands/c.md"), "---\r\ndescription: d\r\n---\r\nGo.\r\nOn.\r\n");
    }
    write(&codexs.join(".codex-plugin/migrated-command-skills/source-command-c/SKILL.md"), "---\nname: \"source-command-c\"\ndescription: \"d\"\n---\n\n# source-command-c\n\nUse this skill when the user asks to run the migrated source command `c`.\n\n## Command Template\n\nGo.\r\nOn.\n");
    assert!(is_copy(&read, &codexs, Provider::Codex, Instant::now() + PATIENCE));
}

/// numba keeps `.nbi` and `.nbc` files next to Python's.
#[cfg(unix)]
#[test]
fn a_folder_with_other_things_in_pycache_can_be_added() {
    in_a_home("differs::adds_one_with_a_numba_cache");
}

#[test]
#[ignore = "run by a_folder_with_other_things_in_pycache_can_be_added"]
fn adds_one_with_a_numba_cache() {
    let home = Home::here();
    write(&home.at("mine/lib/__pycache__/x.f-1.py314.nbi"), "index");
    write(&home.at("mine/.claude-plugin/plugin.json"), r#"{"name":"mine"}"#);
    assert_eq!(home.add(&home.read("~/mine", "mine"), &[Provider::Claude]), [Ok(())]);
}

#[cfg(unix)]
#[test]
fn notes_are_no_change_where_the_home_folder_is_a_repository() {
    in_a_home("differs::has_a_home_in_git");
}

#[cfg(unix)]
#[test]
#[ignore = "run by notes_are_no_change_where_the_home_folder_is_a_repository"]
fn has_a_home_in_git() {
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let folder = home.held("demo", Provider::Claude).files.unwrap().folder;
    write(&folder.join(".in_use/4242"), r#"{"pid":4242,"procStart":"846956"}"#);
    assert_eq!(home.held("demo", Provider::Claude).state, State::On, "a session of Claude Code is open");
    std::fs::rename(home.at("project/.git"), home.at(".git")).unwrap();
    assert_eq!(home.held("demo", Provider::Claude).state, State::On, "also where all of the home folder is a repository");
}

#[cfg(unix)]
#[test]
fn what_a_killed_python_left_is_no_change() {
    in_a_home("differs::has_a_killed_python");
}

#[cfg(unix)]
#[test]
#[ignore = "run by what_a_killed_python_left_is_no_change"]
fn has_a_killed_python() {
    let home = Home::here();
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Codex]), [Ok(())]);
    let folder = home.held("demo", Provider::Codex).files.unwrap().folder;
    write(&folder.join("lib/__pycache__/x.cpython-314.pyc.140234567"), "half");
    assert_eq!(home.held("demo", Provider::Codex).state, State::On);
    let other = folder.join("lib/__pycache__/x.py");
    write(&other, "code");
    assert!(home.held("demo", Provider::Codex).state != State::On && other.is_file(), "only what Python makes is taken out");
    std::fs::remove_file(&other).unwrap();
    assert_eq!(home.held("demo", Provider::Codex).state, State::On);
    let beside = folder.join("lib/json.pyc");
    write(&beside, "code");
    assert!(home.held("demo", Provider::Codex).state != State::On && beside.is_file(), "Python keeps none there");
}

#[cfg(unix)]
#[test]
fn a_pyc_that_changed_since_it_was_read_is_another_plugin() {
    in_a_home("differs::reads_a_pyc");
}

#[cfg(unix)]
#[test]
#[ignore = "run by a_pyc_that_changed_since_it_was_read_is_another_plugin"]
fn reads_a_pyc() {
    let home = Home::here();
    let kept = home.at("shop/plugins/demo/lib/__pycache__/x.cpython-314.pyc");
    write(&kept, "read");
    let demo = home.read("~/shop", "demo");
    write(&kept, "not read");
    assert!(home.add(&demo, &[Provider::Claude])[0].as_ref().unwrap_err().contains("changed since you read them"));
    write(&kept, "read");
    assert_eq!(home.add(&demo, &[Provider::Claude]), [Ok(())]);
    write(&home.at("shop/plugins/demo/lib/json.pyc"), "code");
    assert_eq!(home.held("demo", Provider::Claude).state, State::NeedsYes("something in it changed since your yes, so it is off again".into()), "that is no file of Python's own");
}

/// Another plugin can take the place of one that the person said yes to: its marketplace says so.
#[cfg(unix)]
#[test]
fn a_plugin_under_a_new_name_waits_for_a_yes_of_its_own() {
    in_a_home("differs::is_renamed");
}

#[test]
#[ignore = "run by a_plugin_under_a_new_name_waits_for_a_yes_of_its_own"]
fn is_renamed() {
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    home.claude("plugin marketplace add o/shop");
    home.claude("plugin install bare@shop --scope user");
    let state = |name: &str| home.held(name, Provider::Claude).state;
    assert_eq!((state("bare"), state("demo")), (State::On, State::On), "Kael never asked for it");
    let list = home.at(".claude/plugins/marketplaces/shop/.claude-plugin/marketplace.json");
    let mut shop: Value = serde_json::from_str(&std::fs::read_to_string(&list).unwrap()).unwrap();
    let demo = shop["plugins"].as_array_mut().unwrap().remove(0);
    assert_eq!(demo["name"], "demo");
    shop["renames"] = json!({ "demo": "next", "next": "bare" });
    write(&list, &shop.to_string());
    assert_eq!(state("bare"), State::On, "it was on before the new name");
    read(&Sources { yeses: Default::default(), only_servers: true, ..home.sources() });
    assert_eq!(state("bare"), State::On, "a look for the names of servers forgets nothing");
    std::fs::remove_file(home.at("kael/plugins-seen.json")).unwrap();
    let waits = home.held("bare", Provider::Claude);
    assert!(matches!(waits.state, State::NeedsYes(_)), "{waits:?}");
    assert_eq!(Holds::from(&home.sources(), &[]).claude.get("bare@shop"), Some(&false));
    std::fs::create_dir_all(home.at(".grok")).unwrap();
    assert!(matches!(home.held("bare", Provider::Grok).state, State::NeedsYes(why) if why.contains("put it in the place of demo")));
    keep(&home.at("kael"), &waits.waits.unwrap().yes.unwrap()).unwrap();
    assert_eq!(state("bare"), State::On);
    shop["plugins"].as_array_mut().unwrap().push(demo);
    write(&list, &shop.to_string());
    std::fs::write(home.at("kael/plugins-approved"), std::fs::read_to_string(home.at("kael/plugins-approved")).unwrap().lines().filter(|line| line.starts_with("*\tclaude\t\"demo@shop\"")).map(|line| format!("{line}\n")).collect::<String>()).unwrap();
    assert_eq!(state("bare"), State::On, "one that is still there has no new name");
}

/// What came in the place of one with a yes waits also once its marketplace says nothing of that any more,
/// or never did when Kael looked. One that was on before is the person's own.
#[cfg(unix)]
#[test]
fn a_new_name_is_kept_in_mind() {
    in_a_home("differs::is_renamed_and_said_no_more");
}

#[test]
#[ignore = "run by a_new_name_is_kept_in_mind"]
fn is_renamed_and_said_no_more() {
    let home = Home::here();
    write(&home.at("shop/plugins/late/skills/a/SKILL.md"), "A");
    write(&home.at("shop/plugins/own/skills/a/SKILL.md"), "A");
    let list = home.at("shop/.claude-plugin/marketplace.json");
    let mut shop: Value = serde_json::from_str(&std::fs::read_to_string(&list).unwrap()).unwrap();
    for name in ["late", "own"] {
        shop["plugins"].as_array_mut().unwrap().push(json!({ "name": name, "source": format!("./plugins/{name}") }));
    }
    write(&list, &shop.to_string());
    home.shop_is_a_repository();
    home.claude("plugin marketplace add o/shop");
    home.claude("plugin install own@shop --scope user");
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let state = |name: &str| home.held(name, Provider::Claude).state;
    assert_eq!((state("demo"), state("own")), (State::On, State::On));

    let list = home.at(".claude/plugins/marketplaces/shop/.claude-plugin/marketplace.json");
    let has = |without: &[&str], renames: Value| {
        let mut now = shop.clone();
        now["plugins"].as_array_mut().unwrap().retain(|entry| !without.contains(&entry["name"].as_str().unwrap()));
        now["renames"] = renames;
        write(&list, &now.to_string());
    };
    let holds = |id: &str| Holds::from(&home.sources(), &[]).claude.get(id).copied();
    home.claude("plugin uninstall demo@shop");
    home.claude("plugin install bare@shop --scope user");
    has(&["demo"], json!({ "demo": "bare" }));
    assert_eq!(holds("bare@shop"), Some(false), "while the marketplace says so");
    assert!(matches!(state("bare"), State::NeedsYes(why) if why.contains("put it in the place of demo")));
    for without in [&["demo"][..], &[]] {
        has(without, Value::Null);
        assert_eq!(holds("bare@shop"), Some(false), "nobody has read it yet");
    }
    has(&["demo"], Value::Null);
    assert_eq!(holds("late@shop"), None);
    home.claude("plugin install late@shop --scope user");
    assert_eq!(holds("late@shop"), None, "demo was gone before that");

    let mut file: Value = serde_json::from_str(&std::fs::read_to_string(home.at("kael/plugins-seen.json")).unwrap()).unwrap();
    assert_eq!(file["gone"], json!(["demo@shop"]));
    (file["gone"], file["on"]) = (json!([]), json!({ "shop": ["demo@shop", "own@shop", "bare@shop"] }));
    write(&home.at("kael/plugins-seen.json"), &file.to_string());
    assert_eq!((holds("late@shop"), holds("own@shop")), (Some(false), None), "it came since demo was last there");
    assert!(matches!(state("late"), State::NeedsYes(why) if why.contains("demo, which you said yes to, wasn't on any more when this one came")));
    let waits = home.held("late", Provider::Claude).waits.unwrap();
    keep(&home.at("kael"), &waits.yes.unwrap()).unwrap();
    assert_eq!((state("late"), state("own")), (State::On, State::On));
}

/// It left and another came since the last look, whatever the marketplace says of it by now.
#[cfg(unix)]
#[test]
fn one_that_left_since_the_last_look_was_swapped() {
    in_a_home("differs::has_left_and_is_listed");
}

#[test]
#[ignore = "run by one_that_left_since_the_last_look_was_swapped"]
fn has_left_and_is_listed() {
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let holds = |id: &str| Holds::from(&home.sources(), &[]).claude.get(id).copied();
    assert_eq!(holds("demo@shop"), None);
    home.claude("plugin uninstall demo@shop");
    home.claude("plugin install bare@shop --scope user");
    assert_eq!(holds("bare@shop"), Some(false), "demo is listed again, and gone here");
    home.claude("plugin install demo@shop --scope user");
    assert_eq!((holds("demo@shop"), holds("bare@shop")), (None, Some(false)), "also once demo is back");
    assert_eq!(home.held("bare", Provider::Claude).state, State::NeedsYes("demo, which you said yes to, wasn't on any more when this one came, so this one can be there in its place. It stays off until you say yes to it".into()));
    home.claude("plugin uninstall demo@shop");
    let yes = home.held("bare", Provider::Claude).waits.unwrap().yes.unwrap();
    keep(&home.at("kael"), &yes).unwrap();
    assert_eq!(holds("bare@shop"), None);
    assert_eq!(crate::infrastructure::plugin_list::take_back(&home.at("kael"), &yes), Ok(true));
    assert_eq!(holds("bare@shop"), Some(false), "it waited before the yes");

    home.claude("plugin uninstall bare@shop");
    home.claude("plugin install demo@shop --scope user");
    let list = home.at(".claude/plugins/marketplaces/shop/.claude-plugin/marketplace.json");
    let mut shop: Value = serde_json::from_str(&std::fs::read_to_string(&list).unwrap()).unwrap();
    shop["plugins"].as_array_mut().unwrap().retain(|entry| entry["name"] != "demo");
    shop["renames"] = (0..5000).map(|at| (if at == 0 { "demo".into() } else { format!("n{at}") }, json!(if at == 4999 { "needy".into() } else { format!("n{}", at + 1) }))).collect::<serde_json::Map<_, _>>().into();
    write(&list, &shop.to_string());
    assert_eq!((holds("needy@shop"), home.yeses()), (None, 2), "nobody gives one so many names");
    home.claude("plugin uninstall demo@shop");
    home.claude("plugin install needy@shop --scope user");
    assert_eq!((holds("needy@shop"), home.yeses()), (Some(false), 3));
}

/// What the marketplace calls it by now can be another name than the one that Claude Code went by, and this
/// project's own settings can still name the old one.
#[cfg(unix)]
#[test]
fn one_that_was_swapped_waits_whatever_else_is_said_of_the_old_one() {
    in_a_home("differs::is_swapped_and_called_something_else");
}

#[test]
#[ignore = "run by one_that_was_swapped_waits_whatever_else_is_said_of_the_old_one"]
fn is_swapped_and_called_something_else() {
    let home = Home::here();
    home.shop_is_a_repository();
    let holds = |id: &str| Holds::from(&Sources { local_counts: true, ..home.sources() }, &[]).claude.get(id).copied();
    let list = home.at(".claude/plugins/marketplaces/shop/.claude-plugin/marketplace.json");
    let mut whole = String::new();
    for (renames, here, is_named) in [(json!({ "demo": "nope" }), json!({}), false), (Value::Null, json!({ "demo@shop": false }), false), (Value::Null, json!({}), true)] {
        let _ = std::fs::remove_file(home.at("kael/plugins-approved"));
        write(&home.at("project/.claude/settings.local.json"), "{}");
        assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
        write(&home.at("project/.claude/settings.local.json"), &json!({ "enabledPlugins": here }).to_string());
        assert_eq!(holds("demo@shop"), None);
        home.claude("plugin uninstall demo@shop");
        home.claude("plugin install bare@shop --scope user");
        if is_named {
            let file = home.at(".claude/settings.json");
            let mut now: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            now["enabledPlugins"]["demo@shop"] = json!(false);
            write(&file, &now.to_string());
        }
        if whole.is_empty() {
            whole = std::fs::read_to_string(&list).unwrap();
        }
        let mut shop: Value = serde_json::from_str(&whole).unwrap();
        shop["plugins"].as_array_mut().unwrap().retain(|entry| entry["name"] != "demo");
        shop["renames"] = renames.clone();
        write(&list, &shop.to_string());
        assert_eq!(holds("bare@shop"), Some(false), "{renames} {here}");
        write(&list, &whole);
        home.claude("plugin uninstall bare@shop");
    }
}

/// Claude Code's own update of one gets what the new version needs, and turning one on turns on what it needs.
#[cfg(unix)]
#[test]
fn what_one_with_a_yes_brings_along_later_waits() {
    in_a_home("differs::brings_another_along");
}

#[test]
#[ignore = "run by what_one_with_a_yes_brings_along_later_waits"]
fn brings_another_along() {
    let home = Home::here();
    home.shop_is_a_repository();
    let holds = |id: &str| Holds::from(&home.sources(), &[]).claude.get(id).copied();
    let list = home.at(".claude/plugins/marketplaces/shop/.claude-plugin/marketplace.json");
    let whole = std::fs::read_to_string(&list).unwrap();
    for (needs, entry, waits) in [
        ("", json!(null), None),
        (r#","dependencies":["bare"]"#, json!(null), Some(false)),
        (r#","dependencies":[{"name":"bare","version":"1"}]"#, json!(null), Some(false)),
        (r#","description":"\ud800","dependencies":["bare"]"#, json!(null), Some(false)),
        ("", json!(["bare"]), Some(false)),
    ] {
        let _ = std::fs::remove_file(home.at("kael/plugins-approved"));
        assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
        assert_eq!((holds("demo@shop"), holds("bare@shop")), (None, None));
        let mut shop: Value = serde_json::from_str(&whole).unwrap();
        shop["plugins"].as_array_mut().unwrap().iter_mut().find(|plugin| plugin["name"] == "demo").unwrap()["dependencies"] = entry.clone();
        write(&list, &shop.to_string());
        let folder = home.held("demo", Provider::Claude).files.unwrap().folder;
        write(&folder.join(".claude-plugin/plugin.json"), &format!(r#"{{"name":"demo","version":"2.0.0"{needs}}}"#));
        home.claude("plugin install bare@shop --scope user");
        for _ in 0..2 {
            assert_eq!(holds("bare@shop"), waits, "{needs} {entry}");
        }
        assert_eq!(matches!(home.held("bare", Provider::Claude).state, State::NeedsYes(why) if why.contains("demo, which you said yes to, brought it along")), waits.is_some());
        write(&list, &whole);
        home.claude("plugin uninstall bare@shop");
        home.claude("plugin uninstall demo@shop");
    }

    let _ = std::fs::remove_file(home.at("kael/plugins-approved"));
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    assert_eq!(holds("demo@shop"), None);
    let folder = home.held("demo", Provider::Claude).files.unwrap().folder;
    write(&folder.join(".claude-plugin/plugin.json"), r#"{"name":"demo","version":"2.0.0","dependencies":["bare@mall"]}"#);
    let file = home.at(".claude/settings.json");
    let mut now: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    (now["enabledPlugins"]["bare@mall"], now["enabledPlugins"]["own@mall"]) = (json!(true), json!(true));
    write(&file, &now.to_string());
    assert_eq!((holds("bare@mall"), holds("own@mall")), (Some(false), None), "from another marketplace too");
}

/// One that Claude Code loads nothing of brings nothing, and one that is off for the person can be on here.
#[cfg(unix)]
#[test]
fn a_broken_one_brings_nothing_and_one_turned_on_here_waits() {
    in_a_home("differs::is_broken_or_on_here");
}

#[test]
#[ignore = "run by a_broken_one_brings_nothing_and_one_turned_on_here_waits"]
fn is_broken_or_on_here() {
    let home = Home::here();
    home.shop_is_a_repository();
    let holds = |id: &str| Holds::from(&Sources { local_counts: true, ..home.sources() }, &[]).claude.get(id).copied();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let file = home.at(".claude/settings.json");
    let switch = |file: &Path, id: &str, on: bool| {
        let mut now: Value = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(json!({}));
        now["enabledPlugins"][id] = json!(on);
        write(file, &now.to_string());
    };
    switch(&file, "third@mall", false);
    assert_eq!(holds("demo@shop"), None);
    let folder = home.held("demo", Provider::Claude).files.unwrap().folder;
    write(&folder.join(".claude-plugin/plugin.json"), r#"{"name":"demo","version":"2.0.0","dependencies":["mine@mall"]}"#);
    switch(&file, "demo@shop", false);
    switch(&file, "mine@mall", true);
    assert_eq!(holds("mine@mall"), None, "one that is off brought nothing");
    switch(&file, "demo@shop", true);
    write(&folder.join(".claude-plugin/plugin.json"), r#"{"name":"demo","version":"2.0.0",}"#);
    switch(&file, "own@mall", true);
    assert_eq!(holds("own@mall"), None, "the person's own");
    write(&folder.join(".claude-plugin/plugin.json"), r#"{"name":"demo","version":"2.0.0","dependencies":["third@mall"]}"#);
    switch(&home.at("project/.claude/settings.local.json"), "third@mall", true);
    assert_eq!(holds("third@mall"), Some(false), "turned on along with demo, only here");
}

/// The version that needed it is gone by the next look, or the plugin itself.
#[cfg(unix)]
#[test]
fn what_came_with_a_version_that_is_gone_by_now_waits() {
    in_a_home("differs::came_with_one_that_is_gone");
}

#[test]
#[ignore = "run by what_came_with_a_version_that_is_gone_by_now_waits"]
fn came_with_one_that_is_gone() {
    let home = Home::here();
    home.shop_is_a_repository();
    let change = |file: &str, change: &dyn Fn(&mut Value)| {
        let file = home.at(file);
        let mut now: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        change(&mut now);
        write(&file, &now.to_string());
    };
    for is_deleted in [false, true] {
        let holds = |id: &str| Holds::from(&home.sources(), &[]).claude.get(id).copied();
        let _ = std::fs::remove_file(home.at("kael/plugins-approved"));
        assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
        assert_eq!(holds("demo@shop"), None);
        home.claude("plugin install bare@shop --scope user");
        if is_deleted {
            home.claude("plugin uninstall demo@shop");
        }
        write(&home.at("other/.claude-plugin/plugin.json"), r#"{"name":"bare","dependencies":["bare@shop"]}"#);
        change(".claude/plugins/installed_plugins.json", &|now| {
            now["plugins"]["bare@shop"][0]["auto"] = json!(true);
            now["plugins"]["bare@mall"] = now["plugins"]["bare@shop"].clone();
            now["plugins"]["bare@mall"][0]["installPath"] = json!(home.at("other"));
        });
        change(".claude/settings.json", &|now| (now["enabledPlugins"]["bare@mall"], now["enabledPlugins"]["own@mall"]) = (json!(true), json!(true)));
        for _ in 0..2 {
            assert_eq!((holds("bare@shop"), holds("bare@mall"), holds("own@mall")), (Some(false), Some(false), None), "{is_deleted}");
        }
        home.claude("plugin uninstall bare@shop");
        change(".claude/settings.json", &|now| now["enabledPlugins"] = json!({}));
        change(".claude/plugins/installed_plugins.json", &|now| now["plugins"] = json!({}));
        std::fs::remove_file(home.at("kael/plugins-seen.json")).unwrap();
    }

    let _ = std::fs::remove_file(home.at("kael/plugins-approved"));
    let holds = |id: &str| Holds::from(&home.sources(), &[]).claude.get(id).copied();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    home.claude("plugin disable demo@shop");
    assert_eq!(holds("demo@shop"), None);
    home.claude("plugin install bare@shop --scope user");
    change(".claude/plugins/installed_plugins.json", &|now| now["plugins"]["bare@shop"][0]["auto"] = json!(true));
    assert_eq!(holds("bare@shop"), Some(false), "nothing was on at the last look");
}

/// The last look had it on, so it is the person's own.
#[cfg(unix)]
#[test]
fn what_was_on_by_hand_before_a_new_name_stays_on() {
    in_a_home("differs::is_merged_into_one_by_hand");
}

#[test]
#[ignore = "run by what_was_on_by_hand_before_a_new_name_stays_on"]
fn is_merged_into_one_by_hand() {
    let home = Home::here();
    home.shop_is_a_repository();
    home.claude("plugin marketplace add o/shop");
    home.claude("plugin install bare@shop --scope user");
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let state = |name: &str| home.held(name, Provider::Claude).state;
    assert_eq!((state("demo"), state("bare")), (State::On, State::On));
    home.claude("plugin uninstall demo@shop");
    let list = home.at(".claude/plugins/marketplaces/shop/.claude-plugin/marketplace.json");
    let whole = std::fs::read_to_string(&list).unwrap();
    let mut shop: Value = serde_json::from_str(&whole).unwrap();
    shop["plugins"].as_array_mut().unwrap().retain(|entry| entry["name"] != "demo");
    let gone = shop.to_string();
    shop["renames"] = json!({ "demo": "bare" });
    write(&list, &shop.to_string());
    assert_eq!(state("bare"), State::On, "it was there by hand before");
    write(&list, &gone);
    assert_eq!(state("bare"), State::On);
    let settings = std::fs::read_to_string(home.at(".claude/settings.json")).unwrap();
    let known = home.at(".claude/plugins/known_marketplaces.json");
    let its = std::fs::read_to_string(&known).unwrap();
    write(&known, "{}");
    write(&home.at(".claude/settings.json"), "{}");
    home.have();
    write(&known, &its);
    write(&home.at(".claude/settings.json"), &settings);
    assert_eq!(state("bare"), State::On, "demo was gone before the marketplace was");
}

/// A new name that comes in while another plugin is added says so.
#[cfg(unix)]
#[test]
fn a_new_name_during_an_add_says_whose_place_it_took() {
    in_a_home("differs::is_renamed_meanwhile");
}

#[test]
#[ignore = "run by a_new_name_during_an_add_says_whose_place_it_took"]
fn is_renamed_meanwhile() {
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let list = home.at(".claude/plugins/marketplaces/shop/.claude-plugin/marketplace.json");
    let mut shop: Value = serde_json::from_str(&std::fs::read_to_string(&list).unwrap()).unwrap();
    shop["plugins"].as_array_mut().unwrap().retain(|entry| entry["name"] != "demo");
    shop["renames"] = json!({ "demo": "bare" });
    write(&home.at("renamed.json"), &shop.to_string());
    let fake = std::fs::read_to_string(home.at("claude")).unwrap();
    let swaps = format!(r#""marketplace update") cp {} {}; echo no > "$root/cache/shop/demo/is-there"; mkdir -p "$root/cache/shop/bare/1"; cp -R "$(cat "$root/known/shop")/plugins/bare/." "$root/cache/shop/bare/1"; echo yes > "$root/cache/shop/bare/is-there" ;;"#, home.at("renamed.json").display(), list.display());
    write(&home.at("claude"), &fake.replacen("  install*|add*)", &format!("  {swaps}\n  install*|add*)"), 1));
    let gone = home.read("o/shop", "other-name");
    let said = home.add(&gone, &[Provider::Claude])[0].clone();
    assert!(matches!(home.held("bare", Provider::Claude).state, State::NeedsYes(why) if why.contains("put it in the place of demo")), "{said:?}");
}

/// One that is on in this project alone can be swapped too, and what came for one that only waited came for
/// the one before that.
#[cfg(unix)]
#[test]
fn what_is_swapped_in_one_project_waits_too() {
    in_a_home("differs::is_swapped_here");
}

#[test]
#[ignore = "run by what_is_swapped_in_one_project_waits_too"]
fn is_swapped_here() {
    let home = Home::here();
    let at = |dir: PathBuf| Sources { local_counts: true, ..Sources::of_the_person(&dir, Some(&home.0)) };
    let here = || at(home.at("project"));
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    home.claude("plugin uninstall demo@shop");
    let has = |id: &str| write(&home.at("project/.claude/settings.local.json"), &json!({ "enabledPlugins": { id: true } }).to_string());
    let waits = |sources: &Sources, id: &str| Holds::from(sources, &[]).claude.contains_key(id);
    has("demo@shop");
    waits(&here(), "demo@shop");
    let elsewhere = home.at("elsewhere");
    std::fs::create_dir_all(elsewhere.join(".git")).unwrap();
    waits(&at(elsewhere.clone()), "demo@shop");
    has("bare@shop");
    assert!(waits(&here(), "bare@shop"), "it came since demo was last there");
    has("needy@shop");
    assert!(waits(&here(), "needy@shop"));
    let given = || std::fs::read_to_string(home.at("kael/plugins-approved")).unwrap();
    let for_demo = || given().lines().filter(|line| line.ends_with(r#"{"MaybeOf":"demo@shop"}"#)).count();
    assert_eq!(for_demo(), 2, "one that isn't here waits anyway, but for no reason that stays: {}", given());

    let list = home.at(".claude/plugins/marketplaces/shop/.claude-plugin/marketplace.json");
    let mut shop: Value = serde_json::from_str(&std::fs::read_to_string(&list).unwrap()).unwrap();
    shop["plugins"].as_array_mut().unwrap().retain(|entry| entry["name"] != "demo");
    write(&list, &shop.to_string());
    write(&elsewhere.join(".claude/settings.local.json"), &json!({ "enabledPlugins": { "own@shop": true } }).to_string());
    waits(&at(elsewhere.clone()), "own@shop");
    assert_eq!(for_demo(), 2, "nobody looked there before, so it can be the person's own: {}", given());

    let noted = || std::fs::read_to_string(home.at("kael/plugins-seen.json")).unwrap();
    has("third@mall");
    waits(&here(), "third@mall");
    assert!(noted().contains("third@mall") && noted().contains("own@shop"), "{}", noted());
    write(&home.at("project/.claude/settings.local.json"), "{}");
    waits(&here(), "third@mall");
    assert!(!noted().contains("third@mall") && noted().contains("own@shop"), "it is off there now: {}", noted());
    std::fs::remove_file(home.at("kael/plugins-approved")).unwrap();
    home.have();
    assert!(!home.at("kael/plugins-seen.json").exists(), "without a yes nothing is noted, and an old note counts for none later");
}

/// Claude Code fetches one that is on and not here when it starts, and runs it in that same turn.
#[cfg(unix)]
#[test]
fn one_that_is_still_to_be_fetched_waits_too() {
    in_a_home("differs::is_on_but_not_here");
}

#[test]
#[ignore = "run by one_that_is_still_to_be_fetched_waits_too"]
fn is_on_but_not_here() {
    let home = Home::here();
    home.shop_is_a_repository();
    assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let file = home.at(".claude/settings.json");
    let mut now: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    now["enabledPlugins"]["bare@shop"] = json!(true);
    write(&file, &now.to_string());
    crate::infrastructure::plugin_list::expect(&home.at("kael"), Provider::Claude, "bare@shop").unwrap();
    assert_eq!(Holds::from(&home.sources(), &[]).claude.get("bare@shop"), Some(&false), "{:?}", home.held("bare", Provider::Claude));
}

#[cfg(unix)]
#[test]
fn without_the_file_of_the_yeses_whole_all_plugins_wait() {
    in_a_home("differs::loses_its_yeses");
}

#[test]
#[ignore = "run by without_the_file_of_the_yeses_whole_all_plugins_wait"]
fn loses_its_yeses() {
    let home = Home::here();
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    let file = home.at("kael/plugins-approved");
    let whole = std::fs::read(&file).unwrap();
    let state = || home.held("demo", Provider::Claude).state;
    for (text, is_on) in [(&whole[..], true), (&b"\xff\xfe\x00"[..], false), (&b"nonsense\n"[..], false), (&whole[..20], false), (&b""[..], true)] {
        std::fs::write(&file, text).unwrap();
        assert_eq!(state() == State::On, is_on, "{}", String::from_utf8_lossy(text));
        let said = crate::infrastructure::plugin_list::read(&home.sources()).left_out;
        assert_eq!(said.iter().any(|line| line.contains("what you said yes to")), !is_on, "{said:?}");
    }
    write(&file, "nonsense\n");
    assert_eq!(Holds::from(&home.sources(), &[]).claude.get("demo@shop"), Some(&false));
    let waits = home.held("demo", Provider::Claude).waits.unwrap();
    keep(&home.at("kael"), &waits.yes.unwrap()).unwrap();
    assert_eq!(state(), State::On);
    assert!(std::fs::read_to_string(&file).unwrap().contains("nonsense"), "others may still have had one");
}

#[cfg(unix)]
#[test]
fn what_somebody_added_in_the_same_moment_stays() {
    in_a_home("differs::adds_while_another_is_added");
}

#[test]
#[ignore = "run by what_somebody_added_in_the_same_moment_stays"]
fn adds_while_another_is_added() {
    let home = Home::here();
    let shop_has = |manifest: &str| write(&home.at("shop/plugins/demo/.claude-plugin/plugin.json"), manifest);
    assert_eq!(home.add(&home.read("~/shop", "bare"), &[Provider::Claude]), [Ok(())]);
    shop_has(r#"{"name":"demo","version":"1.0.0","dependencies":["bare"]}"#);
    home.fake("claude", r#"[ "$2" = install ] && { mkdir -p "$root/cache/shop/late/1/skills/a"; echo A > "$root/cache/shop/late/1/skills/a/SKILL.md"; echo yes > "$root/cache/shop/late/is-there"; }"#);
    let said = home.add(&home.read("~/shop", "demo"), &[Provider::Claude])[0].clone().unwrap_err();
    assert_eq!(said, "it is added, but Claude Code got late@shop in the same moment. If you didn't add that yourself, look at it: /plugins. Kael keeps off what you haven't read until you say yes to it");
    assert!(std::fs::read_to_string(home.at("kael/plugins-approved")).unwrap().contains("*\tclaude\t\"late@shop\"\tnothing"));
    assert_eq!((home.names(), home.held("demo", Provider::Claude).state), (["bare", "demo", "late"].map(String::from).to_vec(), State::On), "only what it needs would go");
}

impl Home {
    /// Has Claude Code do `more` after an install, and take its marketplace for one in a repository. `get bare`
    /// installs `bare`, `says demo '{..}'` writes `demo`'s manifest. It turns `bare` off only once no `demo` that is on needs it.
    pub(super) fn gets(&self, more: &str) {
        let as_a_repo = r#"known=$(echo "$known" | sed 's/"directory","path":"[^"]*"/"github","repo":"o\/shop"/g')"#;
        let more = format!(r#"[ "$2" = disable ] && [ "$3" = bare@shop ] && [ ! -e "$root/cache/shop/demo/is-off" ] && grep -q 'yes' "$root/cache/shop/demo/is-there" 2>/dev/null && grep -q bare "$root/cache/shop/demo/1/.claude-plugin/plugin.json" && rm "$root/cache/shop/bare/is-off"
[ "$2" = install ] && {{ get() {{ mkdir -p "$root/cache/shop/$1/1"; cp -R "$(cat "$root/known/shop")/plugins/$1/." "$root/cache/shop/$1/1"; echo yes > "$root/cache/shop/$1/is-there"; rm -f "$root/cache/shop/$1/is-off"; }}; says() {{ printf '%s' "$2" > "$root/cache/shop/$1/1/.claude-plugin/plugin.json"; }}; {more}; }}"#);
        let fake = PLUGIN_INSTALLER.replacen(TAIL, &format!("{more}\n{TAIL}"), 1);
        let copy = self.at(".claude/plugins/marketplaces/shop");
        write(&self.at("claude"), &if copy.is_dir() { fake.replacen("echo", &format!("FAKE_MARKET={}\necho", copy.display()), 1) } else { fake.replacen("if [ \"$who\" = claude ]; then", &format!("{as_a_repo}\nif [ \"$who\" = claude ]; then"), 1) });
    }
}

/// Claude Code got `bare` along with `demo`, as `demo`'s new manifest (or that of `needy`, which `demo`
/// now needs) says in a file that JavaScript reads and Kael can't.
fn gets(manifests: &str) {
    let home = Home::here();
    let demo = home.read("~/shop", "demo");
    home.gets(&format!("get bare; {manifests}"));
    let said = home.add(&demo, &[Provider::Claude])[0].clone().unwrap_err();
    let stays = home.names().contains(&"bare".to_string()).then(|| home.held("bare", Provider::Claude));
    assert!(stays.as_ref().is_none_or(|bare| bare.state != State::On) || said.contains("bare"), "bare is on, nobody read it and nobody says so: {said}");
}

#[cfg(unix)]
#[test]
fn a_dependency_of_a_manifest_that_only_claude_reads_is_no_surprise() {
    in_a_home("differs::gets_one");
}

#[test]
#[ignore = "run by a_dependency_of_a_manifest_that_only_claude_reads_is_no_surprise"]
fn gets_one() {
    gets(r#"says demo '{"name":"demo","version":"1.0.0","description":"\ud800","dependencies":["bare"]}'"#);
}

#[cfg(unix)]
#[test]
fn a_dependency_of_a_dependency_that_only_claude_reads_is_no_surprise() {
    in_a_home("differs::gets_a_deeper_one");
}

#[test]
#[ignore = "run by a_dependency_of_a_dependency_that_only_claude_reads_is_no_surprise"]
fn gets_a_deeper_one() {
    gets(r#"get needy; says demo '{"name":"demo","version":"1.0.0","dependencies":["needy"]}'; says needy '{"name":"needy","description":"\ud800","dependencies":["bare"]}'"#);
}

#[cfg(unix)]
#[test]
fn a_dependency_of_a_dependency_goes_too() {
    in_a_home("differs::gets_a_plain_deeper_one");
}

#[test]
#[ignore = "run by a_dependency_of_a_dependency_goes_too"]
fn gets_a_plain_deeper_one() {
    gets(r#"get needy; says demo '{"name":"demo","version":"1.0.0","dependencies":["needy"]}'; says needy '{"name":"needy","dependencies":["bare"]}'"#);
    assert!(Home::here().have().is_empty());
}

#[cfg(unix)]
#[test]
fn a_turn_goes_without_a_plugin_with_a_new_file_like_pythons() {
    in_a_home("differs::holds_a_new_pyc");
}

#[test]
#[ignore = "run by a_turn_goes_without_a_plugin_with_a_new_file_like_pythons"]
fn holds_a_new_pyc() {
    let home = Home::here();
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    write(&home.at("shop/plugins/demo/lib/__pycache__/x.cpython-314.pyc"), "code");
    assert_eq!(Holds::from(&home.sources(), &[]).claude.get("demo@shop"), Some(&false));
    let told = crate::infrastructure::plugin_hold::news(&home.at("project"), &[]);
    assert_eq!(told, [(crate::infrastructure::plugin_hold::News::Python, "demo".to_string())]);
}

#[cfg(unix)]
#[test]
fn an_add_that_is_refused_leaves_the_copies_of_others() {
    in_a_home("differs::refuses_a_name_in_other_letters");
}

/// Where a file system takes `Foo` and `foo` for one, the folder of the second is that of the first.
#[test]
#[ignore = "run by an_add_that_is_refused_leaves_the_copies_of_others"]
fn refuses_a_name_in_other_letters() {
    let home = Home::here();
    for (folder, name) in [("one", "Foo"), ("two", "foo")] {
        write(&home.at(&format!("{folder}/.claude-plugin/plugin.json")), &json!({ "name": name }).to_string());
        write(&home.at(&format!("{folder}/skills/a/SKILL.md")), "A");
    }
    assert_eq!(home.add(&home.read("~/one", ""), &[Provider::Claude]), [Ok(())]);
    let there = home.at("kael/plugin-marketplace/plugins/foo/skills/a/SKILL.md");
    write(&there, "A");
    assert!(home.add(&home.read("~/two", ""), &[Provider::Claude])[0].as_ref().unwrap_err().contains("one folder can't hold both"));
    assert!(there.is_file());
}

/// What the real codex 0.180.0 makes of commands whose header ends in an odd way (2026-12-26).
#[test]
fn a_command_whose_header_ends_oddly_is_the_one_that_was_read() {
    for (command, made) in [("---\ndescription: D\n---", "No command template body was found."), ("---\ndescription: D\n----\nx\n", "-\nx"), ("---\ndescription: |\n  D\n---x\nfoo: a\n---\ny\n", "x\nfoo: a\n---\ny")] {
        let root = Dir::new();
        let (read, codexs) = (root.path().join("read"), root.path().join("codexs"));
        for at in [&read, &codexs] {
            write(&at.join("commands/go.md"), command);
        }
        write(&codexs.join(".codex-plugin/migrated-command-skills/source-command-go/SKILL.md"), &format!("---\nname: \"source-command-go\"\ndescription: \"D\"\n---\n\n# source-command-go\n\nUse this skill when the user asks to run the migrated source command `go`.\n\n## Command Template\n\n{made}\n"));
        assert!(is_copy(&read, &codexs, Provider::Codex, Instant::now() + PATIENCE), "{command:?}");
    }
}

#[test]
fn a_part_of_another_kind_that_nobody_read_is_more() {
    let root = Dir::new();
    let read = |name: &str| Unpacked::read(&root.path().join(name), &Value::Null, Provider::Codex).files;
    for name in ["one", "two"] {
        write(&root.path().join(name).join(".codex-plugin/plugin.json"), r#"{"name":"x"}"#);
    }
    assert!(!super::super::change::brings_more(&read("one"), &read("two")));
    write(&root.path().join("two/.app.json"), r#"{"apps":{"x":{"id":"y"}}}"#);
    assert!(super::super::change::brings_more(&read("one"), &read("two")) && !super::super::change::brings_more(&read("two"), &read("one")));
}

/// Codex 0.180.0 clears away what a plugin has in the folder for the skills that it makes of commands.
#[cfg(unix)]
#[test]
fn old_skills_that_codex_made_and_a_description_like_its_own_words_are_no_difference() {
    let root = Dir::new();
    let [read, codexs] = ["read", "codexs"].map(|name| root.path().join(name));
    let made = ".codex-plugin/migrated-command-skills";
    let skill = |description: &str, text: &str| format!("---\nname: x\ndescription: x\n---\n\n# x\n\n{description}\n\n## Command Template\n\n{text}\n");
    for at in [&read, &codexs] {
        write(&at.join(".codex-plugin/plugin.json"), r#"{"name":"x"}"#);
        write(&at.join("commands/go.md"), "---\ndescription: |\n  D\n\n  ## Command Template\n\n  z\n---\nGo.\n");
    }
    let is_it = || is_copy(&read, &codexs, Provider::Codex, Instant::now() + PATIENCE);
    let changed = || changed_files(&read, &codexs, Provider::Codex, Instant::now() + PATIENCE).unwrap();
    write(&codexs.join(made).join("source-command-go/SKILL.md"), &skill("D\n\n## Command Template\n\nz", "Go."));
    assert!(is_it() && changed().is_empty(), "a description with that line: {:?}", changed());
    for old in ["source-command-go", "source-command-old"] {
        write(&read.join(made).join(old).join("SKILL.md"), &skill("D", "Old."));
        assert!(is_it() && changed().is_empty(), "{old}: {:?}", changed());
    }
    write(&codexs.join(made).join("source-command-go/SKILL.md"), &skill("D\n\n## Command Template\n\nz", "Stop."));
    assert!(!is_it() && !changed().is_empty(), "nobody read that");
    std::fs::remove_dir_all(codexs.join(made)).unwrap();
    assert!(is_it(), "it can make none");
    write(&root.path().join("elsewhere/source-command-go/SKILL.md"), &skill("D", "Go."));
    std::os::unix::fs::symlink(root.path().join("elsewhere"), codexs.join(made)).unwrap();
    assert!(!is_it());
    std::fs::remove_file(codexs.join(made)).unwrap();
    for old in ["source-command-go", "source-command-old"] {
        write(&codexs.join(made).join(old).join("SKILL.md"), &skill("D", "Old."));
    }
    assert!(is_it(), "an older Codex leaves them as they are");
    assert!(!is_copy(&read, &root.path().join("none"), Provider::Codex, Instant::now() + PATIENCE));
}

/// The project's own copy stays when the one for all projects goes, and so does the yes that was for both.
#[cfg(unix)]
#[test]
fn a_projects_copy_keeps_its_yes_when_the_plugin_is_deleted() {
    in_a_home("differs::deletes_beside_the_projects");
}

#[cfg(unix)]
#[test]
#[ignore = "run by a_projects_copy_keeps_its_yes_when_the_plugin_is_deleted"]
fn deletes_beside_the_projects() {
    let home = Home::here();
    home.shop_is_a_repository();
    let its = |id: &str| Holds::from(&home.sources(), &[]).claude.get(id).copied();
    write(&home.at("project/.claude/settings.json"), r#"{"enabledPlugins":{"demo@shop":true}}"#);
    for (runs, is_on) in [("", true), ("another", false)] {
        assert_eq!(home.add(&home.read("o/shop", "demo"), &[Provider::Claude]), [Ok(())]);
        let copy = home.at(".claude/plugins/cache/shop/demo");
        write(&copy.join("is-here"), "yes");
        home.claude("plugin list");
        let mut fake = std::fs::read_to_string(home.at("claude")).unwrap();
        if !runs.is_empty() {
            assert!(Command::new("cp").arg("-R").args([copy.join("1"), home.at("own")]).status().unwrap().success());
            write(&home.at("own/run.sh"), runs);
            fake = fake.replace(r#"\"scope\":\"local\",\"projectPath\":\"$HOME/project\",$copy"#, r#"\"scope\":\"local\",\"projectPath\":\"$HOME/project\",\"installPath\":\"$HOME/own\"}"#);
            write(&home.at("claude"), &fake);
            home.claude("plugin list");
        }
        let row = home.have().into_iter().find(|listed| listed.name == "demo" && listed.place == crate::infrastructure::mcp_list::Place::Everywhere).unwrap();
        let done = super::super::delete(&home.sources(), &row, &[Provider::Claude], &Stop::default()).unwrap();
        assert_eq!(done, [(Provider::Claude, Ok(()))]);
        let left = home.held("demo", Provider::Claude);
        assert_eq!((left.state == State::On, its("demo@shop") == Some(true)), (is_on, is_on), "{runs}: {left:?}");
        assert!(!std::fs::read_to_string(home.at("kael/plugins-approved")).unwrap().contains("*\tclaude"), "the one for all projects goes");
        std::fs::remove_file(copy.join("is-here")).unwrap();
        std::fs::remove_file(home.at("kael/plugins-approved")).unwrap();
        home.claude("plugin list");
    }
}

/// A yes to a plugin that is off is there all the same, so its page and the one that deletes it can say so.
#[cfg(unix)]
#[test]
fn one_that_is_off_shows_its_yes() {
    in_a_home("differs::has_a_yes_while_off");
}

#[cfg(unix)]
#[test]
#[ignore = "run by one_that_is_off_shows_its_yes"]
fn has_a_yes_while_off() {
    let home = Home::here();
    let both = [Provider::Claude, Provider::Codex];
    assert_eq!(home.add(&home.read("~/shop", "demo"), &both), [Ok(()), Ok(())]);
    let before = Holds::from(&home.sources(), &[]);
    let off = super::super::turn(&home.sources(), &home.row("demo"), &both.map(|provider| (provider, false)), &Stop::default());
    assert!(off.iter().all(|(_, done)| done.is_ok()), "{off:?}");
    let has = |provider: Provider| (home.held("demo", provider).state, home.held("demo", provider).given.is_some(), home.held("demo", provider).waits);
    for provider in both {
        assert_eq!(has(provider), (State::Off, true, None), "{provider:?}");
    }
    assert_eq!(Holds::from(&home.sources(), &[]), before, "that changes nothing for a turn");
    write(&home.at("shop/plugins/demo/run.sh"), "changed");
    assert_eq!(has(Provider::Claude), (State::Off, false, None), "it was for something else");
    let row = home.row("demo");
    assert_eq!(row.given().iter().map(|held| held.provider).collect::<Vec<_>>(), [Provider::Codex]);
    crate::infrastructure::plugin_list::take_back(&home.at("kael"), row.given()[0].given.as_ref().unwrap()).unwrap();
    assert_eq!((has(Provider::Codex), home.yeses()), ((State::Off, false, None), 1));
}

/// Claude Code takes the branch then, and git's own rule, which Kael and Codex go by, the tag.
#[cfg(unix)]
#[test]
fn a_tag_and_a_branch_of_one_name_are_said_to_be_that() {
    in_a_home("differs::names_a_tag_and_a_branch");
}

#[test]
#[ignore = "run by a_tag_and_a_branch_of_one_name_are_said_to_be_that"]
fn names_a_tag_and_a_branch() {
    let home = Home::here();
    let shop = home.at("shop");
    for words in [&["init", "-q"][..], &["add", "-f", "."], &["commit", "-q", "-m", "one"], &["tag", "-a", "v1", "-m", "one"], &["checkout", "-q", "-b", "v1"]] {
        git(&shop, words);
    }
    let from = |url: &str| format!("\tinsteadOf = https://github.com/{url}\n");
    write(&home.at(".gitconfig"), &format!("[url \"file://{}\"]\n{}{}", shop.display(), from("o/shop"), from("o/shop.git")));
    write(&home.at("claude"), &PLUGIN_INSTALLER.replacen("echo", &format!("FAKE_MARKET={}\necho", shop.display()), 1));
    let add = || home.add(&home.read("o/shop@v1", "demo"), &[Provider::Claude])[0].clone();
    write(&shop.join("plugins/demo/run.sh"), "echo other");
    assert_eq!(add().unwrap_err(), "it got other files than the ones you read, so Kael deleted it there again. Open it again to read the new ones", "both are one commit");
    git(&shop, &["commit", "-qam", "two"]);
    std::fs::remove_file(home.at(".claude/plugins/known_marketplaces.json")).unwrap();
    assert_eq!(add().unwrap_err(), "o/shop@v1 is a branch and a tag: Claude Code takes the branch, and Kael takes the tag, so Kael deleted it there again. Name another branch or tag");
    assert!(home.have().is_empty());
}

/// Codex 0.150.0 and 0.180.0 clear that folder.
#[test]
fn skills_that_codex_clears_away_are_not_shown_as_its_own() {
    let root = Dir::new();
    let at = |path: &str| root.path().join(path);
    write(&at(".codex-plugin/plugin.json"), r#"{"name":"x","skills":"./.codex-plugin/migrated-command-skills"}"#);
    write(&at(".codex-plugin/migrated-command-skills/hand/SKILL.md"), "Hi");
    let read = || Unpacked::read(root.path(), &serde_json::Value::Null, Provider::Codex);
    let codexs = read();
    assert_eq!((codexs.files.parts.skills.len(), codexs.without), (0, vec!["1 skill".to_string()]));
    let Ok(look::Found::Plugin(plugin)) = look_in(&root.path().display().to_string(), None, root.path(), &[], &Stop::default()) else { panic!("it is one") };
    assert_eq!(why(&plugin, Provider::Codex), "it would get nothing of it, because it leaves out all that is in it (1 skill)");
    write(&at(".codex-plugin/plugin.json"), r#"{"name":"x","skills":["./.codex-plugin/migrated-command-skills","./more"]}"#);
    write(&at("more/other/SKILL.md"), "Hi");
    let codexs = read();
    assert_eq!((codexs.files.parts.skills, codexs.without), (vec!["other".to_string()], vec!["1 skill".to_string()]));
}
