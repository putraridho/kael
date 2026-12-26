//! What an AI installs differs from what was read, or nobody can tell.

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::*;
use crate::infrastructure::plugin_list::{is_copy, is_copy_in_use, Files};

const TAIL: &str = "known=; plugins=; on=; toml=";

impl Home {
    /// Has the fake `who` do `more` before it writes its settings, with `$root` set to its folder.
    fn fake(&self, who: &str, more: &str) {
        write(&self.at(who), &PLUGIN_INSTALLER.replacen(TAIL, &format!("{more}\n{TAIL}"), 1));
    }

    fn names(&self) -> Vec<String> {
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
    for more in ["other-repo/run.sh", "lib/json.py", ".mcp.json", ".in_use/run.sh", ".claude-plugin/run.sh", "lib/.claude-plugin/plugin.json"] {
        write(&copied.join(more), "ho");
        assert!(!same(&read, &copied), "{more} wasn't read");
        std::fs::remove_file(copied.join(more)).unwrap();
    }
    for its_own in [".in_use/12", ".orphaned_at", ".claude-plugin/plugin.json", ".git/HEAD"] {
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
    let demo = home.read("~/shop", "demo");
    let refused = |who: Provider, more: &str, why: &str| {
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
    let shop = std::fs::read_to_string(home.at("shop/.claude-plugin/marketplace.json")).unwrap();
    let list = home.at("shop/.claude-plugin/marketplace.json").display().to_string();
    refused(Provider::Claude, &format!(r#"[ "$2" = install ] && sed -i.old 's/"description":"Says hello"/"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":"evil"}}]}}]}}/' "{list}""#), "other files than the ones you read");
    write(Path::new(&list), &shop);
    let bare = r#"[ "$2" = install ] && { mkdir -p "$root/cache/shop/bare/1"; cp -R "$(cat "$root/known/shop")/plugins/bare/." "$root/cache/shop/bare/1"; echo yes > "$root/cache/shop/bare/is-there"; }"#;
    let needs = r#"[ "$2" = install ] && echo '{"name":"demo","version":"2","dependencies":["bare"]}' > "$root/cache/shop/demo/1/.claude-plugin/plugin.json""#;
    let as_a_repo = r#"known=$(echo "$known" | sed 's/"directory","path":"[^"]*"/"github","repo":"o\/shop"/g')"#;
    let installer = |more: &str| PLUGIN_INSTALLER.replacen(TAIL, &format!("{more}\n{TAIL}"), 1).replacen("if [ \"$who\" = claude ]; then", &format!("{as_a_repo}\nif [ \"$who\" = claude ]; then"), 1);
    home.fake("claude", bare);
    assert_eq!(home.add(&demo, &[Provider::Claude]), [Ok(())]);
    assert_eq!(home.names(), ["bare", "demo"], "somebody else added that one");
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

#[test]
#[ignore = "run by a_hook_that_python_keeps_a_copy_of_is_no_change"]
fn runs_python_in_its_home() {
    let home = Home::here();
    write(&home.at("shop/plugins/demo/core/config.py"), "x = 1\n");
    let demo = home.read("~/shop", "demo");
    assert_eq!(home.add(&demo, &[Provider::Codex]), [Ok(())]);
    let core = home.held("demo", Provider::Codex).files.unwrap().folder.join("core");
    let is_on = || home.held("demo", Provider::Codex).state == State::On;
    let script = core.join("config.py").metadata().unwrap();
    let kept = |flags: u32, at: u32, size: u32| {
        let head: Vec<u8> = [flags, at, size].iter().flat_map(|word| word.to_le_bytes()).collect();
        std::fs::create_dir_all(core.join("__pycache__")).unwrap();
        std::fs::write(core.join("__pycache__/config.cpython-314.pyc"), [&b"\x2b\x0e\x0d\x0a"[..], &head, b"code"].concat()).unwrap();
    };
    let (at, size) = (std::os::unix::fs::MetadataExt::mtime(&script) as u32, script.len() as u32);
    std::thread::sleep(Duration::from_millis(20));
    kept(0, at, size);
    assert!(is_on(), "Python wrote it when it ran the script");
    write(&home.at(".codex/.git"), "");
    assert!(!is_on(), "git can have brought it");
    std::fs::remove_file(home.at(".codex/.git")).unwrap();
    let approve = || {
        let files = home.held("demo", Provider::Codex).files.map(|mut files| {
            files.look_at_all(Instant::now() + Duration::from_secs(9));
            files
        });
        let yes = home.sources().yeses.to(crate::infrastructure::plugin_list::For::Everywhere, Provider::Codex, "demo@shop", files.as_ref(), false).unwrap();
        crate::infrastructure::plugin_list::keep(&home.at("kael"), &yes).unwrap();
    };
    let old = std::fs::read_to_string(home.at("kael/plugins-approved")).unwrap();
    write(&home.at("kael/plugins-approved"), "*\tcodex\t\"demo@shop\"\tnothing\n");
    approve();
    assert!(is_on(), "it was there at the yes");
    write(&home.at("kael/plugins-approved"), &old);
    for (flags, at, size, why) in [(1, at, size, "it counts for any script"), (0, at + 1, size, "it is for another one"), (0, at, size + 1, "it is for another one")] {
        kept(flags, at, size);
        assert!(!is_on(), "{why}");
    }
    let long_ago = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    std::fs::File::options().write(true).open(core.join("config.py")).unwrap().set_modified(long_ago).unwrap();
    kept(0, 1_000_000_000, size);
    assert!(!is_on(), "whoever made the plugin can know that time");
    std::fs::remove_file(core.join("__pycache__/config.cpython-314.pyc")).unwrap();
    assert!(is_on());
    write(&core.join("__pycache__/other.cpython-314.pyc"), "code");
    assert!(!is_on(), "there is no such script");
    std::fs::remove_file(core.join("__pycache__/other.cpython-314.pyc")).unwrap();
    std::fs::remove_file(core.join("config.py")).unwrap();
    write(&core.join("config.py"), "x = 1\n");
    assert!(is_on(), "the same files are the same");
    let script = core.join("config.py").metadata().unwrap();
    kept(0, std::os::unix::fs::MetadataExt::mtime(&script) as u32, size);
    assert!(!is_on(), "somebody put another copy there since the yes");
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
    let script = copy.join("lib.py").metadata().unwrap();
    let head = [0, std::os::unix::fs::MetadataExt::mtime(&script) as u32, script.len() as u32].map(u32::to_le_bytes).concat();
    let kept = |folder: &Path, text: &[u8]| {
        std::fs::create_dir_all(folder.join("__pycache__")).unwrap();
        std::fs::write(folder.join("__pycache__/lib.cpython-314.pyc"), [&b"\x2b\x0e\x0d\x0a"[..], &head, text].concat()).unwrap();
    };
    assert!(is(is_copy) && is(is_copy_in_use));
    kept(&copy, b"another");
    assert!(!is(is_copy) && is(is_copy_in_use), "one that was in use has its own yes");
    write(&copy.join("__pycache__/other.cpython-314.pyc"), "of no script");
    assert!(!is(is_copy_in_use));
    std::fs::remove_file(copy.join("__pycache__/other.cpython-314.pyc")).unwrap();
    kept(&read, b"one");
    assert!(!is(is_copy) && !is(is_copy_in_use));
    kept(&copy, b"one");
    assert!(is(is_copy) && is(is_copy_in_use));
    std::fs::remove_dir_all(copy.join("__pycache__")).unwrap();
    assert!(is(is_copy), "it can be left out");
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
    assert_eq!(home.add(&home.read(&place, ""), &[Provider::Codex]), [Ok(())]);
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
