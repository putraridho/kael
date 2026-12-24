use super::*;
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
        assert_eq!(only(line), ("linear".into(), keyed.clone()), "{line}");
        assert_eq!(only(&format!("mine {line}")).0, "mine", "a name typed before it wins");
    }
    assert_eq!(only("claude mcp add x -e A=1 B=2 -- run"), ("x".into(), stdio("run", &[("A", "1"), ("B", "2")])));
    let header = "claude mcp add --transport http api https://x.example/mcp --header \"Authorization: Bearer t\"";
    assert_eq!(only(header), ("api".into(), http("https://x.example/mcp", &[("Authorization", "Bearer t")])));
    assert_eq!(only("codex mcp add api --url https://x.example/mcp"), ("api".into(), http("https://x.example/mcp", &[])));
    assert!(only("claude mcp add --transport sse old https://x.example/old").1.sse);
    assert!(only("claude mcp add x --scope user -- run").1.all_projects);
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
        ("codex mcp add x --url https://x.example --bearer-token-env-var T", "`--bearer-token-env-var`"),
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
    assert_eq!(only("A=1 npx -y @upstash/context7-mcp --api-key abc").0, "upstash", "never the key");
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
