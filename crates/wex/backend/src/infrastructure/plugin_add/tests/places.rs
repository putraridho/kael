//! Marketplaces and downloads that are not what they seem.

use std::time::Duration;

use super::*;
use crate::infrastructure::plugin_list::Sources;

fn list(name: &str) -> String {
    json!({ "name": name, "owner": { "name": "me" }, "plugins": [{ "name": "demo", "source": "./demo" }] }).to_string()
}

#[test]
fn a_marketplace_has_no_name_of_another_one() {
    let root = Dir::new();
    let at = |path: &str| root.path().join(path);
    for (name, whose) in [("claude-plugins-official", "Anthropic's"), ("kael", "Kael's"), ("openai-curated", "OpenAI's"), ("openai-api-curated", "OpenAI's"), ("OpenAI-Curated", "OpenAI's"), ("Claude-Plugins-Official", "Anthropic's"), ("Kael", "Kael's")] {
        write(&at("shop/.claude-plugin/marketplace.json"), &list(name));
        let said = look_in("./shop", None, root.path(), &[], &Stop::default()).unwrap_err();
        assert!(said.contains(&format!("calls itself {name}, which is {whose} own name")), "{said}");
    }
    let named = |origin: Origin| marketplaces::no_borrowed_name(Marketplace { name: "claude-plugins-official".into(), origin, offers: Vec::new() });
    assert!(named(Origin::Repo(Repo::on_github("Anthropics/x"))).is_ok() && named(Origin::Repo(Repo::on_github("anthropic/x"))).is_err());

    write(&at("shop/.claude-plugin/marketplace.json"), &list("nice"));
    write(&at("shop/demo/SKILL.md"), "Hi");
    write(&at("claude/plugins/known_marketplaces.json"), &json!({ "nice": { "source": { "source": "directory", "path": at("shop") }, "installLocation": at("shop") } }).to_string());
    let sources = Sources { claude: Some(at("claude")), ..Sources::default() };
    let read = || read_again(&sources, "demo@nice", &[], &Stop::default());
    assert_eq!(read().unwrap().offer.place(), Some(at("shop").display().to_string()));
    write(&at("shop/.claude-plugin/marketplace.json"), &list("nicer"));
    assert!(read().unwrap_err().contains("it calls itself nicer now"));

    write(&at("shop/.claude-plugin/marketplace.json"), &list("openai-curated"));
    write(&at("claude/plugins/known_marketplaces.json"), &json!({ "openai-curated": { "source": { "source": "directory", "path": at("shop") }, "installLocation": at("shop") } }).to_string());
    let borrowed = read_again(&sources, "demo@openai-curated", &[], &Stop::default()).unwrap_err();
    assert!(borrowed.contains("which is OpenAI's own name"), "also where an AI knows it already: {borrowed}");
}

#[cfg(unix)]
#[test]
fn openais_marketplace_goes_by_the_name_that_codex_has_for_it_now() {
    in_a_home("places::openais_in_its_home");
}

#[test]
#[ignore = "run by openais_marketplace_goes_by_the_name_that_codex_has_for_it_now"]
fn openais_in_its_home() {
    let home = Home::here();
    let missing = || marketplaces::without_openais(&home.sources()).unwrap_or_default();
    write(&home.at(".codex/auth.json"), r#"{"OPENAI_API_KEY":"sk-x"}"#);
    assert!(missing().contains("start codex once"), "{}", missing());
    write(&home.at(".codex/auth.json"), r#"{"tokens":{}}"#);
    assert!(missing().contains("ChatGPT account"), "{}", missing());
    let theirs = home.at(".codex/.tmp/plugins");
    let entry = |name: &str| json!({ "name": name, "source": { "source": "local", "path": "./plugins/lin" } });
    write(&theirs.join(".agents/plugins/marketplace.json"), &json!({ "name": "openai-curated", "plugins": [entry("lin"), entry("chat")] }).to_string());
    write(&theirs.join(".agents/plugins/api_marketplace.json"), &json!({ "name": "openai-api-curated", "plugins": [entry("lin")] }).to_string());
    write(&theirs.join("plugins/lin/.codex-plugin/plugin.json"), r#"{"name":"lin","description":"Plans work"}"#);
    let found = |names: &[&str]| {
        let said = json!({ "marketplaces": names.iter().map(|name| json!({ "name": name })).collect::<Vec<_>>() });
        home.fake("codex", &format!("[ \"$2 $3\" = \"marketplace list\" ] && echo '{}'", if names.is_empty() { String::new() } else { said.to_string() }));
        let shop = ["openai-curated", "openai-api-curated"].into_iter().filter_map(|name| marketplaces::called(&home.sources(), name, None, &Stop::default()).ok()).collect::<Vec<_>>();
        shop.into_iter().map(|(shop, _)| (shop.name, shop.offers.len(), shop.offers[0].description.clone(), shop.offers[0].takers.clone())).collect::<Vec<_>>()
    };
    let one = |name: &str, plugins: usize| vec![(name.to_string(), plugins, "Plans work".to_string(), vec![Provider::Codex])];
    assert_eq!(missing(), "");
    assert_eq!(found(&["openai-api-curated", "shop"]), one("openai-api-curated", 1));
    assert_eq!(found(&["openai-curated"]), one("openai-curated", 2));
    assert_eq!(found(&[]), one("openai-curated", 2), "an old one doesn't say");
    assert_eq!(found(&["shop"]), [], "Codex would find none of its plugins");
}

#[test]
fn of_two_marketplaces_of_a_name_the_plugins_own_one_counts() {
    let root = Dir::new();
    let at = |path: &str| root.path().join(path);
    for whose in ["claudes", "codexs"] {
        write(&at(&format!("{whose}/.claude-plugin/marketplace.json")), &list("shop"));
        write(&at(&format!("{whose}/demo/SKILL.md")), whose);
    }
    write(&at("claude/plugins/known_marketplaces.json"), &json!({ "shop": { "source": { "source": "directory", "path": at("claudes") }, "installLocation": at("claudes") } }).to_string());
    write(&at("codex/config.toml"), &format!("[marketplaces.shop]\nsource_type = \"local\"\nsource = {:?}\n", at("codexs").display().to_string()));
    let sources = Sources { claude: Some(at("claude")), codex: Some(at("codex")), ..Sources::default() };
    let place = |have: &[Listed]| read_again(&sources, "demo@shop", have, &Stop::default()).unwrap().offer.place();
    assert_eq!((place(&[listed("demo", "demo@shop")]), place(&[])), (Some(at("codexs").display().to_string()), Some(at("claudes").display().to_string())));
}

#[test]
fn addresses_are_taken_as_people_copy_them() {
    for (text, shown) in [
        ("https://github.com/o/r?tab=readme-ov-file", "o/r"),
        ("https://github.com/o/r#readme", "o/r"),
        ("https://www.github.com/o/r/", "o/r"),
        ("https://me@dev.azure.com/me/p/_git/r", "https://dev.azure.com/me/p/_git/r"),
        ("work:o/r.git", "work:o/r.git"),
    ] {
        assert!(is_a_place(text), "{text}");
        let repo = Repo::read(text).filter(|_| !text.contains("github"));
        assert!(repo.is_none_or(|repo| repo.shown() == shown), "{text}");
    }
    assert!(["ssh://me:key@host/a/b", "https://me:key@host/a", "note:this", ":o/r.git", "-x:o/r.git"].into_iter().all(|text| !is_a_place(text)));
}

#[cfg(unix)]
#[test]
fn what_cant_be_shown_isnt_added() {
    let root = Dir::new();
    let at = |path: &str| root.path().join(path);
    write(&at("shop/.claude-plugin/marketplace.json"), &list("shop"));
    write(&at("shop/demo/SKILL.md"), "Hi");
    write(&at("shop/demo/.claude-plugin/plugin.json"), r#"{"name":"demo"}"#);
    let read = || match look_in("./shop", None, root.path(), &[], &Stop::default()).unwrap() {
        Found::Marketplace(shop) => read_offer(&shop.offers[0], &[], &Stop::default()).unwrap(),
        Found::Plugin(plugin) => *plugin,
    };
    assert!(read().is_as_read());
    assert!(Command::new("mkfifo").arg(at("shop/demo/pipe")).status().unwrap().success());
    let piped = read();
    assert!(why(&piped, Provider::Claude).contains("can't read all that it runs: pipe") && !piped.is_as_read(), "{:?}", piped.of);
    std::fs::remove_file(at("shop/demo/pipe")).unwrap();

    let repo = Repo { url: "https://example.com/o/r".into(), at: None };
    let mut offer = read().offer;
    offer.source = Source::Repo { repo, folder: None };
    std::fs::create_dir(at("shop/demo/vendor")).unwrap();
    let plugin = look::to_add(offer, at("shop/demo"), Vec::new(), false, &[]);
    assert_eq!((why(&plugin, Provider::Claude), why(&plugin, Provider::Codex)), ("a part of it is in another repository, which Kael can't show you: vendor", ""));
}

#[test]
fn a_download_that_grows_too_large_is_stopped() {
    let folder = Dir::new();
    let work = |stop: &Stop| {
        write(&folder.path().join("a/large"), &"x".repeat(2000));
        for _ in 0..400 {
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("stopped".to_string());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    };
    let started = Instant::now();
    assert_eq!(download::within(folder.path(), 1000, &Stop::default(), work), Err("it is larger than 0 MB".into()));
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(download::within(folder.path(), 1000, &Stop::default(), |_| Ok(())), Err("it is larger than 0 MB".into()));
    assert_eq!(download::within(folder.path(), 9000, &Stop::default(), |_| Ok(1)), Ok(1));
    let stopped = Stop::default();
    stopped.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(download::within(folder.path(), 9000, &stopped, work), Err("stopped".into()));
}

#[cfg(unix)]
#[test]
fn git_uses_the_persons_own_ssh_and_says_what_it_said() {
    in_a_home("places::downloads_with_a_key_in_its_home");
}

#[test]
#[ignore = "run by git_uses_the_persons_own_ssh_and_says_what_it_said"]
fn downloads_with_a_key_in_its_home() {
    let home = Home::here();
    write(&home.at("my-ssh"), "#!/bin/sh\necho 'me@git.invalid: Permission denied (publickey).' >&2\nexit 255\n");
    write(&home.at(".gitconfig"), &format!("[core]\nsshCommand = sh {}\n", home.at("my-ssh").display()));
    let all = kael_shared::infrastructure::jsonl_log::state_dir().unwrap().join("plugin-downloads");
    ["old", "new"].iter().for_each(|name| std::fs::create_dir_all(all.join(name)).unwrap());
    std::fs::File::open(all.join("old")).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(3 * 24 * 60 * 60)).unwrap();
    let said = Repo::read("me@git.invalid:o/r.git").unwrap().download(&[], &Stop::default()).unwrap_err();
    assert_eq!(said, "couldn't download me@git.invalid:o/r.git: me@git.invalid: Permission denied (publickey).");
    assert!(!all.join("old").exists() && all.join("new").exists(), "what a crash left goes");
}

#[cfg(unix)]
#[test]
fn git_uses_the_ssh_that_this_computer_sets_but_not_that_of_a_project() {
    in_a_home("places::downloads_with_the_computers_ssh_in_its_home");
}

#[test]
#[ignore = "run by git_uses_the_ssh_that_this_computer_sets_but_not_that_of_a_project"]
fn downloads_with_the_computers_ssh_in_its_home() {
    let home = Home::here();
    std::env::remove_var("GIT_CONFIG_NOSYSTEM");
    std::env::set_var("GIT_CONFIG_SYSTEM", home.at("system"));
    git(&home.at("project"), &["init", "-q"]);
    git(&home.at("project"), &["config", "core.sshCommand", "the-projects"]);
    assert!(!download::ssh_is_configured());
    write(&home.at("my-ssh"), "#!/bin/sh\necho 'me@git.invalid: Permission denied (publickey).' >&2\nexit 255\n");
    write(&home.at("system"), &format!("[core]\nsshCommand = sh {}\n", home.at("my-ssh").display()));
    let said = Repo::read("me@git.invalid:o/r.git").unwrap().download(&[], &Stop::default()).unwrap_err();
    assert_eq!(said, "couldn't download me@git.invalid:o/r.git: me@git.invalid: Permission denied (publickey).");
}

/// The list in the home folder, which Codex has without a word in its settings.
#[test]
fn the_persons_own_marketplace_of_codex_is_found_too() {
    let root = Dir::new();
    let at = |path: &str| root.path().join(path);
    let sources = Sources { codex: Some(at(".codex")), home: Some(root.path().into()), ..Sources::default() };
    let own = |sources: &Sources| marketplaces::called(sources, "mine", None, &Stop::default()).map(|(own, _)| own);
    assert!(own(&sources).is_err());
    write(&at(".agents/plugins/marketplace.json"), r#"{"name":"mine","plugins":[{"name":"demo","source":{"source":"local","path":"./tools/demo"}}]}"#);
    write(&at("tools/demo/.codex-plugin/plugin.json"), r#"{"name":"demo"}"#);
    let mine = own(&sources).unwrap();
    assert_eq!((mine.origin.clone(), &mine.offers[0].takers[..]), (Origin::Folder(root.path().into()), &[Provider::Codex][..]));
    assert!(read_offer(&mine.offers[0], &[], &Stop::default()).unwrap().takers().eq([Provider::Codex]));
    assert!(own(&Sources { codex: None, ..sources }).is_err(), "there is no Codex");
}

#[test]
fn a_github_name_that_ends_in_git_is_that_repository() {
    for text in ["o/r.git", "o/r.git#side"] {
        assert_eq!(Repo::read(text).unwrap().url, "https://github.com/o/r.git", "{text}");
    }
}

#[test]
fn a_place_is_taken_as_people_copy_it() {
    for (text, shown) in [("http://github.com/o/r", "o/r"), ("HTTPS://GitHub.com/o/r", "o/r"), ("https://github.com/o/r/blob/main/README.md", "o/r@main"), ("https://github.com/o/r/issues", "o/r"), ("github.com/o/r/wiki/Home", "o/r")] {
        let Some(look::Named::Repo(repo, folder)) = look::named(text, None) else { panic!("{text}") };
        assert_eq!((repo.shown().as_str(), folder), (shown, None), "{text}");
    }
    let Some(look::Named::Repo(_, folder)) = look::named("https://github.com/o/r/blob/v1/a/b/SKILL.md", None) else { panic!("it is a file in a folder") };
    assert_eq!(folder.as_deref(), Some("a/b"));
    let folder = |text: &str| if let Some(look::Named::Folder(folder)) = look::named(text, Some(Path::new("/home/me"))) { Some(folder) } else { None };
    assert_eq!(folder("'/my shop'"), Some("/my shop".into()));
    assert_eq!(folder("\"~/shop\""), Some("/home/me/shop".into()));
    #[cfg(unix)]
    assert_eq!(folder("/my\\ shop"), Some("/my shop".into()));
    assert!(!is_a_place("'words to look for'") && !is_a_place("https://github.com/o/r/settings"));
}

#[test]
fn a_part_of_a_page_that_is_no_branch_is_named() {
    let root = Dir::new();
    write(&root.path().join("SKILL.md"), "Hi");
    for words in [&["init", "-q"][..], &["add", "."], &["commit", "-q", "-m", "one"]] {
        git(root.path(), words);
    }
    let file_url = if cfg!(windows) {
        format!("file:///{}", root.path().display().to_string().replace('\\', "/"))
    } else {
        format!("file://{}", root.path().display())
    };
    let look = |end: &str| look_in(&format!("{file_url}{end}"), None, root.path(), &[], &Stop::default());
    let said = look("#installation").unwrap_err();
    assert!(said.contains("remote ref") && said.ends_with("Kael takes what is after the # for a branch: leave #installation out for the usual one"), "{said}");
    assert!(look("").is_ok());
}

/// A marketplace that can't be reached is read as the AI has it, and that is said.
#[test]
fn a_marketplace_as_it_was_before_is_said_to_be_that() {
    let root = Dir::new();
    let at = |path: &str| root.path().join(path);
    write(&at("copy/.claude-plugin/marketplace.json"), &list("shop"));
    let gone = if cfg!(windows) {
        format!("file:///{}", at("gone").display().to_string().replace('\\', "/"))
    } else {
        format!("file://{}", at("gone").display())
    };
    write(&at("claude/plugins/known_marketplaces.json"), &json!({ "shop": { "source": { "source": "git", "url": gone }, "installLocation": at("copy") } }).to_string());
    let sources = Sources { claude: Some(at("claude")), ..Sources::default() };
    let (shop, old) = marketplaces::called(&sources, "shop", None, &Stop::default()).unwrap();
    assert_eq!((shop.offers.len(), old.unwrap().ends_with(". This is how it was before")), (1, true));
}

#[cfg(unix)]
#[test]
fn a_link_to_a_branch_with_a_slash_in_its_name_is_followed() {
    in_a_home("places::follows_links_to_branches");
}

#[test]
#[ignore = "run by a_link_to_a_branch_with_a_slash_in_its_name_is_followed"]
fn follows_links_to_branches() {
    let home = Home::here();
    home.shop_is_a_repository();
    let shop = home.at("shop");
    git(&shop, &["checkout", "-q", "-b", "feature/new/x"]);
    write(&shop.join("plugins/demo/run.sh"), "echo new");
    git(&shop, &["commit", "-qam", "two"]);
    git(&shop, &["checkout", "-q", "-"]);
    let look = |end: &str| look_in(&format!("https://github.com/o/shop/{end}"), None, &home.at("project"), &[], &Stop::default());
    for end in ["tree/feature/new/x/plugins/demo", "blob/feature/new/x/plugins/demo/run.sh"] {
        let Ok(Found::Plugin(demo)) = look(end) else { panic!("{end}: {:?}", look(end)) };
        assert_eq!((std::fs::read_to_string(demo.folder.join("run.sh")).unwrap().as_str(), demo.offer.place().unwrap().as_str()), ("echo new", "o/shop@feature/new/x, plugins/demo"), "{end}");
    }
    for end in ["tree/feature/new/x", "blob/feature/new/x/README.md"] {
        assert!(matches!(look(end), Ok(Found::Marketplace(shop)) if shop.origin == Origin::Repo(Repo::read("o/shop@feature/new/x").unwrap())), "{end}");
    }
    let said = look("tree/feature/none/plugins/demo").unwrap_err();
    assert!(said.contains("couldn't download o/shop@feature: ") && said.contains("remote ref feature"), "{said}");
    for end in ["tree/typo/.claude/plugins/demo", "tree/typo/plugins/my%20demo", "tree/typo/x.lock/y"] {
        let said = look(end).unwrap_err();
        assert!(said.contains("couldn't download o/shop@typo: ") && said.contains("remote ref typo"), "{end}: {said}");
    }
    git(&shop, &["branch", "-q", "a/b/c/d/e/f", "feature/new/x"]);
    let said = look("tree/a/b/c/d/e/f").unwrap_err();
    assert!(said.contains("remote ref a") && said.ends_with(". If the branch has more than 4 slashes in its name, name it as o/shop@a/…"), "{said}");
    git(&shop, &["tag", "feature"]);
    let Ok(Found::Plugin(demo)) = look("tree/feature/new/x/plugins/demo") else { panic!("a tag has the first part of its name") };
    assert_eq!(demo.offer.place().unwrap(), "o/shop@feature/new/x, plugins/demo");
    assert_eq!(look("tree/feature/none/plugins/demo").unwrap_err(), "there is no folder none/plugins/demo in o/shop@feature");
}
