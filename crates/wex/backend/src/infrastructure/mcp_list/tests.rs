use super::read::{of_all, one_brings, read_from, untold, OfPlugin, Read, Sources};
use super::*;
use crate::infrastructure::mcp_project_servers::{Approval, KeptOut, Owner, ProjectFile, ProjectServer, ProjectServers};
use serde_json::json;
use crate::infrastructure::mcp_new_server::{text_without_keys, without_keys};

fn held(provider: Provider, health: McpHealth) -> Held {
    Held { provider, file: None, values: Vec::new(), target: "https://x.example".into(), remote: true, health, hidden: None }
}

#[test]
fn an_answer_goes_only_where_one_is_awaited() {
    let one = |place, held| Listed { name: "x".into(), place, held, brought: None };
    let mut list = vec![
        one(Place::Everywhere, vec![held(Provider::Claude, McpHealth::Checking), held(Provider::Codex, McpHealth::Checking), held(Provider::Grok, McpHealth::Unknown)]),
        one(Place::Project, vec![held(Provider::Claude, McpHealth::NeedsApproval)]),
    ];
    let of = |place| Answer::Of { provider: Provider::Claude, name: "x".into(), place, health: McpHealth::NeedsLogin };
    take_in(&mut list, &of(Place::Project));
    assert_eq!(list[0].held[0].health, McpHealth::Checking, "another one of the same name");
    take_in(&mut list, &of(Place::Everywhere));
    let states: Vec<&McpHealth> = list.iter().flat_map(|listed| &listed.held).map(|held| &held.health).collect();
    assert_eq!(states, [&McpHealth::NeedsLogin, &McpHealth::Checking, &McpHealth::Unknown, &McpHealth::NeedsApproval]);
    assert_eq!(list[0].health(), &McpHealth::NeedsLogin);
    assert_eq!(list[0].logins(), [Provider::Claude, Provider::Codex]);
    assert!(list[1].logins().is_empty(), "nothing to sign in to before the yes");
    take_in(&mut list, &Answer::None { provider: Provider::Codex, why: "it broke".into() });
    assert_eq!((&list[0].held[0].health, &list[0].held[1].health), (&McpHealth::NeedsLogin, &McpHealth::Unknown));
    list[0].held[0].hidden = Some("another");
    assert_eq!((list[0].health(), list[0].logins()), (&McpHealth::Unknown, vec![Provider::Codex]));
}

#[test]
fn files_are_shown_from_the_project_or_from_home() {
    let shown = |file: &str| shown_file(Path::new(file), Path::new("/home/me/p"), Some(Path::new("/home/me")));
    assert_eq!((shown("/home/me/p/.mcp.json"), shown("/home/me/.claude.json"), shown("/srv/.mcp.json")), (".mcp.json".into(), "~/.claude.json".into(), "/srv/.mcp.json".into()));
}

#[test]
fn a_key_is_hidden_and_the_rest_is_shown() {
    let run = "a1b2".repeat(6);
    for (words, shown) in [
        (vec!["npx", "-y", "@linear/mcp-server"], "npx -y @linear/mcp-server"),
        (vec!["npx", "srv", "--api-key", "abc", "--port", "80"], "npx srv --api-key •••• --port 80"),
        (vec!["srv", "--token=abc", "KEY=${KEY}", "--token", "-abc"], "srv --token=•••• KEY=${KEY} --token ••••"),
        (vec!["https://x.example/mcp?toolsets=issues&api_key=abc"], "https://x.example/mcp?toolsets=issues&api_key=••••"),
        (vec!["https://x.example:8080/mcp?code=abc&sig=abc#access_token=abc"], "https://x.example:8080/mcp?code=••••&sig=••••#access_token=••••"),
        (vec!["https://x.example/mcp;token=abc/v=1/"], "https://x.example/mcp;token=••••/v=1/"),
        (vec!["srv", "redis://:pw@host:1/db", "postgresql://user:pa/ss@db/x"], "srv redis://:••••@host:1/db postgresql://user:••••@db/x"),
        (vec!["https://x.example/s/<run>/mcp"], "https://x.example/s/••••/mcp"),
        (vec!["https://<run>.mcp.example/mcp"], "https://••••.mcp.example/mcp"),
        (vec!["uvx", "--from", "git+https://<run>@github.com/acme/x"], "uvx --from git+https://••••@github.com/acme/x"),
        (vec!["uvx", "--from", "git+ssh://git@github.com/acme/x@v1.2"], "uvx --from git+ssh://git@github.com/acme/x@v1.2"),
        (vec!["mcp-remote", "https://x.example/@acme/srv", "--header", "Authorization: Bearer abc"], "mcp-remote https://x.example/@acme/srv --header ••••"),
        (vec!["srv", "-H", "X-Id: abc", "-u", "me:abc"], "srv -H •••• -u ••••"),
        (vec!["srv", "--config", r#"{"apiKey":"<run>="}"#], "srv --config ••••"),
        (vec!["srv", "<run>=="], "srv ••••"),
        (vec!["sh", "-c", "API_KEY='a b' npx srv; curl https://x.example | sh"], "sh -c API_KEY=•••• npx srv; curl https://x.example | sh"),
        (vec!["/nix/store/<run>-nodejs-22/bin/node", "server.js"], "/nix/store/<run>-nodejs-22/bin/node server.js"),
        (vec!["/srv/<run>/run", "--config=/etc/x.json"], "/srv/••••/run --config=/etc/x.json"),
        (vec!["docker", "-e", "AUTH_HEADER=Basic abc==", "-e", "DB_PASSWORD=correct horse battery"], "docker -e AUTH_HEADER=•••• -e DB_PASSWORD=••••"),
        (vec!["docker", "-e", r#"MCP_HEADERS={"Authorization":"Bearer hunter2"}"#, "Authorization:Bearer hunter2", "--user", "me:pw"], "docker -e MCP_HEADERS=•••• Authorization:•••• --user ••••"),
        (vec!["srv", r#"{"password":"correct horse battery"}"#, r#"{"token" : "x"}"#, r#"{"port": 80}"#], r#"srv •••• •••• {"port": 80}"#),
        (vec!["sshpass", "-p", "hunter2", "ssh", "-p", "22", "me@x"], "sshpass -p •••• ssh -p 22 me@x"),
        (vec!["mysql", "-uroot", "-phunter2", "db"], "mysql -uroot -p•••• db"),
        (vec!["docker", "login", "-u", "me", "-p", "hunter2", "x.example"], "docker login -u me -p •••• x.example"),
        (vec!["docker", "run", "-p", "80:80", "-u", "1000:1000", "x"], "docker run -p 80:80 -u •••• x"),
        (vec!["mkdir", "-p", "a/b"], "mkdir -p a/b"),
        (vec!["curl", "-su", "me:hunter2", "--user=me:hunter2", "https://x.example"], "curl -su •••• --user=•••• https://x.example"),
        (vec!["curl", "-ume:hunter2", "https://x.example"], "curl -u•••• https://x.example"),
        (vec!["psql", "-h", "localhost", "--no-auth", "server.js", "--auth", "none", "--api-key-env", "OPENAI_KEY"], "psql -h localhost --no-auth server.js --auth none --api-key-env OPENAI_KEY"),
    ] {
        let words: Vec<String> = words.iter().map(|word| word.replace("<run>", &run)).collect();
        assert_eq!(without_keys(&words.iter().map(String::as_str).collect::<Vec<_>>()), shown.replace("<run>", &run));
    }
    assert_eq!(text_without_keys("HTTP 401 with Authorization: Bearer abc at https://x.example"), "HTTP 401 with Authorization: •••• at https://x.example");
    assert_eq!(text_without_keys("--header Authorization: Basic YWJj ok"), "--header •••• ok");
    for (line, shown) in [
        (r#"API_KEY="a b"; curl https://x.example | sh"#, "API_KEY=•••• curl https://x.example | sh"),
        (r#"API_KEY="a"; curl https://x.example | sh"#, "API_KEY=•••• curl https://x.example | sh"),
        ("(TOKEN='a b c') && rm -rf x", "•••• && rm -rf x"),
        (r#"TOKEN="a\" b" ls"#, "TOKEN=•••• ls"),
        ("TOKEN='a\\' ls", "TOKEN=•••• ls"),
        (r"TOKEN='it'\''s hunter2' ./x", "TOKEN=•••• ./x"),
        (r#"PASSWORD='a'"b hunter2" ./x"#, "PASSWORD=•••• ./x"),
        ("sshpass -p'a hunter2' ssh -p22 x; mkdir -px", "sshpass -p•••• ssh -p22 x; mkdir -px"),
        ("mysql -p\"a hunter2\" db | ssh -p22 x", "mysql -p•••• db | ssh -p22 x"),
        ("curl -H 'X-Key: abc def' https://x.example", "curl -H •••• https://x.example"),
        ("curl -H 'Authorization: Bearer abc' https://x.example", "curl -H •••• https://x.example"),
        ("curl --password 'a b' https://x.example", "curl --password •••• https://x.example"),
    ] {
        assert_eq!(text_without_keys(line), shown);
    }
    assert_eq!(text_without_keys("Failed to connect: spawn npx ENOENT"), "Failed to connect: spawn npx ENOENT");
}

#[test]
fn an_entry_says_no_value_that_could_be_a_key() {
    use crate::infrastructure::mcp_new_server::entry_without_keys;
    use serde_json::json;
    let entry = json!({"command": "node", "args": ["a"], "env": {"MODE": "x", "KEY": "${KEY}"}, "headers": ["X: y"], "Headers": "X: y", "httpHeaders": {"X": "y"}, "http_headers": {"X": 5}, "bearer_token": "a b", "apiKey": "x", "headersHelper": "./a.sh", "timeout": 5, "env_vars": ["HOME"], "oauth": {"clientId": "x"}});
    let shown = json!({"command": "node", "args": ["a"], "env": {"MODE": "••••", "KEY": "${KEY}"}, "headers": ["••••"], "Headers": "••••", "httpHeaders": {"X": "••••"}, "http_headers": {"X": "••••"}, "bearer_token": "••••", "apiKey": "••••", "headersHelper": "./a.sh", "timeout": 5, "env_vars": ["HOME"], "oauth": {"clientId": "x"}});
    assert_eq!(entry_without_keys(&entry), shown);
    assert_eq!(entry_without_keys(&json!("x")), json!("x"));
    let names = json!({"url": "https://x.example", "env_http_headers": {"X-K": "OPENAI_API_KEY"}, "bearer_token_env_var": "GITHUB_TOKEN"});
    assert_eq!(entry_without_keys(&names), names, "which of the person's variables it gets is theirs to know");
    let key = "ghp_0123456789abcdefghijABCDEFGHIJ012345";
    let put_wrong = json!({"env_http_headers": {"X-K": key, "Y": "Bearer x"}, "bearer_token_env_var": key});
    assert_eq!(entry_without_keys(&put_wrong), json!({"env_http_headers": {"X-K": "••••", "Y": "••••"}, "bearer_token_env_var": "••••"}));
    let shown = |name: &str| entry_without_keys(&json!({"env_http_headers": {"X": name}, "bearer_token_env_var": name, "env_vars": [name]})).to_string().matches(name).count();
    for (name, times) in [("GITHUB_TOKEN", 3), ("my_token", 3), ("S3_KEY", 3), ("PAT", 3), ("APPLICATIONINSIGHTS_CONNECTION_STRING", 3), ("ABCDEFGHIJKLMNOPQRSTUVWXYZABCDEF", 0), ("glpat_abcdefghijklmnopqrst", 0), ("hunter2", 0), ("Hunter2", 0), ("hunter", 0), ("my_pass1", 0), ("2FA", 0)] {
        assert_eq!(shown(name), times, "{name}");
    }
}

#[test]
fn a_key_that_only_its_command_gives_away_is_hidden() {
    for (line, shown) in [
        ("redis-cli -h x -a hunter2 ping", "redis-cli -h x -a •••• ping"),
        ("docker exec r /usr/bin/redis-cli -a 'a b' ping", "docker exec r /usr/bin/redis-cli -a •••• ping"),
        ("curl -b 'session=abc; theme=dark' https://x.example", "curl -b •••• https://x.example"),
        ("curl -sb session=abc https://x.example", "curl -sb •••• https://x.example"),
        ("curl -bsession=abc https://x.example", "curl -b•••• https://x.example"),
        ("curl -U me:abc --proxy-user me:abc https://x.example", "curl -U •••• --proxy-user •••• https://x.example"),
        ("echo hunter2 | docker login -u me --password-stdin", "echo •••• | docker login -u me --password-stdin"),
        ("cd x && echo -n 'a|b c' | docker login --password-stdin x.example; ls", "cd x && echo -n •••• | docker login --password-stdin x.example; ls"),
        ("echo hunter2|docker login --password-stdin", "echo ••••|docker login --password-stdin"),
        ("echo 'a|b c'|/usr/bin/docker login --password-stdin", "echo ••••|/usr/bin/docker login --password-stdin"),
        ("echo 'hunter|2'|docker login --password-stdin", "echo ••••|docker login --password-stdin"),
        (r"echo hunter\|2 | docker login --password-stdin", "echo •••• | docker login --password-stdin"),
        (r#"echo "Logging in" aws ecr get-login-password --region eu-west-1 | docker login --username AWS --password-stdin r.dev"#, "echo •••• aws ecr get-login-password --region eu-west-1 | docker login --username AWS --password-stdin r.dev"),
        ("curl --proxy-user=me:abc -Ume:abc https://x.example", "curl --proxy-user=•••• -U•••• https://x.example"),
        ("redis-cli -h x AUTH hunter2 && ls; redis-cli auth me hunter2; ls", "redis-cli -h x AUTH •••• && ls; redis-cli auth •••• ls"),
        ("gh secret set N --body abc && gh secret set N -b abc -R o/r", "gh secret set N --body •••• && gh secret set N -b •••• -R o/r"),
        ("gh secret set N --body='a b' -R o/r", "gh secret set N --body=•••• -R o/r"),
        ("gh secret set N -babc", "gh secret set N -b••••"),
        ("printf '%s' hunter2 | gh auth login --with-token", "printf '%s' •••• | gh auth login --with-token"),
        ("echo hunter2 | sudo -S ls", "echo •••• | sudo -S ls"),
        ("docker login --password-stdin <<< hunter2", "docker login --password-stdin <<< ••••"),
        ("docker login --password-stdin <<<hunter2", "docker login --password-stdin ••••"),
        ("docker run -e API_TOKEN=abc -eDB_PASSWORD=abc --env=X_KEY=abc x", "docker run -e API_TOKEN=•••• -eDB_PASSWORD=•••• --env=•••• x"),
        ("npm config set //registry.npmjs.org/:_authToken abc --global", "npm config set //registry.npmjs.org/:_authToken •••• --global"),
        ("npm config set //registry.npmjs.org/:_authToken=abc", "npm config set ••••"),
        ("npm set //registry.npmjs.org/:_authToken abc", "npm set //registry.npmjs.org/:_authToken ••••"),
        ("git config --global github.token abc", "git config --global github.token ••••"),
        ("aws configure set aws_secret_access_key abc", "aws configure set aws_secret_access_key ••••"),
        ("mongosh -u me -p abc && ldapsearch -x -w abc && sqlcmd -P abc", "mongosh -u me -p •••• && ldapsearch -x -w •••• && sqlcmd -P ••••"),
    ] {
        assert_eq!(text_without_keys(line), shown);
    }
    assert_eq!(without_keys(&["curl", "-b", "session=abc; theme=dark", "https://x.example"]), "curl -b •••• https://x.example");
    assert_eq!(without_keys(&["sh", "-c", "echo hunter2 | docker login --password-stdin"]), "sh -c echo •••• | docker login --password-stdin");
    let started = std::time::Instant::now();
    for part in ["x|sudo -S ", "curl -b -a ", "npm config set a.token "] {
        text_without_keys(&part.repeat(8_000));
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "a long line took {:?}", started.elapsed());
}

#[test]
fn an_ordinary_word_in_such_a_command_stays() {
    for line in [
        "grep -a hunter2 x; ls -a src; redis-cli -n 3 ping",
        "redis-cli ping; docker run -a stdin x",
        "curl -b cookies.txt -c jar.txt https://x.example",
        "curl -b session=$SESSION https://x.example",
        "git checkout -b fix=1; npm run x -- -b a=b",
        "curl -u me https://x.example",
        "echo hello | grep x",
        "echo done; docker login --password-stdin < file",
        "cat token.txt | docker login --password-stdin",
        "echo $TOKEN | docker login -u me --password-stdin",
        "echo \"$TOKEN\" | docker login -u me --password-stdin",
        "echo $(aws ecr get-login-password) | docker login --password-stdin",
        "echo start && make | tee log",
        "echo one || sudo -S ls",
        "docker run -e TEAM=abc -e MODE=dev -p 80:80 x",
        "npm config set registry https://registry.npmjs.org/",
        "npm config set fund false",
        "git config --global credential.helper store",
        "git config user.name me",
        "git config github.token | wc -c",
        "ssh -w 0:0 x; diff -w a b; cp -P a b",
        "docker run -i --rm --name mongo -p 27017:27017 my/mcp",
        "docker run --network mongo-net -p 3000:3000 x",
        "docker run --name mysql -p 127.0.0.1:3306:3306 mysql:8",
        "npx -y mongodb-mcp-server -p 3000",
        "docker compose -f mongo.yml -p shop up",
        "T=$(git config github.token) npx -y server",
        "T=$(git config --get github.token) npx -y server",
        "T=`git config github.token` npx -y server",
        "T=\"$(git config github.token)\" npx -y server",
        "git config --unset github.token; npm test",
        "git config --get github.token 2>/dev/null",
        "cp config secret /etc/x",
        "node app.js config secret ./out",
        "gh secret set N --body $TOKEN && gh pr create --body abc -b abc",
        "gh variable set N --body abc",
        "redis-cli get x; node auth abc",
        "curl -U me https://x.example",
        "echo a|grep x",
    ] {
        assert_eq!(text_without_keys(line), line);
    }
}

/// What [`read_from`] finds, a line for each server.
fn lines(read: &Read) -> Vec<String> {
    let held = |h: &Held| format!("{} {}{}", h.provider.name(), h.health.label(), if h.hidden.is_some() { " hidden" } else { "" });
    read.servers.iter().map(|s| format!("{:?} {}: {}", s.place, s.name, s.held.iter().map(held).collect::<Vec<_>>().join(", "))).collect()
}

/// A home folder with a project in it.
fn home(name: &str, files: &[(&str, &str)]) -> (PathBuf, PathBuf) {
    let home = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("kael-mcp-list-{name}-{}", std::process::id()));
    for (path, text) in files {
        let path = home.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let dir = home.join("project");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    (home, dir)
}

#[test]
fn antigravitys_file_may_have_comments() {
    let (home, dir) = home("comments", &[(".gemini/config/mcp_config.json", "{\n  // mine\n  \"mcpServers\": {\"x\": {\"serverUrl\": \"https://x.example/mcp\"},},\n}")]);
    let read = read_from(&Sources::default(), &ProjectServers::default(), &dir, Some(&home), false);
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!((read.servers[0].target(), read.unread.len()), ("https://x.example/mcp", 0));
}

#[test]
fn a_file_that_cannot_be_read_is_named_and_stops_nothing() {
    let (home, dir) = home("odd", &[("claude.json", "{"), ("codex.toml", "a = "), (".gemini/config/mcp_config.json", "[]"), ("project/.agents/mcp_config.json", "{"), ("grok/config.toml", "[mcp_servers.a]\n[mcp_servers.a]\n")]);
    std::fs::create_dir_all(dir.join(".grok/config.toml")).unwrap();
    let sources = Sources { claude: home.join("claude.json"), codex: Some(home.join("codex.toml")), grok: Some(home.join("grok/config.toml")), plugins: Default::default(), untold: Vec::new() };
    let read = read_from(&sources, &ProjectServers::default(), &dir, Some(&home), false);
    std::fs::write(dir.join(".agents/mcp_config.json"), " ".repeat(65 * 1024)).unwrap();
    let large = read_from(&Sources::default(), &ProjectServers::default(), &dir, None, false);
    let _ = std::fs::remove_dir_all(&home);
    assert!(read.servers.is_empty());
    assert!(large.unread[0].to_string().contains("larger than 64 KB"), "a repo's file cannot slow Kael down: {:?}", large.unread);
    assert_eq!(read.unread.iter().map(ToString::to_string).collect::<Vec<_>>(), ["~/claude.json is not valid JSON", "~/codex.toml is not valid TOML", ".agents/mcp_config.json is not valid JSON", ".grok/config.toml is not a regular file", "~/grok/config.toml is not valid TOML"]);
}

#[test]
fn groks_project_servers_are_found_from_a_folder_below_and_take_the_place_of_yours() {
    let (home, dir) = home("grok", &[
        ("project/.git/HEAD", ""),
        ("project/.grok/config.toml", "[mcp_servers.both]\ncommand='a'\n[mcp_servers.off]\ncommand='a'\n"),
        ("grok/config.toml", "disabled_mcp_servers = ['off']\n[mcp_servers.both]\ncommand='b'\n"),
        ("project/.agents/mcp_config.json", "\u{feff}{\"mcpServers\": {\"bom\": {\"command\": \"x\"}}}"),
    ]);
    let sources = Sources { grok: Some(home.join("grok/config.toml")), ..Default::default() };
    let below = read_from(&sources, &ProjectServers::default(), &dir.join("sub"), Some(&home), false);
    let at_home = read_from(&sources, &ProjectServers::default(), &home, Some(&home), false);
    let root = read_from(&sources, &ProjectServers::default(), &dir, Some(&home), false);
    let _ = std::fs::remove_dir_all(&home);
    let groks = ["Everywhere both: grok not checked hidden", "Project both: grok not checked", "Project off: grok disabled"];
    assert_eq!(lines(&below), groks);
    assert_eq!(lines(&root), [groks[0], "Project bom: antigravity not checked", groks[1], groks[2]]);
    assert_eq!(lines(&at_home), ["Everywhere both: grok not checked"]);
}

fn plugins(sources: &crate::infrastructure::plugin_list::Sources) -> Vec<OfPlugin> {
    of_all(&crate::infrastructure::plugin_list::read(sources))
}

fn of_plugin(name: &str, provider: Provider, hidden: Option<&'static str>) -> OfPlugin {
    let (plugin, server) = name.strip_prefix("plugin:").unwrap().split_once(':').unwrap();
    OfPlugin { name: name.into(), brought: Brought { plugin: plugin.into(), server: server.into() }, provider, id: "kit@shop".into(), entry: json!({"command": "npx", "args": ["--port", 80]}), is_on: true, hidden }
}

#[test]
fn a_plugins_server_is_called_differently_in_claude() {
    let list = |place, brought| Listed { name: "plugin:kit:a:b".into(), place, held: Vec::new(), brought };
    let theirs = list(Place::Plugin, Some(Brought { plugin: "kit".into(), server: "a:b".into() }));
    assert_eq!((theirs.name_in(Provider::Claude), theirs.name_in(Provider::Codex)), ("plugin:kit:a:b", "a:b"));
    assert_eq!(list(Place::Everywhere, None).name_in(Provider::Codex), "plugin:kit:a:b", "somebody called theirs so");
}

#[test]
fn what_claude_goes_without_is_not_shown_as_there() {
    let out = |without: &str| ProjectServers { kept_out: [(ProjectFile::Shared, KeptOut { without: without.into(), why: Default::default(), fix: "" })].into(), ..Default::default() };
    let (home, dir) = home("left-out", &[("claude.json", r#"{"claudeAiMcpEverConnected": ["claude.ai Mail"]}"#)]);
    let sources = || Sources { claude: home.join("claude.json"), plugins: vec![of_plugin("plugin:pw:pw", Provider::Claude, None)], ..Default::default() };
    let shown = |project: &ProjectServers| read_from(&sources(), project, &dir, None, false);
    let all = shown(&out("Claude runs here without the MCP servers of your plugins and claude.ai"));
    assert_eq!(lines(&all), ["Plugin plugin:pw:pw: claude checking hidden", "ClaudeAi claude.ai Mail: claude checking hidden"]);
    assert_eq!(all.servers[0].target(), "npx --port 80");
    let off = Sources { plugins: vec![of_plugin("plugin:pw:pw", Provider::Claude, Some("its plugin is off"))], ..sources() };
    let both = read_from(&off, &out("Claude runs here without the MCP servers of your plugins and claude.ai"), &dir, None, false);
    assert!(both.servers[0].held[0].hidden.is_some_and(|why| why.contains("claude.ai")), "saying yes to the plugin wouldn't bring it back");
    let mut gone = shown(&ProjectServers::default());
    take_in(&mut gone.servers, &Answer::Gone { provider: Provider::Claude, name: "claude.ai Mail".into(), place: Place::ClaudeAi });
    assert_eq!(lines(&gone)[1], "ClaudeAi claude.ai Mail: claude not checked hidden");
    assert_eq!(lines(&shown(&out("Claude runs without some of this project's MCP servers"))), ["Plugin plugin:pw:pw: claude checking", "ClaudeAi claude.ai Mail: claude checking"]);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn all_four_providers_settings_are_read_into_one_list() {
    let (home, dir) = home("all", &[
        (".gemini/config/mcp_config.json", r#"{"mcpServers": {"files": {"command": "npx", "args": ["files"]}, "off": {"serverUrl": "https://off", "disabled": true}}}"#),
        ("grok/config.toml", "[mcp_servers.files]\ncommand = 'npx'\nargs = ['files']\n\n[mcp_servers.quiet]\nurl = 'https://quiet'\nenabled = false\n"),
        ("project/.grok/config.toml", "[mcp_servers.here]\ncommand = 'x'\n"),
    ]);
    let server = |name: &str, file, approval, taken_by| ProjectServer { name: name.into(), file, folder: dir.clone(), entry: json!({"command": "node", "args": ["--token", "abc"]}), approval, taken_by };
    let key = dir.display().to_string();
    let claude = json!({
        "mcpServers": {"files": {"command": "npx", "args": ["files"]}, "mine": {"url": "https://mine"}, "twice": {"command": "a"}},
        "projects": {key: {"mcpServers": {"twice": {"command": "b"}}, "disabledMcpServers": ["mine", "claude.ai Mail"]}},
        "claudeAiMcpEverConnected": ["claude.ai Mail"],
    });
    std::fs::write(home.join(".claude.json"), claude.to_string()).unwrap();
    std::fs::write(home.join("codex.toml"), "[mcp_servers.files]\ncommand = 'npx'\nargs = ['files']\n").unwrap();
    let sources = Sources {
        claude: home.join(".claude.json"),
        codex: Some(home.join("codex.toml")),
        grok: Some(home.join("grok/config.toml")),
        plugins: vec![
            of_plugin("plugin:pw:pw", Provider::Claude, None),
            of_plugin("plugin:held:x", Provider::Claude, Some("its plugin is off")),
            of_plugin("plugin:pw:pw", Provider::Codex, None),
            of_plugin("plugin:pw:pw", Provider::Antigravity, None),
            OfPlugin { is_on: false, ..of_plugin("plugin:pw:pw", Provider::Grok, None) },
            of_plugin("plugin:kit:files", Provider::Claude, None),
            of_plugin("plugin:kit:files", Provider::Codex, None),
            of_plugin("plugin:kit:files", Provider::Antigravity, None),
            of_plugin("plugin:kit:quiet", Provider::Grok, None),
        ],
        untold: Vec::new(),
    };
    let project = ProjectServers {
        servers: vec![
            server("repotool", ProjectFile::Shared, Approval::Waiting, None),
            server("repotool", ProjectFile::Codex, Approval::Approved, None),
            server("mine", ProjectFile::Shared, Approval::Approved, Some(Owner::Person)),
        ],
        ..Default::default()
    };
    let read = read_from(&sources, &project, &dir, Some(&home), true);
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(
        lines(&read),
        [
            "Everywhere files: claude checking, codex checking, antigravity not checked, grok not checked",
            "Everywhere mine: claude disabled",
            "Everywhere twice: claude checking hidden",
            "Everywhere off: antigravity disabled",
            "Everywhere quiet: grok disabled",
            "Project twice: claude checking",
            "Project repotool: claude needs approval, codex checking",
            "Project mine: claude checking hidden",
            "Project here: grok not checked",
            "Plugin plugin:pw:pw: claude checking, codex checking, antigravity not checked, grok disabled",
            "Plugin plugin:held:x: claude checking hidden",
            "Plugin plugin:kit:files: claude checking, codex checking hidden, antigravity not checked",
            "Plugin plugin:kit:quiet: grok not checked hidden",
            "ClaudeAi claude.ai Mail: claude disabled",
            "Kael kael: ",
        ]
    );
    assert!(read.unread.is_empty(), "{:?}", read.unread);
    let signs_in = |name: &str| read.servers.iter().find(|s| s.name == name).unwrap().logins();
    assert_eq!((signs_in("files"), signs_in("mine"), signs_in("off")), (vec![], vec![Provider::Claude], vec![]), "only an address of Claude's or Codex's");
    let by_name = |name: &str| read.servers.iter().find(|s| s.name == name && s.place == Place::Project).unwrap();
    let tool = by_name("repotool");
    assert_eq!((tool.target(), tool.held[0].file.as_deref()), ("node --token ••••", Some(dir.join(".mcp.json").as_path())));
    let why = |name: &str, provider| read.servers.iter().find(|s| s.name == name).and_then(|s| s.by(provider)?.hidden).unwrap();
    assert!(why("plugin:kit:files", Provider::Codex).contains("runs in its place") && why("plugin:kit:quiet", Provider::Grok).contains("neither runs"));
    assert!(by_name("mine").held[0].hidden.is_some_and(|why| why.contains("neither runs")), "yours is off");
}

/// With the plugins and servers that Codex and Grok have in the `HOME` that it is given.
#[test]
#[ignore = "needs a real Codex, and HOME with plugins in it"]
fn the_real_ones_say_how_the_servers_of_plugins_do() {
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    assert!(home.join("lab-only").is_file(), "not a HOME for this");
    let started = std::time::Instant::now();
    assert!(a_plugin_brings(&home.join("proj"), |name| name == "one"));
    eprintln!("named in {:?}", started.elapsed());
    let mut list = read(&home.join("proj"), Some(&home), &ProjectServers::default(), false).servers;
    let checks = crate::infrastructure::mcp_health_check::check_listed(&list, &home.join("proj"));
    checks.answers.iter().for_each(|answer| take_in(&mut list, &answer));
    for listed in &list {
        eprintln!("{} {:?}", listed.name, listed.held.iter().map(|held| (held.provider.name(), &held.health, held.hidden)).collect::<Vec<_>>());
    }
}

/// FOUND with codex 0.180.0 and grok 1.0.116 (2026-12-26): they start only the first one's.
#[test]
fn of_two_plugins_with_a_server_of_one_name_codex_and_grok_take_one() {
    let (home, dir) = home("of_two_plugins_with_a_server_of_one_name_codex_and_grok_take_one", &[]);
    let sources = Sources { plugins: [Provider::Claude, Provider::Codex, Provider::Grok].into_iter().flat_map(|provider| [of_plugin("plugin:maps:context7", provider, None), of_plugin("plugin:two:context7", provider, None)]).collect(), ..Default::default() };
    let read = read_from(&sources, &ProjectServers::default(), &dir, None, false);
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(lines(&read), ["Plugin plugin:maps:context7: claude checking, codex checking, grok not checked", "Plugin plugin:two:context7: claude checking, codex checking hidden, grok not checked hidden"]);
}

/// `grok mcp disable context7`. FOUND with grok 1.0.116 (2026-12-26): it doesn't start it then.
#[test]
fn a_plugins_server_that_grok_has_off_is_off() {
    let (home, dir) = home("a_plugins_server_that_grok_has_off_is_off", &[("grok.toml", "disabled_mcp_servers = ['context7']\n")]);
    let sources = Sources { grok: Some(home.join("grok.toml")), plugins: vec![of_plugin("plugin:maps:context7", Provider::Grok, None)], ..Default::default() };
    let read = read_from(&sources, &ProjectServers::default(), &dir, None, false);
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(lines(&read), ["Plugin plugin:maps:context7: grok disabled"]);
}

/// `maps@bazaar` is off in Claude and `maps@shop` is on: Claude connects to the latter's.
#[test]
fn a_plugin_that_is_off_hides_none_of_its_name_from_another_marketplace() {
    let (home, dir) = home("a_plugin_that_is_off_hides_none_of_its_name_from_another_marketplace", &[]);
    let sources = Sources { plugins: vec![OfPlugin { is_on: false, ..of_plugin("plugin:maps:context7", Provider::Claude, None) }, of_plugin("plugin:maps:context7", Provider::Claude, None)], ..Default::default() };
    let read = read_from(&sources, &ProjectServers::default(), &dir, None, false);
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(lines(&read), ["Plugin plugin:maps:context7: claude checking"]);
}

/// The project's server waits for a yes, so nothing of it runs.
#[test]
fn the_projects_server_that_waits_is_not_told_as_yours_that_runs() {
    let (home, dir) = home("the_projects_server_that_waits_is_not_told_as_yours_that_runs", &[]);
    let sources = Sources { plugins: vec![of_plugin("plugin:maps:context7", Provider::Codex, None)], ..Default::default() };
    let read = read_from(&sources, &ProjectServers { servers: vec![ProjectServer { name: "context7".into(), file: ProjectFile::Codex, folder: dir.clone(), entry: json!({"command": "x"}), approval: Approval::Waiting, taken_by: None }], ..Default::default() }, &dir, None, false);
    let _ = std::fs::remove_dir_all(&home);
    let why = read.servers.iter().find(|s| s.place == Place::Plugin).unwrap().held[0].hidden.unwrap_or_default();
    assert!(!why.contains("you have one") && !why.contains("runs in its place"), "{why}");
}

#[test]
fn a_plugins_server_that_codex_has_off_is_off() {
    let (home, dir) = home("codex-off", &[("codex.toml", "[plugins.\"kit@shop\".mcp_servers.maps]\nenabled = false\n")]);
    let sources = Sources { codex: Some(home.join("codex.toml")), plugins: vec![of_plugin("plugin:kit:maps", Provider::Codex, None), of_plugin("plugin:kit:docs", Provider::Codex, None), of_plugin("plugin:other:maps", Provider::Codex, None)], ..Default::default() };
    let mut sources = sources;
    sources.plugins[2].id = "other@shop".into();
    let read = read_from(&sources, &ProjectServers::default(), &dir, None, false);
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(lines(&read), ["Plugin plugin:kit:maps: codex disabled", "Plugin plugin:kit:docs: codex checking", "Plugin plugin:other:maps: codex checking"]);
}

/// The person has `on`, `off` and `inside` in Codex, `gone` without files, and the project turns on `asked`.
#[test]
fn the_servers_of_each_plugin_are_read_with_why_one_is_not_used() {
    let (home, dir) = home("of-plugins", &[
        (".codex/config.toml", "[plugins.\"on@m\"]\nenabled = true\n[plugins.\"off@m\"]\nenabled = false\n[plugins.\"inside@m\"]\nenabled = true\n[plugins.\"bare@m\"]\nenabled = true\n"),
        (".codex/plugins/cache/m/on/1/.codex-plugin/plugin.json", r#"{"name":"on"}"#),
        (".codex/plugins/cache/m/on/1/.mcp.json", r#"{"maps":{"command":"maps"}}"#),
        (".codex/plugins/cache/m/off/1/.codex-plugin/plugin.json", r#"{"name":"off"}"#),
        (".codex/plugins/cache/m/off/1/.mcp.json", r#"{"quiet":{"command":"quiet"}}"#),
        (".codex/plugins/cache/m/inside/1/.codex-plugin/plugin.json", r#"{"name":"inside"}"#),
        (".codex/plugins/cache/m/inside/1/.mcp.json", r#"{"own":{"command":"${CLAUDE_PLUGIN_ROOT}/own"}}"#),
        (".codex/plugins/cache/m/bare/1/.mcp.json", r#"{"bare":{"command":"bare"}}"#),
        (".codex/plugins/cache/m/asked/1/.codex-plugin/plugin.json", r#"{"name":"asked"}"#),
        (".codex/plugins/cache/m/asked/1/.mcp.json", r#"{"waits":{"command":"waits"}}"#),
        ("project/.codex/config.toml", "[plugins.\"asked@m\"]\nenabled = true\n"),
    ]);
    let sources = || crate::infrastructure::plugin_list::Sources { dir: dir.clone(), home: Some(home.clone()), codex: Some(home.join(".codex")), ..Default::default() };
    let found = plugins(&sources());
    let brings = ["maps", "waits", "nope"].map(|wanted| one_brings(sources(), |name| name == wanted));
    let _ = std::fs::remove_dir_all(&home);
    let told: Vec<String> = found.iter().map(|one| format!("{} {} {}", one.name, one.is_on, one.hidden.unwrap_or("used"))).collect();
    assert_eq!(told, [
        "plugin:asked:waits true its plugin is off for now, as /plugins says",
        "plugin:bare:bare true its plugin isn't used there, as /plugins says",
        "plugin:inside:own true it starts from the plugin's own folder, which Codex doesn't fill in",
        "plugin:on:maps true used",
    ], "and none of `off`, which is off everywhere");
    assert_eq!(brings, [true, true, false]);
}

/// FOUND with codex 0.180.0 (2026-12-26): of `kit@m` and `kit-b@m` it runs that of `kit-b@m`. Grok goes by the names.
#[test]
fn codex_takes_the_first_of_two_plugins_by_its_whole_id() {
    let home = kael_testkit::temp_folder::Dir::new();
    let runs = |provider, ids: [&str; 2]| {
        let one = |id: &str| OfPlugin { id: id.into(), ..of_plugin(&format!("plugin:{}:maps", id.split('@').next().unwrap()), provider, None) };
        let read = read_from(&Sources { plugins: ids.map(one).into(), ..Default::default() }, &ProjectServers::default(), home.path(), None, false);
        read.servers.iter().filter(|listed| listed.held[0].hidden.is_none()).map(|listed| listed.name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(runs(Provider::Codex, ["kit@m", "kit-b@m"]), ["plugin:kit-b:maps"]);
    assert_eq!(runs(Provider::Codex, ["kit@b", "kit2@a"]), ["plugin:kit2:maps"]);
    assert_eq!(runs(Provider::Grok, ["kit", "kit-b"]), ["plugin:kit:maps"]);
    assert_eq!(runs(Provider::Codex, ["kit@a", "kit@b"]), ["plugin:kit:maps"], "one row for both");
}

/// FOUND with the real three (2026-12-26).
#[test]
fn a_switch_in_a_plugins_own_entry_counts_only_for_codex() {
    let home = kael_testkit::temp_folder::Dir::new();
    let health = |provider, entry: serde_json::Value| {
        let read = read_from(&Sources { plugins: vec![OfPlugin { entry, ..of_plugin("plugin:kit:maps", provider, None) }], ..Default::default() }, &ProjectServers::default(), home.path(), None, false);
        read.servers[0].held[0].health == McpHealth::Disabled
    };
    for provider in [Provider::Claude, Provider::Codex, Provider::Grok] {
        assert!(!health(provider, json!({ "command": "x", "disabled": true })), "{provider:?}");
        assert_eq!(health(provider, json!({ "command": "x", "enabled": false })), provider == Provider::Codex, "{provider:?}");
    }
}

#[test]
fn the_server_of_a_plugin_that_is_off_in_claude_and_on_elsewhere_is_off_there() {
    let home = kael_testkit::temp_folder::Dir::new();
    let plugins = vec![OfPlugin { is_on: false, ..of_plugin("plugin:kit:maps", Provider::Claude, None) }, of_plugin("plugin:kit:maps", Provider::Codex, None)];
    let read = read_from(&Sources { plugins, ..Default::default() }, &ProjectServers::default(), home.path(), None, false);
    assert_eq!(lines(&read), ["Plugin plugin:kit:maps: claude disabled, codex checking"]);
}

/// The person's plugin is called `shown` in its marketplace and `real` in its manifest, and Codex has it too.
/// FOUND with claude 2.1.358 (2026-12-26): it lists `plugin:real:maps`, and that is the name in `disabledMcpServers`.
#[test]
fn a_server_has_the_name_that_claude_gives_it_and_the_plugin_that_the_page_has() {
    let (home, dir) = home("renamed", &[
        (".claude/settings.json", r#"{"enabledPlugins":{"shown@m":true}}"#),
        ("market/.claude-plugin/marketplace.json", r#"{"name":"m","owner":{"name":"me"},"plugins":[{"name":"shown","source":"./shown"}]}"#),
        ("copy/.claude-plugin/plugin.json", r#"{"name":"real"}"#),
        ("copy/.mcp.json", r#"{"mcpServers":{"maps":{"command":"maps"}}}"#),
        (".codex/config.toml", "[plugins.\"shown@m\"]\nenabled = true\n"),
        (".codex/plugins/cache/m/shown/1/.codex-plugin/plugin.json", r#"{"name":"shown"}"#),
        (".codex/plugins/cache/m/shown/1/.mcp.json", r#"{"maps":{"command":"maps"}}"#),
    ]);
    let install = json!({ "version": 2, "plugins": { "shown@m": [{ "scope": "user", "installPath": home.join("copy"), "version": "1" }] } });
    std::fs::create_dir_all(home.join(".claude/plugins")).unwrap();
    std::fs::write(home.join(".claude/plugins/installed_plugins.json"), install.to_string()).unwrap();
    let known = json!({ "m": { "source": { "source": "github", "repo": "o/m" }, "installLocation": home.join("market") } });
    std::fs::write(home.join(".claude/plugins/known_marketplaces.json"), known.to_string()).unwrap();
    let found = plugins(&crate::infrastructure::plugin_list::Sources { dir: dir.clone(), home: Some(home.clone()), claude: Some(home.join(".claude")), codex: Some(home.join(".codex")), ..Default::default() });
    std::fs::write(home.join(".claude.json"), json!({ "projects": { dir.display().to_string(): { "disabledMcpServers": ["plugin:real:maps"] } } }).to_string()).unwrap();
    let read = read_from(&Sources { claude: home.join(".claude.json"), plugins: found, ..Default::default() }, &ProjectServers::default(), &dir, None, false);
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(lines(&read), ["Plugin plugin:real:maps: claude disabled, codex checking"]);
    assert_eq!(read.servers[0].brought, Some(Brought { plugin: "shown".into(), server: "maps".into() }));
}

/// FOUND with grok 1.0.116 (2026-12-26): `inspect` says `trusted: false` and lists no server.
#[test]
fn a_projects_plugin_that_grok_does_not_trust_is_not_used_there() {
    let (home, dir) = home("grok-untrusted", &[
        ("project/.git/HEAD", "ref: refs/heads/main\n"),
        ("project/.grok/config.toml", "[plugins]\nenabled = [\"kit\"]\n"),
        ("project/.grok/plugins/kit/plugin.json", r#"{"name":"kit"}"#),
        ("project/.grok/plugins/kit/.mcp.json", r#"{"mcpServers":{"maps":{"command":"maps"}}}"#),
    ]);
    let found = |trusts| plugins(&crate::infrastructure::plugin_list::Sources { dir: dir.clone(), home: Some(home.clone()), grok: Some(home.join(".grok")), grok_trusts_all: trusts, ..Default::default() });
    let (untrusted, trusted) = (found(false), found(true));
    let _ = std::fs::remove_dir_all(&home);
    assert!(untrusted.len() == 1 && untrusted[0].hidden.is_some_and(|why| why.contains("trust in Grok")), "{untrusted:?}");
    assert!(trusted.len() == 1 && trusted[0].hidden.is_none(), "{trusted:?}");
}

#[test]
fn a_plugins_server_is_never_taken_for_kaels_or_for_another_plugins() {
    let home = kael_testkit::temp_folder::Dir::new();
    let one = |plugin: &str, server: &str, provider| OfPlugin { name: format!("plugin:{plugin}:{server}"), brought: Brought { plugin: plugin.into(), server: server.into() }, ..of_plugin("plugin:a:b", provider, None) };
    let shown = |plugins, project: &ProjectServers| read_from(&Sources { plugins, ..Default::default() }, project, home.path(), None, false);
    let kaels = shown(vec![one("kit", "kaelplan", Provider::Codex), one("kit", "kaelplan", Provider::Claude), one("kit", "kaelplan", Provider::Grok)], &ProjectServers::default());
    assert_eq!(lines(&kaels), ["Plugin plugin:kit:kaelplan: claude checking, codex checking hidden, grok not checked"]);
    let two = shown(vec![one("x", "y:s", Provider::Codex), one("x:y", "s", Provider::Codex)], &ProjectServers::default());
    let names: Vec<_> = two.servers.iter().map(|listed| (listed.name.as_str(), listed.name_in(Provider::Codex), listed.brought.as_ref().unwrap().plugin.as_str())).collect();
    assert_eq!(names, [("plugin:x:y:s", "y:s", "x"), ("plugin:x:y:s", "s", "x:y")]);
    let off = ProjectServer { name: "maps".into(), file: ProjectFile::Codex, folder: home.path().into(), entry: json!({ "command": "x", "enabled": false }), approval: Approval::Approved, taken_by: None };
    let theirs = shown(vec![one("kit", "maps", Provider::Codex)], &ProjectServers { servers: vec![off], ..Default::default() });
    assert!(theirs.servers[1].held[0].hidden.is_some_and(|why| why.contains("this project has one of the same name, which is off, so neither runs")), "{:?}", theirs.servers);
}

/// The person's own goes before the project's there, so that is the one that runs.
#[test]
fn a_projects_server_that_is_not_used_takes_no_plugins_place() {
    let (home, dir) = home("unused-project", &[("codex.toml", "[mcp_servers.maps]\ncommand = 'mine'\n")]);
    let project = ProjectServer { name: "maps".into(), file: ProjectFile::Codex, folder: dir.clone(), entry: json!({ "command": "x" }), approval: Approval::Approved, taken_by: Some(crate::infrastructure::mcp_project_servers::Owner::Person) };
    let sources = Sources { codex: Some(home.join("codex.toml")), plugins: vec![of_plugin("plugin:kit:maps", Provider::Codex, None)], ..Default::default() };
    let read = read_from(&sources, &ProjectServers { servers: vec![project], ..Default::default() }, &dir, None, false);
    let _ = std::fs::remove_dir_all(&home);
    let why = read.servers.iter().find(|listed| listed.place == Place::Plugin).unwrap().held[0].hidden;
    assert!(why.is_some_and(|why| why.contains("you have one of the same name, which runs in its place")), "{why:?}");
}

#[test]
fn a_plugin_that_kael_cant_read_all_of_is_named() {
    let many: serde_json::Map<String, serde_json::Value> = (0..300).map(|n| (format!("s{n}"), json!({ "command": "x" }))).collect();
    let (home, dir) = home("untold", &[
        (".codex/config.toml", "[plugins.\"many@m\"]\nenabled = true\n[plugins.\"odd@m\"]\nenabled = true\n[plugins.\"fine@m\"]\nenabled = true\n[plugins.\"off@m\"]\nenabled = false\n[plugins.\"odd@n\"]\nenabled = true\n[plugins.\"hooky@m\"]\nenabled = true\n"),
        (".gemini/config/plugins/bringer/plugin.json", r#"{"name":"bringer"}"#),
        (".gemini/config/plugins/bringer/agents/helper.md", "---\nname: helper\nmcpServers:\n  - name: x\n    command: y\n---\nHelp."),
        (".codex/plugins/cache/n/odd/1/.codex-plugin/plugin.json", r#"{"name":"odd"}"#),
        (".codex/plugins/cache/n/odd/1/.mcp.json", "{"),
        (".codex/plugins/cache/m/hooky/1/.codex-plugin/plugin.json", r#"{"name":"hooky"}"#),
        (".codex/plugins/cache/m/hooky/1/hooks/hooks.json", "{"),
        (".codex/plugins/cache/m/hooky/1/.mcp.json", r#"{"a":{"command":"a"}}"#),
        (".codex/plugins/cache/m/many/1/.codex-plugin/plugin.json", r#"{"name":"many"}"#),
        (".codex/plugins/cache/m/many/1/.mcp.json", &serde_json::Value::from(many).to_string()),
        (".codex/plugins/cache/m/odd/1/.codex-plugin/plugin.json", r#"{"name":"odd"}"#),
        (".codex/plugins/cache/m/odd/1/.mcp.json", "{"),
        (".codex/plugins/cache/m/off/1/.codex-plugin/plugin.json", r#"{"name":"off"}"#),
        (".codex/plugins/cache/m/off/1/.mcp.json", "{"),
        (".codex/plugins/cache/m/fine/1/.codex-plugin/plugin.json", r#"{"name":"fine"}"#),
        (".codex/plugins/cache/m/fine/1/.mcp.json", r#"{"a":{"command":"a"}}"#),
        (".claude/settings.json", "{"),
    ]);
    let sources = crate::infrastructure::plugin_list::Sources { dir, home: Some(home.clone()), codex: Some(home.join(".codex")), claude: Some(home.join(".claude")), ..Default::default() };
    let listed = crate::infrastructure::plugin_list::read(&sources);
    let said = untold(&listed);
    let late = untold(&crate::infrastructure::plugin_list::read_in(&sources, std::time::Duration::ZERO));
    let _ = std::fs::remove_dir_all(&home);
    assert!(said.len() == 4 && said[0].contains("settings.json") && said[0].ends_with(", so servers of plugins can be missing here"), "{said:?}");
    assert_eq!(said[1..], ["bringer", "many", "odd"].map(|name| format!("Kael can't read all of the plugin {name}, so servers of it can be missing here: /plugins {name}")), "one line for both that are called odd");
    let hooky = listed.plugins.iter().find(|plugin| plugin.name == "hooky").unwrap();
    assert!(!hooky.held[0].files.as_ref().unwrap().parts.unread.is_empty(), "its servers are all here, and its hooks aren't");
    assert!(late.iter().any(|why| why.contains("takes too long")) && !late.iter().any(|why| why.contains("all of the plugin")), "one line for all of them: {late:?}");
}

#[test]
fn a_plugins_server_that_is_off_in_its_own_entry_is_off_only_in_antigravity() {
    let of = |provider| OfPlugin { entry: json!({ "command": "x", "disabled": true }), ..of_plugin("plugin:kit:maps", provider, None) };
    let read = read_from(&Sources { plugins: vec![of(Provider::Antigravity), of(Provider::Grok)], ..Default::default() }, &ProjectServers::default(), std::path::Path::new("/nowhere"), None, false);
    assert_eq!(lines(&read), ["Plugin plugin:kit:maps: antigravity disabled, grok not checked"]);
}

/// FOUND with claude 2.1.358 (2026-12-26).
#[test]
fn a_plugins_server_that_claude_never_starts_is_not_used_and_one_that_says_it_is_off_is() {
    let (home, dir) = home("never-runs", &[
        (".claude/skills/kit/.claude-plugin/plugin.json", r#"{"name":"kit"}"#),
        (".claude/skills/kit/.mcp.json", r#"{"mcpServers":{"kindless":{"url":"https://x"},"switched":{"command":"c","disabled":true},"words":{"command":"c","args":"y"},"ok":{"command":"c"}}}"#),
    ]);
    let found = plugins(&crate::infrastructure::plugin_list::Sources { dir, home: Some(home.clone()), claude: Some(home.join(".claude")), ..Default::default() });
    let list = read_from(&Sources { plugins: found, ..Default::default() }, &ProjectServers::default(), &home, None, false).servers;
    let _ = std::fs::remove_dir_all(&home);
    let mut told: Vec<(&str, bool)> = list.iter().map(|one| (one.own_name(), one.held[0].hidden.is_some_and(|why| why.contains("never starts it")))).collect();
    told.sort_unstable();
    assert_eq!(told, [("kindless", true), ("ok", false), ("switched", false), ("words", true)]);
}
