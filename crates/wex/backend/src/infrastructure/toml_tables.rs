//! Putting a table into a TOML settings file, changing it ([`set`]) and taking one out, with every other byte of the
//! file left as it is: comments, order and spacing. The change is made in the text and then read
//! back; where it would change anything else, the file is refused. Must not know what is in it.

use serde_json::{Map, Value};

mod set;
pub use set::set;

/// `text` with the table `[<list>.<name>]` added at its end.
pub fn put(text: &str, list: &str, name: &str, entry: &Map<String, Value>) -> Result<String, String> {
    let mut wanted = parsed(text)?;
    let tables = wanted.entry(list).or_insert_with(|| toml::Table::new().into());
    let tables = tables.as_table_mut().ok_or_else(|| format!("`{list}` in it is not a table"))?;
    if tables.contains_key(name) {
        return Err(format!("`{name}` is already in it"));
    }
    tables.insert(name.into(), toml::Value::try_from(entry).map_err(|e| e.to_string())?);
    let gap = if text.is_empty() || text.ends_with("\n\n") || text.ends_with("\n\r\n") { "" } else if text.ends_with('\n') { "\n" } else { "\n\n" };
    let added = format!("{gap}{}", table(&format!("{list}.{}", key(name)), entry));
    let new = format!("{text}{}", if text.contains("\r\n") { added.replace('\n', "\r\n") } else { added });
    checked(new, &wanted)
}

/// `text` without the table `[<list>.<name>]` and those below it.
pub fn take(text: &str, list: &str, name: &str) -> Result<String, String> {
    let mut wanted = parsed(text)?;
    let taken = wanted.get_mut(list).and_then(toml::Value::as_table_mut).and_then(|tables| tables.remove(name));
    if taken.is_none() {
        return Err(format!("`{name}` is not in it"));
    }
    let (mut kept, mut held, mut inside) = (String::with_capacity(text.len()), String::new(), false);
    for line in text.split_inclusive('\n') {
        let bare = line.trim_start();
        if let Some(path) = header(bare) {
            inside = path.len() >= 2 && path[0] == list && path[1] == name;
            if !inside || held.contains('#') {
                kept.push_str(&held);
            }
            held.clear();
        }
        match inside {
            true if bare.is_empty() || bare.starts_with('#') => held.push_str(line),
            true => held.clear(),
            false => kept.push_str(line),
        }
    }
    if inside && held.contains('#') {
        kept.push_str(&held);
    }
    if wanted.get(list).and_then(toml::Value::as_table).is_some_and(toml::Table::is_empty) && !parsed(&kept).is_ok_and(|now| now.contains_key(list)) {
        wanted.remove(list);
    }
    checked(kept, &wanted)
}

/// `text` without `name` in the list `<list> = ["…"]` that stands before the first table, or in
/// the one called `table`.
pub fn without(text: &str, table: Option<&str>, list: &str, name: &str) -> Result<String, String> {
    let mut wanted = parsed(text)?;
    let lists = if let Some(table) = table { wanted.get_mut(table).and_then(toml::Value::as_table_mut) } else { Some(&mut wanted) };
    let Some(names) = lists.and_then(|lists| lists.get_mut(list)).and_then(toml::Value::as_array_mut).filter(|names| names.iter().any(|held| held.as_str() == Some(name))) else {
        return Ok(text.to_string());
    };
    names.retain(|held| held.as_str() != Some(name));
    let names: Value = names.iter().filter_map(toml::Value::as_str).collect();
    let by_hand = || format!("take \"{name}\" out of `{list}` by hand");
    let is_it = |line: &str| line.trim_start().strip_prefix(list).is_some_and(|rest| rest.trim_start().starts_with('='));
    let mut is_there = table.is_none();
    let start = text.split_inclusive('\n').take_while(|line| {
        is_there |= table.is_some_and(|table| header(line.trim_start()).is_some_and(|path| path == [table]));
        !(is_there && is_it(line))
    }).map(str::len).sum::<usize>();
    let mut ends = text[start..].split_inclusive('\n').scan(start, |end, line| {
        *end += line.len();
        Some(*end)
    });
    let end = ends.find(|end| text[start..*end].parse::<toml::Table>().is_ok()).filter(|end| !text[start..*end].contains('#')).ok_or_else(by_hand)?;
    let line_end = if text[start..end].ends_with("\r\n") { "\r\n" } else { "\n" };
    checked(format!("{}{list} = {}{line_end}{}", &text[..start], inline(&names), &text[end..]), &wanted).map_err(|_| by_hand())
}

/// The text of a file with all of `config`, for a copy that the person doesn't edit. Each table has a header of
/// its own, because a program that changes the file can refuse one that is written inline.
pub fn whole(config: &toml::Table) -> Result<String, String> {
    let new = sections("", config);
    if parsed(&new).is_ok_and(|now| sections("", &now) == new) { Ok(new) } else { Err("Kael can't copy it".into()) }
}

/// What `config`, the table at `path`, says: its own values first, then the tables in it.
fn sections(path: &str, config: &toml::Table) -> String {
    let (mut values, mut tables) = (String::new(), String::new());
    for (name, value) in config {
        let below = if path.is_empty() { key(name) } else { format!("{path}.{}", key(name)) };
        let rows = value.as_array().filter(|rows| !rows.is_empty()).and_then(|rows| rows.iter().map(toml::Value::as_table).collect::<Option<Vec<_>>>());
        match (value, rows) {
            (toml::Value::Table(table), _) => tables.push_str(&format!("\n[{below}]\n{}", sections(&below, table))),
            (_, Some(rows)) => rows.into_iter().for_each(|row| tables.push_str(&format!("\n[[{below}]]\n{}", sections(&below, row)))),
            _ => values.push_str(&format!("{} = {}\n", key(name), as_it_is(value))),
        }
    }
    values + &tables
}

/// Any value, also those that JSON doesn't have.
fn as_it_is(value: &toml::Value) -> String {
    match value {
        toml::Value::String(text) => quoted(text),
        toml::Value::Integer(number) => number.to_string(),
        toml::Value::Float(number) => format!("{number:?}").replace("NaN", "nan"),
        toml::Value::Boolean(is) => is.to_string(),
        toml::Value::Datetime(time) => time.to_string(),
        toml::Value::Array(items) => format!("[{}]", items.iter().map(as_it_is).collect::<Vec<_>>().join(", ")),
        toml::Value::Table(values) => format!("{{ {} }}", values.iter().map(|(name, value)| format!("{} = {}", key(name), as_it_is(value))).collect::<Vec<_>>().join(", ")),
    }
}

fn parsed(text: &str) -> Result<toml::Table, String> {
    text.parse().map_err(|_| "it is not valid TOML".to_string())
}

fn checked(new: String, wanted: &toml::Table) -> Result<String, String> {
    if parsed(&new).is_ok_and(|now| now == *wanted) { Ok(new) } else { Err("it is written in a way that Kael can't change safely: change it by hand".into()) }
}

/// The keys of a `[a."b.c"]` line.
fn header(line: &str) -> Option<Vec<String>> {
    if !line.starts_with('[') || line.starts_with("[[") {
        return line.starts_with("[[").then(Vec::new);
    }
    let table: toml::Table = line.parse().ok()?;
    let (mut keys, mut at) = (Vec::new(), &table);
    while let Some((key, value)) = at.iter().next() {
        keys.push(key.clone());
        let Some(below) = value.as_table() else { break };
        at = below;
    }
    Some(keys)
}

/// A table and those below it. What is not a table stands first, as TOML has it.
fn table(path: &str, entry: &Map<String, Value>) -> String {
    let mut out = format!("[{path}]\n");
    for (name, value) in entry.iter().filter(|(_, value)| !value.is_object()) {
        out.push_str(&format!("{} = {}\n", key(name), inline(value)));
    }
    for (name, value) in entry {
        if let Value::Object(below) = value {
            out.push_str(&format!("\n{}", table(&format!("{path}.{}", key(name)), below)));
        }
    }
    out
}

fn inline(value: &Value) -> String {
    match value {
        Value::String(text) => quoted(text),
        Value::Array(items) => format!("[{}]", items.iter().map(inline).collect::<Vec<_>>().join(", ")),
        Value::Object(values) => format!("{{ {} }}", values.iter().map(|(name, value)| format!("{} = {}", key(name), inline(value))).collect::<Vec<_>>().join(", ")),
        plain => plain.to_string(),
    }
}

fn key(name: &str) -> String {
    let bare = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if bare { name.into() } else { quoted(name) }
}

/// A basic string: JSON's escapes are all TOML's too, but JSON leaves DEL as it is.
fn quoted(text: &str) -> String {
    Value::from(text).to_string().replace('\u{7f}', "\\u007F")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    const FILE: &str = "# mine\nmodel = \"x\"   # keep\n\n[mcp_servers.old]\ncommand = 'a'\n\n# about b\n[mcp_servers.\"b\"]\nurl = \"https://b\"\n[mcp_servers.b.tools.go]\nask = true\n\n# the profile\n[profiles.p]\nmodel = \"y\"\n";

    #[test]
    fn a_table_goes_in_at_the_end_and_comes_out_with_nothing_else_changed() {
        let new = entry(json!({"command": "npx", "args": ["-y", "a\"b\\c\n"], "env": {"K": "v", "odd key": "\u{7f}"}}));
        let with = put(FILE, "mcp_servers", "linear", &new).unwrap();
        assert_eq!(with, format!("{FILE}\n[mcp_servers.linear]\nargs = [\"-y\", \"a\\\"b\\\\c\\n\"]\ncommand = \"npx\"\n\n[mcp_servers.linear.env]\nK = \"v\"\n\"odd key\" = \"\\u007F\"\n"));
        assert_eq!(take(&with, "mcp_servers", "linear").unwrap().trim_end(), FILE.trim_end());
        assert_eq!(take(FILE, "mcp_servers", "b").unwrap(), FILE.replace("[mcp_servers.\"b\"]\nurl = \"https://b\"\n[mcp_servers.b.tools.go]\nask = true\n", ""));
        let off = "\n# off for now:\n# [mcp_servers.sentry]\n\n";
        assert_eq!(take(&format!("[mcp_servers.x]\ncommand = 'a'\n{off}[mcp_servers.x.env]\nA = 'b'\n"), "mcp_servers", "x").unwrap(), off, "what is commented out between its tables");
        assert_eq!(put("", "mcp_servers", "x", &entry(json!({"url": "https://x"}))).unwrap(), "[mcp_servers.x]\nurl = \"https://x\"\n");
        assert_eq!(put("a = 1", "mcp_servers", "x", &entry(json!({"url": "u"}))).unwrap(), "a = 1\n\n[mcp_servers.x]\nurl = \"u\"\n");
        let windows = put("a = 1\r\n", "mcp_servers", "x", &entry(json!({"url": "u"}))).unwrap();
        assert_eq!(windows, "a = 1\r\n\r\n[mcp_servers.x]\r\nurl = \"u\"\r\n");
        assert_eq!(take(&windows, "mcp_servers", "x").unwrap(), "a = 1\r\n\r\n");
    }

    #[test]
    fn a_copy_has_a_header_for_each_table() {
        let config: toml::Table = "x = nan\nat = 2026-12-26T10:00:00Z\nnone = []\n[a]\n[a.\"b c\"]\nd = { e = 1 }\nf = 2.0\n[[rows]]\nn = 1\n[rows.in]\nm = 2\n[[rows]]\n[last]\nmixed = [{ a = 1 }, 2]\n".parse().unwrap();
        assert_eq!(whole(&config).unwrap(), "at = 2026-12-26T10:00:00Z\nnone = []\nx = nan\n\n[a]\n\n[a.\"b c\"]\nf = 2.0\n\n[a.\"b c\".d]\ne = 1\n\n[last]\nmixed = [{ a = 1 }, 2]\n\n[[rows]]\nn = 1\n\n[rows.in]\nm = 2\n\n[[rows]]\n");
    }

    #[test]
    fn a_name_goes_out_of_a_list_with_nothing_else_changed() {
        let of = |text: &str| without(text, None, "off", "b");
        assert_eq!(of("# mine\nx = 1\noff = [\"a\", \"b\"]\ny = 2 # keep\n[t]\noff = [\"b\"]\n").unwrap(), "# mine\nx = 1\noff = [\"a\"]\ny = 2 # keep\n[t]\noff = [\"b\"]\n");
        assert_eq!(of("off = [\n  \"b\",\n  \"c\",\n]\r\n").unwrap(), "off = [\"c\"]\r\n");
        for same in ["", "off = [\"a\"]", "off = 1\n", "[t]\noff = [\"b\"]\n"] {
            assert_eq!(of(same).unwrap(), same);
        }
        let in_table = without("off = [\"b\"]\n[a]\noff = [\"b\"]\n[t]\noff = [\"b\", \"c\"]\n", Some("t"), "off", "b");
        assert_eq!(in_table.unwrap(), "off = [\"b\"]\n[a]\noff = [\"b\"]\n[t]\noff = [\"c\"]\n");
        for odd in ["off = [\"b\"] # why\n", "\"off\" = [\"b\"]\n"] {
            assert!(of(odd).unwrap_err().contains("by hand"), "{odd}");
        }
    }

    #[test]
    fn what_cannot_be_changed_safely_is_refused() {
        let new = entry(json!({"command": "x"}));
        for (text, why) in [
            ("a = ", "not valid TOML"),
            ("[mcp_servers.x]\ncommand = 'a'", "already in it"),
            ("mcp_servers = { a = { command = 'a' } }\n", "by hand"),
            ("mcp_servers = 1\n", "not a table"),
        ] {
            assert!(put(text, "mcp_servers", "x", &new).unwrap_err().contains(why), "{text}");
        }
        for (text, why) in [
            ("[mcp_servers.y]\ncommand = 'a'", "not in it"),
            ("mcp_servers = { x = { command = 'a' } }\n", "by hand"),
            ("[mcp_servers]\nx.command = 'a'\n", "by hand"),
            ("[mcp_servers.x]\ncommand = 'a'\n[other]\nt = '''\n[mcp_servers.x]\n'''\n", "by hand"),
        ] {
            assert!(take(text, "mcp_servers", "x").unwrap_err().contains(why), "{text}");
        }
        assert_eq!(take("[mcp_servers]\n[mcp_servers.x]\ncommand = '''\n[a]\n'''\n[b]\n", "mcp_servers", "x").map_err(|e| e.contains("by hand")), Err(true));
        assert_eq!(take("[mcp_servers]\n\n[mcp_servers.x]\ncommand = 'a'\n[[b]]\nc = 1\n", "mcp_servers", "x").unwrap(), "[mcp_servers]\n\n[[b]]\nc = 1\n");
    }
}
