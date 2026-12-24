//! Changing some keys of a table, statement by statement: what stays the same is not written anew.

use serde_json::{Map, Value};

use super::{checked, header, inline, key, parsed, table};

/// `text` with `entry` in place of what the table `[<list>.<name>]` has under `keys`.
pub fn set(text: &str, list: &str, name: &str, keys: &[&str], entry: &Map<String, Value>) -> Result<String, String> {
    let mut wanted = parsed(text)?;
    let there = wanted.get_mut(list).and_then(|tables| tables.get_mut(name)).and_then(toml::Value::as_table_mut).ok_or_else(|| format!("`{name}` is not in it"))?;
    there.retain(|key, _| !keys.contains(&key));
    there.extend(toml::Table::try_from(entry).map_err(|e| e.to_string())?);

    let path = [list.to_string(), name.to_string()];
    let headers: Vec<Vec<String>> = text.lines().filter_map(|line| header(line.trim_start())).collect();
    let has_its_own = |key: &String| headers.iter().any(|at| at.strip_prefix(&path).is_some_and(|below| below == std::slice::from_ref(key)));
    let mut new = Edited { text: String::with_capacity(text.len()), held: String::new(), line_end: if text.contains("\r\n") { "\r\n" } else { "\n" }, table: Table::Other };
    let mut statement = String::new();
    for line in text.split_inclusive('\n') {
        let opens = if statement.is_empty() { header(line.trim_start()) } else { None };
        if let Some(at) = opens {
            new.end(&path);
            new.table = match at.strip_prefix(&path) {
                Some([]) => Table::Changed { keys: Some(keys), left: entry.iter().filter(|(key, _)| !has_its_own(key)).map(|(key, value)| (key.clone(), value.clone())).collect() },
                Some([below, rest @ ..]) if keys.contains(&below.as_str()) => match entry.get(below).and_then(Value::as_object).filter(|_| rest.is_empty()) {
                    Some(values) => Table::Changed { keys: None, left: values.clone() },
                    None => Table::Gone,
                },
                _ => Table::Other,
            };
            if !matches!(new.table, Table::Gone) {
                new.text.push_str(line);
            }
            continue;
        }
        statement.push_str(line);
        if let Ok(values) = statement.parse::<toml::Table>() {
            new.take(&std::mem::take(&mut statement), &values);
        }
    }
    new.end(&path);
    checked(new.text + &statement, &wanted)
}

/// Which table the statements stand in.
enum Table<'a> {
    Other,
    /// These of its keys change, or all of them, to what is `left`.
    Changed { keys: Option<&'a [&'a str]>, left: Map<String, Value> },
    Gone,
}

struct Edited<'a> {
    text: String,
    /// Blank lines and comments that no statement has followed yet.
    held: String,
    line_end: &'a str,
    table: Table<'a>,
}

impl Edited<'_> {
    fn take(&mut self, statement: &str, values: &toml::Table) {
        let Some((name, value)) = values.iter().next() else { return self.held.push_str(statement) };
        if matches!(self.table, Table::Gone) {
            return;
        }
        self.text.push_str(&std::mem::take(&mut self.held));
        match &mut self.table {
            Table::Changed { keys, left } if keys.is_none_or(|keys| keys.contains(&name.as_str())) => match left.remove(name) {
                Some(new) if toml::Value::try_from(&new).is_ok_and(|new| new == *value) => self.text.push_str(statement),
                Some(new) => self.text.push_str(&format!("{} = {}{}", key(name), inline(&new), comment(statement, values).map_or(self.line_end.into(), |comment| format!(" {comment}")))),
                None => {}
            },
            _ => self.text.push_str(statement),
        }
    }

    /// What the table still lacks, and what stands after it.
    fn end(&mut self, path: &[String; 2]) {
        if let Table::Changed { left, .. } = &mut self.table {
            let left = std::mem::take(left);
            let (tables, plain): (Vec<_>, Vec<_>) = left.into_iter().partition(|(_, value)| value.is_object());
            if !(tables.is_empty() && plain.is_empty() || self.text.ends_with('\n')) {
                self.text.push_str(self.line_end);
            }
            for (name, value) in plain {
                self.text.push_str(&format!("{} = {}{}", key(&name), inline(&value), self.line_end));
            }
            for (name, value) in tables {
                let below = table(&format!("{}.{}.{}", key(&path[0]), key(&path[1]), key(&name)), value.as_object().unwrap_or(&Map::new()));
                self.text.push_str(&format!("\n{below}").replace('\n', self.line_end));
            }
        }
        let held = std::mem::take(&mut self.held);
        if !matches!(self.table, Table::Gone) || held.contains('#') {
            self.text.push_str(&held);
        }
    }
}

/// The comment after the value of a statement, with its line's end.
fn comment<'a>(statement: &'a str, values: &toml::Table) -> Option<&'a str> {
    let is_whole = |at: &usize| statement[..*at].parse::<toml::Table>().is_ok_and(|before| before == *values);
    statement.match_indices('#').map(|(at, _)| at).find(is_whole).map(|at| &statement[at..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const KEYS: [&str; 5] = ["command", "args", "env", "url", "http_headers"];

    fn to(text: &str, entry: Value) -> Result<String, String> {
        set(text, "mcp_servers", "x", &KEYS, entry.as_object().unwrap())
    }

    const FILE: &str = "# mine\nmodel = \"m\"\n\n[mcp_servers.x]\n# why\ncommand = 'npx' # quoted so\nargs = [\n  \"-y\",\n  \"srv\",\n]\nstartup_timeout_sec = 30\n\n[mcp_servers.x.env]\n# the key\nA = 'one'\nB = \"two\"\n\n[mcp_servers.x.tools.go]\nask = true\n\n# the last\n[mcp_servers.y]\ncommand = \"y\"\n";

    #[test]
    fn only_what_changes_is_written_anew() {
        let same = json!({"command": "npx", "args": ["-y", "srv"], "env": {"A": "one", "B": "two"}});
        assert_eq!(to(FILE, same), Ok(FILE.into()));
        let changed = to(FILE, json!({"command": "npx", "args": ["srv"], "env": {"A": "1", "C": "3"}})).unwrap();
        assert_eq!(changed, FILE.replace("args = [\n  \"-y\",\n  \"srv\",\n]\n", "args = [\"srv\"]\n").replace("A = 'one'\nB = \"two\"\n", "A = \"1\"\nC = \"3\"\n"));
        let remote = to(FILE, json!({"url": "https://x", "http_headers": {"K": "v"}})).unwrap();
        assert_eq!(remote, "# mine\nmodel = \"m\"\n\n[mcp_servers.x]\n# why\nstartup_timeout_sec = 30\nurl = \"https://x\"\n\n[mcp_servers.x.http_headers]\nK = \"v\"\n\n# the key\n\n[mcp_servers.x.tools.go]\nask = true\n\n# the last\n[mcp_servers.y]\ncommand = \"y\"\n");
        let windows = FILE.replace('\n', "\r\n");
        assert_eq!(to(&windows, json!({"command": "npx", "args": ["srv"], "env": {"A": "1", "C": "3"}})), Ok(changed.replace('\n', "\r\n")));
    }

    #[test]
    fn the_comment_after_a_value_stays() {
        let text = "[mcp_servers.x]\nurl = \"https://a#b\" # prod\nargs = [\n  \"a\", # one\n] # all\ncommand = 'x' # gone\n";
        assert_eq!(to(text, json!({"url": "https://c", "args": ["b"]})), Ok("[mcp_servers.x]\nurl = \"https://c\" # prod\nargs = [\"b\"] # all\n".into()));
    }

    #[test]
    fn a_table_written_inline_or_with_dots_stays_one_and_what_is_odd_is_refused() {
        let inline = "[mcp_servers.x]\ncommand = \"a\"\nenv = { A = \"1\" }";
        assert_eq!(to(inline, json!({"command": "b", "env": {"A": "2", "b c": "3"}})), Ok("[mcp_servers.x]\ncommand = \"b\"\nenv = { A = \"2\", \"b c\" = \"3\" }\n".into()));
        assert_eq!(to("[mcp_servers.x]\nenv.A = \"1\"\nenv.B = \"2\"\ncommand = \"a\"\n", json!({"command": "a", "env": {"A": "3"}})), Ok("[mcp_servers.x]\nenv = { A = \"3\" }\ncommand = \"a\"\n".into()));
        assert_eq!(to("[mcp_servers.x]\ncommand = \"a\"", json!({"command": "a", "env": {"A": "3"}})), Ok("[mcp_servers.x]\ncommand = \"a\"\n\n[mcp_servers.x.env]\nA = \"3\"\n".into()));
        for odd in ["mcp_servers = { x = { command = \"a\" } }\n", "[mcp_servers]\nx = { command = \"a\" }\n", "[mcp_servers.x.env]\nA = \"1\"\n"] {
            assert!(to(odd, json!({"command": "b", "env": {"A": "2"}})).unwrap_err().contains("by hand"), "{odd}");
        }
        assert!(to("[mcp_servers.y]\ncommand = \"a\"\n", json!({"command": "b"})).is_err());
    }
}
