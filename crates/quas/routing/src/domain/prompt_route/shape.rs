//! The shape of a message, before its sentences are read: a heading and what stands under it, a
//! setting ("swarm: no"), words that are to be written somewhere, a dash. What a heading or a
//! label says of the lines after it is put into those lines, so that each can be read by itself.

use super::team::{names_a_way, JOB_VERBS, LEADS, SAYS_ABOUT, TEAM, VERBS, VERBS_OR_NAMES};

/// Something to write or change that holds words of its own.
const HOLDS_WORDS: [&str; 65] = [
    "choice", "combination", "category", "status", "aria-label", "accept", "accepts", "detect", "headed", "outline", "amenities", "categories", "usage", "input", "state", "palette", "icon", "behaviour", "behavior", "recipe", "reproduce", "before", "after", "changelog", "button", "string", "header", "column", "label", "tab", "option", "example", "phrase", "keyword", "name", "value", "preset", "chip", "section", "variant", "toggle", "flag", "tooltip", "placeholder", "caption", "title", "subtitle", "text", "heading", "headline", "copy", "tagline",
    "slogan", "banner", "toast", "hint", "tip", "tweet", "commit", "translate", "translation", "proofread", "reword", "shorten", "typed",
];
/// The same, once something is done with it ("add these rules:"): "Rules:" by itself is for Kael.
const HOLDS_WORDS_WRITTEN: [&str; 26] = [
    "line", "note", "sentence", "rule", "bullet", "message", "comment", "post", "entry", "item", "command", "menu", "prompt", "paragraph", "error", "output", "log", "issue", "session", "readme", "changelog", "type", "mode", "word", "snippet", "transcript",
];
/// What is done with it.
const WRITES: [&str; 46] = [
    "add", "write", "put", "append", "insert", "create", "set", "change", "rename", "give", "show", "display", "print", "update", "make", "draft", "send", "remove", "delete", "replace", "translate", "document", "test", "support", "handle", "list", "render", "sort", "fix", "look", "read", "summarize", "summarise", "rewrite",
    "explain", "parse", "accept", "accepts", "detect", "review", "use", "these", "following", "here's", "says", "got",
];
/// A line that ends in one of these refuses what comes under it, or after its colon.
const REFUSES: [&str; 13] = ["don't", "dont", "never", "avoid", "skip", "no", "not", "don'ts", "donts", "without", "forbidden", "allowed", "disallowed"];
const OFF: [&str; 14] = ["no", "off", "none", "false", "never", "skip", "nope", "not", "disabled", "don't", "dont", "0", "unnecessary", "nah"];
const ON: [&str; 7] = ["yes", "on", "true", "enabled", "please", "needed", "required"];

/// What the lines under a heading are.
#[derive(Clone, Copy, PartialEq)]
enum Under {
    /// Each is said to Kael.
    Said,
    /// Each is refused.
    Refused,
    /// Words of something else: a list of buttons, a pasted issue.
    Words,
}

/// `prose` in lower case with its shape written out.
pub(super) fn shaped(prose: &str) -> String {
    let lines: Vec<String> = prose.to_lowercase().lines().flat_map(|line| cut_long(line)).map(spaced).collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut under = Under::Said;
    let (mut paragraphs, mut pasted) = (0, false);
    let mut carried = String::new();
    for (at, line) in lines.iter().enumerate() {
        let (bullet, text) = unbulleted(line);
        if bullet && under == Under::Said && names_only(&lines, at) {
            out.push("_".into());
            continue;
        }
        if text.is_empty() {
            let more = lines[at + 1..].iter().any(|l| !l.is_empty());
            paragraphs += usize::from(under == Under::Words && more);
            let last = !lines[at + 1..].iter().skip_while(|l| l.is_empty()).any(|l| l.is_empty());
            if under != Under::Words || (paragraphs > 1 && last) || !pasted {
                under = if pasted && !last { under } else { Under::Said };
            }
            out.push(String::new());
            continue;
        }
        if let Some(head) = text.strip_suffix(':').map(|h| h.trim_matches(['*', '_', '#', ' '])) {
            let kind = heading(head);
            if kind != Under::Said || (under != Under::Words && !bullet) {
                under = kind;
                paragraphs = 0;
                pasted = kind == Under::Words && lines.get(at + 1).is_some_and(String::is_empty);
            }
            out.push(if kind == Under::Refused { String::new() } else { format!("{head}.") });
            continue;
        }
        if under == Under::Words {
            out.push("_".into());
            continue;
        }
        let text = std::mem::take(&mut carried) + text;
        if under == Under::Refused {
            out.push(refused(&text));
            continue;
        }
        if unfinished(&text) && lines.get(at + 1).is_some_and(|l| !l.is_empty()) {
            carried = text + " ";
            continue;
        }
        out.push(labelled(&mentioned(&headed(&settings(&text)))));
    }
    out.join("\n")
}

/// A line of a paste that never ends, by its two ends.
fn cut_long(line: &str) -> Vec<&str> {
    const LONG: usize = 1500;
    let (Some((head, _)), Some((tail, _))) = (line.char_indices().nth(LONG), line.char_indices().rev().nth(LONG)) else { return vec![line] };
    if head < tail { vec![&line[..head], &line[tail..]] } else { vec![line] }
}

/// `line` with room around its dashes, bars and commas: "fix it—no grilling", "fix it -- no grilling".
fn spaced(line: &str) -> String {
    let line = line.trim().replace('—', " — ").replace(" -- ", " — ").replace("->", " — ").replace('→', " — ").replace(" | ", " — ").replace('[', ", ");
    let line = if line.contains(|c: char| c.is_ascii_digit()) { line } else { line.replace('–', " — ") };
    let line = if let Some(boxed) = line.strip_prefix(", ") { boxed.to_string() } else { line };
    let mut out = String::with_capacity(line.len() + 8);
    let chars: Vec<char> = line.chars().collect();
    for (at, c) in chars.iter().enumerate() {
        out.push(*c);
        let (before, after) = (at.checked_sub(1).map(|b| chars[b]), chars.get(at + 1));
        let joins = *c == ',' && before.is_some_and(char::is_alphabetic) && after.is_some_and(|c| c.is_alphabetic());
        let dash = *c == '-' && before == Some(' ') && ["no ", "don't ", "grill ", "swarm ", "skip "].iter().any(|word| line[line.char_indices().nth(at + 1).map_or(line.len(), |(i, _)| i)..].starts_with(word));
        if joins || dash {
            out.push(' ');
        }
    }
    out
}

/// Whether the item at `at` is a bare name in a list of names ("- solo", "- swarm"), and not one of
/// the things to do.
fn names_only(lines: &[String], at: usize) -> bool {
    let named = |line: &String| {
        let (bullet, text) = unbulleted(line);
        let words = words_of(text);
        bullet && !words.is_empty() && words.len() < 3 && !words.first().is_some_and(|w| VERBS.contains(w) || JOB_VERBS.contains(w) || ["no", "don't", "use", "please"].contains(w)) && !words.contains(&"it") && !words.contains(&"this")
    };
    let near = lines[at.saturating_sub(20)..at].iter().rev().take_while(|l| unbulleted(l).0).chain(lines[at + 1..].iter().take(20).take_while(|l| unbulleted(l).0));
    named(&lines[at]) && near.into_iter().any(named)
}

/// A line without the mark of a list ("- ", "2. ", "- [ ] "), and whether it had one.
fn unbulleted(line: &str) -> (bool, &str) {
    let line = line.trim();
    let marked = ["- ", "* ", "• ", "+ "].iter().find_map(|mark| line.strip_prefix(mark)).or_else(|| {
        let (number, rest) = line.split_once(['.', ')'])?;
        (!number.is_empty() && number.len() < 3 && number.chars().all(|c| c.is_ascii_digit()) && rest.starts_with(' ')).then_some(rest)
    });
    let Some(text) = marked.map(str::trim_start) else { return (false, line) };
    (true, text.strip_prefix(", ] ").or_else(|| text.strip_prefix(", x] ")).unwrap_or(text))
}

fn words_of(text: &str) -> Vec<&str> {
    text.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '.')).filter(|w| !w.is_empty()).collect()
}

/// Whether the line breaks off inside a phrase, as one wrapped by hand does.
fn unfinished(text: &str) -> bool {
    let words = words_of(text);
    let alone = matches!(words[..], ["don't" | "dont" | "never" | "please" | "without"] | ["do", "not"]);
    alone || (words.len() > 1 && !text.contains(':') && matches!(words[..], [.., "don't" | "dont" | "never" | "to" | "a" | "the" | "should" | "without" | "with" | "or" | "and" | "using" | "use" | "no"] | [.., "do", "not"]) && !text.ends_with(['.', '!', '?', ',']))
}

/// What a heading makes of the lines under it.
fn heading(head: &str) -> Under {
    let words = words_of(head);
    if ["not to do", "do not want", "don't want", "not needed", "do not use", "don't use", "do any of this", "never do these", "never do", "don't do"].iter().any(|said| head.trim().ends_with(said) && (*said != "do any of this" || head.contains("not") || head.contains("n't"))) {
        return Under::Refused;
    }
    let allowed = words.last() == Some(&"allowed");
    if words.last().is_some_and(|w| REFUSES.contains(w)) && words.len() < 6 && (!allowed || words.contains(&"not")) {
        return Under::Refused;
    }
    let start = words.iter().position(|w| !["please", "then", "also", "now", "and"].contains(w)).unwrap_or(0);
    let of_these = words.get(start).is_some_and(|w| WRITES.contains(w) || ["post", "publish", "paste", "say", "implement"].contains(w)) && !words.contains(&"tasks")
        && (words.iter().any(|w| ["these", "following", "this"].contains(w)) || words.last().is_some_and(|w| ["for", "of", "from", "with", "to"].contains(w)));
    if of_these || holds_words(&words) { Under::Words } else { Under::Said }
}

/// Whether what stands after `words` and a colon is the words of something: "add a tooltip on
/// hover:", "translate these strings:", "here's the log:", "add to AGENTS.md:".
fn holds_words(words: &[&str]) -> bool {
    let one = |w: &str| w.strip_suffix('s').filter(|w| w.len() > 2).unwrap_or(w).to_string();
    let last = &words[words.len().saturating_sub(7)..];
    let written = words.iter().any(|w| WRITES.contains(w));
    last.iter().any(|w| HOLDS_WORDS.contains(w) || HOLDS_WORDS.contains(&one(w).as_str())) || (written && last.iter().any(|w| HOLDS_WORDS_WRITTEN.contains(&one(w).as_str()) || w.ends_with(".md") || w.ends_with(".txt") || *w == "entries"))
}

/// A line under "Don't:": what it names or says is refused.
fn refused(text: &str) -> String {
    let way = |w: &&str| TEAM.contains(w) || names_a_way(w);
    let words = words_of(text);
    let named = words.iter().all(|w| way(w) || ["a", "the", "any", "and", "or"].contains(w)) || (words.first().is_some_and(way) && words.first().is_some_and(|w| w.ends_with('s') || w.ends_with("ing") || w.ends_with("ion")));
    format!("{} {text}.", if named { "no" } else { "don't" })
}

/// "Swarm: rename usr to user" as "use a swarm, rename usr to user". "Swarm: the panel flickers"
/// is about something called that.
fn headed(line: &str) -> String {
    let Some((name, job)) = line.split_once(": ").and_then(|(name, job)| Some((way_of(name.trim_matches(['*', '_', '#', ' ']))?, job))) else { return line.to_string() };
    let words = words_of(job);
    let start = words.iter().position(|w| !LEADS.contains(w)).unwrap_or(0);
    let does = |w: &&str| VERBS.contains(w) || VERBS_OR_NAMES.contains(w) || JOB_VERBS.contains(w) || TEAM.contains(w) || w.ends_with('/');
    let all = matches!(words[start..], ["all" | "every" | "each" | "this" | "these" | "it", ..]);
    let to_do = words.get(start).is_some_and(does) || all || (!words[start..].is_empty() && !words.iter().any(|w| SAYS_ABOUT.contains(w) || *w == "the" || *w == "a") && words[start].ends_with("ate"));
    if to_do { format!("use {}, {job}", if name == "swarm" { "a swarm" } else { name }) } else { format!("_ {job}") }
}

/// The way to work that `word` names in a setting, as its noun.
fn way_of(word: &str) -> Option<&'static str> {
    Some(match word {
        "swarm" | "swarming" => "swarm",
        "grill" | "grilling" => "grilling",
        "orchestrate" | "orchestration" => "orchestration",
        "subagents" | "sub-agents" => "subagents",
        "agents" => "agents",
        "workers" => "workers",
        _ => return None,
    })
}

/// "Swarm: no, grill: yes" and "mode: swarm" said as "no swarm, use grilling" and "use swarm".
fn settings(line: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let pieces: Vec<&str> = line.split(", ").collect();
    let set = |piece: &str| -> Option<String> {
        let open = if piece.contains('(') { piece.rfind('(').map(|at| at + 1) } else { None };
        let at = open.or_else(|| piece.rfind(". ").map(|at| at + 2)).unwrap_or(0);
        let (before, piece) = piece.split_at(at);
        let split = piece.split_once([':', '=']);
        let (name, value) = match split {
            Some((name, value)) => (name.trim(), value.trim()),
            None => piece.trim().split_once(' ').filter(|(_, value)| ["no", "yes", "off", "on"].contains(value))?,
        };
        let name = name.trim_matches(['*', '_', '-', ' ']);
        let name = name.strip_prefix("use a ").or_else(|| name.strip_prefix("use ")).unwrap_or(name);
        let name = [" mode", " it", " this"].iter().find_map(|end| name.strip_suffix(end)).unwrap_or(name);
        let value = value.strip_prefix("please ").filter(|v| v.starts_with("don't") || v.starts_with("no")).unwrap_or(value);
        let first = value.split_whitespace().next().unwrap_or_default().trim_matches(|c: char| !c.is_alphanumeric() && c != '\'');
        if let Some(way) = way_of(name) {
            let rest = value.get(first.len()..).unwrap_or_default().trim_start_matches(" needed");
            let small = rest.trim_start_matches([',', '.', ';', ' ', ')']);
            let off = match first {
                "no" => rest.trim_start() == rest || small.starts_with("thanks") || small.starts_with("need"),
                "not" => value.starts_with("not needed"),
                _ => OFF.contains(&first),
            };
            if off {
                return Some(format!("{before}no {way}, {small}"));
            }
            let way = if way == "swarm" { "a swarm" } else if way == "agents" || way == "workers" { "multiple agents" } else { way };
            return (ON.contains(&first) && small.len() < 24).then(|| format!("{before}use {way}, {small}"));
        }
        split.filter(|_| !line.contains("docker") && ["mode", "run mode", "way", "how", "approach"].contains(&name))?;
        let ways: Vec<&str> = value.split([' ', '+', '/', '.']).filter(|w| !["", "and", "with", "a", "use", "&"].contains(w)).collect();
        let ways: Option<Vec<&str>> = ways.iter().map(|w| way_of(w)).collect();
        ways.filter(|ways| !ways.is_empty()).map(|ways| format!("{before}{}", ways.iter().map(|way| if *way == "swarm" { "use a swarm".into() } else { format!("use {way}") }).collect::<Vec<_>>().join(", ")))
    };
    for piece in pieces {
        out.push(set(piece).unwrap_or_else(|| piece.to_string()));
    }
    out.join(", ")
}

/// `line` without the ways to work it only mentions: "add test cases for swarm this, grill it",
/// "handle phrases like no swarm", "translate no swarm to French", "kael: grilling".
fn mentioned(line: &str) -> String {
    if let Some((who, _)) = line.split_once(": ").filter(|(who, _)| ["user", "you", "kael", "assistant", "me", "human", "expected", "got", "cta", "h1", "actual"].contains(who)) {
        return format!("{who}.");
    }
    let mut start = 0;
    while let Some(end) = [". ", "! ", "? "].iter().filter_map(|mark| line[start..].find(mark)).min().map(|at| start + at + 2).or((start < line.len()).then_some(line.len())) {
        let sentence = &line[start..end];
        let words = words_of(sentence);
        let way = |w: &&str| TEAM.contains(w) || names_a_way(w);
        let joined = |w: &&str| w.contains(['+', '/']) && w.split(['+', '/']).all(|part| TEAM.contains(&part));
        let phrase = |rest: &[&str]| rest.first().is_some_and(joined) || rest.first().is_some_and(way) || matches!(rest, ["no" | "don't" | "use" | "a", w, ..] | ["use" | "do", _, w, ..] if way(w));
        let verb = words.iter().position(|w| !LEADS.contains(w)).unwrap_or(0);
        let writes = words.get(verb).is_some_and(|w| WRITES.contains(w) || VERBS.contains(w) || ["say", "says"].contains(w));
        let things = |w: &str| w.ends_with('s') && holds_words(&[w, "add"]) || ["cases", "combinations", "icons", "docs", "tests"].contains(&w);
        let cut = (1..words.len()).find(|at| {
            let of_names = ["like", "for", "as", "on", "options", "phrases", "phrase", "option"].contains(&words[at - 1]) && writes && words[..*at].iter().any(|w| things(w) || ["phrase", "option", "support", "words"].contains(w));
            let told = ["translate", "document", "support", "understand", "typed", "called", "wrote", "write", "ignored", "ignores", "said", "say", "types", "type"].contains(&words[at - 1]) && !(words[at - 1] == "said" && *at < 4);
            (of_names || told) && phrase(&words[*at..])
        });
        if let Some(cut) = cut {
            return format!("{}{} _.{}", &line[..start], words[..cut].join(" "), mentioned(&line[end..]));
        }
        start = end;
    }
    line.to_string()
}

/// `line` without the words that a label gives to something: "add a tooltip on hover: grill this",
/// "add three buttons: swarm this, grill this, cancel". What is asked for after the colon is kept
/// ("update the button: make it blue, no grilling"), and so is "note: no grilling".
fn labelled(line: &str) -> String {
    let mut from = 0;
    while let Some(colon) = line[from..].find(": ").map(|at| from + at) {
        let start = line[..colon].rfind(['(', '—', ';']).map_or(0, |at| at + line[at..].chars().next().map_or(1, char::len_utf8));
        let start = line[start..colon].rfind(". ").map_or(start, |at| start + at + 2);
        let label = words_of(&line[start..colon]);
        let rest = &line[colon + 2..];
        let end = [". ", "! ", "? "].iter().filter_map(|mark| rest.find(mark)).min().map_or(rest.len(), |at| at + 1);
        let said = &rest[..end];
        let named = |text: &str| words_of(text).iter().take(5).any(|w| TEAM.contains(w) || names_a_way(w) || *w == "agent");
        let several = label.iter().any(|w| w.ends_with('s') && !w.ends_with("ss") && holds_words(&[w, "add"])) || label.contains(&"options");
        if holds_words(&label) && (named(said) || (several && said.split(", ").any(named))) {
            let tail = &rest[end..];
            return format!("{} _.{}", &line[..colon], labelled(tail));
        }
        if label.len() < 4 && label.last().is_some_and(|w| REFUSES.contains(w)) {
            let no = if label.last().is_some_and(|w| w.ends_with("allowed") || *w == "forbidden") { "no".to_string() } else { label.join(" ") };
            let (said, tail) = rest.split_at(end);
            let several = said.split(", ").all(|item| item.split_whitespace().count() < 4);
            let said = if several { said.replace(", ", &format!(", {no} ")) } else { said.to_string() };
            return format!("{}{no} {said}{}", &line[..start], labelled(tail));
        }
        from = colon + 2;
    }
    line.to_string()
}
