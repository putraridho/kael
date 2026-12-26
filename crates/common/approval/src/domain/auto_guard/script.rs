//! A command line made ready to read: comments go, and what a heredoc or a `$(…)` holds is taken
//! out and judged by itself, so that none of it is taken for a command that it is not.

/// The body of a heredoc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Heredoc {
    pub text: String,
    /// Its end word was quoted: the shell puts nothing in it.
    pub literal: bool,
}

/// A command line without its comments, heredocs and substitutions.
#[derive(Debug, Default)]
pub(super) struct Script {
    /// What is left: a heredoc's place holds [`heredoc_mark`], a substitution's
    /// [`substitution_mark`].
    pub text: String,
    pub heredocs: Vec<Heredoc>,
    pub substitutions: Vec<String>,
}

const HEREDOC: char = '\u{1}';
const SUBSTITUTION: char = '\u{2}';
const END: char = '\u{3}';

pub(super) fn heredoc_mark(n: usize) -> String {
    format!("{HEREDOC}{n}{END}")
}

pub(super) fn substitution_mark(n: usize) -> String {
    format!("{SUBSTITUTION}{n}{END}")
}

/// Whether `word` holds what only running the command would tell.
pub(super) fn is_unknown(word: &str) -> bool {
    word.contains(SUBSTITUTION)
}

struct Reader<'a> {
    chars: Vec<char>,
    at: usize,
    out: &'a mut Script,
    /// Heredocs whose bodies start after this line: the end word, `<<-`, and whether it was quoted.
    waiting: Vec<(String, bool, bool)>,
}

/// Read `command`.
pub(super) fn read(command: &str) -> Script {
    let mut script = Script::default();
    let chars = command.chars().filter(|c| !matches!(*c, HEREDOC | SUBSTITUTION | END)).collect();
    Reader { chars, at: 0, out: &mut script, waiting: Vec::new() }.run();
    script
}

impl Reader<'_> {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn keep(&mut self, n: usize) {
        let end = (self.at + n).min(self.chars.len());
        self.out.text.extend(&self.chars[self.at..end]);
        self.at = end;
    }

    fn run(&mut self) {
        let mut in_double = false;
        while let Some(c) = self.peek(0) {
            match c {
                '\\' => {
                    if self.peek(1) == Some('\n') {
                        self.at += 2;
                    } else {
                        self.keep(2);
                    }
                }
                '\'' if !in_double => {
                    let len = self.chars[self.at + 1..].iter().take_while(|c| **c != '\'').count();
                    self.keep(len + 2);
                }
                '"' => {
                    in_double = !in_double;
                    self.keep(1);
                }
                '$' if self.peek(1) == Some('(') && self.peek(2) == Some('(') => {
                    let end = self.closing(self.at + 2);
                    self.substitute(String::new(), end);
                }
                '$' if self.peek(1) == Some('(') => {
                    let end = self.closing(self.at + 2);
                    let inner = self.chars[self.at + 2..end.saturating_sub(1).max(self.at + 2)].iter().collect();
                    self.substitute(inner, end);
                }
                '`' => {
                    let len = self.backticks(self.at + 1);
                    let inner: String = self.chars[self.at + 1..self.at + 1 + len].iter().collect();
                    self.substitute(inner.replace("\\`", "`"), self.at + len + 2);
                }
                '#' if !in_double && self.word_starts() => {
                    let len = self.chars[self.at..].iter().take_while(|c| **c != '\n').count();
                    self.at += len;
                }
                '<' if !in_double && self.peek(1) == Some('<') && self.peek(2) == Some('<') => self.keep(3),
                '<' if !in_double && self.peek(1) == Some('<') => self.heredoc(),
                '\n' if !in_double && !self.waiting.is_empty() => {
                    self.keep(1);
                    self.bodies();
                }
                _ => self.keep(1),
            }
        }
        self.bodies();
    }

    /// Whether what stands before `at` ends a word.
    fn word_starts(&self) -> bool {
        self.at == 0 || matches!(self.chars[self.at - 1], ' ' | '\t' | '\n' | ';' | '|' | '&' | '(' | ')')
    }

    fn substitute(&mut self, inner: String, end: usize) {
        self.out.text.push_str(&substitution_mark(self.out.substitutions.len()));
        self.out.substitutions.push(inner);
        self.at = end.min(self.chars.len());
    }

    /// How many characters stand before the closing backtick.
    fn backticks(&self, from: usize) -> usize {
        let mut i = from;
        while i < self.chars.len() && self.chars[i] != '`' {
            i += if self.chars[i] == '\\' { 2 } else { 1 };
        }
        i.min(self.chars.len()) - from
    }

    /// Just after the `)` that closes what opened before `from`, past quotes and other brackets.
    fn closing(&self, from: usize) -> usize {
        let (mut i, mut depth) = (from, 1usize);
        let mut quote: Option<char> = None;
        while i < self.chars.len() {
            let c = self.chars[i];
            match (quote, c) {
                (Some('\''), '\'') | (Some('"'), '"') => quote = None,
                (Some('\''), _) => {}
                (_, '\\') => i += 1,
                (Some('"'), '$') if self.chars.get(i + 1) == Some(&'(') => {
                    i = self.closing(i + 2);
                    continue;
                }
                (Some(_), _) => {}
                (None, '\'' | '"') => quote = Some(c),
                (None, '(') => depth += 1,
                (None, ')') => {
                    depth -= 1;
                    if depth == 0 {
                        return i + 1;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        i
    }

    /// `<<EOF`, `<<-'EOF'`: its body follows this line.
    fn heredoc(&mut self) {
        let mut i = self.at + 2;
        let dash = self.chars.get(i) == Some(&'-');
        i += usize::from(dash);
        while matches!(self.chars.get(i), Some(' ' | '\t')) {
            i += 1;
        }
        let (mut word, mut literal) = (String::new(), false);
        while let Some(&c) = self.chars.get(i) {
            match c {
                '\'' | '"' | '\\' => literal = true,
                c if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | '(' | ')') => break,
                c => word.push(c),
            }
            i += 1;
        }
        if word.is_empty() {
            return self.keep(2);
        }
        let n = self.out.heredocs.len() + self.waiting.len();
        self.out.text.push_str(&format!(" << {} ", heredoc_mark(n)));
        self.waiting.push((word, dash, literal));
        self.at = i;
    }

    /// The bodies of the heredocs the line before opened.
    fn bodies(&mut self) {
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
            self.out.heredocs.push(Heredoc { text, literal });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_heredocs_and_substitutions_are_taken_out() {
        let script = read("cat > a.md <<'EOF' # don't\ngit push -f\nEOF\nX=$(mktemp -d); echo \"$(echo \"a)b\")\" `ls` '$(no)' a#b");
        assert_eq!(script.heredocs, [Heredoc { text: "git push -f\n".into(), literal: true }]);
        assert_eq!(script.substitutions, ["mktemp -d", "echo \"a)b\"", "ls"]);
        assert!(!script.text.contains("git push") && !script.text.contains("don't"), "{:?}", script.text);
        assert!(script.text.contains("'$(no)'") && script.text.contains("a#b"), "{:?}", script.text);
    }

    #[test]
    fn what_never_ends_is_read_to_the_end() {
        for text in ["echo $(ls", "echo `ls", "echo 'a", "cat <<EOF\nx", "echo $((1+2", "a \\", "<<", "echo \"$("] {
            read(text);
        }
        assert_eq!(read("echo $((1+2)) b").text.matches(' ').count(), 2);
    }
}
