use super::*;
use crate::infrastructure::mcp_list::Place;
use crate::infrastructure::mcp_project_file::{parse_env, write_env};

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn stdio(words: &str, env: &[(&str, &str)]) -> NewServer {
    let words: Vec<String> = words.split(' ').map(str::to_string).collect();
    McpSpec::Stdio { command: words[0].clone(), args: words[1..].to_vec(), env: pairs(env) }.into()
}

fn http(url: &str, headers: &[(&str, &str)]) -> NewServer {
    NewServer { headers: pairs(headers), ..McpSpec::Http { url: url.into() }.into() }
}

fn only(text: &str) -> (String, NewServer) {
    let mut found = named_in(text).unwrap_or_else(|why| panic!("{text}: {why}"));
    assert_eq!(found.len(), 1, "{text}");
    found.remove(0)
}

#[test]
fn a_readme_s_settings_are_read_whatever_they_stand_in() {
    let linear = ("linear".to_string(), stdio("npx -y @linear/mcp-server", &[("LINEAR_API_KEY", "lin_abc")]));
    let entry = r#"{"command": "npx", "args": ["-y", "@linear/mcp-server"], "env": {"LINEAR_API_KEY": "lin_abc"}}"#;
    for text in [
        format!(r#"{{"mcpServers": {{"linear": {entry}}}}}"#),
        format!("```json\n{{\n  \"mcpServers\": {{\n    \"linear\": {entry}\n  }}\n}}\n```"),
        format!(r#"{{"inputs": [], "servers": {{"linear": {entry}}}}}"#),
        format!(r#"{{"mcp": {{"servers": {{"linear": {entry}}}}}}}"#),
        format!(r#"{{"linear": {entry}}}"#),
        format!(r#""linear": {entry},"#),
        format!("linear {entry}"),
        format!("claude mcp add-json linear '{entry}'"),
        format!("// .cursor/mcp.json\n{{\n  /* a, */ \"mcpServers\": {{\n    \"linear\": {entry}, // \"//\"\n  }},\n}}"),
        format!(r#"{{"context_servers": {{"linear": {entry}}}}}"#),
        r#"{"mcp": {"linear": {"type": "local", "command": ["npx", "-y", "@linear/mcp-server"], "environment": {"LINEAR_API_KEY": "lin_abc"}, "enabled": true}}}"#.to_string(),
        "# ~/.codex/config.toml\nexperimental_use_rmcp_client = true\n\n[mcp_servers.linear]\ncommand = \"npx\"\nargs = [\"-y\", \"@linear/mcp-server\"]\n\n[mcp_servers.linear.env]\nLINEAR_API_KEY = \"lin_abc\"\n".to_string(),
    ] {
        assert_eq!(only(&text), linear, "{text}");
    }
    assert_eq!(only(r#"{"mcp": {"command": "npx"}}"#), ("mcp".into(), stdio("npx", &[])), "a server may be called mcp");
    let remote = r#"{"mcpServers": {"git hub": {"type": "http", "url": "https://x.example/mcp", "headers": {"Authorization": "Bearer a b"}, "disabled": false}}}"#;
    assert_eq!(only(remote), ("git-hub".into(), http("https://x.example/mcp", &[("Authorization", "Bearer a b")])));
    assert!(only(r#"{"old": {"type": "sse", "url": "https://x.example/sse"}}"#).1.sse);
    let two = r#"{"mcpServers": {"a": {"command": "x"}, "b": {"url": "https://b.example"}}}"#;
    assert_eq!(named_in(two).unwrap().len(), 2);
    assert!(named_in(&format!("mine {two}")).unwrap_err().contains("2 servers"));
}

#[test]
fn an_mcp_add_line_of_any_provider_is_read() {
    let keyed = stdio("npx -y @linear/mcp-server", &[("LINEAR_API_KEY", "lin_abc")]);
    for line in [
        "claude mcp add linear -e LINEAR_API_KEY=lin_abc -- npx -y @linear/mcp-server",
        "claude mcp add --env LINEAR_API_KEY=lin_abc --transport stdio linear -- npx -y @linear/mcp-server",
        "$ claude mcp add linear --scope local \\\n  --env=LINEAR_API_KEY=lin_abc \\\n  -- npx -y @linear/mcp-server",
        "codex mcp add linear --env LINEAR_API_KEY=lin_abc -- npx -y @linear/mcp-server",
        "droid mcp add -s project -e LINEAR_API_KEY=lin_abc linear npx -y @linear/mcp-server",
    ] {
        let (name, server) = only(line);
        assert_eq!((name.as_str(), NewServer { place: None, ..server }), ("linear", keyed.clone()), "{line}");
        assert_eq!(only(&format!("mine {line}")).0, "mine", "a name typed before it wins");
    }
    assert_eq!(only("claude mcp add x -e A=1 B=2 -- run"), ("x".into(), stdio("run", &[("A", "1"), ("B", "2")])));
    let header = "claude mcp add --transport http api https://x.example/mcp --header \"Authorization: Bearer t\"";
    assert_eq!(only(header), ("api".into(), http("https://x.example/mcp", &[("Authorization", "Bearer t")])));
    assert_eq!(only("codex mcp add api --url https://x.example/mcp"), ("api".into(), http("https://x.example/mcp", &[])));
    assert!(only("claude mcp add --transport sse old https://x.example/old").1.sse);
    let place = |scope: &str| only(&format!("claude mcp add x {scope} -- run")).1.place;
    assert_eq!((place("--scope user"), place("-s local"), place("")), (Some(Place::Everywhere), Some(Place::Project), None));
    assert_eq!(only("claude mcp add x -eA=1 -- run"), ("x".into(), stdio("run", &[("A", "1")])));
    assert_eq!(only("cc claude mcp serve"), ("cc".into(), stdio("claude mcp serve", &[])), "that is a server, not a line that adds one");
    let two = named_in("# add both\nclaude mcp add a -- npx x\nclaude mcp add b -- npx y").unwrap();
    assert_eq!(two.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
}

#[test]
fn what_cannot_be_saved_whole_is_refused_and_never_taken_for_a_command() {
    for (text, why) in [
        (r#"{"mcpServers": {"linear": {"command": "npx","#, "paste all of it"),
        (r#"{"mcpServers": {"linear": {"command" "npx"}}}"#, "near line 1"),
        (r#"{"mcpServers": {}}"#, "no server"),
        (r#"{"a": 1}"#, "no server"),
        (r#"{"x": {"command": "run", "cwd": "/srv"}}"#, "sets `cwd`"),
        (r#"{"x": {"url": "https://x.example", "oauth": {}}}"#, "sets `oauth`"),
        (r#"{"x": {"type": "ws", "url": "wss://x.example"}}"#, "neither a command"),
        (r#"{"x": {"url": "x.example/mcp?key=abc"}}"#, "without https://"),
        (r#"{"x": {"command": "run", "url": "https://x.example"}}"#, "neither"),
        ("[mcp_servers.x", "TOML"),
        ("claude mcp list", "adds no server"),
        ("claude mcp add", "names no server"),
        ("claude mcp add x", "no command or address"),
        ("claude mcp add --client-secret abc x https://x.example", "`--client-secret`"),
        ("codex mcp add x --url --web -H 'A: abc'", "no command or address"),
        ("codex mcp add x --url https://x.example --env A=abc", "no command or address"),
        ("claude mcp add x -- npx y && claude mcp list", "`&&`"),
        ("claude mcp add x -- npx y\nclaude mcp list", "adds no server"),
        ("npm install -g y\nclaude mcp add x -- y", "only the `mcp add` ones"),
        ("npx foo\nnpx bar", "2 lines"),
        ("claude mcp add a -- npx x; claude mcp list", "`;`"),
        ("claude mcp add a -- npx x\nclaude mcp add a -- npx y", "two servers named a"),
        ("claude mcp add-from-claude-desktop", "adds no server"),
        ("linear }", "not a URL or a command"),
        ("x -y @linear/mcp-server", "is an option"),
        ("x https://x.example extra", "takes nothing after it"),
        ("x KEY=abc", "a command goes after"),
        ("x 'open", "a quote"),
        ("bad.name run", "usable name"),
        ("X-API-KEY=abc npx srv", "usable name"),
        ("mcp.x.example/mcp?key=abc", "https:// in front"),
        ("x mcp.x.example/mcp?key=abc", "https:// in front"),
    ] {
        let said = named_in(text).map(|found| panic!("{text}: {found:?}")).unwrap_err();
        assert!(said.contains(why), "{text}: {said}");
        assert!(!said.contains("abc"), "a key is not repeated: {said}");
    }
}

#[test]
fn a_command_may_have_its_keys_in_front_and_a_url_or_a_package_names_itself() {
    assert_eq!(only("linear LINEAR_API_KEY=lin_abc npx srv"), ("linear".into(), stdio("npx srv", &[("LINEAR_API_KEY", "lin_abc")])));
    assert_eq!(only("LINEAR_API_KEY=lin_abc npx @linear/mcp-server").0, "linear");
    assert_eq!(only("https://mcp.lunagraph.app/mcp"), ("lunagraph".into(), http("https://mcp.lunagraph.app/mcp", &[])));
    assert!(only("https://mcp.x.example/sse").1.sse);
    assert_eq!(only("npx @playwright/mcp@latest").1, stdio("npx @playwright/mcp@latest", &[]));
    assert_eq!(only("env K=v npx srv"), ("srv".into(), stdio("npx srv", &[("K", "v")])));
    assert_eq!(only("docker docker run image"), ("docker".into(), stdio("docker run image", &[])), "a name, then the command");
    assert_eq!(only("A=1 npx -y @upstash/context7-mcp --api-key abc").0, "context7", "never the key");
    assert_eq!(only(r"win C:\tools\srv.exe --port 1").1, stdio(r"C:\tools\srv.exe --port 1", &[]));
    assert_eq!(typed("A=1 B=2 run", pairs(&[("A", "3")])).unwrap(), stdio("run", &[("B", "2"), ("A", "3")]), "the field wins");
    assert_eq!(only(r#"x "https://x.example/mcp""#).1, http("https://x.example/mcp", &[]));
    assert_eq!(only(r#"{"x": {"command": "npx -y srv"}}"#).1, stdio("npx -y srv", &[]));
    let header = "claude mcp add -t http x https://x.example -H \"Authorization: Bearer $GITHUB_TOKEN\"";
    assert_eq!(only(header).1, http("https://x.example", &[("Authorization", "Bearer ${GITHUB_TOKEN}")]));
    assert_eq!(only("x run $HOME/Documents --at=$DIR").1, stdio("run ${HOME}/Documents --at=${DIR}", &[]));
    assert_eq!(only("x run --dir ${env:DIR}").1, stdio("run --dir ${DIR}", &[]), "as Claude writes it");
}

#[test]
fn what_looks_like_a_key_is_private_and_what_does_not_is_not() {
    for text in [
        "x run --api-key abc",
        "x run --token=abc",
        "x npx mcp-remote https://x.example/sse --header 'Authorization: Bearer abc'",
        "x docker run -e GITHUB_TOKEN=abc image",
        "x run postgresql://me:pw@localhost/db",
        "x run sk-ant-api03-Ab3dEf6hIj9kLm2nOp",
        "x https://x.example/mcp?api_key=abc",
        "x https://x.example/s/Ab3dEf6hIj9kLm2nOp/mcp",
        "x KEY=abc run",
        "x https://eu2.example/mcp/api/v1/u/3f2b9c1e-77aa-4d0e-9a51-2f1f0c9e7b11/sse",
        "x docker run --env=API_KEY=abc image",
        "x run 'Server=h;Password=Hunter2!'",
        r#"x run --config '{"exaApiKey": "abc"}'"#,
        "x sh -c 'npx srv --api-key abc'",
        "x run --secretKey abc",
        "x run -password '$ecret!1'",
        "x run 'root:pw@tcp(localhost)/db'",
        "x run redis://:pw@localhost:6379",
        "x run 'postgres://me:p#w@localhost/db'",
        "x run --password '$ecret'",
    ] {
        assert!(only(text).1.private(), "{text}");
    }
    for text in [
        "x npx -y @linear/mcp-server",
        "x npx -y @modelcontextprotocol/server-filesystem@2025.1.14 /Users/me/projects",
        "x docker run -i --rm -e GITHUB_TOKEN ghcr.io/github/github-mcp-server",
        "x run --api-key ${API_KEY}",
        "x TOKEN=$TOKEN run",
        r#"{"x": {"url": "https://x.example/mcp", "headers": {"Authorization": "Bearer ${TOKEN}"}}}"#,
        "x run --token=$TOKEN",
        "x https://x.example/mcp?toolsets=issues",
        "x https://x.example/mcp?key=${KEY}",
        "x run --verbose --port 8080",
        "x run --token-limit 4096 --key-file ./k.pem",
        "x docker run mcp/time@sha256:9c46a918633fb474bf8035e3ee90ebac6bcf2b18ccb00679ac4c179cba0ebfcf",
        "x uvx --from git+https://github.com/oraios/serena@0123456789abcdef0123456789abcdef01234567 serena",
        "x npm exec npm:foo@1.0.0",
    ] {
        assert!(!only(text).1.private(), "{text}");
    }
}

#[test]
fn an_example_value_is_told_from_a_key() {
    for text in ["K='<your key>' run", "K=YOUR_API_KEY run", "K=xoxb-your-token run", "K=sk-xxxxxxxx run", "K=... run", "run --api-key YOUR_KEY", "run ${input:url}", "run ${workspaceFolder}/x", "https://x.example/mcp?key=<your-key>", "K='Bearer $(cat key)' run", "K=api-key-here run"] {
        assert!(typed(text, Vec::new()).unwrap().example().is_some(), "{text}");
    }
    for text in ["K=lin_abc run", "K=${KEY} run", "K= run", "K=youremail@x.example run", "run ${DIR:-/tmp}", "run ./...", "npx replace-in-files-mcp", "sh -c 'run $(pwd)'", "https://x.example/mcp?key=abc"] {
        assert_eq!(typed(text, Vec::new()).unwrap().example(), None, "{text}");
    }
}

#[test]
fn a_command_line_is_written_as_it_is_read() {
    for words in [vec!["run", r"C:\Users\me\My Files", "say \"hi\"", ""], vec!["run", "two words", "it's", "$HOME;", r"a\b", ""], vec!["run", r"C:\x", "it's \"so\""]] {
        let words: Vec<String> = words.into_iter().map(str::to_string).collect();
        let server = NewServer::from(McpSpec::Stdio { command: words[0].clone(), args: words[1..].to_vec(), env: Vec::new() });
        assert_eq!(typed(&server.target(), Vec::new()), Ok(server.clone()), "{}", server.target());
    }
}

#[test]
fn environment_values_are_written_as_they_are_read() {
    let values = pairs(&[("A", "plain"), ("B", "two words"), ("C", r#"it's "so""#), ("D", r"C:\tools\x"), ("E", ""), ("F", "a=b")]);
    let text = write_env(&values);
    assert_eq!(parse_env(&text), Ok(values), "{text}");
    assert!(parse_env("A='open").is_err());
}

#[test]
fn a_key_the_screen_hides_or_a_program_gets_is_private_too() {
    for text in ["x npx srv -u admin:hunter2", "x https://hunter3@x.example/mcp", "x docker run -i -e DB_CODE=hunter4 img", "x docker run --env=LOG=debug img", "x https://x.example/mcp?code=abc"] {
        assert!(only(text).1.private(), "{text}");
    }
    for text in ["x docker run -i -e DB_CODE img", "x docker run -e DB_CODE=$DB_CODE img", "x npx srv -u admin"] {
        assert!(!only(text).1.private(), "{text}");
    }
}

#[test]
fn codex_s_settings_are_read_and_what_limits_a_server_is_named() {
    let server = only("[mcp_servers.gh]\nurl = \"https://x.example/mcp\"\nbearer_token_env_var = \"PAT\"\nenabled = false\ndisabled_tools = [\"delete\"]\nenabled_tools = []\nstartup_timeout_sec = 9\n[mcp_servers.gh.env_http_headers]\nX-Team = \"TEAM\"").1;
    assert_eq!(server.headers, [("X-Team".to_string(), "${TEAM}".to_string()), ("Authorization".to_string(), "Bearer ${PAT}".to_string())]);
    assert_eq!(server.left_out, ["disabled_tools", "enabled", "startup_timeout_sec"]);
    let server = only(r#"{"x": {"command": "run", "env_vars": ["KEY"], "disabled": false, "autoApprove": ["a"]}}"#).1;
    assert_eq!((server.values(), server.left_out.len()), (&[("KEY".to_string(), "${KEY}".to_string())][..], 0));
    assert_eq!(typed("run", vec![("KEY".into(), "$KEY".into())]).unwrap().values()[0].1, "${KEY}");
}

#[test]
fn what_no_provider_could_start_is_put_right_or_refused() {
    let vscode = "code --add-mcp '{\"name\":\"playwright\",\"command\":\"npx\",\"args\":[\"@playwright/mcp@latest\"]}'";
    assert_eq!(only(vscode), ("playwright".into(), stdio("npx @playwright/mcp@latest", &[])));
    let home = std::env::var("HOME").unwrap();
    for text in ["t uv --directory ~/srv run", "claude mcp add t -- uv --directory ~/srv run"] {
        assert_eq!(only(text).1.target(), format!("uv --directory {home}/srv run"), "{text}");
    }
    assert_eq!(only("x HTTPS://X.example/mcp").1, http("https://X.example/mcp", &[]));
    for (text, why) in [("x redis://localhost/1", "not of an MCP server"), ("x ws://localhost:3000/mcp", "not of an MCP server"), ("Server URL: https://x.example/mcp", "only the address")] {
        assert!(typed(text.trim_start_matches("x "), Vec::new()).unwrap_err().contains(why), "{text}");
    }
    assert!(typed("npx mcp-remote https://x.example --header 'A: b'", Vec::new()).is_ok());
    for text in ["run /path/to/dir", "run /Users/username/Desktop", "H='{\"Authorization\": \"Bearer ntn_****\", \"a\": \"b\"}' run"] {
        assert!(typed(text, Vec::new()).unwrap().example().is_some(), "{text}");
    }
    assert!(only("x docker run -eTEAM=abc img").1.private());
    assert!(!only("x docker run -i --rm --name mongo -p 27017:27017 my/mcp").1.private(), "a port is no key");
}

#[test]
fn a_line_as_a_terminal_or_a_blog_shows_it_is_read() {
    for line in ["> claude mcp add fetch -- uvx srv", "% claude mcp add fetch -- uvx srv", "me@host:~$ claude mcp add fetch -- uvx srv", "PS C:\\Users\\me> claude mcp add fetch -- uvx srv", "C:\\Users\\me>claude mcp add fetch -- uvx srv", "(base) me@Mac ~ % claude mcp add fetch -- uvx srv", "(.venv) $ claude mcp add fetch -- uvx srv", "➜  proj git:(main) ✗ claude mcp add fetch -- uvx srv", "C:\\Users\\My Name>claude mcp add fetch -- uvx srv", "me@MacBook ~ % claude mcp add fetch -- uvx srv", "`claude mcp add fetch -- uvx srv`", "claude mcp add fetch — uvx srv", "fetch -- uvx srv"] {
        assert_eq!(only(line), ("fetch".into(), stdio("uvx srv", &[])), "{line}");
    }
    assert_eq!(only("npx -y srv --root ./x"), ("srv".into(), stdio("npx -y srv --root ./x", &[])), "its flag is not Claude's");
    assert_eq!(only("`npx -y srv`").0, "srv");
    assert_eq!(only("`claude mcp add x -e KEY=<your-key> -- npx srv`").1, stdio("npx srv", &[("KEY", "<your-key>")]));
    for line in ["docker -- docker run -i mcp/x", "docker -e K=v -- docker run -i mcp/x"] {
        assert!(matches!(only(line), (name, NewServer { spec: McpSpec::Stdio { args, .. }, .. }) if name == "docker" && args == ["run", "-i", "mcp/x"]), "{line}");
    }
    for line in ["docker --transport http https://x.example/mcp", "docker --transport=http https://x.example/mcp", "docker -s user https://x.example/mcp"] {
        assert_eq!((only(line).0, only(line).1.target()), ("docker".to_string(), "https://x.example/mcp".to_string()), "{line}");
    }
    assert_eq!(only("docker -- mcp-server-docker").1.target(), "mcp-server-docker");
    assert_eq!(only("node -e K=v").1.target(), "node -e 'K=v'");
    assert_eq!(only("npx @scope/srv@1.0").0, "srv");
    assert_eq!(only("<https://x.example/mcp>").1, http("https://x.example/mcp", &[]));
    let escaped = r#"claude mcp add-json weather "{\"type\":\"http\",\"url\":\"https://x.example/mcp\"}""#;
    assert_eq!(only(escaped).1, http("https://x.example/mcp", &[]));
    assert_eq!(only(r"cmd /c npx -y srv C:\Users\me"), ("srv".into(), stdio(r"cmd /c npx -y srv C:\Users\me", &[])));
    let codex = only("codex mcp add x --url https://x.example/mcp --bearer-token-env-var T").1;
    assert_eq!(codex.headers, [("Authorization".to_string(), "Bearer ${T}".to_string())]);
    for (line, why) in [
        ("KEY=abc claude mcp add foo -- npx srv", "with its keys as -e"),
        ("pip install mcp-server-fetch", "only installs"),
        ("npm install -g srv", "only installs"),
        ("yarn global add srv", "only installs"),
        ("npx -y @smithery/cli install srv --client claude", "only installs"),
        ("https://github.com/github/github-mcp-server", "a page about the server"),
        ("x >> npx srv", "not a command"),
        (r#"{"x": {"url": "${BASE:-https://x.example}/mcp"}}"#, "starts with a variable"),
    ] {
        assert!(named_in(line).as_ref().is_err_and(|e| e.contains(why)), "{line}: {:?}", named_in(line));
    }
}

#[test]
fn all_tools_is_no_limit_and_a_wait_that_is_not_saved_is_named() {
    let entry = |more: &str| only(&format!(r#"{{"x": {{"command": "srv", {more}}}}}"#)).1.not_saved();
    assert_eq!(entry(r#""tools": ["*"]"#), None);
    assert_eq!(entry(r#""timeout": 60"#).unwrap(), "not saved with it: timeout");
    assert!(entry(r#""tools": ["read"]"#).unwrap().ends_with("may do more than what you pasted lets it"));
    for text in ["run https://x.example/{API_KEY}/mcp", "run https://x.example/mcp?key=[API_KEY]", "MAIL=your.email@company.com run", "run --api-key …"] {
        assert!(typed(text, Vec::new()).unwrap().example().is_some(), "{text}");
    }
    for (text, part) in [("https://x.example/{API_KEY}/mcp", "{API_KEY}"), ("https://x.example/YOUR_KEY/mcp?a=b", "YOUR_KEY"), ("run https://x.example/<your-id>/mcp", "<your-id>"), ("https://YOUR_PROJECT.x.example/mcp", "YOUR_PROJECT"), ("run redis://YOUR_HOST:5432/1", "YOUR_HOST"), ("run /path/to/dir", "/path/to/dir")] {
        assert_eq!(typed(text, Vec::new()).unwrap().example().unwrap().of, part);
    }
    assert!(typed("run --login me:hunter2", Vec::new()).unwrap().private());
}

#[test]
fn a_change_keeps_every_other_word_and_only_a_new_key_is_one() {
    let there = |entry: serde_json::Value| super::entry_of("x", entry.as_object().unwrap().clone()).unwrap();
    let args = |server: &NewServer| server.words()[1..].iter().map(|word| word.to_string()).collect::<Vec<_>>();
    let twice = there(serde_json::json!({"command": "srv", "args": ["--a=$T", "--a=${T}", "~/a", "one"]}));
    assert_eq!(args(&twice), ["--a=$T", "--a=${T}", "~/a", "one"]);
    assert_eq!(args(&NewServer::typed_over(&twice, "srv '--a=$T' '--a=${T}' '~/a' two", Vec::new()).unwrap()), ["--a=$T", "--a=${T}", "~/a", "two"]);

    let url = there(serde_json::json!({"url": "https://a.example/o'b"}));
    assert_eq!(NewServer::typed_over(&url, "https://a.example/o'bc", Vec::new()).unwrap().target(), "https://a.example/o'bc");

    let key = there(serde_json::json!({"command": "srv", "args": ["--api-key", "abc", "one"]}));
    for (text, adds) in [("srv --api-key abc two", false), ("srv --api-key new one", true), ("srv --api-key abc one --token new", true), ("srv --api-key abc --db=redis://:pw@host one", true), ("srv --token abc one", false), ("srv --api-key one", true), ("srv one --api-key abc", false)] {
        assert_eq!(NewServer::typed_over(&key, text, Vec::new()).unwrap().adds_a_key(&key), adds, "{text}");
    }
    for (old, new) in [("srv --auth basic --user ${U}", "srv --user admin:hunter2"), ("srv --auth basic -e A=${K}", "srv -e A=hunter2")] {
        let there = typed(old, Vec::new()).unwrap();
        assert!(NewServer::typed_over(&there, new, Vec::new()).unwrap().adds_a_key(&there), "{new}");
    }
    for before in ["--header Authorization: Bearer", "--header Authorization: Basic", "--header X-Api-Key:", "--auth bearer", "--api-key=", "--api-key", "-H", "'{\"key\":'", "-e", "--header 'Authorization: Bearer'", "--header Authorization:Bearer", "--header=Authorization:Bearer", "'run --api-key'"] {
        let there = typed(&format!("srv {before} ${{K}} one"), Vec::new()).unwrap();
        let becomes = |value: &str| NewServer::typed_over(&there, &format!("srv {before} {value}"), Vec::new()).unwrap().adds_a_key(&there);
        assert!(becomes(if before == "-e" { "K=hunter2 one" } else { "hunter2 one" }), "{before}");
        assert!(!becomes("'${K}' one"), "{before}");
    }
}
