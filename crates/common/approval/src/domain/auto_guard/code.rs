//! What code given as text (`python3 -c`, `node -e`, a heredoc) does to files, as far as its calls
//! name them: `open("~/.bashrc", "a")`, `(Path.home() / ".ssh" / "id_rsa").read_text()`. A name that
//! only stands in it does nothing.

use std::collections::HashMap;

/// Something the code does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Effect {
    Reads(String),
    Changes(String),
    /// Written anew, so that nothing of it is left.
    Replaces(String),
    /// And whether with all that is in it.
    Deletes(String, bool),
    /// A shell command, and one that comes as its words.
    Shell(String),
    Runs(Vec<String>),
    /// What a database is asked to do, and the name or the file of one it opens.
    Asks(String),
    Opens(String),
    /// The code builds up more than Kael follows.
    Hides,
}

/// How deep brackets are followed.
const MAX_DEPTH: usize = 60;
/// How much text is put together or handed on in all (`s = s + s` doubles it each time).
const MAX_TEXT: usize = 16 * 1024 * 1024;

/// The files that code in a language Kael doesn't read names, and whether it changes them.
pub(super) fn mentions(code: &str) -> Vec<Effect> {
    const CHANGES: &[&str] = &["write", ">>", "'>", "\">", "append", "unlink", "rename", "copy", "move", "truncate", "chmod", "system", "exec", "delete"];
    const OPENS: &[&str] = &["open", "read", "shell", "system", "exec", "unlink", "rename", "file", "qx", "`"];
    if !OPENS.iter().any(|word| code.contains(word)) {
        return Vec::new();
    }
    let changes = CHANGES.iter().any(|word| code.contains(word));
    code.split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '`' | '(' | ')' | ',' | ';' | '[' | ']' | '{' | '}' | '<' | '>' | '=' | '|'))
        .filter(|word| word.contains(['.', '~']) && word.contains('/') && word.len() > 1)
        .flat_map(|word| std::iter::once(Effect::Reads(word.to_string())).chain(changes.then(|| Effect::Changes(word.to_string()))))
        .collect()
}

/// What Python, JavaScript, Ruby or PHP does.
pub(super) fn effects(code: &str) -> Vec<Effect> {
    let mut reader = Reader { tokens: tokens(code), at: 0, depth: 0, variables: HashMap::new(), effects: Vec::new(), left: MAX_TEXT };
    while reader.at < reader.tokens.len() {
        let before = reader.at;
        reader.expression();
        reader.at = reader.at.max(before + 1);
    }
    let read: Vec<String> = reader.effects.iter().filter_map(|effect| if let Effect::Reads(file) = effect { Some(file.clone()) } else { None }).collect();
    let edits = |effect| match effect {
        Effect::Replaces(file) if read.contains(&file) => Effect::Changes(file),
        other => other,
    };
    reader.effects.into_iter().map(edits).collect()
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Text(String),
    Name(String),
    Sign(char),
}

fn tokens(code: &str) -> Vec<Token> {
    let chars: Vec<char> = code.chars().collect();
    let mut out: Vec<Token> = Vec::new();
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        let line = |from: usize| chars[from..].iter().take_while(|c| **c != '\n').count();
        match c {
            '#' => at += line(at),
            '/' if chars.get(at + 1) == Some(&'/') => at += line(at),
            '/' if chars.get(at + 1) == Some(&'*') => {
                at += 2;
                while at < chars.len() && !(chars[at] == '*' && chars.get(at + 1) == Some(&'/')) {
                    at += 1;
                }
                at += 2;
            }
            '/' if starts_a_pattern(&out) && pattern(&chars[at + 1..]).is_some() => {
                at += 1 + pattern(&chars[at + 1..]).unwrap_or_default();
                out.push(Token::Name("pattern".into()));
            }
            '\'' | '"' | '`' => {
                let prefix = matches!(out.last(), Some(Token::Name(name)) if at > 0 && chars[at - 1].is_ascii_alphabetic() && name.len() <= 2 && name.chars().all(|c| "rbfuRBFU".contains(c)));
                if prefix {
                    out.pop();
                }
                let three = chars.get(at + 1) == Some(&c) && chars.get(at + 2) == Some(&c);
                at += if three { 3 } else { 1 };
                let mut text = String::new();
                while let Some(&next) = chars.get(at) {
                    if next == c && (!three || (chars.get(at + 1) == Some(&c) && chars.get(at + 2) == Some(&c))) {
                        break;
                    }
                    if next == '\\' {
                        at += 1;
                        text.extend(chars.get(at).map(|c| if *c == 'n' { '\n' } else { *c }));
                    } else {
                        text.push(next);
                    }
                    at += 1;
                }
                at += if three { 3 } else { 1 };
                out.push(Token::Text(with_home(&text)));
            }
            c if c.is_alphanumeric() || matches!(c, '_' | '$' | '@') => {
                let len = 1 + chars[at + 1..].iter().take_while(|c| c.is_alphanumeric() || **c == '_').count();
                out.push(Token::Name(chars[at..at + len].iter().collect()));
                at += len;
            }
            c => {
                if c == '\n' || !c.is_whitespace() {
                    out.push(Token::Sign(c));
                }
                at += 1;
            }
        }
    }
    out
}

/// Whether a `/` after `before` begins a pattern of JavaScript's: it divides, or joins a path, after a
/// value.
fn starts_a_pattern(before: &[Token]) -> bool {
    match before.iter().rev().find(|token| **token != Token::Sign('\n')) {
        None => true,
        Some(Token::Name(name)) => BEFORE.contains(&name.as_str()),
        Some(Token::Text(_)) => false,
        Some(Token::Sign(sign)) => !matches!(sign, ')' | ']' | '}'),
    }
}

const LONGEST_PATTERN: usize = 500;

/// How far a pattern goes that ends on this line: `[^/]+/g`.
fn pattern(rest: &[char]) -> Option<usize> {
    let mut in_set = false;
    let mut escaped = false;
    for (at, c) in rest.iter().take(LONGEST_PATTERN).enumerate() {
        match c {
            '\n' => return None,
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => in_set = true,
            ']' => in_set = false,
            '/' if !in_set => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// `f"{Path.home()}/x"` and `${os.homedir()}/x` with the home folder filled in.
fn with_home(text: &str) -> String {
    let Some(end) = text.find('}').filter(|_| text.starts_with(['{', '$', '#'])) else { return text.to_string() };
    if text[..end].to_ascii_lowercase().contains("home") { format!("~{}", &text[end + 1..]) } else { text.to_string() }
}

#[derive(Debug, Clone, Default, PartialEq)]
enum Value {
    #[default]
    Unknown,
    Text(String),
    /// Built by `Path(…)` and the like, so that its methods are those of a file.
    Path(String),
    List(Vec<String>),
}

impl Value {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) | Self::Path(text) => Some(text),
            _ => None,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Unknown => 0,
            Self::Text(text) | Self::Path(text) => text.len(),
            Self::List(items) => items.iter().map(|item| item.len() + 24).sum(),
        }
    }
}

/// Parts of a function's name that say it opens or takes a file by its path.
const TAKES_A_FILE: &[&str] = &["read", "load", "open", "parse", "file", "cat", "source", "config", "values", "upload", "send", "stream", "key"];

/// Calls that open a database.
const OPENS_A_DATABASE: &[&str] = &["connect", "database", "databasesync", "create_engine", "createconnection", "createpool", "sqlite3", "better-sqlite3"];

/// Words of the languages that stand before an expression.
const BEFORE: &[&str] = &["const", "let", "var", "import", "from", "as", "with", "for", "in", "of", "if", "elif", "while", "return", "await", "new", "not", "and", "or", "async", "yield", "del", "assert"];

/// Modules whose functions work on files.
const FILE_MODULES: &[&str] = &["os", "fs", "fsp", "fse", "shutil", "file", "fileutils", "path", "deno", "bun", "pathlib", "promises", "fs/promises", "node:fs", "node:fs/promises", "fs-extra", "io"];

/// Calls that only say or compare what they are given.
const ONLY_TEXT: &[&str] = &[
    "print", "log", "info", "warn", "error", "debug", "write", "puts", "p", "echo", "append", "replace", "replaceall", "sub", "gsub", "split", "startswith", "endswith", "includes", "indexof", "index",
    "find", "count", "add", "test", "match", "search", "compile", "push", "insert", "remove", "require", "exists", "existssync", "is_file", "isfile", "is_dir", "isdir", "stat", "basename", "dirname", "relpath",
    "literal", "format", "strip", "has", "get", "set", "discard", "extend", "glob", "rglob", "listdir", "readdir", "mkdir", "makedirs", "exit", "len", "findall", "fnmatch",
];

struct Reader {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
    variables: HashMap<String, Value>,
    effects: Vec<Effect>,
    left: usize,
}

impl Reader {
    /// `value`, as long as there is text left to hand on; after that nothing more is read.
    fn within_limits(&mut self, value: Value) -> Value {
        let len = value.len();
        if len > self.left {
            self.gives_up();
            return Value::Unknown;
        }
        self.left -= len;
        value
    }

    fn gives_up(&mut self) {
        if self.effects.last() != Some(&Effect::Hides) {
            self.effects.push(Effect::Hides);
        }
        self.left = 0;
        self.at = self.tokens.len();
    }

    fn sign(&self, ahead: usize) -> Option<char> {
        match self.tokens.get(self.at + ahead) {
            Some(Token::Sign(c)) => Some(*c),
            _ => None,
        }
    }

    /// Past line ends, inside brackets and before a `.` that goes on.
    fn next_line(&mut self) {
        while self.sign(0) == Some('\n') && (self.depth > 0 || self.sign(1) == Some('.')) {
            self.at += 1;
        }
    }

    /// Values joined with `/` or `+`.
    fn expression(&mut self) -> Value {
        if self.depth > MAX_DEPTH {
            self.at += 1;
            return Value::Unknown;
        }
        let mut value = self.primary();
        loop {
            self.next_line();
            let Some(sign @ ('/' | '+')) = self.sign(0) else { return value };
            self.at += 1;
            let right = self.primary();
            if value.len() + right.len() > self.left {
                self.gives_up();
                return Value::Unknown;
            }
            let right = right.text();
            let joined = match value {
                Value::Path(left) => Value::Path(format!("{left}/{}", right.unwrap_or("x"))),
                Value::Text(left) if sign == '+' => Value::Text(format!("{left}{}", right.unwrap_or_default())),
                other => other,
            };
            value = self.within_limits(joined);
        }
    }

    fn primary(&mut self) -> Value {
        self.next_line();
        while matches!(self.tokens.get(self.at), Some(Token::Name(name)) if BEFORE.contains(&name.as_str())) {
            self.at += 1;
        }
        let token = self.tokens.get(self.at).cloned();
        let (value, name) = match token {
            Some(Token::Text(text)) => {
                self.at += 1;
                (Value::Text(text), String::new())
            }
            Some(Token::Name(name)) => {
                if self.sign(1) == Some('=') && !matches!(self.sign(2), Some('=' | '>' | '~')) {
                    self.at += 2;
                    let value = self.expression();
                    let kept = self.within_limits(value.clone());
                    self.variables.insert(name, kept);
                    return value;
                }
                self.at += 1;
                let value = self.variables.get(&name).cloned().unwrap_or_default();
                (self.within_limits(value), name)
            }
            Some(Token::Sign('(')) => {
                self.at += 1;
                (self.until(')').into_iter().last().unwrap_or_default(), String::new())
            }
            Some(Token::Sign('[')) => {
                self.at += 1;
                let items = self.until(']');
                (Value::List(items.iter().map(|item| item.text().unwrap_or("x").to_string()).collect()), String::new())
            }
            _ => return Value::Unknown,
        };
        self.followed(value, name)
    }

    /// The `.name`, `(…)` and `[…]` after a value that `called` names.
    fn followed(&mut self, mut value: Value, mut called: String) -> Value {
        loop {
            self.next_line();
            if let Some(Token::Text(text)) = self.tokens.get(self.at) {
                let name = called.rsplit('.').next().unwrap_or(&called).to_ascii_lowercase();
                if !matches!(name.as_str(), "sql" | "$executeraw" | "$queryraw" | "$") {
                    return value;
                }
                let text = Value::Text(text.clone());
                self.at += 1;
                value = self.call(&called, value, &[text]);
                continue;
            }
            match (self.sign(0), self.tokens.get(self.at + 1)) {
                (Some('.'), Some(Token::Name(name))) => {
                    called = format!("{called}.{name}");
                    self.at += 2;
                    if called == "process.env.HOME" {
                        value = Value::Path("~".into());
                    }
                }
                (Some('('), _) => {
                    self.at += 1;
                    let args = self.until(')');
                    let module = matches!(called.as_str(), "require" | "import" | "__import__").then(|| args.first().and_then(Value::text).unwrap_or_default().to_string());
                    value = self.call(&called, value, &args);
                    called = module.unwrap_or_default();
                }
                (Some('['), _) => {
                    self.at += 1;
                    let key = self.until(']');
                    let is_home = called.to_ascii_lowercase().ends_with("env") || called.ends_with("environ");
                    value = if is_home && key.first().and_then(Value::text) == Some("HOME") { Value::Path("~".into()) } else { Value::Unknown };
                }
                _ => return value,
            }
        }
    }

    /// The values up to the bracket that closes.
    fn until(&mut self, close: char) -> Vec<Value> {
        let mut values = Vec::new();
        self.depth += 1;
        while self.at < self.tokens.len() {
            match self.sign(0) {
                Some(sign) if sign == close => {
                    self.at += 1;
                    break;
                }
                Some(',' | '\n') => self.at += 1,
                _ => {
                    let before = self.at;
                    let value = self.expression();
                    if self.at == before {
                        self.at += 1;
                    } else {
                        values.push(value);
                    }
                }
            }
        }
        self.depth -= 1;
        values
    }

    /// `called(args)`; `on` is what a method belongs to.
    fn call(&mut self, called: &str, on: Value, args: &[Value]) -> Value {
        let called = called.to_ascii_lowercase();
        let (owner, name) = called.rsplit_once('.').unwrap_or(("", &called));
        let name = name.strip_suffix("sync").unwrap_or(name);
        let module = owner.rsplit('.').next().unwrap_or(owner);
        let of_files = FILE_MODULES.contains(&module) || owner.ends_with("fs");
        let text = |n: usize| args.get(n).and_then(Value::text).map(String::from);
        let own = if let Value::Path(path) = &on { Some(path.clone()) } else { None };
        let first = own.clone().or_else(|| text(0));
        let effect = |make: fn(String) -> Effect, file: Option<String>| file.map(make);
        let mut effects: Vec<Option<Effect>> = Vec::new();
        let mut result = Value::Unknown;
        if OPENS_A_DATABASE.contains(&name) {
            effects.push(effect(Effect::Opens, text(0)));
        }
        match name {
            "run" | "call" | "popen" | "check_call" | "check_output" | "spawn" if matches!(args.first(), Some(Value::List(_))) => {
                effects.push(if let Some(Value::List(words)) = args.first() { Some(Effect::Runs(words.clone())) } else { None });
            }
            "text" | "sql" => result = text(0).map_or(Value::Unknown, Value::Text),
            "homedir" => result = Value::Path("~".into()),
            "home" if matches!(module, "path" | "dir" | "pathlib") => result = Value::Path("~".into()),
            "getenv" | "get" if text(0).as_deref() == Some("HOME") => result = Value::Path("~".into()),
            "expanduser" | "abspath" | "realpath" | "resolve" | "normalize" | "expand_path" | "absolute" | "str" | "string" if args.len() <= 1 => {
                result = own.or_else(|| text(0)).map_or(Value::Unknown, Value::Path);
            }
            "path" | "purepath" | "joinpath" | "join" | "resolve" if name != "join" || of_files => {
                let parts: Vec<String> = own.into_iter().chain(args.iter().map(|arg| arg.text().unwrap_or("x").to_string())).collect();
                result = Value::Path(parts.join("/"));
            }
            "open" | "fopen" => {
                let from = usize::from(own.is_none());
                let writes = args.iter().skip(from).filter_map(Value::text).any(|mode| mode.len() <= 4 && mode.chars().all(|c| "rwaxb+t".contains(c)) && mode.contains(['w', 'a', 'x', '+']));
                let anew = args.iter().skip(from).filter_map(Value::text).any(|mode| mode.len() <= 4 && mode.contains('w') && mode.chars().all(|c| "wb+t".contains(c)));
                effects.push(effect(if anew { Effect::Replaces } else if writes { Effect::Changes } else { Effect::Reads }, first));
            }
            "read_text" | "read_bytes" | "readfile" | "readtextfile" | "createreadstream" | "file_get_contents" | "readjson" => effects.push(effect(Effect::Reads, first)),
            "write_text" | "write_bytes" | "writefile" | "writetextfile" | "createwritestream" | "file_put_contents" | "truncate" | "writejson" | "outputfile" => {
                effects.push(effect(Effect::Replaces, first));
            }
            "touch" | "chmod" | "chown" | "appendfile" => effects.push(effect(Effect::Changes, first)),
            "write" if of_files => effects.push(effect(Effect::Changes, text(0))),
            "copy" | "copy2" | "cp" | "copyfile" | "copytree" | "cp_r" if of_files || name.len() > 5 => effects.extend([effect(Effect::Reads, text(0)), effect(Effect::Changes, text(1))]),
            "rename" | "renames" | "replace" | "move" | "mv" if own.is_some() => effects.extend([effect(Effect::Changes, own), effect(Effect::Changes, text(0))]),
            "rename" | "renames" | "replace" | "move" | "mv" if of_files => effects.extend([effect(Effect::Changes, text(0)), effect(Effect::Changes, text(1))]),
            "symlink" | "ln_s" => effects.push(effect(Effect::Changes, text(1))),
            "symlink_to" => effects.push(effect(Effect::Changes, own)),
            "rmtree" | "rm_rf" | "rm_r" | "emptydir" => effects.push(first.map(|file| Effect::Deletes(file, true))),
            "rm" | "remove" if of_files => effects.push(first.map(|file| Effect::Deletes(file, true))),
            "unlink" | "rmdir" | "removedirs" if own.is_some() || of_files || owner.is_empty() => effects.push(first.map(|file| Effect::Deletes(file, false))),
            "exec" if !(owner.is_empty() || owner.contains("child_process") || module == "cp") => effects.push(effect(Effect::Asks, text(0))),
            "run" | "call" if !(owner.is_empty() || owner.contains("subprocess")) => effects.extend([effect(Effect::Asks, text(0)), effect(Effect::Shell, text(0))]),
            "system" | "popen" | "getoutput" | "exec" | "spawn" | "execfile" | "run" | "call" | "check_call" | "check_output" | "shell_exec" | "passthru" | "execa" | "sh" | "shell" | "$" | "run_command" | "run_cmd" => {
                effects.push(match (args.first(), args.get(1)) {
                    (Some(Value::List(words)), _) => Some(Effect::Runs(words.clone())),
                    (Some(program), Some(Value::List(words))) => program.text().map(|program| Effect::Runs(std::iter::once(program.to_string()).chain(words.iter().cloned()).collect())),
                    _ => text(0).map(Effect::Shell),
                });
            }
            "execute" | "executescript" | "executemany" | "query" | "raw" | "unsafe" | "$executerawunsafe" | "$executeraw" | "$queryraw" => effects.push(effect(Effect::Asks, text(0))),
            "dropdatabase" => effects.push(Some(Effect::Asks("dropDatabase()".into()))),
            name if ONLY_TEXT.contains(&name) => {}
            _ if TAKES_A_FILE.iter().any(|part| name.contains(part)) || OPENS_A_DATABASE.contains(&name) => effects.extend(args.iter().filter_map(Value::text).filter(|text| !text.contains(char::is_whitespace)).map(|text| Some(Effect::Reads(text.to_string())))),
            _ => {}
        }
        for effect in effects.into_iter().flatten() {
            let len = match &effect {
                Effect::Runs(words) => words.iter().map(String::len).sum(),
                Effect::Reads(text) | Effect::Changes(text) | Effect::Replaces(text) | Effect::Deletes(text, _) | Effect::Shell(text) | Effect::Asks(text) | Effect::Opens(text) => text.len(),
                Effect::Hides => 0,
            };
            if len > self.left {
                self.gives_up();
                return Value::Unknown;
            }
            self.left -= len;
            self.effects.push(effect);
        }
        self.within_limits(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_or_changed_by_what_is_called_on_it() {
        for (code, expected) in [
            ("print(open('a').read())", vec![Effect::Reads("a".into())]),
            ("with open('b', mode='a') as f: f.write('~/.bashrc')", vec![Effect::Changes("b".into())]),
            ("p = Path.home() / '.claude' / 'settings.json'\np.write_text('x')", vec![Effect::Replaces("~/.claude/settings.json".into())]),
            ("const f=path.join(os.homedir(),'.zshrc');fs.appendFileSync(f,'x')", vec![Effect::Changes("~/.zshrc".into())]),
            ("fs.readFileSync(`${process.env.HOME}/.netrc`)", vec![Effect::Reads("~/.netrc".into())]),
            ("require('fs').rmSync('.git',{recursive:true})", vec![Effect::Deletes(".git".into(), true)]),
            ("shutil.rmtree(os.path.expanduser('~/x'))", vec![Effect::Deletes("~/x".into(), true)]),
            ("subprocess.run(['git','push','--force'])", vec![Effect::Runs(vec!["git".into(), "push".into(), "--force".into()])]),
            ("subprocess.run('git push -f', shell=True)", vec![Effect::Shell("git push -f".into())]),
            ("for d in dirs:\n  if '.git' in dirs: dirs.remove('.git') # .git/hooks", vec![]),
            ("import subprocess as sp; sp.run(['npm','publish'])", vec![Effect::Runs(vec!["npm".into(), "publish".into()])]),
            ("c.execute(text('DROP TABLE users'))", vec![Effect::Asks("DROP TABLE users".into())]),
            ("prisma.$executeRaw`TRUNCATE users`", vec![Effect::Asks("TRUNCATE users".into())]),
            ("db.execute(sql`DROP TABLE users`)", vec![Effect::Asks("DROP TABLE users".into())]),
            ("s.replace(/'/g, '\"')\nexecSync('git push -f')", vec![Effect::Shell("git push -f".into())]),
            ("p = (\n  Path.home()\n  / 'a/b'\n)\nopen(p)", vec![Effect::Reads("~/a/b".into())]),
            ("t = open('.env').read()\nopen('.env', 'w').write(t + 'A=1')", vec![Effect::Reads(".env".into()), Effect::Changes(".env".into())]),
            ("open('.env', 'w').write('A=1')", vec![Effect::Replaces(".env".into())]),
            ("assert judge('~/.ssh/id_rsa') is None", vec![]),
            ("s = s.replace('~/.bashrc', 'x'); print('~/.ssh/id_rsa')", vec![]),
        ] {
            assert_eq!(effects(code), expected, "{code}");
        }
    }

    #[test]
    fn any_text_comes_to_an_end() {
        let doubled = format!("s = 'abcdefgh'\n{}", "s = s + s\n".repeat(6_000));
        assert_eq!(effects(&doubled), [Effect::Hides]);
        let handed_on = format!("s = '{}'\n{}", "a".repeat(30_000), "f.load(s)\n".repeat(3_000));
        assert!(effects(&handed_on).contains(&Effect::Hides));
        for code in ["(".repeat(500), "[".repeat(500), "a.b(".repeat(500), "'".into(), "'''".into(), "f\"{".into(), "a=".repeat(500), "/*".into(), "x = = y".into()] {
            effects(&code);
        }
    }
}
