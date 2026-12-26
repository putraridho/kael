//! A command line taken apart as the shell reads it: simple commands with their redirections, what
//! a heredoc or a `$(…)` holds by itself, and which words were quoted. Nothing in a quoted text, a
//! comment or a heredoc is taken for a command that it is not.

/// The body of a heredoc or a here-string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Heredoc {
    pub text: String,
    /// Its end word was quoted: the shell puts nothing in it.
    pub literal: bool,
}

/// One word. What quotes or a backslash protect is kept as a mark until [`shown`], and a
/// substitution's place holds its [`mark`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Token {
    pub text: String,
    /// A part of it was quoted, so that what a variable holds stays one word.
    pub quoted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Target {
    File(Token),
    Heredoc(usize),
    Text(Token),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Redirect {
    pub writes: bool,
    pub appends: bool,
    /// Only what a program says of errors goes there.
    pub errors: bool,
    pub target: Target,
}

/// One simple command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Command {
    pub tokens: Vec<Token>,
    pub redirects: Vec<Redirect>,
    /// `name=(…)`: the name and the values.
    pub arrays: Vec<(String, Vec<Token>)>,
    /// It reads what the command before it prints.
    pub from_pipe: bool,
    pub to_pipe: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Part {
    Command(Command),
    /// `(` and `)`: where it goes and what it sets in between stays there.
    Open,
    Close,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Script {
    pub parts: Vec<Part>,
    pub heredocs: Vec<Heredoc>,
    pub substitutions: Vec<Script>,
    /// Something in it is nested deeper than Kael follows.
    pub too_deep: bool,
}

const MARK: char = '\u{e010}';
const END: char = '\u{e011}';
/// What quotes protect, and the marks that stand for it.
const PROTECTED: [(char, char); 5] = [('{', '\u{e001}'), ('}', '\u{e002}'), (',', '\u{e003}'), ('$', '\u{e004}'), ('~', '\u{e005}')];
const MAX_DEPTH: usize = 12;
/// How far the end of an arithmetic expression is looked for.
const MAX_ARITHMETIC: usize = 1_000;

/// Where the output of substitution `n` goes in a word.
pub(super) fn mark(n: usize) -> String {
    format!("{MARK}{n}{END}")
}

/// The substitutions whose places are in `word`.
pub(super) fn marks_in(word: &str) -> impl Iterator<Item = usize> + '_ {
    word.split(MARK).skip(1).filter_map(|rest| rest.split_once(END)?.0.parse().ok())
}

/// Whether `word` holds what only running the command would tell.
pub(super) fn is_unknown(word: &str) -> bool {
    word.contains(MARK)
}

fn protected(c: char, but: &[char]) -> char {
    PROTECTED.iter().find(|(plain, _)| *plain == c && !but.contains(plain)).map_or(c, |(_, mark)| *mark)
}

/// `word` with the characters that its quotes protected.
pub(super) fn shown(word: &str) -> String {
    word.chars().map(|c| PROTECTED.iter().find(|(_, mark)| *mark == c).map_or(c, |(plain, _)| *plain)).collect()
}

/// `text` with what only a shell would fill in protected: a program printed it.
pub(super) fn kept(text: &str) -> String {
    text.chars().map(|c| protected(c, &['~'])).collect()
}

/// Read `command`.
pub(super) fn read(command: &str) -> Script {
    Reader::new(command, 0).script(false)
}

/// The substitutions in the body of a heredoc that isn't literal.
pub(super) fn read_body(text: &str) -> Script {
    let mut reader = Reader::new(text, 0);
    let mut script = Script::default();
    while let Some(c) = reader.peek(0) {
        match c {
            '\\' => reader.at += 2,
            '$' => {
                reader.dollar(&mut script, true);
            }
            '`' => {
                reader.backticks(&mut script);
            }
            _ => reader.at += 1,
        }
    }
    script
}

struct Reader {
    chars: Vec<char>,
    at: usize,
    depth: usize,
    /// Heredocs whose bodies start after this line: the end word, `<<-`, and whether it was quoted.
    waiting: Vec<(String, bool, bool)>,
}

impl Reader {
    fn new(text: &str, depth: usize) -> Self {
        let chars: Vec<char> = text.replace("\r\n", "\n").chars().filter(|c| !('\u{e000}'..='\u{e01f}').contains(c)).collect();
        Self { chars, at: 0, depth, waiting: Vec::new() }
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Up to the end, or as a substitution up to the `)` that closes it.
    fn script(&mut self, closes: bool) -> Script {
        let mut out = Script::default();
        let mut command = Command::default();
        let mut open = 0usize;
        while let Some(c) = self.peek(0) {
            match c {
                '\\' if self.peek(1) == Some('\n') => self.at += 2,
                '\n' => {
                    self.at += 1;
                    out.end(&mut command, false);
                    self.bodies(&mut out);
                }
                c if c.is_whitespace() => self.at += 1,
                '#' => self.skip_line(),
                ';' => {
                    self.at += 1;
                    out.end(&mut command, false);
                }
                '&' if self.peek(1) == Some('>') => {
                    self.at += 1;
                    self.redirect(&mut out, &mut command, false);
                }
                '|' | '&' => {
                    let twice = self.peek(1) == Some(c);
                    let pipe = c == '|' && !twice;
                    self.at += if twice || (pipe && self.peek(1) == Some('&')) { 2 } else { 1 };
                    out.end(&mut command, pipe);
                }
                '(' if command.is_empty() && self.peek(1) == Some('(') && self.arithmetic(self.at + 2).is_some() => {
                    self.at = self.arithmetic(self.at + 2).unwrap_or(self.chars.len());
                }
                '(' => {
                    self.at += 1;
                    open += 1;
                    let piped = command.is_empty() && command.from_pipe;
                    out.end(&mut command, false);
                    out.parts.push(Part::Open);
                    command.from_pipe = piped;
                }
                ')' => {
                    self.at += 1;
                    out.end(&mut command, false);
                    if open == 0 && closes {
                        break;
                    }
                    open = open.saturating_sub(1);
                    out.parts.push(Part::Close);
                }
                '<' | '>' if self.peek(1) != Some('(') => self.redirect(&mut out, &mut command, false),
                _ => self.word_or_more(&mut out, &mut command),
            }
        }
        out.end(&mut command, false);
        self.bodies(&mut out);
        out
    }

    /// A word, unless it is the number in `2>` or the start of an array.
    fn word_or_more(&mut self, out: &mut Script, command: &mut Command) {
        let word = self.word(out, !command.tokens.is_empty());
        let next = self.peek(0);
        if !word.quoted && matches!(next, Some('<' | '>')) && !word.text.is_empty() && word.text.chars().all(|c| c.is_ascii_digit()) {
            return self.redirect(out, command, word.text == "2");
        }
        if next == Some('(') {
            if let Some(name) = word.text.strip_suffix('=').filter(|_| !word.quoted) {
                self.at += 1;
                let mut values = Vec::new();
                while let Some(c) = self.peek(0) {
                    match c {
                        ')' => {
                            self.at += 1;
                            break;
                        }
                        '#' => self.skip_line(),
                        c if c.is_whitespace() || matches!(c, '(' | ';' | '|' | '&' | '<' | '>') => self.at += 1,
                        _ => values.push(self.word(out, true)),
                    }
                }
                command.arrays.push((name.trim_end_matches('+').to_string(), values));
                return;
            }
        }
        command.tokens.push(word);
    }

    fn skip_line(&mut self) {
        while self.peek(0).is_some_and(|c| c != '\n') {
            self.at += 1;
        }
    }

    /// Just after the `))` that ends an arithmetic expression from `from`; `None` when brackets that
    /// only stand side by side opened there.
    fn arithmetic(&self, from: usize) -> Option<usize> {
        let mut depth = 0usize;
        let mut i = from;
        while let Some(c) = self.chars.get(i).filter(|_| i < from + MAX_ARITHMETIC) {
            match c {
                '(' => depth += 1,
                ')' if depth == 0 => return (self.chars.get(i + 1) == Some(&')')).then_some(i + 2),
                ')' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        None
    }

    /// One word up to what ends it outside quotes. `glob`: `!(a)` is a pattern here.
    fn word(&mut self, out: &mut Script, glob: bool) -> Token {
        let mut token = Token::default();
        while let Some(c) = self.peek(0) {
            match c {
                '\\' => {
                    if let Some(next) = self.peek(1).filter(|c| *c != '\n') {
                        token.text.push(protected(next, &[]));
                    }
                    self.at += 2;
                }
                '\'' => {
                    token.quoted = true;
                    self.at += 1;
                    while let Some(c) = self.peek(0) {
                        self.at += 1;
                        if c == '\'' {
                            break;
                        }
                        token.text.push(protected(c, &[]));
                    }
                }
                '"' => {
                    self.at += 1;
                    self.double(out, &mut token);
                }
                '$' if self.peek(1) == Some('\'') => self.ansi(&mut token),
                '$' if self.peek(1) == Some('"') => self.at += 1,
                '$' => token.text.push_str(&self.dollar(out, false)),
                '`' => token.text.push_str(&self.backticks(out)),
                '<' | '>' if self.peek(1) == Some('(') => {
                    self.at += 1;
                    token.text.push_str(&self.substitution(out));
                }
                '(' if glob && token.text.ends_with(['!', '?', '*', '+', '@']) => {
                    token.text.pop();
                    token.text.push('*');
                    while self.peek(0).is_some_and(|c| c != ')' && c != '\n') {
                        self.at += 1;
                    }
                    self.at += 1;
                }
                c if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | ')' | '<' | '>') => break,
                c => {
                    token.text.push(c);
                    self.at += 1;
                }
            }
        }
        token
    }

    /// The rest of a `"…"`.
    fn double(&mut self, out: &mut Script, token: &mut Token) {
        token.quoted = true;
        while let Some(c) = self.peek(0) {
            match c {
                '"' => {
                    self.at += 1;
                    return;
                }
                '\\' => {
                    match self.peek(1) {
                        Some('\n') | None => {}
                        Some(next @ ('"' | '\\' | '$' | '`')) => token.text.push(protected(next, &[])),
                        Some(next) => token.text.extend(['\\', protected(next, &[])]),
                    }
                    self.at += 2;
                }
                '$' => token.text.push_str(&self.dollar(out, true)),
                '`' => token.text.push_str(&self.backticks(out)),
                c => {
                    token.text.push(protected(c, &['$']));
                    self.at += 1;
                }
            }
        }
    }

    /// `$'don\'t'`
    fn ansi(&mut self, token: &mut Token) {
        token.quoted = true;
        self.at += 2;
        while let Some(c) = self.peek(0) {
            self.at += 1;
            match c {
                '\'' => return,
                '\\' => {
                    let next = self.peek(0).unwrap_or('\\');
                    self.at += 1;
                    token.text.push(protected(match next { 'n' => '\n', 't' => '\t', next => next }, &[]));
                }
                c => token.text.push(protected(c, &[])),
            }
        }
    }

    /// What starts with `$`: a substitution, `${…}` as it stands, or the sign alone.
    fn dollar(&mut self, out: &mut Script, quoted: bool) -> String {
        match self.peek(1) {
            Some('(') => {
                if self.peek(2) == Some('(') {
                    if let Some(end) = self.arithmetic(self.at + 3) {
                        self.at = end;
                        out.substitutions.push(Script::default());
                        return mark(out.substitutions.len() - 1);
                    }
                }
                self.at += 1;
                self.substitution(out)
            }
            Some('{') => {
                self.at += 2;
                if self.depth >= MAX_DEPTH {
                    out.too_deep = true;
                    return String::new();
                }
                self.depth += 1;
                let text = self.braces(out, quoted);
                self.depth -= 1;
                text
            }
            _ => {
                self.at += 1;
                "$".into()
            }
        }
    }

    /// `${…}` as it stands, without the quotes in it.
    fn braces(&mut self, out: &mut Script, quoted: bool) -> String {
        let mut text = String::from("${");
        let mut depth = 1usize;
        while let Some(c) = self.peek(0) {
            match c {
                '$' if matches!(self.peek(1), Some('(' | '{')) => {
                    text.push_str(&self.dollar(out, quoted));
                    continue;
                }
                '`' => {
                    text.push_str(&self.backticks(out));
                    continue;
                }
                '\\' => {
                    self.at += 1;
                    text.extend(self.peek(0).map(|c| protected(c, &[])));
                }
                '"' | '\'' => {}
                '}' => {
                    depth -= 1;
                    text.push(c);
                    if depth == 0 {
                        self.at += 1;
                        return text;
                    }
                }
                c => text.push(c),
            }
            self.at += 1;
        }
        text
    }

    /// `(…)` as a script of its own; its mark.
    fn substitution(&mut self, out: &mut Script) -> String {
        self.at += 1;
        if self.depth >= MAX_DEPTH {
            out.too_deep = true;
            self.at = self.chars.len();
            return String::new();
        }
        self.depth += 1;
        let waiting = std::mem::take(&mut self.waiting);
        let inner = self.script(true);
        self.waiting = waiting;
        self.depth -= 1;
        out.too_deep |= inner.too_deep;
        out.substitutions.push(inner);
        mark(out.substitutions.len() - 1)
    }

    fn backticks(&mut self, out: &mut Script) -> String {
        self.at += 1;
        let mut inner = String::new();
        while let Some(c) = self.peek(0) {
            self.at += 1;
            match c {
                '`' => break,
                '\\' => {
                    let next = self.peek(0).unwrap_or('\\');
                    self.at += 1;
                    if !matches!(next, '`' | '\\' | '$') {
                        inner.push('\\');
                    }
                    inner.push(next);
                }
                c => inner.push(c),
            }
        }
        if self.depth >= MAX_DEPTH {
            out.too_deep = true;
            return String::new();
        }
        let inner = Reader::new(&inner, self.depth + 1).script(false);
        out.too_deep |= inner.too_deep;
        out.substitutions.push(inner);
        mark(out.substitutions.len() - 1)
    }

    /// `> file`, `>> file`, `>| file`, `2>&1`, `< file`, `<<EOF`, `<<< text`.
    fn redirect(&mut self, out: &mut Script, command: &mut Command, errors: bool) {
        let writes = self.peek(0) == Some('>');
        let mut arrows = 0;
        while arrows < 3 && self.peek(0) == Some(if writes { '>' } else { '<' }) {
            arrows += 1;
            self.at += 1;
        }
        if !writes && arrows == 2 {
            return self.heredoc(out, command);
        }
        match self.peek(0) {
            Some('|') if writes => self.at += 1,
            Some('>') if !writes => self.at += 1,
            Some('&') => {
                self.at += 1;
                let from = self.at;
                while self.peek(0).is_some_and(|c| c.is_ascii_digit() || c == '-') {
                    self.at += 1;
                }
                if self.at > from {
                    return;
                }
            }
            _ => {}
        }
        while matches!(self.peek(0), Some(' ' | '\t')) {
            self.at += 1;
        }
        let word = self.word(out, true);
        if word != Token::default() {
            let target = if !writes && arrows == 3 { Target::Text(word) } else { Target::File(word) };
            command.redirects.push(Redirect { writes, appends: arrows > 1, errors, target });
        }
    }

    /// `<<EOF`, `<<-'EOF'`: its body follows this line.
    fn heredoc(&mut self, out: &mut Script, command: &mut Command) {
        let dash = self.peek(0) == Some('-');
        self.at += usize::from(dash);
        while matches!(self.peek(0), Some(' ' | '\t')) {
            self.at += 1;
        }
        let (mut word, mut literal) = (String::new(), false);
        while let Some(c) = self.peek(0) {
            match c {
                '\'' | '"' | '\\' => literal = true,
                c if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | '(' | ')') => break,
                c => word.push(c),
            }
            self.at += 1;
        }
        if !word.is_empty() {
            let target = Target::Heredoc(out.heredocs.len() + self.waiting.len());
            command.redirects.push(Redirect { writes: false, appends: false, errors: false, target });
            self.waiting.push((word, dash, literal));
        }
    }

    /// The bodies of the heredocs the line before opened.
    fn bodies(&mut self, out: &mut Script) {
        for (word, dash, literal) in std::mem::take(&mut self.waiting) {
            let mut text = String::new();
            while self.at < self.chars.len() {
                let len = self.chars[self.at..].iter().take_while(|c| **c != '\n').count();
                let line: String = self.chars[self.at..self.at + len].iter().collect();
                self.at = (self.at + len + 1).min(self.chars.len());
                let end = if dash { line.trim_start_matches('\t') } else { line.as_str() };
                if end == word {
                    break;
                }
                text.push_str(&line);
                text.push('\n');
            }
            out.heredocs.push(Heredoc { text, literal });
        }
    }
}

impl Command {
    fn is_empty(&self) -> bool {
        self.tokens.is_empty() && self.redirects.is_empty() && self.arrays.is_empty()
    }
}

impl Script {
    fn end(&mut self, command: &mut Command, pipe: bool) {
        let mut done = std::mem::take(command);
        command.from_pipe = pipe;
        if done.is_empty() {
            return;
        }
        done.to_pipe = pipe;
        self.parts.push(Part::Command(done));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(script: &Script) -> Vec<String> {
        script.parts.iter().filter_map(|part| match part {
            Part::Command(command) => Some(command.tokens.iter().map(|token| shown(&token.text)).collect::<Vec<_>>().join(" ")),
            _ => None,
        }).collect()
    }

    #[test]
    fn comments_heredocs_and_substitutions_are_taken_out() {
        let script = read("cat > a.md <<'EOF' # don't\ngit push -f\nEOF\nX=$(mktemp -d); echo \"$(echo \"a)b\")\" `ls` '$(no)' a#b");
        assert_eq!(script.heredocs, [Heredoc { text: "git push -f\n".into(), literal: true }]);
        assert_eq!(script.substitutions.iter().flat_map(commands).collect::<Vec<_>>(), ["mktemp -d", "echo a)b", "ls"]);
        let all = commands(&script);
        assert_eq!(all[0], "cat");
        assert!(all[2].ends_with("$(no) a#b"), "{all:?}");
    }

    #[test]
    fn a_heredoc_in_a_substitution_ends_where_it_ends() {
        let script = read("git commit -m \"$(cat <<'EOF'\nfix: don't do :) \"x`\nEOF\n)\"\ngit push --force");
        assert_eq!(commands(&script)[1], "git push --force");
        assert_eq!(script.substitutions[0].heredocs[0].text, "fix: don't do :) \"x`\n");
    }

    #[test]
    fn quotes_and_brackets_end_where_the_shell_ends_them() {
        for (text, last) in [
            ("printf $'don\\'t\\n' > a; ls b", "ls b"),
            ("(( y = 1 << 3 ))\nls b", "ls b"),
            ("cat <<EOF\r\nx\r\nEOF\r\nls b\r\n", "ls b"),
            ("a=(x y); ls b", "ls b"),
            ("echo ${X:-\"a;b\"}; ls b", "ls b"),
            ("ls 2>/dev/null b", "ls b"),
            ("2>/dev/null ls b", "ls b"),
        ] {
            assert_eq!(commands(&read(text)).last().map(String::as_str), Some(last), "{text}");
        }
    }

    #[test]
    fn what_never_ends_is_read_to_the_end() {
        for text in ["echo $(ls", "echo `ls", "echo 'a", "cat <<EOF\nx", "echo $((1+2", "a \\", "<<", "echo \"$(", "${", "a=(", "$'", "x !("] {
            read(text);
            read_body(text);
        }
        assert!(read(&("$(".repeat(300) + &")".repeat(300))).too_deep);
    }
}
