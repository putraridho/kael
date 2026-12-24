//! `/mcp add [--here] [--in <providers>] …` on one line: where to add what.

use kael_backend::infrastructure::mcp_change::{in_words, Adding, Takers};
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::mcp_new_server::named_in;

pub(crate) const USAGE: &str = "usage: /mcp add [--here] [--in claude,codex,…] [<name> <url | command…>], or paste a README's JSON or `mcp add` line after it";

/// What stands after `/mcp add`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpAddLine {
    /// `--here`: for this project only.
    here: bool,
    /// `--in`: only for these; for every one that is installed when it is empty.
    providers: Vec<Provider>,
    text: String,
}

impl McpAddLine {
    /// Kael's own flags come first, because a server's command may have any of its own.
    pub fn parse(rest: &str) -> Result<Self, String> {
        let mut line = Self::default();
        let mut rest = rest.trim();
        while rest.starts_with('-') {
            let whole = rest;
            let (flag, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let (flag, value) = flag.split_once('=').map_or((flag, None), |(flag, value)| (flag, Some(value)));
            rest = after.trim_start();
            match (flag, value) {
                ("--here", None) => line.here = true,
                ("--in", value) => {
                    let names = value.unwrap_or_else(|| {
                        let (names, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                        rest = after.trim_start();
                        names
                    });
                    if names.is_empty() {
                        return Err(USAGE.into());
                    }
                    let wrong = |name: &str| format!("--in takes claude, codex, antigravity or grok, or several as claude,codex, not `{name}`");
                    for name in names.split(',') {
                        let provider = Provider::ALL.into_iter().find(|provider| provider.name() == name || provider.command().1 == name);
                        line.providers.push(provider.ok_or_else(|| wrong(names))?);
                    }
                    let mut next = rest.split_whitespace();
                    if next.next().is_some_and(|word| Provider::ALL.iter().any(|provider| provider.name() == word)) && next.next() != Some("mcp") {
                        return Err(wrong(&format!("{names} {}", rest.split_whitespace().next().unwrap_or_default())));
                    }
                }
                _ => {
                    line.text = whole.to_string();
                    return Ok(line);
                }
            }
        }
        let words: Vec<&str> = rest.split_whitespace().collect();
        let late = |word: &&&str| ["--here", "--in"].contains(*word);
        if let Some(flag) = words.get(1).filter(late).or(words.last().filter(|word| **word == "--here")) {
            return Err(format!("put {flag} before the name: /mcp add {flag} …"));
        }
        let names_itself = rest.contains("://") || rest.starts_with(['{', '[', '"', '`']) || rest.contains('.') && rest.contains('/');
        if !names_itself && !rest.contains(char::is_whitespace) {
            return Err(USAGE.into());
        }
        line.text = rest.to_string();
        Ok(line)
    }

    /// Whether a key may stand in it, or something that cannot be read.
    pub(super) fn may_hold_a_key(&self) -> bool {
        !named_in(&self.text).is_ok_and(|found| !found.iter().any(|(_, server)| server.private()))
    }

    /// Each server of the line with what it is added to, and why a provider goes without it.
    /// None of them when one cannot be added as it is.
    pub fn read(&self, takers: &Takers) -> Result<Vec<(Adding, Vec<String>)>, String> {
        named_in(&self.text)?.into_iter().map(|(name, server)| {
            if let Some(example) = server.example() {
                return Err(format!("{example}. If it is yours already, use the form: /mcp add"));
            }
            let place = if self.here { Place::Project } else { server.place.unwrap_or(Place::Everywhere) };
            let asked = |provider: &Provider| if self.providers.is_empty() { takers.installed.contains(provider) } else { self.providers.contains(provider) };
            let wanted: Vec<Provider> = Provider::ALL.into_iter().filter(asked).collect();
            if wanted.is_empty() {
                return Err("none of claude, codex, antigravity and grok is installed".into());
            }
            let (providers, without) = takers.split(&wanted, &name, &server, place)?;
            if !self.providers.is_empty() && !without.is_empty() {
                return Err(Takers::advice(&without));
            }
            let without = in_words(&without).into_iter().map(|why| format!("left out: {why}")).chain(server.not_saved().map(|what| format!("{name}: {what}"))).collect();
            Ok((Adding { name, server, place, providers }, without))
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_backend::infrastructure::mcp_list::{Held, Listed};
    use kael_backend::infrastructure::mcp_server::McpHealth;

    fn takers() -> Takers {
        let held = Held { provider: Provider::Codex, file: None, target: "x".into(), remote: false, health: McpHealth::Unknown, values: Vec::new(), hidden: None };
        Takers { dir: "/p".into(), installed: vec![Provider::Claude, Provider::Codex, Provider::Grok], list: vec![Listed { name: "old".into(), place: Place::Everywhere, held: vec![held] }] }
    }

    #[test]
    fn a_line_says_where_a_server_goes() {
        let read = |line: &str| McpAddLine::parse(line).and_then(|line| line.read(&takers()));
        let one = |line: &str| {
            let (add, without) = read(line).unwrap().remove(0);
            (add.name, add.place, add.providers, without)
        };
        let all = vec![Provider::Claude, Provider::Codex, Provider::Grok];
        assert_eq!(one("x npx srv --in y"), ("x".into(), Place::Everywhere, all.clone(), vec![]));
        assert_eq!(one("--here x npx srv"), ("x".into(), Place::Project, all, vec![]));
        assert_eq!(one("--in codex --here x npx srv"), ("x".into(), Place::Project, vec![Provider::Codex], vec![]));
        assert_eq!(one("--in=codex,claude claude mcp add --scope project x -- npx srv").1, Place::Project);
        assert_eq!(one("old npx srv"), ("old".into(), Place::Everywhere, vec![Provider::Claude, Provider::Grok], vec!["left out: codex: already has old for all your projects".into()]));
        assert_eq!(one("--here x KEY=abc npx srv").2, [Provider::Claude]);
        for line in ["--transport http x https://x.example", "x --transport http https://x.example", "x -- npx srv", "--in codex codex mcp add x -- npx srv", "npx -y x", "uvx --from git+https://x.example/y x"] {
            assert_eq!(one(line).0, "x", "{line}");
        }
        for (line, why) in [
            ("--in codex old npx srv", "codex: already has old for all your projects"),
            ("--in codex --here x KEY=abc npx srv", "shared in git"),
            ("--in claude,codex old npx srv", "codex: already has old for all your projects"),
            ("--in gemini x npx srv", "not `gemini`"),
            ("--in agy x npx srv", "antigravity: not installed"),
            ("--there x npx srv", "can't save what `--there`"),
            ("--in claude, codex x npx srv", "several as claude,codex"),
            ("--in claude codex x npx srv", "several as claude,codex"),
            ("x npx srv --here", "put --here before the name"),
            ("x --here npx srv", "put --here before the name"),
            ("x.example/mcp", "https:// in front"),
            ("--in", "usage"),
            ("--here", "usage"),
            ("x", "usage"),
            ("x KEY=YOUR_KEY npx srv", "example"),
        ] {
            assert!(read(line).as_ref().is_err_and(|e| e.contains(why)), "{line}: {:?}", read(line));
        }
        let none = McpAddLine::parse("x npx srv").unwrap().read(&Takers::default());
        assert!(none.is_err_and(|e| e.contains("none of claude")));
    }
}
