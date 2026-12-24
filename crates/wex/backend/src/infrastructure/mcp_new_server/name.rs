//! A name for a server that came without one, from what it runs.

use super::pasted::{assignment, is_url};
use super::secrets::{holds_a_key, is_a_secrets_flag};
use crate::infrastructure::mcp_project_file::McpSpec;

/// Programs that run a package or a script, which has the name then.
const RUNNERS: [&str; 20] = [
    "npx", "uvx", "bunx", "pnpx", "pipx", "npm", "pnpm", "yarn", "uv", "bun", "deno", "node", "tsx", "ts-node", "python", "python3", "java", "dotnet", "go", "ruby",
];

/// Words between a runner and what it runs.
const STEPS: [&str; 9] = ["run", "exec", "dlx", "x", "tool", "start", "env", "npx", "uvx"];

/// Options of runners and of docker that take a word.
const TAKE_A_WORD: [&str; 48] = [
    "--from", "--with", "--directory", "--python", "-p", "--package", "--project", "--index-url", "--extra-index-url", "--registry", "-C", "--cwd", "--prefix", "--filter", "--import", "--loader", "-r",
    "--require", "--extra", "--group", "-e", "--env", "--env-file", "-v", "--volume", "--mount", "--publish", "--name", "--network", "-w", "--workdir", "--entrypoint", "-u", "--user", "--add-host",
    "--platform", "-l", "--label", "--index", "--default-index", "--pull", "--cap-add", "--cap-drop", "--memory", "--cpus", "--gpus", "--restart", "--security-opt",
];

/// Parts of a path that say nothing about the server.
const COMMON: [&str; 12] = ["index", "main", "server", "build", "dist", "src", "app", "cli", "start", "run", "bin", "mcp"];

const LONGEST: usize = 40;

/// Lowercase, with `-` for what a name cannot hold. Never a key: a name is shown.
pub(in crate::infrastructure) fn suggested(spec: &McpSpec) -> String {
    let found = match spec {
        McpSpec::Http { url } => of_address(url),
        McpSpec::Stdio { command, args, .. } => {
            let words: Vec<&str> = std::iter::once(command).chain(args).map(String::as_str).collect();
            of_words(&words)
        }
    };
    let name: String = found.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '-' }).take(LONGEST).collect();
    let name = name.trim_matches('-');
    if holds_a_key(&found) || name.is_empty() && !found.is_empty() { "server".into() } else { name.into() }
}

fn of_address(url: &str) -> String {
    let host = url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default().split(':').next().unwrap_or_default();
    if host.split('.').all(|part| part.parse::<u8>().is_ok()) {
        return if host.starts_with("127.") { "localhost".into() } else { host.to_string() };
    }
    let parts: Vec<&str> = host.split('.').filter(|part| !part.is_empty() && !matches!(*part, "www" | "mcp" | "api")).collect();
    parts.get(parts.len().saturating_sub(2)).copied().unwrap_or(host).to_string()
}

/// The name in a command line: that of the package, the image or the script it runs.
fn of_words(words: &[&str]) -> String {
    let words: Vec<&str> = words.iter().copied().skip_while(|word| ["env", "sudo"].contains(word) || assignment(word).is_some()).collect();
    let Some((command, args)) = words.split_first() else { return String::new() };
    let program = stem(command).to_ascii_lowercase();
    if ["sh", "bash", "zsh", "cmd"].contains(&program.as_str()) {
        let line = args.iter().copied().filter(|arg| !arg.starts_with(['-', '/'])).collect::<Vec<_>>().join(" ");
        let last = line.rsplit("&&").next().unwrap_or_default().trim();
        let inner = shlex::split(last).unwrap_or_default();
        return if inner.is_empty() { program } else { of_words(&inner.iter().map(String::as_str).collect::<Vec<_>>()) };
    }
    if ["docker", "podman"].contains(&program.as_str()) {
        return what_runs(args).map_or(program, |image| {
            let image = image.split('@').next().unwrap_or_default();
            let end = image.rfind('/').map_or(0, |slash| slash + 1);
            let image = image[end..].split(':').next().map_or(image, |last| &image[..end + last.len()]);
            package(image)
        });
    }
    if !RUNNERS.contains(&program.as_str()) {
        return of_a_path(command);
    }
    match what_runs(args) {
        Some(relay) if ["mcp-remote", "supergateway"].iter().any(|name| relay.starts_with(name)) && args.iter().any(|arg| is_url(arg)) => {
            args.iter().find(|arg| is_url(arg)).map(|url| of_address(url)).unwrap_or_default()
        }
        Some(path) if path.starts_with(['/', '.', '~']) || path.contains('\\') || is_a_script(path) => of_a_path(path),
        Some(named) => package(named),
        None => program,
    }
}

/// The first word that is no option, no option's word and no step on the way.
fn what_runs<'a>(args: &[&'a str]) -> Option<&'a str> {
    let mut skip = false;
    let own = args.iter().copied().filter(|arg| {
        let taken = std::mem::replace(&mut skip, TAKE_A_WORD.contains(arg) || is_a_secrets_flag(arg));
        !taken && !arg.starts_with('-') && !holds_a_key(arg)
    });
    let own: Vec<&str> = own.collect();
    own.iter().find(|word| !STEPS.contains(word) && assignment(word).is_none()).or(own.last()).copied()
}

fn is_a_script(word: &str) -> bool {
    [".js", ".mjs", ".cjs", ".ts", ".py", ".rb", ".jar", ".dll"].iter().any(|end| word.ends_with(end))
}

fn stem(path: &str) -> &str {
    let last = path.rsplit(['/', '\\']).next().unwrap_or(path);
    last.split_once('.').map_or(last, |(stem, _)| if stem.is_empty() { last } else { stem })
}

/// The last part of a path that says something: `notes` for `/srv/notes/build/index.js`.
fn of_a_path(path: &str) -> String {
    let parts = || path.split(['/', '\\']).filter(|part| !part.is_empty()).map(stem);
    trimmed(parts().rfind(|part| !COMMON.contains(part)).unwrap_or(stem(path))).to_string()
}

/// `@linear/mcp-server@1.0` → `linear`, `git+https://github.com/oraios/serena` → `serena`.
fn package(name: &str) -> String {
    let name = name.split(['[', '=', '<', '>', '~', ';', '#']).next().unwrap_or_default().trim_end_matches(".git");
    let slash = name.rfind('/').map_or(0, |at| at + 1);
    let name = name[slash..].rfind('@').filter(|at| *at > 0).map_or(name, |at| &name[..slash + at]);
    let mut parts = name.rsplit('/');
    let (last, scope) = (trimmed(parts.next().unwrap_or_default()), parts.next().unwrap_or_default().trim_start_matches('@'));
    if ["", "mcp", "server"].contains(&last) && !scope.is_empty() { scope.to_string() } else { last.trim_start_matches('@').to_string() }
}

/// `name` without the `mcp` and `server` that most of them have around it.
fn trimmed(name: &str) -> &str {
    let mut name = name;
    while let Some(less) = ["mcp-", "mcp_", "server-", "server_"].iter().find_map(|start| name.strip_prefix(start)).or_else(|| ["-mcp", "_mcp", "-mcp-server", "_mcp_server", "-server"].iter().find_map(|end| name.strip_suffix(end))) {
        name = less;
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_that_of_what_runs() {
        for (line, name) in [
            ("npx -y @playwright/mcp@latest", "playwright"),
            ("npx -y @upstash/context7-mcp --api-key abc", "context7"),
            ("npx -y chrome-devtools-mcp@latest", "chrome-devtools"),
            ("npx -y @modelcontextprotocol/server-filesystem /home/me/notes", "filesystem"),
            ("npx -y tavily --api-key sk-KEY", "tavily"),
            ("npx -y mcp-remote https://mcp.linear.app/sse", "linear"),
            ("uvx mcp-server-fetch==2025.4.7", "fetch"),
            ("uvx duckdb-server --port 8080", "duckdb"),
            ("uvx --from git+https://github.com/oraios/serena serena start-mcp-server", "serena"),
            ("uv --directory /srv/weather run weather.py", "weather"),
            ("python -m mcp_server_time", "time"),
            ("docker run -i --rm -e TOKEN ghcr.io/github/github-mcp-server:latest", "github"),
            ("docker run -i --rm mcp/postgres postgresql://db", "postgres"),
            ("node /srv/notes/build/index.js", "notes"),
            ("node server.js --token s3cretTok9", "server"),
            ("cmd /c npx -y firecrawl-mcp", "firecrawl"),
            ("sh -c 'fc=KEY npx -y github-thing'", "github-thing"),
            ("cmd /c 'set fc=KEY && npx -y firecrawl-mcp'", "firecrawl"),
            ("/opt/tools/acme-mcp --port 80", "acme"),
            ("abc123def456ghi789jkl", "server"),
            ("sudo docker run -i --rm mcp/fetch", "fetch"),
            ("uvx --index https://LOGIN@pypi.corp srv", "srv"),
            ("npx --token s3cret pkg", "pkg"),
            ("docker run --pull always --cap-drop ALL mcp/fetch", "fetch"),
            ("npx", "npx"),
        ] {
            let line = line.replace("KEY", &["abcdef", "1234567890"].concat()).replace("LOGIN", &["me", "hunter2"].join(":"));
            assert_eq!(suggested(&McpSpec::parse(&line, vec![]).unwrap()), name, "{line}");
        }
        for (url, name) in [("https://mcp.lunagraph.app/sse", "lunagraph"), ("http://127.0.0.1:3845/mcp", "localhost"), ("http://localhost:3000/mcp", "localhost"), ("http://10.0.0.5/mcp", "10-0-0-5")] {
            assert_eq!(suggested(&McpSpec::Http { url: url.into() }), name, "{url}");
        }
    }
}
