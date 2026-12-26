//! What a message asks about how its work is run: "orchestrate this", "swarm this", "grill
//! this", "use 2 agents", "no orchestration", "no swarm", "no grilling", "no workers". It holds
//! for that one turn.
//!
//! These are ordinary words too ("add a grill menu page", "fix the orchestrate function"), so
//! one counts only as an instruction: the verb where a clause starts, on the work itself
//! ("this", "it", "the changes"), or a set phrase ("do this with orchestration"). A refusal
//! reads more loosely than a request, because missing one does what the person said not to.
//! What the clause around a request says of it ("I don't think we should", "later", "but let's
//! not") is weighed in one place, [`super::doubt`].
//! Quoted text, code and pastes are never read ([`super::grammar::prose`]).

use super::doubt::{declined, dismissed, says_no, takes_it_back, wants_more, weigh, Said};
use super::grammar::{prose, sentences, Sentence};
use super::idioms::plainly;
use super::shape::shaped;

/// What a message asks about the team that works on it: `Some(true)` asks for it,
/// `Some(false)` refuses it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TeamAsk {
    pub orchestrate: Option<bool>,
    pub swarm: Option<bool>,
    pub grill: Option<bool>,
    /// More than one agent, or a separate one to check: "use 2 agents", "a reviewer agent looks
    /// at it"; `Some(false)` refuses them ("no subagents", "without workers").
    pub agents: Option<bool>,
}

/// What the work is called when it is the object of a verb.
const WORK: [&str; 30] = ["what you just did", "what you did", "what you just wrote", "what you wrote", "what you just changed", "what you changed", "what you built", "the following tasks", "the following jobs", "the following changes", "the following work", "the following", "the entire thing", "the whole lot", "all of them", "all of these", "all of that", "this", "it", "these", "that", "them", "everything", "all of it", "all of this", "all this", "the whole thing", "what you make", "ini", "semuanya"];
/// What may follow "this", "that" or "these" and still name the work ("orchestrate this feature").
const NOUNS: [&str; 22] = ["repo", "codebase", "file", "folder", "crate", "app", "thing", "implementation", "logic", "feature", "features", "request", "one", "project", "build", "plan", "port", "tickets", "issues", "issue", "ticket", "module"];
/// What names the work after "the", "my" or "each" too.
const OF_THE_WORK: [&str; 13] = ["this", "that", "these", "those", "the", "my", "our", "your", "their", "each", "every", "all", "any"];
const CODE: [&str; 33] = [
    "implementation", "codebase", "repo", "repository",
    "work", "job", "jobs", "task", "tasks", "change", "changes", "code", "result", "results", "refactor", "refactoring", "migration", "rewrite", "redesign", "upgrade", "cleanup", "pr", "diff",
    "branch", "patch", "commit", "commits", "fix", "fixes", "worker", "workers", "piece", "pieces",
];
/// What may follow the object: the clause goes on about how, not about what.
const ONWARD: [&str; 66] = ["afterwards", "afterward", "alright", "till", "ty", "good", "like", "down", "rather", "real", "quick", "bro", "man", "dude", "mate", "either", "to", "by", "unless", "today", "tonight", "tomorrow", "yet", "anymore", "everywhere", "even", "until", "or", "instead", "together", "later",
    ",", "here", "+", "and", "then", "please", "pls", "with", "without", "across", "using", "but", "in", "as", "before", "while", "after", "when", "hard", "harder", "properly", "too", "first", "now", "again",
    "so", "well", "once", "if", "thoroughly", "for", "at", "since", "dulu", "ya",
];
/// The words an instruction may start with before its verb.
pub(super) const LEADS: [&str; 44] = ["ps", "yep", "yup", ",", "and", "then", "also", "please", "pls", "plz", "just", "now", "ok", "okay", "so", "but", "let's", "lets", "kael", "jev", "+", "actually", "still", "maybe", "yes", "tolong", "coba", "only", "always", "lastly", "finally", "done",
    "hey", "hmm", "btw", "honestly", "tbh", "wait", "yeah", "oh", "well", "right", "alright", "sure",
];
/// The verbs that make "you" a request ("can you grill this").
const MODALS: [&str; 7] = ["need", "can", "could", "would", "will", "want", "sure"];
/// Before a comma or colon, these make what follows somebody's words or a list of examples
/// ("rename the button to: grill it"), not an instruction.
const INTRODUCES: [&str; 15] = ["reproduce", "repro", "types", "typing", "to", "say", "says", "saying", "reads", "read", "called", "named", "titled", "like", "as"];
/// A question that starts with one of these asks about something; it asks for nothing.
const ASKS_ABOUT: [&str; 16] = ["why", "how", "what", "what's", "when", "where", "which", "who", "does", "did", "is", "are", "was", "has", "should", "kenapa"];
/// With one of these in the message, "grill" is most likely about food.
const FOOD: [&str; 62] = ["lamb", "pork", "charred", "golden", "salt", "oil", "flip", "salad", "marinated", "ribs", "spices", "zucchini", "pepper", "peppers", "onions", "ingredients", "patio", "serve", "toast", "bread", "sandwich", "pineapple", "halloumi", "crispy", "lemon", "overnight", "tender", "juicy", "corn", "slice", "cheese", "tofu", "shrimp", "prawns", "veggies", "skewers", "season", "marinate", "recipe", "recipes", "cook", "cooking", "cooked", "bake", "baking", "roast", "steak", "steaks", "burger", "burgers", "chicken", "beef", "fish", "salmon", "bbq", "barbecue",
    "sausage", "sausages", "oven", "kitchen", "vegetables", "meat",
];
/// What says no to what comes after it.
const NOT: [&str; 18] = ["neither", "mustn't", "disable", "shouldn't", "doesn't", "doesnt", "don't", "dont", "never", "not", "wouldn't", "avoid", "skip", "stop", "off", "jangan", "tidak", "gak"];
/// What may stand between a "no" and what it refuses ("don't [start a] swarm", "no [need to]
/// grill this", "no swarm [or] grilling").
const BRIDGES: [&str; 76] = ["circumstances", "delegate", "give", "split", "across", "between", "among", "spawning", "launching", "both", "either", "into", "turn", "kick", "fire", "must", "ever", "want", "need", "you", "us", "me", "we", "i", "to", "a", "an", "the", "any", "use", "using", "start", "starting", "run", "running", "do", "doing", "have", "having", "make", "launch", "spawn", "spin", "spinning", "up", "hand",
    "bother", "with", "for", "or", "nor", "it", "this", "think", "really", "just", "be", "another", "pakai", "pake", "usah", "perlu", "even", "that",
    "two", "multiple", "several", "many", "other", "extra", "separate", "more", "additional", "sub", "parallel", "being",
];
/// These say what a thing is or does; an instruction has none of them.
pub(super) const SAYS_ABOUT: [&str; 28] = [
    "works", "starts", "stops", "hangs", "loses", "ignores",
    "is", "are", "was", "were", "isn't", "aren't", "has", "have", "does", "doesn't", "do", "don't", "should", "can", "can't", "could", "fails", "fail", "crashes", "breaks", "shows", "needs",
];
/// After "with", "using" or "in", these say how a team works; anything else is the tool or the
/// place of the thing being built ("orchestrate the jobs with airflow", "… in the DAG").
const HOW: [&str; 39] = ["one", "only", "up", "at", "max", "more", "lots", "fresh", "six", "seven", "eight", "nine", "ten", "another", "different",
    "a", "as", "several", "multiple", "many", "some", "few", "two", "three", "four", "five", "separate", "parallel", "small", "pieces", "chunks", "detail", "depth", "care", "agents", "workers", "subagents", "grilling",
    "orchestration",
];
/// Who may work on it ("grill it with codex").
const WHO: [&str; 11] = ["claude", "codex", "gemini", "grok", "deepseek", "opencode-go", "antigravity", "opus", "sonnet", "haiku", "gpt"];
/// Verbs that leave "swarm" before them an instruction ("swarm rename usr to user").
pub(super) const VERBS: [&str; 46] = ["scan", "explore", "analyze", "solve", "handle", "simplify", "optimize", "drop", "harden", "rebuild", "rework", "use", "rename", "port", "fix", "add", "migrate", "convert", "write", "rewrite", "refactor", "replace", "remove", "delete", "move", "translate", "implement", "clean", "upgrade", "split", "create",
    "generate", "find", "investigate", "apply", "make", "extract", "merge", "improve", "finish", "complete", "redesign", "bring", "go", "through", "across",
];
/// The same, which are names too: they need an object ("swarm test every crate", not "swarm
/// test results").
pub(super) const VERBS_OR_NAMES: [&str; 14] = ["test", "review", "run", "build", "check", "change", "search", "format", "update", "document", "audit", "research", "lint", "do"];
/// How a commit or a note names its kind; what follows its colon is a title, not an instruction.
const KINDS: [&str; 12] = ["fix", "feat", "feature", "docs", "bug", "chore", "refactor", "test", "tests", "perf", "todo", "issue"];
/// How many agents, or which one, make a message ask for more than the one that reads it.
const COUNTS: [&str; 24] = ["some", "six", "seven", "eight", "nine", "ten", "2", "3", "4", "5", "two", "three", "four", "five", "multiple", "several", "many", "parallel", "separate", "another", "second", "independent", "other", "extra",
];
/// What an agent beside the one that reads the message does.
const ROLES: [&str; 17] = [
    "quality", "qa", "review", "reviewer", "reviewing", "audit", "auditor", "auditing", "checker", "checking", "verifier", "verification", "critic", "coder", "coding", "fixer", "tester",
];
/// A message about these means Docker's swarm by "with swarm".
const DEPLOYS: [&str; 58] = ["prod", "hosting", "host", "server", "vps", "box", "boxes", "stack", "traefik", "nginx", "terraform", "runner", "secrets", "image", "env", "ingress", "particles", "iterations", "epochs", "inertia", "loss", "minimum", "params", "boss", "wave", "enemy", "enemies", "zombies", "bees", "boids", "birds", "drones", "player", "background", "level", "fps", "flock", "managers", "manager", "raspberry", "servers", "hosts", "nodes", "replicas", "staging", "production", "docker", "deploy", "deploys", "deployed", "deployment", "container", "containers", "cluster", "kubernetes", "k8s", "compose", "helm"];
/// The words of all three, which one "no" may refuse together.
pub(super) const TEAM: [&str; 9] = ["swarm", "swarms", "swarming", "orchestrate", "orchestration", "orchestrating", "grill", "grilling", "grilled"];

/// Of a sentence longer than twice this many words, which is a paste with no full stops, only its
/// two ends are read: an instruction stands there, and reading takes no longer for a long one.
const LONG: usize = 120;

/// One of the three things a message may ask for, in the forms it is written.
struct Topic {
    verb: &'static str,
    nouns: &'static [&'static str],
}

const ORCHESTRATE: Topic = Topic { verb: "orchestrate", nouns: &["orchestration", "orchestrating"] };
const SWARM: Topic = Topic { verb: "swarm", nouns: &["swarm", "swarming", "swarms"] };
const AGENTS: Topic = Topic { verb: "", nouns: &["agents", "subagents", "subagent", "sub-agents", "sub-agent", "workers"] };
const GRILL: Topic = Topic { verb: "grill", nouns: &["grilling", "grill", "grilled"] };

impl TeamAsk {
    /// What `message` asks. A later instruction of the same kind wins over an earlier one.
    pub fn read(message: &str) -> Self {
        let prose = shaped(&prose(message));
        let mut ask = Self::default();
        let all = sentences(&prose.replace('(', ", "));
        let food = all.iter().flat_map(|s| &s.words).any(|w| FOOD.contains(&w.as_str()));
        let mut before: Option<&Sentence> = None;
        for sentence in &all {
            ask.read_sentence(sentence, food, before.is_some_and(|before| before.asked));
            if let Some(question) = before.filter(|before| before.asked && says_no(&sentence.words)) {
                ask.refuse_what_is_in(&question.words);
            }
            before = Some(sentence);
        }
        ask
    }

    /// "Grill this? No." refuses what the question was about.
    fn refuse_what_is_in(&mut self, words: &[String]) {
        for (topic, asked) in [(&ORCHESTRATE, &mut self.orchestrate), (&SWARM, &mut self.swarm), (&GRILL, &mut self.grill), (&AGENTS, &mut self.agents)] {
            if words.iter().any(|w| *w == topic.verb || (*w != "workers" && topic.nouns.contains(&w.as_str()))) {
                *asked = Some(false);
            }
        }
    }

    fn read_sentence(&mut self, sentence: &Sentence, food: bool, after_a_question: bool) {
        let spoken = |w: &&String| w.contains(|c: char| c.is_ascii()) || w.contains(char::is_alphanumeric);
        let said: Vec<&str> = sentence.words.iter().filter(spoken).flat_map(|w| apart(w)).collect();
        let said = if said.len() > 2 * LONG { [&said[..LONG], &[","], &said[said.len() - LONG..]].concat() } else { said };
        let mut words = paused(&said);
        words = plainly(&words);
        suggested(&mut words);
        turned(&mut words);
        plain_names(&mut words);
        if words.first() == Some(&"steps") || words.iter().any(|w| ["reproduce", "repro"].contains(w)) {
            return;
        }
        let asks = words.first().is_some_and(|w| ASKS_ABOUT.contains(w));
        let helped = words.get(1).is_some_and(|w| ["does", "do", "did", "is", "are", "was", "can", "will", "would", "should"].contains(w));
        let question = if words.first() == Some(&"why") || (asks && (sentence.asked || helped)) { words.iter().position(|w| *w == ",").unwrap_or(words.len()) } else { 0 };
        if takes_it_back(&words, after_a_question) {
            for asked in [&mut self.orchestrate, &mut self.swarm, &mut self.grill, &mut self.agents] {
                *asked = asked.filter(|asked| !asked);
            }
        }
        let heard = |at: usize| match weigh(&words, at) {
            Said::Meant => Some(true),
            Said::Refused => Some(false),
            Said::Open => None,
        };
        if sentence.asked && a_choice(&words) {
            return;
        }
        for at in question..words.len() {
            for (topic, asked) in [(&ORCHESTRATE, &mut self.orchestrate), (&SWARM, &mut self.swarm), (&GRILL, &mut self.grill), (&AGENTS, &mut self.agents)] {
                let named = words[at] == topic.verb || topic.nouns.contains(&words[at]);
                if named && dismissed(&words, at) && !names_a_thing(&words[at + 1..], false) {
                    *asked = Some(false);
                }
            }
        }
        let mut team = false;
        for at in question..words.len() {
            if refuses(&words, at, &ORCHESTRATE) {
                self.orchestrate = Some(self.orchestrate == Some(true) && of_a_part(&words, at));
            } else if demands(&words, at, &ORCHESTRATE) {
                (self.orchestrate, team) = (Some(true), true);
            } else if let Some(said) = (wants(&words, at, &ORCHESTRATE) || by_way_of(&words, at, &ORCHESTRATE)).then(|| heard(at)).flatten() {
                let said = said || (self.orchestrate == Some(true) && of_a_part(&words, at));
                (self.orchestrate, team) = (Some(said), team || said);
            }
            if refuses(&words, at, &AGENTS) {
                if self.agents != Some(true) || !only_limits(&words, at) {
                    self.agents = Some(false);
                }
            } else if let Some(said) = (wants_agents(&words, at) && no_before(&words, at, &AGENTS).is_none()).then(|| heard(at)).flatten() {
                (self.agents, team) = (Some(said), team || said);
            }
            if refuses(&words, at, &SWARM) {
                self.swarm = Some(self.swarm == Some(true) && of_a_part(&words, at));
            } else if demands(&words, at, &SWARM) {
                (self.swarm, team) = (Some(true), true);
            } else if let Some(said) = wants_swarm(&words, at).then(|| heard(at)).flatten() {
                let said = said || (self.swarm == Some(true) && of_a_part(&words, at));
                (self.swarm, team) = (Some(said), team || said);
            }
            if refuses(&words, at, &GRILL) {
                self.grill = Some(self.grill == Some(true) && of_a_part(&words, at));
            } else if demands(&words, at, &GRILL) || (!food && waits_for_it(&words, at)) {
                self.grill = Some(true);
            } else if let Some(said) = (wants_grilling(&words, at, food) || (team && joined(&words, at))).then(|| heard(at)).flatten() {
                self.grill = Some(said || (self.grill == Some(true) && of_a_part(&words, at)));
            }
        }
    }
}

/// "Swarm this or orchestrate it?", "grill this or not?": which one is what is asked.
fn a_choice(words: &[&str]) -> bool {
    let way = |w: &&str| TEAM.contains(w) || AGENTS.nouns.contains(w);
    let asked_of_you = words.iter().take(3).any(|w| ["can", "could", "would"].contains(w));
    let Some(or) = words.iter().position(|w| *w == "or") else { return false };
    !asked_of_you && words[..or].iter().any(way) && !words[..or].iter().any(|w| NOT.contains(w) || *w == "no")
}

/// Whether the refusal at `at` names one part, so that it only limits what was asked for before:
/// "swarm the tests but don't swarm the docs", "grill it, no grilling for the docs".
fn of_a_part(words: &[&str], at: usize) -> bool {
    let rest = &words[at + 1..];
    let rest = rest.strip_prefix(&["for"]).or_else(|| rest.strip_prefix(&["on"])).unwrap_or(rest);
    matches!(rest, ["the" | "my" | "our", _, ..]) && names_the_work(rest).is_none()
}

/// "swarm+grill" and "no swarm/no grilling" as the words they join, and "doesnt" with its
/// apostrophe; any other word as it is.
fn apart(word: &str) -> Vec<&str> {
    let parts: Vec<&str> = word.split(['+', '/', '&']).collect();
    match word {
        "&" => return vec!["and"],
        "w/o" => return vec!["without"],
        "w/" => return vec!["with"],
        "u" => return vec!["you"],
        "ur" => return vec!["your"],
        "thats" => return vec!["that's"],
        "theres" => return vec!["there's"],
        "doesnt" => return vec!["doesn't"],
        "isnt" => return vec!["isn't"],
        "shouldnt" => return vec!["shouldn't"],
        "cant" => return vec!["can't"],
        "wont" => return vec!["won't"],
        "didnt" => return vec!["didn't"],
        _ => {}
    }
    if parts.len() < 2 || !parts.iter().all(|p| TEAM.contains(p) || AGENTS.nouns.contains(p) || *p == "no") {
        return vec![word];
    }
    if parts.len() > 2 && !parts.contains(&"no") {
        return parts.iter().enumerate().flat_map(|(n, part)| if n == 0 { vec![*part] } else { vec!["or", *part] }).collect();
    }
    parts.iter().enumerate().flat_map(|(n, part)| if n == 0 { vec![*part] } else { vec!["+", *part] }).collect()
}

/// How many words of `rest` the phrase `phrase` takes when they start with it.
fn takes(rest: &[&str], phrase: &str) -> Option<usize> {
    let mut n = 0;
    for part in phrase.split(' ') {
        if rest.get(n) != Some(&part) {
            return None;
        }
        n += 1;
    }
    Some(n)
}

/// How many words of `rest` name the work, when they start with it.
fn names_the_work(rest: &[&str]) -> Option<usize> {
    let coded = |n: usize| rest.get(n).is_some_and(|w| CODE.contains(w)) || takes(rest.get(n..).unwrap_or_default(), "pull request").is_some();
    let numbered = |w: &&str| w.parse::<u32>().is_ok() || ["two", "three", "four", "five", "six"].contains(w);
    if rest.first().is_some_and(|w| OF_THE_WORK.contains(w)) && rest.get(1).is_some_and(numbered) && coded(2) {
        return Some(3);
    }
    if rest.first().is_some_and(|w| OF_THE_WORK.contains(w)) {
        let n = if rest.get(1).is_some_and(|w| ["the", "final", "finished", "whole", "entire", "new", "full", "last", "latest"].contains(w)) { 2 } else { 1 };
        if coded(n) || (n == 2 && rest.get(n).is_some_and(|w| NOUNS.contains(w))) {
            return Some(if rest[n] == "pull" { n + 2 } else { n + 1 });
        }
        if ["this", "that", "these"].contains(&rest[0]) && rest.get(1).is_some_and(|w| NOUNS.contains(w)) {
            return Some(2);
        }
    }
    WORK.iter().find_map(|w| takes(rest, w))
}

/// Whether `word` after an instruction goes on about how: "grill it carefully".
fn onward(word: &str) -> bool {
    ONWARD.contains(&word) || (word.len() > 5 && word.ends_with("ly"))
}

/// Before a "why", these ask for the reason: "explain why not to use a swarm".
const TOLD_WHY: [&str; 12] = ["explain", "me", "us", "out", "down", "know", "understand", "wonder", "document", "describe", "about", "is"];

/// `words` with a comma before a reason or a courtesy ("no swarm because it's small", "grill it to
/// be safe", "no grilling thanks"), where what the message asks for ends, and before a suggestion
/// ("it touches payments so why don't we grill it").
fn paused<'w>(words: &[&'w str]) -> Vec<&'w str> {
    let mut out: Vec<&str> = Vec::with_capacity(words.len() + 2);
    for (at, word) in words.iter().enumerate() {
        let next = |n: usize| words.get(at + n).copied().unwrap_or_default();
        let pause = match *word {
            "since" if next(1).ends_with(|c: char| c.is_ascii_digit()) || (next(1) == "the" && ["last", "release", "update", "upgrade", "start", "migration"].contains(&next(2))) => false,
            "because" | "since" | "cause" | "cuz" | "bc" => !(next(1) == "they" && out.last() == Some(&"workers") && !out.ends_with(&["no", "workers"])),
            "thanks" | "thx" | "plz" | "cheers" | "asap" | "though" | "tho" | "given" => true,
            "just" if next(1) == "in" => next(2) == "case",
            "just" => refused_so_far(&out) && (TEAM.contains(&next(1)) || ["use", "do", "fix", "start"].contains(&next(1))),
            "use" | "grill" | "swarm" | "orchestrate" if run_on(&out, &words[at..]) => true,
            "use" => refused_so_far(&out) && out.last().is_some_and(|last| *last == "it" || *last == "wait" || (!BRIDGES.contains(last) && !LEADS.contains(last) && !["should", "can", "gonna", "than", "of"].contains(last))),
            "why" if out.last().is_some_and(|last| TOLD_WHY.contains(last)) => false,
            "why" => next(1) == "not" || (["don't", "dont"].contains(&next(1)) && ["we", "you", "i"].contains(&next(2))),
            "don't" | "dont" if out.ends_with(&["you", "do"]) || out.ends_with(&["i", "said"]) => true,
            "don't" | "dont" => ["we", "you", "i"].contains(&next(1)) && ["need", "want", "think"].contains(&next(2)) && out.last() != Some(&"why"),
            "shouldn't" | "can't" | "couldn't" | "won't" => ["we", "you", "i"].contains(&next(1)) && !out.iter().rev().take_while(|w| **w != ",").any(|w| ["why", "when", "what", "which", "where", "how"].contains(w)),
            "right" => ["away", "now"].contains(&next(1)),
            "as" => next(1) == "usual" || (["the", "they", "there", "these"].contains(&next(1)) && (2..6).any(|n| ["is", "are", "needs", "has", "have"].contains(&next(n)))),
            "like" => ["before", "last", "always", "usual"].contains(&next(1)),
            "from" => next(1) == "now" && next(2) == "on",
            "even" => next(1) == "though",
            "to" => match next(1) {
                "save" => ["time", "tokens", "money", "my", "some", "cost", "costs", "usage"].contains(&next(2)),
                "be" => ["safe", "sure", "careful", "quick", "fast"].contains(&next(2)),
                "speed" => true,
                "avoid" => next(2) != "the",
                "keep" => ["it", "this", "things"].contains(&next(2)),
                _ => false,
            },
            _ => false,
        } || (says_it_all(&out) && opens_a_clause(&words[at..], &out));
        if pause && out.last().is_some_and(|last| *last != ",") {
            out.push(",");
        }
        out.push(word);
    }
    out
}

/// Whether `rest` is a command of its own after a job, with no comma between them: "rename usr to
/// user everywhere [use a swarm]", "make the sidebar collapsible [grill it before you merge]".
fn run_on(said: &[&str], rest: &[&str]) -> bool {
    let clause = said.iter().rposition(|w| *w == ",").map_or(said, |cut| &said[cut + 1..]);
    let job = clause.iter().find(|w| !LEADS.contains(w)).is_some_and(|w| JOB_VERBS.contains(w) || ["write", "build", "make", "create", "delete"].contains(w));
    let command = matches!(rest, ["use", "a" | "the", "swarm", ..] | ["use", "orchestration" | "grilling" | "subagents", ..]) || matches!(rest, ["grill" | "swarm" | "orchestrate", "it" | "this", next, ..] if onward(next)) || matches!(rest, ["grill" | "swarm" | "orchestrate", "it" | "this"]);
    let open = |w: &&str| LEADS.contains(w) || BRIDGES.contains(w) || TELLS.contains(w) || INTRODUCES.contains(w) || HANGS_ON.contains(w) || NOT.contains(w) || ["should", "can", "could", "will", "would", "must", "than", "they", "users", "who", "which"].contains(w);
    job && command && clause.len() > 2 && !clause.last().is_some_and(open) && !clause.iter().any(|w| ["that", "which", "button", "label", "text", "how", "when", "why", "page", "phrase"].contains(w))
}

/// Whether the clause that `said` ends with refuses something else, said in full: "no tests [just
/// swarm it]", "skip the docs [use 2 agents]". "Don't [just grill it]" goes on.
fn refused_so_far(said: &[&str]) -> bool {
    let clause = said.iter().rposition(|w| *w == ",").map_or(said, |cut| &said[cut + 1..]);
    let no = |w: &&str| NOT.contains(w) || **w == *"no";
    let no_at = clause.iter().position(|w| no(w) || ["nothing", "can't", "cannot"].contains(w));
    no_at.is_some_and(|at| clause.len() > at + 1) && !clause.last().is_some_and(no) && !clause.iter().any(|w| ["to", "let", "have", "why", "if", "when"].contains(w))
}

/// The clause that `said` ends with, when it is a whole command or refusal already: "no swarm",
/// "grill this", "use 2 agents". "Fix the swarm" is not: it goes on about one.
fn says_it_all(said: &[&str]) -> bool {
    let clause = said.iter().rposition(|w| *w == ",").map_or(said, |cut| &said[cut + 1..]);
    let way = |w: &str| TEAM.contains(&w) || AGENTS.nouns.contains(&w) || w == "agent";
    match clause {
        [.., "skip" | "no", "the", word] if way(word) => true,
        [.., "the" | "every" | "each" | "that" | "which" | "whose", word] if way(word) => false,
        [.., word] if way(word) => true,
        [before @ .., "this" | "it" | "that" | "these" | "them" | "here" | "now"] => before.iter().any(|w| way(w)),
        _ => false,
    }
}

/// Whether `rest` starts another clause after a command or a refusal said in full, as people type
/// without a comma: "no grilling its a typo", "don't use a swarm just fix it", "use 2 agents due to
/// the size". After a "no", what to do in its place and what small job it is said of count too.
fn opens_a_clause(rest: &[&str], said: &[&str]) -> bool {
    let clause = said.iter().rposition(|w| *w == ",").map_or(said, |cut| &said[cut + 1..]);
    let no = clause.iter().any(|w| NOT.contains(w) || ["no", "without", "needn't"].contains(w));
    let of_the_program = clause.last().is_some_and(|w| AGENTS.nouns.contains(w)) && !clause.iter().any(|w| ["no", "use", "without", "using", "need", "want"].contains(w));
    match rest {
        ["it", ..] if clause.last().is_some_and(|w| ["grill", "swarm", "orchestrate", "grilling", "orchestrating", "swarming"].contains(w)) => false,
        ["i" | "i'm" | "im" | "i've" | "i'd" | "i'll" | "it" | "it's" | "its" | "we" | "we're" | "we've" | "we'll" | "you" | "you're" | "they're" | "there's" | "there" | "nothing", ..] => true,
        ["due" | "considering" | "cos" | "coz" | "b/c" | "seeing" | "anyway", ..] | ["in", "order", ..] => true,
        ["as", why, ..] => ["it", "it's", "its", "i", "i'm", "we", "we're", "you", "this", "that", "there's", "my", "our", "nothing", "they're"].contains(why),
        ["not", way, ..] if names_a_way(way) => true,
        ["not", "a" | "the", way, ..] => names_a_way(way),
        ["just", next, ..] => !["before", "after", "like", "as", "in", "for", "a", "the", "to"].contains(next),
        ["to", "keep", ..] => true,
        ["do" | "fix" | "ship", "it" | "this" | "that" | "the" | "them", ..] => no,
        ["merge" | "commit" | "push" | "finish" | "keep", "it" | "this" | "that" | "the" | "them", ..] => no && !clause.last().is_some_and(|w| AGENTS.nouns.contains(w)),
        ["ever", ..] | ["under", "any" | "no", ..] => no,
        ["for", "a" | "an" | "something" | "such" | "one" | "docs" | "documentation" | "tests" | "typos" | "readme", ..] => no && !of_the_program,
        _ => false,
    }
}

/// "Why don't we grill this?", "why not use a swarm" and "shouldn't we grill it?" suggest it: the
/// words that ask are taken off, and what is left is the instruction. "Don't we need a swarm?" is
/// said as "we need a swarm".
fn suggested(words: &mut Vec<&str>) {
    let mut from = 0;
    while from < words.len() {
        let at = from + words[from..].iter().take_while(|w| LEADS.contains(w)).count();
        let asks = match &words[at..] {
            ["why", "don't" | "dont", "we" | "you" | "i", ..] => 3,
            ["what", "if", "we" | "you", rest @ ..] if !rest.contains(&"and") => 3,
            ["how", "about", "we" | "you", ..] => 3,
            ["why", "not", ..] | ["shall", "we", ..] => 2,
            ["shouldn't" | "can't" | "couldn't" | "won't", "we" | "you" | "i", ..] => 2,
            ["don't" | "dont", "we" | "you" | "i", "need" | "want" | "think", ..] => 1,
            _ => 0,
        };
        words.drain(at..at + asks);
        if let ["shouldn't", "this" | "it" | "that", ..] | ["doesn't", "this" | "it" | "that", "need", ..] = &words[at..] {
            let asked = words.remove(at);
            if asked == "shouldn't" {
                words.insert(at + 1, "should");
            }
        }
        if asks > 0 && matches!(&words[at..], ["we" | "you" | "i", "need" | "want", "to", ..]) {
            words.drain(at..at + 3);
        }
        from = words[at..].iter().position(|w| *w == ",").map_or(words.len(), |cut| at + cut + 1);
    }
}

/// Whether `word` names a way to work as a thing: "the swarm", "grilling", "subagents".
pub(super) fn names_a_way(word: &str) -> bool {
    ["swarm", "swarming", "grilling", "orchestration", "orchestrating"].contains(&word) || AGENTS.nouns.contains(&word)
}

/// What may be said after the name of a way to work and still mean it: "swarm mode", "the grilling
/// round".
const STAGES: [&str; 10] = ["mode", "step", "steps", "round", "rounds", "part", "phase", "stage", "pass", "bit"];

/// "Turn grilling off" and "turn swarm mode on", said as "turn off grilling" and "turn on swarm
/// mode". The word goes with the nearest verb, and with nothing but names between them: "keep the
/// swarm but turn off grilling" keeps both.
fn turned(words: &mut [&str]) {
    for at in 2..words.len() {
        if !["on", "off"].contains(&words[at]) {
            continue;
        }
        let named = |n: usize| names_a_way(words[n]) || STAGES.contains(&words[n]) || ["the", "a", "both"].contains(&words[n]) || (words[n] == "and" && n > 0 && (names_a_way(words[n - 1]) || STAGES.contains(&words[n - 1])));
        let names = words[..at].iter().enumerate().rev().take_while(|(n, _)| named(*n)).count();
        let verb = (at - names).checked_sub(1).filter(|_| names > 0);
        if verb.is_some_and(|verb| ["turn", "switch", "keep", "leave"].contains(&words[verb])) {
            words[at - names..=at].rotate_right(1);
        }
    }
}

/// A refusal by its plain names: "turn off swarm mode" and "skip the grilling round" refuse the
/// swarm and the grilling, "skip the swarm and the grilling" and "no swarm/grilling" refuse both.
/// "Skip the grilling and swarm this" refuses one and asks for the other.
fn plain_names(words: &mut Vec<&str>) {
    while let Some(leave) = words.windows(2).position(|two| two == ["leave", "out"]) {
        words.splice(leave..leave + 2, ["skip"]);
    }
    let mut at = 1;
    while at < words.len() {
        let no = words[..at].iter().rposition(|w| !["the", "a", "any", "use", "using", "both"].contains(w)).map(|no| words[no]);
        let refused = no.is_some_and(|no| ["no", "or"].contains(&no) || NOT.contains(&no) || no == "without");
        if !names_a_way(words[at]) || !refused {
            at += 1;
            continue;
        }
        let ends = |next: Option<&&str>| next.is_none_or(|w| [",", "or", "nor"].contains(w) || STANDS_ALONE.contains(w) || onward(w));
        if words.get(at + 1).is_some_and(|w| STAGES.contains(w)) && ends(words.get(at + 2)) {
            words.remove(at + 1);
        }
        let list = named_together(&words[at + 1..]);
        let joined = |with: &str| words[at + 1..at + 1 + list].contains(&with);
        if joined("+") || joined("or") || joined("nor") || (joined("and") && (no != Some("no") || joined(","))) {
            let names: Vec<&str> = words[at + 1..at + 1 + list].iter().copied().filter(|w| names_a_way(w)).collect();
            words.splice(at + 1..at + 1 + list, names.into_iter().flat_map(|name| ["or", name]));
        }
        at += 1;
    }
}

/// How many words of `rest` go on with more ways to work, as names: ", grilling and the swarm". A
/// "swarm" with something to swarm, or with a word said of it ("a swarm is overkill"), is no name.
fn named_together(rest: &[&str]) -> usize {
    let mut taken = 0;
    loop {
        let more = &rest[taken..];
        let joins = more.iter().take_while(|w| [",", "and", "or", "nor", "+", "the", "a"].contains(w)).count();
        let ordered = more.get(joins) == Some(&"swarm") && joins > 0 && !["the", "a"].contains(&more[joins - 1]) && more.get(joins + 1).is_some_and(|w| OF_THE_WORK.contains(w) || WORK.contains(w) || VERBS.contains(w) || JOB_VERBS.contains(w));
        let told = more.get(joins + 1).is_some_and(|w| ["is", "isn't", "are", "would", "can", "seems"].contains(w));
        if joins == 0 || ordered || told || !more.get(joins).is_some_and(|w| names_a_way(w)) {
            return taken;
        }
        taken += joins + 1;
        if rest.get(taken).is_some_and(|w| STAGES.contains(w)) {
            taken += 1;
        }
    }
}

/// Whether `rest` starts with the work as an object, and nothing after it makes it another thing
/// ("grill this menu page", "grill it for 5 minutes").
fn on_the_work(rest: &[&str]) -> bool {
    let Some(n) = names_the_work(rest) else { return false };
    match rest.get(n) {
        None => true,
        Some(&"with" | &"using" | &"in") => rest.get(n + 1).is_some_and(|w| HOW.contains(w) || *w == "no" || w.contains('/') || TEAM.contains(w) || WHO.contains(w) || w.chars().all(|c| c.is_ascii_digit())),
        Some(&"for") => !rest.get(n + 1).is_some_and(|w| w.starts_with(|c: char| c.is_ascii_digit())),
        Some(&"this") => rest.get(n + 1) == Some(&"time"),
        Some(&"no" | &"you" | &"we" | &"i" | &"you've" | &"we've" | &"i've") => true,
        Some(next) => onward(next),
    }
}

/// Whether an instruction may start at `at`: the clause starts there, after at most words that
/// lead into one, or a request to you ("can you", "I want you to", "don't forget to").
fn starts(words: &[&str], at: usize) -> bool {
    let Some(before) = at.checked_sub(1) else { return true };
    if words[before] == "," {
        return !before.checked_sub(1).is_some_and(|b| INTRODUCES.contains(&words[b]));
    }
    if ["always", "only", "still", "definitely", "really", "absolutely"].contains(&words[before]) {
        return starts(words, before) && !(before > 0 && ["kael", "jev"].contains(&words[before - 1]));
    }
    if ["kael", "jev"].contains(&words[before]) {
        return before == 0 || LEADS.contains(&words[before - 1]);
    }
    if words[before] == "do" && (before == 0 || LEADS.contains(&words[before - 1])) {
        return true;
    }
    if LEADS.contains(&words[before]) {
        return words[before] != "and" || !(told_of_another(&words[..before]) || told_of_a_purpose(&words[..before]));
    }
    if causes(&words[..at]) {
        return true;
    }
    if words[before] == "to" && before.checked_sub(1).is_some_and(|b| ["forget", "remember", "sure", "hesitate"].contains(&words[b])) {
        return true;
    }
    let done_first = ["be safe", "be sure", "before merging", "we merge", "you merge", "it merges", "it's done", "you're done", "when done", "it's risky", "more thing", "last thing", "as well"];
    if before > 0 && done_first.contains(&[words[before - 1], words[before]].join(" ").as_str()) {
        return true;
    }
    if ["should", "can", "could"].contains(&words[before]) && before.checked_sub(1).is_some_and(|b| ["we", "you"].contains(&words[b]) && (b == 0 || LEADS.contains(&words[b - 1]) || words[b - 1] == "think" || words[..b].ends_with(&["wondering", "if"]))) {
        return true;
    }
    if words[before] == "to" && before.checked_sub(1).is_some_and(|b| (["want", "like", "need", "love", "prefer"].contains(&words[b]) && instructed_by_me(words, b)) || (words[b] == "free" && b > 0 && words[b - 1] == "feel")) {
        return true;
    }
    if matches!(words[..at], ["for", "this", "one" | "task" | "job"] | ["at" | "in", "the", "end"] | ["after", "that"] | ["this", "time"] | ["for", "this"] | ["if", "possible"]) {
        return true;
    }
    let you = if words[before] == "to" { before.checked_sub(1) } else { Some(before) };
    you.is_some_and(|you| ["you", "we"].contains(&words[you]) && you.checked_sub(1).is_some_and(|m| MODALS.contains(&words[m]) || words[m] == "like"))
}

/// Whether `before` has somebody do what follows: "have codex", "let another worker", "get gemini to".
fn causes(before: &[&str]) -> bool {
    let before = before.strip_suffix(&["to"]).unwrap_or(before);
    (1..=3).filter_map(|n| before.len().checked_sub(n + 1)).any(|at| {
        let who = &before[at + 1..];
        ["have", "let", "get", "ask", "use"].contains(&before[at]) && starts(before, at) && who.last().is_some_and(|w| WHO.contains(w) || ["agent", "worker", "model", "one"].contains(w))
    })
}

/// Whether the clause before an "and" says what something else does ("the planner can plan and
/// …", "how Jev decides to split a job and …") rather than asking for work ("make sure users can
/// log in and …"). When in doubt it asks: an unasked grilling costs less than a missed one.
fn told_of_another(before: &[&str]) -> bool {
    let told_to = |at: usize| before[at] == "and" && before.get(at + 1).is_some_and(|w| VERBS.contains(w));
    let cut = (0..before.len()).rfind(|at| before[*at] == "," || told_to(*at)).map_or(0, |at| at + 1);
    let clause = &before[cut..];
    let leads = clause.iter().take_while(|w| LEADS.contains(w) && !KAELS_OWN.contains(w)).count();
    let clause = &clause[leads..];
    let by_kael = |pair: &[&str]| KAELS_OWN.contains(&pair[0]) && DOES.contains(&pair[1]);
    let (first, rest) = match clause {
        ["the" | "a" | "our" | "each" | "every", rest @ ..] => (true, rest),
        _ => (false, clause),
    };
    let asked_about = ["find", "explain", "tell", "describe", "figure", "how", "why", "when", "if"].iter().any(|w| clause.first() == Some(w));
    if clause.windows(2).position(by_kael).is_some_and(|at| asked_about || at <= usize::from(first)) {
        return true;
    }
    cut == 0 && matches!(rest, [_, "can", next, ..] if *next != "you") && !matches!(rest, ["you" | "we", ..])
}

/// Who a message tells about when it is about Kael itself, and what it says of them.
const KAELS_OWN: [&str; 7] = ["planner", "kael", "jev", "worker", "workers", "agent", "agents"];
const DOES: [&str; 11] = ["can", "should", "must", "will", "would", "could", "won't", "doesn't", "don't", "decides", "picks"];

/// "Add a button to open and …": what the button is for. In "port the script to python and …" and
/// "add a button to settings and …" the "to" says into what or where.
fn told_of_a_purpose(before: &[&str]) -> bool {
    matches!(before, [.., "a" | "an" | "the", _, "to", "open" | "plan" | "load" | "schedule" | "start" | "select" | "pick" | "split" | "queue"])
}

/// Whether the clause ends after the word at `at`, or goes on about how. "Use orchestration in the
/// title" and "… to deploy the jobs" go on about what.
fn ends(words: &[&str], at: usize) -> bool {
    let next = |n: usize| words.get(at + n).copied().unwrap_or(",");
    match next(1) {
        "for" | "on" => true,
        "as" => next(2) == "well",
        "this" => next(2) == "time",
        "with" | "without" => next(2) == "no" || TEAM.contains(&next(2)),
        "to" => VERBS.contains(&next(2)) || ["drop", "stop", "catch", "speed", "cut"].contains(&next(2)),
        "in" | "using" | "by" => false,
        word => onward(word),
    }
}

/// "`verb` this" as an instruction at `at`; "grill the login code" names a part of the work.
fn wants(words: &[&str], at: usize, topic: &Topic) -> bool {
    let code = |w: &str| CODE.contains(&w);
    let file = |w: &str| w.contains('/') || [".rs", ".ts", ".tsx", ".js", ".py", ".go", ".md"].iter().any(|kind| w.ends_with(kind));
    let part = match &words[at + 1..] {
        [w, ..] if topic.verb == "grill" && file(w) => true,
        [the, which, ..] if topic.verb != "grill" || !OF_THE_WORK.contains(the) || SAYS_ABOUT.contains(which) => false,
        [_, _, w, ..] if code(w) || ["part", "parts", "logic"].contains(w) => true,
        [_, _, _, w, ..] => code(w),
        _ => false,
    };
    let joins = matches!(&words[at + 1..], ["and" | "+", other, ..] if TEAM.contains(other)) && !in_a_list(words, at);
    if topic.verb == "orchestrate" && with_a_tool(&words[at + 1..]) {
        return false;
    }
    let shorthand = at > 0 && words[at - 1] == "," && matches!(&words[at + 1..], [] | [","] | [",", "no" | "please" | "grill" | "then", ..] | ["please", ..]) && !in_a_list(words, at);
    words[at] == topic.verb && starts(words, at) && (part || shorthand || joins || bare(words, at) || by_contrast(words, at) || on_the_work(&words[at + 1..]))
}

/// "Orchestrate this with a makefile", "… them as a saga", "… it in a dag": what the program
/// orchestrates them with.
fn with_a_tool(rest: &[&str]) -> bool {
    let Some(n) = names_the_work(rest) else { return false };
    let own = ["planner", "few", "couple", "team", "swarm", "bunch", "handful", "fresh", "second", "different", "separate", "small", "worker", "agent", "bit", "smart", "good", "way"];
    matches!(&rest[n..], ["with" | "using" | "in" | "as" | "through" | "via", "a" | "an" | "the" | "our" | "one", tool, ..] if !own.contains(tool) && !WHO.contains(tool) && !tool.ends_with('s'))
        || rest.iter().any(|w| ["saga", "dag", "makefile", "airflow", "temporal", "choreography", "containers", "microservices", "cron"].contains(w))
}

/// "Grill this", "with grilling", "have it grilled", and in a message about `food` only what can
/// mean nothing else.
fn wants_grilling(words: &[&str], at: usize, food: bool) -> bool {
    (wants(words, at, &GRILL) && (!food || alone(words, at))) || (by_way_of(words, at, &GRILL) && !(food && words[at - 1] == "with")) || to_be_grilled(words, at)
}

/// "Don't swarm it, just orchestrate", "no swarm, but do grill": the one word names the way to work
/// in place of the one refused before it.
fn by_contrast(words: &[&str], at: usize) -> bool {
    let first = words[..at].iter().rposition(|w| *w == ",").unwrap_or(0);
    let refused = words[..first].iter().any(|w| NOT.contains(w) || *w == "no") && words[..first].iter().any(|w| TEAM.contains(w));
    refused && words[first..at].iter().all(|w| LEADS.contains(w) || *w == "do") && matches!(&words[at + 1..], [] | [",", ..] | ["instead" | "please", ..])
}

/// Whether the word at `at`, said by itself between commas, is one of a list of things: "deploy
/// targets: compose, swarm, k8s", "remove the unused variants: Swarm, Grill". "Port the handlers to
/// axum, swarm" has the job before it and nothing listed after it.
fn in_a_list(words: &[&str], at: usize) -> bool {
    let to = words[at + 1..].iter().position(|w| *w == ",").map_or(words.len(), |cut| at + 1 + cut);
    let run = words[at + 1..].iter().take_while(|w| TEAM.contains(w) || ["and", "or"].contains(w)).count();
    let object = words.get(at + 1 + run).is_some_and(|w| OF_THE_WORK.contains(w) || WORK.contains(w));
    if let [before @ .., name, ","] = &words[..at] {
        let refused = before.iter().rev().take_while(|w| **w != ",").any(|w| NOT.contains(w) || *w == "no");
        if TEAM.contains(name) && !refused && !object {
            return true;
        }
    }
    let alone = words[at + 1..to].iter().all(|w| *w == "and" || *w == "or" || *w == "+" || TEAM.contains(w));
    let before = &words[..at];
    if !alone || before.iter().all(|w| LEADS.contains(w)) {
        return false;
    }
    let before = before.strip_suffix(&["and"]).unwrap_or(before);
    let before = before.strip_suffix(&[","]).unwrap_or(before);
    let before = &before[before.iter().rposition(|w| *w == ",").map_or(0, |cut| cut + 1)..];
    let before = &before[before.iter().take_while(|w| LEADS.contains(w)).count()..];
    let together: Vec<&&str> = words[at..to].iter().filter(|w| TEAM.contains(w)).collect();
    let names = before.last().is_some_and(|w| TEAM.contains(w)) || (together.contains(&&"swarm") && together.contains(&&"orchestrate"));
    let job = !names && before.len() > 1 && before.first().is_some_and(|w| VERBS.contains(w) || JOB_VERBS.contains(w) || VERBS_OR_NAMES.contains(w)) && !before.last().is_some_and(|w| LISTED.contains(w));
    let next = words.get(to + 1..).unwrap_or_default().split(|w| *w == ",").next().unwrap_or_default();
    let both = next == ["grill"] || next == ["grilling"];
    let listed_on = !both && !next.is_empty() && next.len() < 3 && !next.iter().any(|w| ["please", "pls", "thanks", "no", "ok"].contains(w));
    !job || listed_on
}

/// Whether the word at `at` is the first of several names: "the README with swarm, orchestrate and
/// grill".
fn heads_a_list(words: &[&str], at: usize) -> bool {
    let run = &words[at + 1..];
    let run = &run[..run.iter().take_while(|w| TEAM.contains(w) || [",", "and", "or"].contains(w)).count()];
    let alone = words.get(at + 1 + run.len()).is_none_or(|w| !OF_THE_WORK.contains(w) && !WORK.contains(w));
    let named = run.iter().filter(|w| TEAM.contains(w)).count();
    let both = words[at] == "swarm" && run.contains(&"orchestrate");
    alone && named > 0 && (both || (at > 0 && words[at - 1] != "," && matches!(run, [",", name, ..] if TEAM.contains(name))))
}

/// What a message lists the kinds of, or their names.
const LISTED: [&str; 40] = [
    "targets", "modes", "states", "variants", "settings", "docs", "toggles", "options", "types", "plots", "charts", "methods", "modules", "names", "items", "support", "enum", "list", "commands", "words", "tabs", "sections", "topics", "kinds", "values", "keys", "fields", "labels", "flags", "features", "patterns", "categories",
    "tags", "terms", "strategies", "backends", "platforms", "orchestrators", "behaviours", "behaviors",
];

/// Whether the word at `at` is the whole sentence but for courtesies ("Orchestrate, please").
fn bare(words: &[&str], at: usize) -> bool {
    words[..at].iter().all(|w| LEADS.contains(w)) && (words[at + 1..].iter().all(|w| LEADS.contains(w)) || (words[at] == "orchestrate" && words[at + 1] == ","))
}

/// Whether the instruction at `at` is a sentence of its own ("Grill it.").
fn alone(words: &[&str], at: usize) -> bool {
    words[..at].iter().all(|w| LEADS.contains(w) && *w != ",") && names_the_work(&words[at + 1..]).is_some_and(|n| at + 1 + n == words.len() || words[at + 1 + n] == ",")
}

/// "use orchestration", "do this with orchestration", ", with orchestration": the way to do the
/// work. "build an operator with orchestration" says what to build, so it does not count.
fn by_way_of(words: &[&str], at: usize, topic: &Topic) -> bool {
    if topic.verb == "orchestrate" && words.iter().any(|w| ["choreography", "saga", "airflow", "dag"].contains(w)) {
        return false;
    }
    if !topic.nouns.contains(&words[at]) || words[at] == topic.verb || heads_a_list(words, at) || !ends(words, at) || at == 0 {
        return false;
    }
    match words[at - 1] {
        "use" | "want" | "need" | "pakai" | "pake" => {
            let for_other_work = words.get(at + 1) == Some(&"for") && names_the_work(&words[at + 2..]).is_none() && !["now", "today"].contains(&words.get(at + 2).copied().unwrap_or_default());
            !for_other_work && (starts(words, at - 1) || instructed_by_me(words, at - 1))
        }
        "with" | "using" => !told_or_built(words, at - 1) && (is_the_way(words, at - 1, at) || one_job_with(words, at - 1, at)),
        "enable" | "run" => starts(words, at - 1),
        "turn" => words.get(at + 1) == Some(&"on") && starts(words, at - 1),
        "on" => at > 1 && words[at - 2] == "turn" && starts(words, at - 2),
        _ => false,
    }
}

/// Whether the "with" at `from` tells how to do the one job of its sentence, up to its noun at `at`:
/// "fix the login with grilling", "add paging with no swarm". What is told about ("the page with
/// grilling") or built with orchestration ("a DAG with orchestration") is none.
fn one_job_with(words: &[&str], from: usize, at: usize) -> bool {
    let ends_there = match &words[at + 1..] {
        [] | [",", ..] => true,
        ["and" | "or" | "+" | "but", other, ..] => TEAM.contains(other) || ["no", "then"].contains(other) || VERBS.contains(other) || VERBS_OR_NAMES.contains(other),
        [next, ..] => ["please", "pls", "this", "then", "now", "here"].contains(next),
    };
    let first = words[..from].iter().rposition(|w| *w == ",").map_or(0, |cut| cut + 1);
    let told = words[first..from].iter().find(|w| !LEADS.contains(w)).is_none_or(|w| ["the", "a", "an", "there", "why", "how", "what", "when", "is", "does", "it", "explain", "list", "tell", "give", "describe", "summarize", "document", "compare", "this", "that", "these"].contains(w));
    let of_a_thing = from.checked_sub(1).is_some_and(|b| ["case", "cases", "design", "state", "page", "view", "mode", "screen", "row", "list", "pool", "queue", "server", "config", "run", "runs", "test", "start", "help", "problem", "bug", "wrong", "crash", "crashes", "hangs", "happens", "works", "breaks", "fails", "flicker"].contains(&words[b]) || HANGS_ON.contains(&words[b])) || words[first..from].iter().any(|w| ["when", "while"].contains(w));
    let things = from > 1 && words[from - 1].ends_with('s') && !words[from - 1].ends_with("ss");
    let for_things = things && (words[first..from].contains(&"for") || words[at].ends_with("workers") || (words[at - 1] == "no" && words[at] == "agents"));
    let holds_them = ["dashboard", "scheduler", "panel", "chart", "table", "runner", "cluster", "team", "project", "host", "office", "node", "site"].contains(&words[from.saturating_sub(1)]);
    let runs_it = (words[at] == "workers" || words[at] == "agents") && (holds_them || !words[first..from].iter().find(|w| !LEADS.contains(w)).is_some_and(|w| JOB_VERBS.contains(w) || (words[at] != "workers" && (VERBS_OR_NAMES.contains(w) || ["investigate", "explore", "find", "write", "debug", "scan", "analyze", "build"].contains(w)))));
    let of_agents = ["agents", "subagents", "agent"].contains(&words[at]) && words[first..from].iter().any(|w| ["bot", "chatbot", "crew", "simulation", "debate", "example", "tutorial", "demo", "assistant", "system", "sdk", "langgraph", "crewai", "autogen", "team", "setup", "game", "conversation", "workflow", "playground"].contains(w));
    let deploys = words[first..from].iter().any(|w| DEPLOYS.contains(w));
    let makes = words[first..from].iter().any(|w| ["add", "build", "create", "write", "make", "implement", "design"].contains(w));
    let built = words[at].starts_with("orchestrat") && (deploys || makes && words[first..from].iter().any(|w| ["operator", "dag", "dags", "airflow", "dagster", "pipeline", "pipelines", "service", "platform", "engine", "scheduler"].contains(w)));
    ends_there && !of_agents && !told && !of_a_thing && !for_things && !runs_it && !built && !pairs_with(&words[first..from])
}

/// Before a "like", these make it a wish: "I'd like a swarm", and not "I like the swarm".
const WOULD: [&str; 4] = ["i'd", "we'd", "you'd", "would"];

/// Whether the "like" at `at` is said of something there, and wishes for nothing.
fn only_likes(words: &[&str], at: usize) -> bool {
    words[at] == "like" && !words[..at].iter().rfind(|w| !["really", "also", "just"].contains(w)).is_some_and(|w| WOULD.contains(w))
}

/// Right before "with", "using", "in" or "as", these take it for their own: "the advantages of using
/// a swarm", "the bug that happens with a swarm", "the tests that were written with a swarm".
const HANGS_ON: [&str; 38] = [
    "of", "on", "about", "for", "from", "by", "than", "like", "happens", "happen", "running", "runs", "written", "made", "built", "created", "generated", "done", "ran", "used", "broken", "broke", "fail", "failed", "hang", "crash", "lost", "empty", "stuck",
    "slow", "slower", "works", "worked", "working", "behaves", "missing", "shown", "tested",
];

/// Whether "with", "using", "in" or "as", at `from` before a swarm at `at`, tells how to do the
/// work: it goes with an instruction ("port the handlers with a swarm", "run this as a swarm"), not
/// with what is told, asked or built ("kael hangs with a swarm", "make the bees move as a swarm").
fn how_to_do_it(words: &[&str], from: usize, at: usize) -> bool {
    let first = words[..from].iter().rposition(|w| [",", "but", "so", "then"].contains(w)).map_or(0, |cut| cut + 1);
    let first = words[first..from].iter().rposition(|w| *w == "and").filter(|and| starts(words, first + and + 1)).map_or(first, |and| first + and + 1);
    let clause = &words[first..from];
    let mut clause = &clause[clause.iter().take_while(|w| LEADS.contains(w)).count()..];
    for asks in [&["can", "you"][..], &["could", "you"], &["can", "we"], &["could", "we"], &["would", "you"], &["i", "want", "you", "to"], &["i'd", "like", "you", "to"], &["i", "need", "you", "to"], &["you", "can"], &["we", "should"], &["you", "should"], &["i", "want", "to"]] {
        clause = clause.strip_prefix(asks).unwrap_or(clause);
    }
    let clause = &clause[clause.iter().take_while(|w| LEADS.contains(w)).count()..];
    let Some((verb, object)) = clause.split_first() else { return is_the_way(words, from, at) };
    if object.last().is_some_and(|w| HANGS_ON.contains(w) || ["app", "server", "service", "services", "site", "database", "db"].contains(w) && ["run", "start"].contains(verb)) || told_or_built(words, from) {
        return false;
    }
    let runs = ["do", "try", "redo", "retry", "run", "handle", "tackle", "process", "execute", "go", "work", "solve", "treat"].contains(verb);
    let on_it = runs && (object.is_empty() || names_the_work(object).is_some() || object.first().is_some_and(|w| ["the", "all", "every", "each", "on"].contains(w)));
    let one_job = JOB_VERBS.contains(verb) || (words[from] != "as" && (VERBS.contains(verb) || VERBS_OR_NAMES.contains(verb)) && *verb != "make");
    let built = words[from] == "as" && ["add", "implement", "update", "move", "change"].contains(verb);
    on_it || (one_job && !built)
}

/// Whether the clause before `from` tells of running something, or builds what runs it: "what happens
/// when I run this with …", "add a flag to run the job with …".
fn told_or_built(words: &[&str], from: usize) -> bool {
    let first = words[..from].iter().rposition(|w| *w == ",").map_or(0, |cut| cut + 1);
    let clause = &words[first..from];
    let runs = clause.windows(2).any(|two| matches!(two, ["to" | "that", "run" | "runs" | "start" | "starts" | "use" | "always" | "do"]));
    let builds = clause.iter().any(|w| ["add", "write", "create", "build", "make", "implement"].contains(w));
    clause.iter().any(|w| ["when", "while", "what", "how", "whether", "lets"].contains(w)) || (runs && builds)
}

/// Verbs that change the code as one job; the first eleven change all of what they name.
pub(super) const JOB_VERBS: [&str; 19] = [
    "rename", "port", "migrate", "convert", "rewrite", "refactor", "replace", "translate", "upgrade", "redesign", "rebuild", "fix", "add", "implement", "update", "move", "clean", "change", "remove",
];

/// "Replace orchestration with a swarm", "compare the planner with a swarm": the "with" is the verb's.
fn pairs_with(clause: &[&str]) -> bool {
    clause.iter().find(|w| !LEADS.contains(w)).is_some_and(|verb| ["replace", "compare", "merge", "combine", "swap", "sync"].contains(verb))
}

/// Whether what the word at `at` ends is one job from its start: "rewrite the login with grilling",
/// "rename usr to user in swarm mode". "Fix the flicker in swarm mode" says where it flickers.
fn whole_job(words: &[&str], at: usize) -> bool {
    let first = words[..at].iter().rposition(|w| *w == ",").map_or(0, |cut| cut + 1);
    let verb = words[first..at].iter().find(|w| !LEADS.contains(w));
    words.get(at + 1).is_none_or(|next| *next == ",") && verb.is_some_and(|v| JOB_VERBS[..11].contains(v))
}

/// Whether `before` ends with the work, or with the comma after it.
fn ends_on_the_work(before: &[&str]) -> bool {
    before.last().is_none_or(|w| *w == ",") || (1..=3).filter_map(|n| before.len().checked_sub(n)).any(|from| names_the_work(&before[from..]) == Some(before.len() - from))
}

/// Whether "with orchestration", from `from` to its noun at `at`, says how to do the work: after
/// the work ("do this with …"), or in front of an instruction ("with a swarm, rename …"). In front
/// of anything else it tells when something happens ("with a swarm, the panel is empty").
fn is_the_way(words: &[&str], from: usize, at: usize) -> bool {
    if !ends_on_the_work(&words[..from]) {
        return false;
    }
    let mut rest = &words[at + 1..];
    if from > 0 && (!rest.contains(&",") || rest.first().is_some_and(|w| ["rather", "instead"].contains(w))) {
        return true;
    }
    while let Some((first, more)) = rest.split_first().filter(|(first, _)| **first != "on" && (LEADS.contains(first) || ["mode", "for", "it"].contains(first))) {
        if *first == "for" {
            return true;
        }
        rest = more;
    }
    rest.first().is_none_or(|verb| VERBS.contains(verb) || VERBS_OR_NAMES.contains(verb) || TEAM.contains(verb)) || (from > 0 && names_the_work(rest).is_some())
}

/// Whether the verb at `at` is what I or we want ("I want", "we'd need"), said as the clause.
fn instructed_by_me(words: &[&str], at: usize) -> bool {
    let mut at = at;
    if words[..at].ends_with(&["lets", "you"]) {
        return false;
    }
    while at > 0 && ["really", "do", "just", "also", "would", "only", "still"].contains(&words[at - 1]) {
        at -= 1;
    }
    at > 0 && ["i", "we", "i'd", "we'd", "you"].contains(&words[at - 1]) && (at == 1 || LEADS.contains(&words[at - 2]))
}

/// "swarm this", "use a swarm", "run it as a swarm". "The swarm view" and "swarm tests are slow"
/// are about something called that.
fn wants_swarm(words: &[&str], at: usize) -> bool {
    if words[at] != "swarm" {
        return false;
    }
    let next = words.get(at + 1);
    if heads_a_list(words, at) {
        return false;
    }
    if next == Some(&"of") && !words[at + 2..].iter().take(2).any(|w| ["agents", "workers", "subagents", "models"].contains(w) || WHO.contains(w)) {
        return false;
    }
    let listed = at > 1 && words[at - 1] == "," && ["orchestration", "grilling"].contains(&words[at - 2]) && matches!(next, Some(&"and" | &"or" | &","));
    if at > 0 && (listed || !timed_by_the_job(&words[at + 1..])) {
        return false;
    }
    if (on_the_work(&words[at + 1..]) || bare(words, at) || by_contrast(words, at)) && (starts(words, at) || (at == 1 && ["mega", "super", "big", "hyper"].contains(&words[0]))) {
        return true;
    }
    let article = at > 0 && ["a", "the", "another", "one", "big", "mega"].contains(&words[at - 1]);
    let sized = at > 1 && ["big", "huge", "large", "small", "full"].contains(&words[at - 1]) && ["a", "the", "one"].contains(&words[at - 2]);
    let article = article || sized;
    let head = at.checked_sub(1 + usize::from(article) + usize::from(sized));
    let as_the_way = match next {
        None => true,
        Some(&"in") => words.get(at + 2).is_some_and(|w| ["parallel", "chunks", "pieces", "small"].contains(w)),
        Some(&"as") => words.get(at + 2).is_some_and(|w| ["well", "soon"].contains(w)),
        Some(&"this") => words.get(at + 2) == Some(&"time"),
        Some(&"mode") => words.get(at + 2).is_none_or(|w| [",", "for", "on", "please", "pls", "here", "now", "and", "but"].contains(w)),
        Some(&"to") if at == 0 => true,
        Some(&"to") => (words[at - 1] != "the" || (at > 1 && words[at - 2] == "use")) && (article || words.get(at + 2).is_some_and(|verb| VERBS.contains(verb))),
        Some(&"do") => article && names_the_work(&words[at + 2..]).is_some(),
        Some(next) => onward(next) || *next == "+" || (*next == "on" && words.get(at + 2).is_none_or(|w| OF_THE_WORK.contains(w) || *w == "it")) || (article && *next == "of"),
    };
    let Some(head) = head else { return heads_an_instruction(&words[at + 1..]) };
    let clause = |from: &[&str]| from.iter().take_while(|w| **w != ",").any(|w| DEPLOYS.contains(w));
    let before: Vec<&str> = words[..at].iter().rev().copied().collect();
    if clause(&before) || clause(&words[at + 1..]) {
        return false;
    }
    if only_likes(words, head) {
        return false;
    }
    match words[head] {
        "in" => as_the_way && words[at - 1] != "the" && words[..head].last().is_none_or(|w| w.ends_with('s') || !article || words[..head].iter().any(|w| ["all", "every", "each"].contains(w)) || ends_on_the_work(&words[..head])) && ((article && how_to_do_it(words, head, at)) || (!article && is_the_way(words, head, at) && how_to_do_it(words, head, at)) || (next == Some(&"mode") && whole_job(words, at + 1))),
        "with" => as_the_way && !sized && words[at - 1] != "the" && !with_a_swarm_in_it(&words[..head]) && !pairs_with(&words[..head]) && how_to_do_it(words, head, at),
        "as" | "using" | "via" => as_the_way && how_to_do_it(words, head, at),
        "spawn" | "create" | "run" | "start" | "launch" if article && !matches!(&words[at + 1..], [] | [",", ..] | ["of" | "and" | "please" | "instead" | "now", ..] | ["on" | "for", "this" | "it" | "these" | "that" | "all", ..]) && !matches!(&words[at + 1..], ["to", verb, ..] if VERBS.contains(verb) || JOB_VERBS.contains(verb)) => false,
        "use" | "start" | "run" | "launch" | "spawn" | "want" | "need" | "do" | "like" | "try" | "prefer" | "pakai" | "pake" => as_the_way && (starts(words, head) || instructed_by_me(words, head)),
        "enable" => as_the_way && starts(words, head),
        "on" => as_the_way && head > 0 && ["turn", "switch"].contains(&words[head - 1]) && starts(words, head - 1),
        "up" | "off" => as_the_way && head > 0 && ["spin", "fire", "kick", "set", "start", "bring"].contains(&words[head - 1]) && starts(words, head - 1),
        "create" | "have" | "let" | "get" => {
            as_the_way && article && starts(words, head)
        }
        "it" | "this" => as_the_way && article && head > 0 && words[head - 1] == "make" && starts(words, head - 1),
        _ if article => false,
        _ if starts(words, at) => !in_a_list(words, at) && heads_an_instruction(&words[at + 1..]) && !(next.is_none() && at == 2 && KINDS.contains(&words[0])),
        _ => false,
    }
}

/// "Add a level with a swarm", "create a scene with a swarm": what is made has one in it.
fn with_a_swarm_in_it(before: &[&str]) -> bool {
    let clause = before.iter().rposition(|w| *w == ",").map_or(before, |cut| &before[cut + 1..]);
    let clause = &clause[clause.iter().take_while(|w| LEADS.contains(w)).count()..];
    matches!(clause, ["add" | "create" | "build" | "make" | "implement" | "design" | "draw", "a" | "an", ..])
}

/// "Start a swarm when the player enters the room" is about the program; "… when that's done" and
/// "… once you have the list" are about the job.
fn timed_by_the_job(rest: &[&str]) -> bool {
    match rest {
        ["when" | "whenever" | "after" | "at" | "once" | "before" | "while" | "until", when @ ..] => about_the_job(when) || when.first().is_some_and(|w| ["that", "that's", "all", "i", "i'm", "we"].contains(w)) || matches!(when, ["the", "tests" | "build", ..] | ["tests", ..]),
        _ => true,
    }
}

/// Whether what follows "swarm" at the start of a clause makes it an instruction ("swarm rename
/// usr to user", "swarm, please"), and not what the clause is about ("swarm loses messages").
fn heads_an_instruction(rest: &[&str]) -> bool {
    if let ["mode", ",", verb, ..] = rest {
        return VERBS.contains(verb) || VERBS_OR_NAMES.contains(verb);
    }
    let clause: Vec<&str> = rest.iter().take_while(|w| **w != ",").copied().collect();
    if clause.iter().take(4).any(|w| SAYS_ABOUT.contains(w)) {
        return false;
    }
    let object = |at: usize| match clause.get(at) {
        Some(&"all" | &"every" | &"each") => true,
        Some(w) if OF_THE_WORK.contains(w) && clause.get(at + 1).is_some_and(|how| ["remaining", "other", "failing", "open", "new", "last"].contains(how)) => clause.get(at + 2).is_some_and(|thing| thing.ends_with('s')),
        Some(&"this" | &"that") => false,
        Some(&"the" | &"these" | &"our" | &"my" | &"those") if clause.get(at + 2).is_some_and(|thing| thing.ends_with('s') && !thing.ends_with("ss") && !SAYS_ABOUT.contains(thing)) && !clause.get(at + 1).is_some_and(|w| ["with", "for", "in", "on", "and", "when"].contains(w)) => true,
        Some(w) if OF_THE_WORK.contains(w) => clause.get(at + 1).is_some_and(|thing| (thing.ends_with('s') && !SAYS_ABOUT.contains(thing)) || (thing.parse::<u32>().is_ok() && clause[at + 2..].iter().take(2).any(|thing| thing.ends_with('s')))),
        _ => false,
    };
    match clause.as_slice() {
        [] => true,
        ["and" | "+" | "with" | "without", next, ..] => TEAM.contains(next) || VERBS.contains(next),
        [verb, ..] if VERBS.contains(verb) => true,
        [verb, ..] if VERBS_OR_NAMES.contains(verb) => object(1) || on_the_work(&clause[1..]),
        clause => object(0) || clause.iter().any(|w| ["please", "pls", "plz"].contains(w)),
    }
}

/// "have it grilled", "I want this grilled", "get the changes grilled", "this needs grilling".
fn to_be_grilled(words: &[&str], at: usize) -> bool {
    let clause = words[..at].iter().rposition(|w| [",", "and", "but", "so"].contains(w)).map_or(0, |cut| cut + 1);
    if let Some(n) = names_the_work(&words[clause..at]) {
        let says = &words[clause + n..at];
        let due = matches!((says, words[at]), (["needs" | "need"], "grilling") | (["should" | "must", "be"] | ["needs" | "need" | "has", "to", "be"], "grilled"));
        if due && ends(words, at) {
            return true;
        }
    }
    if words[at] == "grilled" && ends(words, at) && matches!(words[..at], [.., "sure", "it's" | "this's"] | [.., "sure", "it" | "this" | "that", "is" | "gets"]) {
        return true;
    }
    words[at] == "grilled"
        && (ends(words, at) || words.get(at + 1).is_some_and(|next| ["before", "by", "first", "too", "after"].contains(next)))
        && (1..=5).filter_map(|n| at.checked_sub(n + 1)).any(|verb| {
            ["have", "get", "want", "need", "like"].contains(&words[verb])
                && names_the_work(&words[verb + 1..at]).is_some_and(|n| matches!(words[verb + 1 + n..at], [] | ["to", "be"]))
                && (starts(words, verb) || instructed_by_me(words, verb))
        })
}

/// "Don't merge until it's grilled", "never ship it before you grill it". "Don't wait to merge until
/// it's grilled" says the opposite.
fn waits_for_it(words: &[&str], at: usize) -> bool {
    let Some(until) = (at.saturating_sub(3)..at).rev().find(|n| ["until", "till", "unless", "before"].contains(&words[*n])) else { return false };
    let it = words[at] == "grilled" || (words[at] == "grill" && on_the_work(&words[at + 1..]));
    let clause = words[..until].iter().rposition(|w| *w == ",").map_or(0, |cut| cut + 1);
    let lands = |verb: &str| ["merge", "ship", "land", "commit", "release"].contains(&verb);
    let refused = match &words[clause..until] {
        ["don't" | "dont" | "never", verb, rest @ ..] | ["do", "not", verb, rest @ ..] => lands(verb) && (rest.is_empty() || names_the_work(rest) == Some(rest.len()) || *rest == ["anything"]),
        _ => false,
    };
    it && refused
}

/// "don't merge without grilling", "nothing lands without a swarm": two refusals that ask for it.
///
/// "Don't skip the grilling" is another.
fn demands(words: &[&str], at: usize, topic: &Topic) -> bool {
    let before = words[..at].strip_suffix(&["the"]).unwrap_or(&words[..at]);
    if let [first @ .., "don't" | "dont" | "never" | "not", "skip" | "forget"] = before {
        return topic.nouns.contains(&words[at]) && goes_on(words, at) && first.last().is_none_or(|w| *w == "do" || LEADS.contains(w));
    }
    topic.nouns.contains(&words[at]) && goes_on(words, at) && without(words, at).is_some_and(|w| refused_without(words, w) == Some(true))
}

/// The "without" that the word at `at` belongs to.
fn without(words: &[&str], at: usize) -> Option<usize> {
    let mut from = at;
    while let Some(before) = from.checked_sub(1) {
        match words[before] {
            "without" | "tanpa" => return Some(before),
            word if BRIDGES.contains(&word) && at - before < 5 => from = before,
            _ => return None,
        }
    }
    None
}

/// Whether the clause before the "without" at `at` refuses something itself: `Some(true)` as an
/// instruction ("don't merge without"), `Some(false)` as something told ("users can't start without").
fn refused_without(words: &[&str], at: usize) -> Option<bool> {
    let clause = words[..at].iter().rposition(|w| [",", "and", "but", "then"].contains(w)).map_or(0, |cut| cut + 1);
    let no = (clause..at).rev().find(|n| NOT.contains(&words[*n]) || ["no", "nothing", "nobody", "cannot", "can't", "cant", "won't", "shouldn't", "mustn't"].contains(&words[*n]))?;
    let head = if words[no] == "not" && no > clause && words[no - 1] == "do" { no - 1 } else { no };
    if let ["let" | "allow", whom, ..] = &words[no + 1..at] {
        if !WORK.contains(whom) && *whom != "anything" {
            return Some(false);
        }
    }
    Some(!["skip", "avoid", "stop"].contains(&words[no]) && (head == clause || starts(words, head)))
}

/// Whether what follows the word at `at` leaves it the whole of what is said.
fn goes_on(words: &[&str], at: usize) -> bool {
    words.get(at + 1).is_none_or(|next| onward(next) || ["or", "nor", "on"].contains(next)) || on_the_work(&words[at + 1..])
}

/// Whether what follows the word at `at` leaves it about this job: nothing, how, or for it.
fn said_of_the_job(words: &[&str], at: usize) -> bool {
    match &words[at + 1..] {
        ["when" | "if" | "unless" | "while" | "in" | "during", rest @ ..] => about_the_job(rest),
        ["for", ..] => true,
        ["mode", rest @ ..] => rest.first().is_none_or(|w| [",", "please", "for", "here"].contains(w)),
        _ => goes_on(words, at),
    }
}

/// "Use 2 agents", "split this across several agents", "a reviewer agent checks it": more than the
/// agent that reads the message, put to this work. Agents that are part of what is built or told
/// about ("build a coding agent", "show 2 agents per row", "rename subagent") are none.
fn wants_agents(words: &[&str], at: usize) -> bool {
    let sub = ["subagent", "subagents", "sub-agent", "sub-agents"].contains(&words[at]);
    if !sub && !["agent", "agents"].contains(&words[at]) {
        return false;
    }
    let many = |w: &&str| COUNTS.contains(w) || ROLES.contains(w) || w.parse::<u8>().is_ok_and(|n| n > 1);
    let around = ["a", "an", "sub", "your", "some", "more", "few", "new", "one", "1"];
    let mut from = at;
    while from > 0 && (many(&words[from - 1]) || around.contains(&words[from - 1])) {
        from -= 1;
    }
    let several = words[from..at].iter().any(|w| many(w) || *w == "sub") || sub || one_to_check(words, at);
    let Some(head) = from.checked_sub(1) else { return several && works(words, at) };
    if only_likes(words, head) {
        return false;
    }
    let to_work = put_to_work(words, at) || (words[head] == "use" && words.get(at + 1) == Some(&"to"));
    let told = || starts(words, head) || instructed_by_me(words, head) || weigh(words, at) == Said::Refused;
    match words[head] {
        "use" => (several || words[at] == "agents") && to_work && told(),
        "spawn" | "launch" | "run" | "start" | "get" | "have" | "let" | "want" | "need" | "ask" | "like" => several && to_work && told(),
        "up" | "off" => several && to_work && head > 0 && ["spin", "fire", "kick", "set", "start", "bring"].contains(&words[head - 1]) && starts(words, head - 1),
        "using" | "spawning" | "launching" | "starting" | "running" => several && (weigh(words, at) == Said::Refused || (words[head] == "using" && !told_or_built(words, head) && (is_the_way(words, head, at) || one_job_with(words, head, at)))),
        "with" => several && !told_or_built(words, head) && (is_the_way(words, head, at) || one_job_with(words, head, at) || (to_work && (ends_on_the_work(&words[..head]) || matches!(words[..head], [.., "do" | "run", "the", "loop"])))),
        "until" | "till" => several && words.get(at + 1).is_some_and(|w| DOES_ITS_PART.contains(w)),
        "across" | "between" | "among" | "over" | "by" | "to" => {
            let shared = words[..head].iter().rposition(|w| *w == ",").map_or(&words[..head], |cut| &words[cut + 1..head]);
            let shares = shared.iter().position(|w| ["split", "divide", "delegate", "hand", "distribute", "spread", "farm", "give", "fan"].contains(w));
            several && to_work && shares.filter(|at| starts(words, head - shared.len() + at) || weigh(words, head) == Said::Refused).is_some_and(|at| shared[at + 1..].iter().all(|w| ["out", "off", "up"].contains(w)) || names_the_work(&shared[at + 1..]).is_some())
        }
        "of" => several && head > 0 && ["work", "loop", "team"].contains(&words[head - 1]) && to_work,
        "no" => several && to_work && starts(words, head),
        _ => several && words[from] != "the" && works(words, at) && starts(words, from) && !in_a_list(&[&words[..from], &words[at..]].concat(), from),
    }
}

/// "1 agent to check the final product", "an agent review it": one agent, to look at the work of
/// the one that reads the message.
fn one_to_check(words: &[&str], at: usize) -> bool {
    let rest = words[at + 1..].strip_prefix(&["to"]).unwrap_or(&words[at + 1..]);
    let counted = at > 0 && ["1", "one"].contains(&words[at - 1]);
    matches!(rest, [check, what @ ..] if ["check", "review", "verify", "test", "audit", "grill"].contains(check) && (counted || names_the_work(what).is_some()))
}

/// Whether what follows the agents at `at` has them work on the job: nothing, or how, on what and
/// what they do. "Use 2 agents per row" and "3 agents in the seed data" are about something else.
fn put_to_work(words: &[&str], at: usize) -> bool {
    match &words[at + 1..] {
        [] => true,
        ["in", next, ..] => ["parallel", "turn", "turns"].contains(next) || TEAM.contains(next),
        ["at", next, ..] => ["once", "most", "least"].contains(next),
        ["to" | "that" | "who", verb, ..] => VERBS.contains(verb) || VERBS_OR_NAMES.contains(verb) || JOB_VERBS.contains(verb) || DOES_ITS_PART.contains(verb),
        [next, ..] => ["for", "on", "of", "each", "one"].contains(next) || onward(next) || DOES_ITS_PART.contains(next) || VERBS.contains(next) || VERBS_OR_NAMES.contains(next) || names_the_work(&words[at + 1..]).is_some(),
    }
}

/// What an agent put to this work does ("a QA agent verifies the screenshots").
const DOES_ITS_PART: [&str; 29] = [
    "review", "check", "accept", "approves", "should", "must", "checks", "checking", "verify", "verifies", "reviews", "reviewing", "audits", "writes", "looks", "look", "tests", "fixes", "grills", "grill", "works", "work", "touch", "watch", "watches", "validates", "validate", "accepts", "builds",
];

/// Whether the agents at `at`, which a clause starts with, are told what to do.
fn works(words: &[&str], at: usize) -> bool {
    let opens = words[..at].iter().rposition(|w| *w == ",").map_or(0, |cut| cut + 1) + 4 > at && !words[..at].contains(&"and");
    words.get(at + 1).map_or(opens, |next| (opens && [",", "please", "pls", "for", "on"].contains(next)) || (DOES_ITS_PART.contains(next) && *next != "tests"))
}

/// Whether the refusal at `at` only limits agents that were asked for: "no other agents", "don't
/// run the agents in parallel".
fn only_limits(words: &[&str], at: usize) -> bool {
    at > 0 && ["other", "extra", "more", "additional", "another", "the", "parallel"].contains(&words[at - 1])
}

/// "swarm and grill", "use orchestration and grilling": grilling joined to the way to work.
fn joined(words: &[&str], at: usize) -> bool {
    let by_itself = matches!(words[..at], [.., "swarm" | "orchestrate", ","]) && words.get(at + 1).is_none_or(|w| ["please", ","].contains(w));
    ["grill", "grilling"].contains(&words[at]) && at > 0 && (by_itself || (["and", "+", "with"].contains(&words[at - 1]) && ends(words, at)))
}

/// Whether the comma at `at` is in a list of these words that an "or" closes ("no swarm, grilling,
/// or orchestration"): one "no" refuses all of it.
fn lists_with_or(words: &[&str], at: usize) -> bool {
    let rest = words[at + 1..].iter().take_while(|w| TEAM.contains(w) || [",", "or", "nor"].contains(w));
    at > 0 && TEAM.contains(&words[at - 1]) && rest.into_iter().any(|w| ["or", "nor"].contains(w))
}

/// The "no" that the word at `at` belongs to: "don't start a swarm", "no swarm or grilling".
///
/// An "or" shares it with whatever else is refused: "no tests or grilling", "don't touch other
/// files or use a swarm", "skip the tests and the grilling".
fn no_before(words: &[&str], at: usize, topic: &Topic) -> Option<usize> {
    let mut no = at;
    let (mut shared, mut both) = (false, false);
    loop {
        no = no.checked_sub(1)?;
        let word = words[no];
        if word == "off" && no > 0 && ["kick", "fire", "set"].contains(&words[no - 1]) {
            continue;
        }
        if NOT.contains(&word) || ["no", "without", "tanpa"].contains(&word) {
            let just = words.get(no + 1).is_some_and(|w| ["just", "only"].contains(w)) && no + 2 <= at;
            return (!just && (!both || ["skip", "without", "off", "avoid", "stop", "disable"].contains(&word))).then_some(no);
        }
        shared |= ["or", "nor"].contains(&word);
        let alone = words.get(at + 1).is_none_or(|w| [",", "please", "for", "here"].contains(w));
        if word == "and" && alone && topic.nouns.contains(&words[at]) && words[at] != "grilled" && words[no + 1..at].iter().all(|w| ["the", "a", "any"].contains(w)) {
            (shared, both) = (true, true);
        }
        if shared && at - no < 10 && !["but", "then", "just", "so", "if", "when", "because", "please"].contains(&word) && !(both && word == ",") {
            continue;
        }
        let listed = (TEAM.contains(&word) || AGENTS.nouns.contains(&word)) && ["or", "nor", ","].contains(&words[no + 1]);
        let list_goes_on = word == "," && lists_with_or(words, no);
        let counts = topic.verb.is_empty() && COUNTS.contains(&word);
        if at - no > 7 || !(BRIDGES.contains(&word) || counts || listed || list_goes_on) {
            return None;
        }
    }
}

/// Whether the word at `at` is refused: "don't `verb` this", "I don't want a `noun`", "no
/// `noun`", "without `noun`", "no need to `verb` it".
fn refuses(words: &[&str], at: usize, topic: &Topic) -> bool {
    let (verb, noun) = (words[at] == topic.verb, topic.nouns.contains(&words[at]));
    if (!verb && !noun) || wants_more(&words[at + 1..]) {
        return false;
    }
    let off = matches!(&words[at + 1..], ["off"] | ["off", "," | "please" | "for", ..]) && (starts(words, at) || (at > 1 && words[at - 1] == "with" && (ends_on_the_work(&words[..at - 1]) || whole_job(&words[..at], at - 1))));
    if (noun && (off || needless(&words[at + 1..]))) || declined(words, at, said_of_the_job(words, at)) {
        return true;
    }
    let Some(no) = no_before(words, at, topic) else { return false };
    let said = words[no];
    if no > 0 && words[no - 1] == "why" {
        return false;
    }
    let kept = said == "not" && no > 0 && matches!(words[no - 1], "," | "but") && words[..no].iter().any(|w| ["skip", "off", "no", "disable", "without", "don't", "drop"].contains(w)) && words[no + 1..at].iter().all(|w| ["the", "a"].contains(w));
    if kept || words[..=no].ends_with(&["reason", "not"]) || matches!(&words[at + 1..], ["it" | "this" | "them", "too", ..]) {
        return false;
    }
    let takes_an_object = AGENTS.nouns.contains(&words[at]) || (verb && !["no", "a", "the", "any", "or", "use"].contains(&words[at - 1]));
    if ends_the_program(words, at, said) || (names_a_thing(&words[at + 1..], takes_an_object) && !on_the_work(&words[at + 1..])) {
        return false;
    }
    let ends_something = ["disable", "stop", "skip", "off", "avoid"].contains(&said);
    if (ends_something || (words[at] == "workers" && said != "no")) && depends(words, no) && !on_the_work(&words[at + 1..]) {
        return false;
    }
    if words[at] == "workers" && (ends_something || words[at - 1] == "the") {
        return false;
    }
    let two_words = (said == "not" && no > 0 && words[no - 1] == "do") || (said == "off" && no > 0 && ["turn", "switch", "keep", "leave"].contains(&words[no - 1]));
    if said == "off" && !two_words {
        return false;
    }
    let head = if two_words { no - 1 } else { no };
    let before = head.checked_sub(1).map(|b| words[b]);
    match said {
        "without" | "tanpa" => noun && refused_without(words, no).is_none() && is_the_way_out(words, no, at),
        "no" => {
            let needless = words[no + 1] == "need";
            let said_by = if before == Some(",") { head.checked_sub(2).map(|b| words[b]) } else { before };
            let set_to = before == Some("use") && head > 1 && words[head - 2] == "to";
            let way = before == Some("with") && (one_job_with(words, head - 1, at) || (words[at] != "workers" && ends_on_the_work(&words[..head - 1])));
            let told = !way && (set_to || before.is_some_and(|b| TELLS.contains(&b)) || said_by.is_some_and(|b| INTRODUCES.contains(&b)));
            (starts(words, head) || (words[at] != "grill" && !told)) && (noun || needless)
        }
        "never" if before.is_some_and(|b| ["i", "we", "you"].contains(&b)) => false,
        "not" if before == Some("must") => head > 1 && ["we", "you"].contains(&words[head - 2]),
        "mustn't" => before.is_some_and(|b| ["we", "you"].contains(&b)),
        "neither" => starts(words, head),
        "doesn't" | "doesnt" if words[at] == "workers" && words[no + 1] != "need" => false,
        "doesn't" | "doesnt" => before.is_some_and(|b| WORK.contains(&b) || CODE.contains(&b)),
        "shouldn't" => before.is_some_and(|b| ["we", "you"].contains(&b)) && (head == 1 || LEADS.contains(&words[head - 2])),
        "not" if before == Some("does") => head > 1 && words[no + 1] == "need" && (WORK.contains(&words[head - 2]) || CODE.contains(&words[head - 2])),
        "not" if before == Some("should") => head > 1 && ["we", "you"].contains(&words[head - 2]) && (head == 2 || LEADS.contains(&words[head - 3])),
        "not" if head == no && !starts(words, no) && !before.is_some_and(|b| ["to", "rather", "better"].contains(&b)) => false,
        _ => {
            let may = before.is_some_and(|b| ["can", "may"].contains(&b)) && head > 1 && words[head - 2] == "you";
            let after_the_job = before == Some("and") && !told_of_another(&words[..head - 1]);
            may || after_the_job || starts(words, head) || instructed_by_me(words, head) || before.is_some_and(|b| ["rather", "better"].contains(&b) || (b == "to" && starts(words, head - 1))) || {
                let run_on = !before.is_some_and(|b| TELLS.contains(&b) || ["who", "which", "they", "it", "to", "should", "users", "we", "you", "i"].contains(&b));
                run_on && on_the_work(&words[at + 1..])
            }
        }
    }
}

/// Whether the "no" is about workers the program starts or stops: "stop the workers", "don't run
/// workers by default", and not "no workers", "don't use workers" or a bare "don't start workers".
fn ends_the_program(words: &[&str], at: usize, said: &str) -> bool {
    let put_to_work = words[..at].iter().rev().take(5).any(|w| ["use", "using", "need", "want", "without"].contains(w));
    words[at] == "workers" && said != "no" && (words[at + 1..].starts_with(&["because", "they"]) || !(put_to_work || matches!(words[at + 1..], [] | [",", ..])))
}

/// Whether what follows a refused way to work makes it a part of something else ("no grilling page", "no
/// swarm starts in plan mode") or says when in the program it holds ("when the queue is empty",
/// "on the balcony"). Anything else leaves the "no" standing: the job, a reason, the next clause.
///
/// After a verb ("don't grill fish") and after workers ("no workers pick up the job") any other word
/// goes with it (`takes_it`).
fn names_a_thing(rest: &[&str], takes_it: bool) -> bool {
    let of_this = |rest: &[&str]| about_the_job(rest) || rest.first().is_some_and(|w| ["such", "this", "that", "these", "something", "my", "our", "order", "case"].contains(w));
    let alone = |w: &str| STANDS_ALONE.contains(&w) || LEADS.contains(&w) || onward(w);
    match rest {
        [] | [",", ..] | ["at", "all", ..] | ["on" | "for" | "with", "a" | "an", ..] => false,
        ["when" | "whenever" | "if" | "while" | "during" | "until" | "before" | "after" | "once" | "in" | "on" | "at" | "by" | "from" | "with" | "of" | "to" | "per", then @ ..] => !of_this(then),
        ["unless", who, ..] => !["i", "we", "you", "it's", "needed", "necessary", "asked"].contains(who),
        ["for" | "as" | "since", then @ ..] => !of_this(then) && names_the_work(then).is_none() && !then.first().is_some_and(|w| ["the", "one", "now", "docs", "documentation", "tests", "typos", "readme", "simple", "tiny", "trivial", "it", "it's", "its", "we", "you"].contains(w)),
        [verb, object, ..] if VERBS.contains(verb) || JOB_VERBS.contains(verb) => ["is", "are", "was"].contains(object),
        [verb, "the" | "it" | "this" | "that" | "my", ..] if VERBS_OR_NAMES.contains(verb) => false,
        rest if names_the_work(rest).is_some() => false,
        [who, "is" | "can" | "will", ..] if WHO.contains(who) => false,
        rest if rest.iter().take_while(|w| **w != ",").take(4).any(|w| ["only", "tweak", "tweaks", "change", "fix", "typo", "rename", "edit"].contains(w)) && !takes_it => false,
        [next, ..] if takes_it => !alone(next),
        [_, "is" | "are" | "will", good, ..] if ["enough", "fine", "ok", "okay", "good", "plenty", "expensive", "slow", "do"].contains(good) => false,
        [next, then @ ..] => !(alone(next) || WHO.contains(next)) && (A_PART.contains(next) || SAYS_ABOUT.contains(next) || HAPPENS.contains(next) || then.iter().take(2).any(|w| SAYS_ABOUT.contains(w) || HAPPENS.contains(w))),
    }
}

/// What is named after a way to work without being one ("the swarm panel", "grilling tests").
const A_PART: [&str; 74] = [
    "page", "pages", "test", "tests", "button", "buttons", "view", "views", "panel", "report", "reports", "result", "results", "session", "sessions", "log", "logs", "name", "names", "event", "events", "message", "messages", "state", "card", "cards", "setting", "settings", "option", "icon", "label", "flag",
    "menu", "module", "code", "file", "files", "screen", "tab", "row", "rows", "list", "badge", "banner", "config", "key", "command", "worker", "workers", "agent", "agents", "support", "docs", "sign", "timer", "status", "history", "lock", "api", "table", "column", "error", "errors", "warning", "notification",
    "stats", "data", "prompt", "prompts", "question", "questions", "recipe", "recipes", "food",
];
/// What a named part does ("no grilling report shows up").
const HAPPENS: [&str; 16] = ["ran", "happened", "exists", "exist", "appears", "appear", "arrives", "arrive", "survives", "survive", "start", "saved", "listed", "shown", "happens", "runs"];

/// Words that never make one name with the word before them, so a "no swarm" ends there.
const STANDS_ALONE: [&str; 74] = ["quick", "small", "tiny", "trivial", "simple", "easy", "minor", "little", "anything", "whatever", "regardless", "again", 
    "i", "i'm", "im", "i've", "i'd", "i'll", "it", "it's", "its", "we", "we're", "we've", "you", "you're", "they", "they're", "he", "she", "there", "there's", "this", "that", "that's", "these", "those", "the", "a", "my", "our", "your", "one", "only", "nothing", "everything", "because", "cause", "cos", "coz",
    "b/c", "due", "considering", "given", "or", "nor", "no", "not", "don't", "dont", "do", "either", "anymore", "ever", "whatsoever", "allowed", "needed", "necessary", "required", "here", "today", "yet", "under", "too",
];

/// Whether a condition is about the job at hand: "when you're done", "if it's slow", "in this PR".
fn about_the_job(rest: &[&str]) -> bool {
    names_the_work(rest).is_some() || rest.iter().any(|w| OF_THE_JOB.contains(w) || *w == "it's")
}

/// Whether the clause right before the refusal at `at` says when or where it holds, and not of this
/// job: "when Redis is down, don't start workers". "In the api folder, add zod, no workers" has the
/// job between them, and "in this PR, …", "if possible, …" and "for cost reasons, …" are about it.
fn depends(words: &[&str], at: usize) -> bool {
    let before = words[..at].strip_suffix(&[","]).unwrap_or(&words[..at]);
    let clause = before.iter().rposition(|w| *w == ",").map_or(before, |cut| &before[cut + 1..]);
    let clause = clause.iter().position(|w| !LEADS.contains(w)).map_or(clause, |from| &clause[from..]);
    let Some((when, rest)) = clause.split_first() else { return false };
    let of_the_job = names_the_work(rest).is_some_and(|n| rest.get(n) != Some(&"many")) || rest.iter().any(|w| OF_THE_JOB.contains(w)) || rest.windows(2).any(|two| ["this small", "this simple", "this tiny", "my plan", "my usage", "my limits", "usage left"].contains(&two.join(" ").as_str()));
    CONDITIONS.contains(when) && (*rest == ["it"] || !of_the_job)
}

/// Whether "without …", from `from` to its noun at `at`, is about how to do the work, and not about
/// what is built or what happens ("without a swarm the tests pass", "make it build without workers").
fn is_the_way_out(words: &[&str], from: usize, at: usize) -> bool {
    match from {
        0 => {
            let rest = &words[at + 1..];
            let rest = &rest[rest.iter().take_while(|w| ["or", "nor"].contains(w) || TEAM.contains(w) || AGENTS.nouns.contains(w)).count()..];
            is_the_way(words, 0, at) || matches!(rest, [] | [",", "because" | "since" | "cause" | "cos" | "it's" | "its" | "please", ..] | ["please" | "this", ..])
        }
        _ if words[at] == "workers" => ends_on_the_work(&words[..from]),
        _ => words.get(at + 2) == Some(&"time") || !words.get(at + 1).is_some_and(|next| OF_THE_WORK.contains(next)),
    }
}

/// "grilling is not needed", "grilling isn't necessary".
fn needless(rest: &[&str]) -> bool {
    let needed = |w: &str| ["needed", "necessary", "required"].contains(&w);
    matches!(rest, ["can", "be", "skipped" | "off"]) || matches!(rest, ["isn't" | "isnt" | "aren't" | "arent", w, ..] | ["is" | "are", "not", w, ..] | ["not", w, ..] if needed(w))
}

/// These open a clause that says when, where or for what the rest of the sentence holds.
const CONDITIONS: [&str; 20] = ["if", "when", "whenever", "while", "once", "unless", "until", "during", "after", "before", "on", "in", "for", "with", "under", "without", "inside", "outside", "where", "kalau"];

/// What a condition about the job at hand says, and one about the program being written does not.
const OF_THE_JOB: [&str; 12] = ["you", "you're", "possible", "needed", "necessary", "general", "short", "addition", "case", "thought", "reasons", "interest"];

/// Before a "no", these make it part of what is told ("when there is no grilling").
const TELLS: [&str; 52] = ["my", "type", "typed", "types", "wrote", "call", "called", "write", "the", "a", "another", "this", "that's", "and", "phrase", "label", "text", "saw", "expected", "expect", "ignores", "ignored", "starts", "spawns", "gets", "is", "are", "was", "were", "has", "have", "had", "there", "there's", "with", "of", "say", "says", "show", "shows", "when", "if", "that", "see", "sees", "mention", "mentions", "mean", "means", "handle", "for", "got",
];

#[cfg(test)]
mod tests {
    use super::{TeamAsk, AGENTS, TEAM};

    fn grill(message: &str) -> Option<bool> {
        TeamAsk::read(message).grill
    }

    fn swarm(message: &str) -> Option<bool> {
        TeamAsk::read(message).swarm
    }

    fn orchestrate(message: &str) -> Option<bool> {
        TeamAsk::read(message).orchestrate
    }

    #[test]
    fn asking_for_grilling_counts() {
        for yes in [
            "grill this",
            "grill it with opencode-go",
            "grill it with OpenCode Go",
            "Grill this: move the login check into middleware",
            "Move the login check into middleware. Grill it.",
            "add rate limiting to the API and grill it",
            "swarm and grill: rename this field everywhere",
            "swarm this and grill it hard",
            "orchestrate this and grill",
            "please grill the changes before merging",
            "can you grill this refactor?",
            "I want you to grill the work",
            "grill: delete the old accounts table",
            "rewrite the importer, then grill it until it's good",
            "do this with grilling",
            "ok grill every worker",
            "grill this for bugs",
            "grill my changes",
            "grill this PR",
            "grill the pull request",
            "use orchestration and grilling",
            "swarm+grill this",
            "swarm+grill",
            "orchestrate and grill: port the handlers",
            "no swarm, grill this",
            "don't forget to grill this",
            "I want grilling for this",
            "grill the login code",
            "grill the auth part, please",
            "migrate the users table (grill it)",
            "grill this in detail",
            "rewrite the login and the payments, and don't merge without grilling",
            "nothing merges without grilling",
            "never merge without grilling",
            "don't merge anything without grilling it",
            "do not finish without grilling it",
            "grill it with codex",
            "have codex grill this",
            "get another worker to grill it",
            "rewrite the login and have it grilled",
            "I want this grilled",
            "I'd like this grilled", "I want it to be grilled", "we should grill this", "Why don't we grill this? rewrite the token refresh", "rewrite the token refresh. Why don't you grill it too?", "why don't we grill it before merging", "don't you want to grill this?", "don't we need to grill this?",
            "don't we need grilling for this?", "shouldn't we grill this?", "why not grill it", "Shouldn't this be grilled?", "hey grill this", "What if we grill it?", "how about we grill this", "shall we grill it", "to be safe grill it", "before merging grill it", "when it's done grill it", "one more thing grill it", "Doesn't this need grilling?", "don't merge until you grill it", "never ship this until it's grilled", "don't merge anything before it's grilled", "Do not merge until it's grilled", "Don't we need to grill this, it touches payments?", "Why don't we grill this, it touches money", "Shouldn't we grill this, it's risky?", "migrate the payments table. I want to grill this before it merges", "I'd like to have this grilled", "use codex to grill this", "turn grilling on", "enable grilling", "run grilling on this", "grill the changes in src/auth", "make sure it's grilled", "turn on grilling for this", "Rewrite the login with grilling", "grill it with another model", "grill my last commit", "grill the implementation",
            "grill the login rewrite", "grill this repo", "Find out why the worker doesn't stop and fix it and grill it", "orchestrate and grill the entire thing", "do the whole thing with grilling", "grill it carefully",
            "I want it grilled before merge",
            "get it grilled by codex",
            "grill it once it's done",
            "grill it if risky",
            "When done grill it",
            "and lastly grill the diff",
            "grill the final result",
            "Port the queue to rust – grill it",
            "rewrite the login, this needs grilling",
            "add 2FA to login. It should be grilled",
            "only grill the login part",
        ] {
            assert_eq!(grill(yes), Some(true), "{yes:?}");
        }
    }

    #[test]
    fn asking_for_agents_and_refusing_them() {
        let agents = |message: &str| TeamAsk::read(message).agents;
        for yes in [
            "need an agent to do quality check of the final product. do the loop work of 2 agents, check and fix. break the loop when quality agent accept the final result.",
            "use two agents for this",
            "use agents for this",
            "use 10 agents",
            "Run multiple agents on the migration",
            "have a reviewer agent look at it after",
            "spin up subagents for each package",
            "then a separate agent should audit it",
            "a QA agent verifies the screenshots",
            "coder agent writes it, auditor agent checks it",
            "use a coder agent and a reviewer agent, no other agents",
            "use two agents, no other agents",
            "use 2 agents and do not run the agents in parallel",
            "don't spawn agents with claude -p, use your subagents",
            "use 2 agents. no agents on the docs",
            "use 2 agents: port the importer. Don't use workers for small files.",
        ] {
            assert_eq!(agents(yes), Some(true), "{yes:?}");
        }
        for no in [
            "don't use subagents",
            "fix the login, no subagents",
            "rename it without other agents",
            "do not use multiple agents for this",
            "jangan pakai subagents",
            "don't spawn any sub-agents",
            "riskywork: do it without workers, splitwork",
            "no workers",
            "no workers please, rename usr to user",
            "just do it yourself, no workers no grilling",
            "this is small, no workers needed: split it",
            "workers aren't needed here",
            "please don't spin up workers",
            "For this one, no workers",
            "On the settings page, add a toggle, no workers",
            "In the api folder, add zod, no subagents",
            "For each crate, add a README, don't use workers",
            "With limited usage left, don't use subagents",
            "For something this small, don't use workers",
            "For cost reasons, don't use workers",
            "In this PR, don't use workers",
            "If possible, don't use workers",
            "When you do this, don't use workers",
            "Rename the port, no workers",
            "fix the login and don't use workers for this",
            "don't use workers",
            "don't start workers",
            "no sub agents",
            "do not use sub agents",
            "no parallel agents",
            "don't use parallel agents",
            "use 2 agents. actually, no agents",
        ] {
            assert_eq!(agents(no), Some(false), "{no:?}");
        }
        for unsaid in [
            "no agents are listed in /agents",
            "fix the page when there are no agents",
            "no workers start in plan mode, find out why",
            "the subagents don't stop",
            "how do subagents work?",
            "fix the agent-team-run dock",
            "the multi-agent orchestration page crashes",
            "set the user agent header",
            "this agent keeps failing",
            "rename AgentTeam to AgentGroup",
            "agents list is empty",
            "make the build run without workers",
            "run vitest without workers",
            "the page should load without workers",
            "don't use more than 2 agents",
            "Rewrite the queue and grill it. On shutdown, stop the workers and close the pool.",
            "Add graceful shutdown: stop the workers, flush the queue, close the db",
            "Stop the workers when the queue is empty",
            "Don't start the workers in the web process",
            "Don't start workers until the db is ready",
            "Don't start workers unless the queue is long",
            "Don't use workers because they leak memory",
            "Don't run workers by default",
            "Don't run workers in development",
            "Improve the Celery setup: don't run workers as root, add health checks, and document it",
            "Turn off the workers when idle",
            "add an importer, an API and a dashboard. Don't use workers for small files.",
            "On Windows, don't use workers.",
            "If only one CPU is available, don't use workers.",
            "When Redis is down, don't start workers.",
            "When Redis is down don't start workers.",
            "Port the queue. When Redis is down, don't start workers.",
            "For files under 1 MB, don't use workers.",
            "In serverless mode, don't start workers, run jobs inline.",
            "Add a --single flag. With it, don't use workers.",
            "Port the pool and, on Windows, don't start workers.",
            "Set workers to 0 to mean no workers",
            "Handle the case with no workers",
            "Hide the chart for regions with no workers",
            "Return an empty list for queues with no workers",
            "Skip queues with no workers",
            "Delete pools with no workers",
            "Add a badge to teams with no agents",
            "Run sidekiq with no workers",
            "Add an empty state to the dashboard with no agents",
            "Configure puma with no workers",
            "Benchmark the importer with no workers",
            "Render /agents with no agents",
            "Fix the crash with no workers",
            "Start the server with no workers",
            "Don't start workers to avoid the race in the queue",
            "No workers since v2, bring them back",
            "Set gunicorn to use no workers",
            "Speed up vitest: use 4 workers",
            "In main.rs, spawn 3 workers at startup",
            "The crawl is slow. Use 8 workers and a bounded channel.",
            "Use 4 workers in the pool",
            "When the limit is hit, don't start workers",
            "For the free plan, don't start workers",
            "After this many retries, don't start workers",
            "For small files, don't use workers",
            "Refactor the pool so it doesn't use workers",
            "Rewrite the planner to not use workers",
            "2 agents are listed twice",
            "",
        ] {
            assert_eq!(agents(unsaid), None, "{unsaid:?}");
        }
    }

    #[test]
    fn refusing_grilling_counts() {
        for no in [
            "no grilling", "swarm this, no grilling", "rename the field everywhere, don't grill it", "do not grill this", "when the build is green, don't grill it", "On the settings page, add a toggle, no grilling", "In src/login.rs, rename usr to user, don't grill it",
            "When the user logs out, clear the session, no grilling", "For the login page, no grilling", "On second thought, no grilling", "In the interest of time, skip grilling", "don't grill anything", "we shouldn't grill this", "can you not grill this?", "can we skip grilling?", "why don't we skip grilling", "don't you grill this", "This is a small one so why don't we skip grilling", "disable grilling for this", "Rename usr to user with no grilling", "this does not need grilling", "Please skip the grilling step", "Fix the typo, we should not grill this", "you shouldn't grill it",
            "If the change is small, skip grilling", "swarm this without grilling", "skip the grilling", "orchestrate this but no grill please",
            "I don't want you to grill this",
            "fix the login no grilling",
            "fix the login (no grilling)",
            "no grilling or orchestration",
            "no swarm or grilling",
            "don't swarm or grill this",
            "don't use grilling",
            "no need to grill this",
            "no need for grilling",
            "let's not grill this",
            "please don't bother grilling this",
            "I'd rather not grill this",
            "you don't need to grill it",
            "stop grilling",
            "turn off grilling for this",
            "no swarm/no grilling",
            "no swarm & no grilling",
            "no swarm, grilling, or orchestration",
            "this doesn't need grilling",
            "you can skip the grilling",
            "rename it, grilling is not needed",
            "don't touch the docs, and do it without grilling",
            "we don't need grilling here",
        ] {
            assert_eq!(grill(no), Some(false), "{no:?}");
        }
    }

    #[test]
    fn ordinary_grills_do_not_count() {
        for other in [
            "add a grill menu page",
            "build a page for the grill",
            "Menu sections: burgers, steak, grill",
            "grill me on Rust ownership",
            "grill me about this plan",
            "add a button to grill this item",
            "the recipe says to grill it for 5 minutes",
            "show an error when there is no grill",
            "fix the grill this button",
            "why does `grill this` start a worker?",
            "change the label to \"grill this\"",
            "don't grill fish on this page",
            "Grill, bar and pub pages need a redesign",
            "when you grill this item it crashes",
            "how does grilling work?",
            "grilling recipes page",
            "rename GrillService to KitchenService",
            "write a recipe app with grilling",
            "compare cooking with grilling",
            "season it, grill it, rest it",
            "Rename button to: grill it", "Give the button the label: grill it", "Set the Title: grill it",
            "how should kael grill this?",
            "users who don't grill this see a warning",
            "users can't merge without grilling, show why",
            "With grilling, workers take twice as long. Make it faster.",
            "With grilling on, the merge never happens. Find the bug.",
            "Add a house rule: no grilling on the balcony",
            "Skip grilling when only docs changed",
            "When only docs changed, skip grilling",
            "Set the label: no grilling",
            "why no grilling?",
            "Explain why not use grilling",
            "Tell me why don't you grill this",
            "Don't wait to merge until it's grilled",
            "Don't block the merge until it's grilled, just merge it",
            "You don't need to wait to merge until it's grilled",
            "We could grill this but it's a one-line fix, so just merge it",
            "The order status should not finish before it's grilled",
            "why does kael not grill this",
            "Don't grill when only docs changed",
            "Rewrite the recipe page with grilling",
            "Add a filter for venues with grilling",
            "Add no grilling to the help text",
            "Rename the label to no grilling",
            "Add a checkbox titled no grilling",
            "The salmon needs grilling",
            "Tests shouldn't grill it",
            "The page we should not grill it on",
            "Users who think it needs grilling can press the button",
            "have the chef grill this",
        ] {
            assert_eq!(grill(other), None, "{other:?}");
        }
    }

    #[test]
    fn asking_for_orchestration_counts() {
        for yes in [
            "orchestrate this with 2 agents",
            "orchestrate this with claude and codex",
            "don't start without orchestration",
            "orchestrate this",
            "Orchestrate this refactor across the crates",
            "orchestrate: rebuild the settings pages",
            "rebuild the settings pages, with orchestration",
            "do this with orchestration",
            "rework this feature using orchestration",
            "why don't we orchestrate this?", "orchestrate the migration", "use orchestration to port the handlers", "orchestrate the whole feature",
            "use orchestration and grilling",
            "use orchestration for the migration",
            "add search and export, orchestrate it",
            "could you orchestrate this?",
            "please orchestrate the work",
            "orchestrate and grill: port the handlers",
        ] {
            assert_eq!(orchestrate(yes), Some(true), "{yes:?}");
        }
        for no in ["no orchestration", "do it without orchestration", "don't orchestrate this", "rebuild the pages, don't orchestrate", "I don't want you to orchestrate this", "no grilling or orchestration", "you don't have to orchestrate this"] {
            assert_eq!(orchestrate(no), Some(false), "{no:?}");
        }
    }

    #[test]
    fn ordinary_orchestration_does_not_count() {
        for other in [
            "fix the orchestrate function",
            "orchestrate the docker containers with compose",
            "add an orchestrate button",
            "why did it orchestrate this?",
            "the service should orchestrate this flow",
            "explain how orchestration works",
            "help with orchestration of the k8s jobs",
            "there is a problem with orchestration",
            "write docs for orchestrate mode",
            "the planner can plan and orchestrate it",
            "add a button to open and orchestrate it",
            "the way to plan and orchestrate it is wrong",
            "The planner should split the work and orchestrate it",
            "When a job is large, Jev should split it and orchestrate it",
            "Find out how Jev decides to split a job and orchestrate it",
            "write a service to schedule and orchestrate these jobs",
            "deploy with orchestration",
            "build a k8s operator with orchestration",
            "orchestrate the jobs with airflow",
            "orchestrate the tasks in the DAG",
            "orchestrate this with kubernetes",
            "With orchestration on, the first message takes 10 seconds. Profile it.",
            "using orchestration, the planner crashes",
            "Turn off orchestration when the user is in plan mode",
            "I want orchestration for the ETL jobs with Dagster",
            "rename `orchestrate this` to `plan`",
        ] {
            assert_eq!(orchestrate(other), None, "{other:?}");
        }
    }

    #[test]
    fn a_refused_swarm_is_read_and_a_wanted_one_is_not_a_refusal() {
        for no in [
            "no swarm",
            "don't swarm this",
            "orchestrate this, no swarm please",
            "do it without a swarm",
            "don't use a swarm for this",
            "don't start a swarm",
            "I don't want a swarm",
            "i really don't want a swarm for this",
            "I don't think we need a swarm",
            "fix the login no swarm",
            "no swarm or grilling",
            "don't swarm or grill this",
            "lets not swarm this",
            "please don't swarm the migration",
            "jangan pakai swarm",
            "no swarm/no grilling",
            "no swarm & no grilling",
            "no swarm, grilling, or orchestration",
            "this doesn't need a swarm",
        ] {
            assert_eq!(swarm(no), Some(false), "{no:?}");
        }
        for other in [
            "deploy to docker swarm",
            "deploy to Docker  Swarm",
            "the page says no swarm sessions",
            "fix the swarm function",
            "rename the swarm module",
            "swarm tests are slow",
            "swarm mode crashes on resize",
            "swarm workers need a shorter name",
            "how does swarm mode work?",
            "help with the swarm view",
            "deploy with swarm",
            "deploy the app using swarm",
            "start a swarm with docker compose",
            "use swarm mode in docker for the deployment",
            "use swarm to coordinate the agents in my app",
            "swarm loses messages",
            "Don't start a swarm in plan mode",
            "Replace orchestration with a swarm",
            "Compare the planner with a swarm",
            "create a swarm of drones", "create a swarm simulation", "set up a swarm in docker",
            "Fix the flicker in swarm mode",
            "swarm hangs on startup",
            "swarm uses too many tokens",
            "swarm won't start",
            "swarm gets stuck",
            "swarm stops too early, fix it",
            "swarm ignores /stop, find out why",
            "fix: swarm loses messages",
            "Bug: swarm ignores /stop",
            "docs: swarm explained",
            "feat: swarm for codex",
            "feat: swarm",
            "swarm test results are wrong",
            "swarm review page",
            "Swarm optimization: implement PSO in Python",
            "use swarm in the title",
            "use swarm as the name",
            "In the game, swarm the player with bees",
            "In swarm mode, Esc doesn't stop the workers. Find out why.",
            "In swarm mode the workers can't see each other's messages. Find out why.",
            "In a swarm, workers sometimes post the same message twice. Fix that.",
            "with a swarm, the panel is empty",
            "Using a swarm, I hit the 60 message limit. Raise it to 100.",
            "I want the swarm to stop when Esc is pressed",
            "I want the swarm to use Codex too",
            "I want swarm mode to be off by default",
            "We need swarm mode in the docs",
            "without a swarm the tests pass",
            "stop the swarm when I press Esc",
            "We want a swarm for the staging environment",
            "Start a swarm with 3 nodes",
            "swarming",
            "my_swarm",
            "add audit logging",
        ] {
            assert_eq!(swarm(other), None, "{other:?}");
        }
        for yes in [
            "swarm this",
            "swarm: rename the field",
            "Please SWARM the migration",
            "mega swarm it",
            "docker swarm, then swarm this",
            "rename usr to user, use a swarm",
            "do this as a swarm",
            "port every handler with a swarm",
            "I want a swarm for this",
            "use swarm mode",
            "port the handlers, swarm",
            "can you swarm this?",
            "swarm all the tests",
            "swarm splitwork please",
            "swarm rename usr to user everywhere",
            "please swarm port each handler to the new router",
            "start a swarm to port the handlers",
            "run this in a swarm",
            "do this in swarm mode",
            "swarm this in parallel",
            "swarm, please: port the handlers",
            "swarm test every crate",
            "swarm the handlers",
            "swarm this by crate",
            "swarm this repo", "Rename usr to user everywhere. Why don't we swarm this?", "don't we need a swarm for this?", "why not use a swarm", "It's 40 files so don't we need a swarm?", "why not use a swarm, there are 40 files", "don't we need a swarm for this because it's huge?", "use swarm to port the handlers", "Fix all lint errors in a swarm", "swarm the remaining files",
            "spin up a swarm", "Port every handler, spin up a swarm for it", "kick off a swarm for this", "create a swarm to port the handlers", "make it a swarm", "have a swarm do this", "swarm mode: port the handlers", "swarm these 40 files",
            "swarm the 12 packages",
            "swarm the codebase",
            "Rename usr to user in swarm mode.",
            "I'd like a swarm",
            "don't do this without a swarm",
            "use swarm in parallel for this",
            "with a swarm, rename usr to user",
            "in swarm mode, please port the handlers",
            "using a swarm: fix the lint errors",
            "rename usr to user with a swarm, then run the tests",
        ] {
            assert_eq!(swarm(yes), Some(true), "{yes:?}");
        }
    }

    /// Jobs as people write them, each of which a request or a refusal may follow.
    const JOBS: &[&str] = &[
        "Fix the login", "Rename usr to user", "Please migrate the app to postgres", "Add rate limiting to login", "please add tests to auth", "Can you rename usr to user", "I need you to add 2FA to login",
        "We need to restrict the admin page to admins", "Fix the importer so it can handle empty files", "Add a page where admins can delete users", "Save sessions to redis", "Port the service to rust", "Connect checkout to Stripe", "Could you add paging to users",
        "Allow guests to checkout", "In the api folder, add zod", "On the settings page, add a title", "In crates/routing, rename Foo to Bar", "When the user logs out, clear the session", "If the token is expired, refresh it",
        "After login, redirect to the dashboard", "For every page, add a label", "Before the release, bump the version", "While the list loads, show a spinner", "Users should be able to reset their password", "Let users delete their account",
        "The export button does nothing", "Make sure admins can't be deleted", "I want to upgrade react to 19", "Expose the metrics to prometheus", "Write a script to seed the database", "This is risky", "Port the handlers to axum 0.8",
        "Make the queue retry failed jobs", "Add a button to export invoices",
        "Port the script to python", "Migrate the api to v2", "Migrate our API to GraphQL", "Convert the function to async", "Connect the api to stripe", "Switch the api to fastify", "Rename the method to save",
        "Rename the flag to --force", "Move the helper to utils", "Change the button to blue", "Update the hook to retry", "Add a button to settings", "Add the script to cron", "Set the option to true",
        "Make sure users can log in with Google", "Make sure the importer can handle nulls", "Ensure users can reset their password", "Add OAuth: users can sign in with GitHub", "Fix the bug where the worker doesn't stop",
        "Add a lock so workers don't run the same job twice", "Rework the queue so two workers won't take the same job", "Make sure the planner can handle empty plans", "Fix the case where agents don't answer",
        "Teach the planner to retry", "Let agents reply to each other", "Write a command to clear the cache", "Users can't log in, fix it", "The worker crashes on start, find out why and fix it",
    ];

    /// What may follow either.
    const AFTER: [&str; 24] = [
        "", " please", " pls", " plz", " thanks", ", thanks", ". Then run the tests.", ", keep it simple", " because it's a small change", " because it touches money", " since it's risky", " just in case", " to be safe",
        " to save time", " to save my plan", " to save tokens", " to avoid surprises", " given how old this is", " right away", " as usual", " like last time", " though", " from now on", " - I'm in a hurry",
    ];

    /// Every job of [`JOBS`], and none, up to the word after it.
    fn openings(joins: &'static [&'static str]) -> impl Iterator<Item = String> {
        ["", "ok, ", "Once you are done, "].into_iter().map(String::from).chain(JOBS.iter().flat_map(move |job| joins.iter().map(move |join| format!("{job}{join}"))))
    }

    type Read = fn(&TeamAsk) -> Option<bool>;

    /// The messages of these parts that `expected` is not read from: every ending after some of the
    /// openings, and the first ones after each.
    fn misread(openings: &[String], said: &[(&str, Read)], endings: &[&str], expected: bool) -> Vec<String> {
        let few = |at: usize| if at.is_multiple_of(40) { endings } else { &endings[..3] };
        let every = openings.iter().enumerate().flat_map(|(at, start)| said.iter().flat_map(move |(words, read)| few(at).iter().map(move |end| (format!("{start}{words}{end}"), read))));
        every.filter(|(message, read)| read(&TeamAsk::read(message)) != Some(expected)).map(|(message, _)| message).collect()
    }

    /// The three ways to work and grilling, as an instruction, as what is used, and how each is read.
    const WAYS: [(&str, &str, Read); 4] = [
        ("grill this", "grilling", |a| a.grill),
        ("swarm this", "a swarm", |a| a.swarm),
        ("orchestrate this", "orchestration", |a| a.orchestrate),
        ("use 2 agents", "subagents", |a| a.agents),
    ];

    /// What each of `frames` comes to around every way to work ("{do}" is the instruction, "{it}"
    /// what is used), after some jobs, where that is not `expected`.
    fn framed(frames: &[&str], expected: Option<bool>) -> Vec<String> {
        let said = frames.iter().flat_map(|frame| WAYS.iter().map(move |(act, it, read)| (frame.replace("{do}", act).replace("{it}", it), *read)));
        let after = ["", "Fix the login. ", "Rename usr to user in all the handlers, ", "Port the queue to rust. This is small: "];
        said.flat_map(|(words, read)| after.iter().map(move |start| (format!("{start}{words}"), read))).filter(|(message, read)| read(&TeamAsk::read(message)) != expected).map(|(message, _)| message).collect()
    }

    #[test]
    fn a_request_its_clause_says_no_to_is_a_refusal() {
        let wrong = framed(
            &[
                "I don't think we should {do}", "I don't think you should {do}", "I do not think we should {do}", "I don't think we should use {it}", "I don't want you to {do}", "you don't have to use {it}", "please don't use {it}", "never use {it}", "quit using {it}", "stop using {it}", "avoid using {it}",
                "do it yourself instead of using {it}", "just do it directly rather than using {it}", "there's no point using {it}", "it's not worth using {it}", "do it without using {it}", "don't do this using {it}", "don't do this with {it}",
                "there's no need to {do}", "there is no need to use {it}", "no reason to {do}", "there's no point in using {it}", "I don't think this needs {it}", "we probably shouldn't use {it} for this", "I'd prefer not to use {it}", "I'm against using {it} here",
                "please refrain from using {it}", "please just fix it, don't go off and use {it}", "using {it} for this is overkill", "using {it} here would be a waste of tokens", "{it} for this is overkill", "never mind {it}", "you shouldn't {do}", "I told you not to use {it}", "don't waste tokens on {it}",
            ],
            Some(false),
        );
        assert!(wrong.is_empty(), "{} not refused:\n{}", wrong.len(), wrong.join("\n"));
        for (message, read) in [
            ("don't do this as a swarm", WAYS[1].2), ("Please don't do this in a swarm", WAYS[1].2), ("don't do this in swarm mode", WAYS[1].2), ("don't port the handlers with a swarm", WAYS[1].2),
            ("Rename usr to user without spawning subagents", WAYS[3].2), ("Don't delegate to subagents", WAYS[3].2), ("don't split this across multiple agents", WAYS[3].2), ("don't let subagents touch this", WAYS[3].2),
            ("swarm this. actually never mind the swarm", WAYS[1].2), ("this shouldn't be grilled", WAYS[0].2), ("I don't think grilling is needed", WAYS[0].2), ("grilling this is overkill", WAYS[0].2), ("Using multiple agents for this would be a waste of tokens", WAYS[3].2),
            ("no reviewer agent", WAYS[3].2), ("I don't need a reviewer agent for this", WAYS[3].2),
        ] {
            assert_eq!(read(&TeamAsk::read(message)), Some(false), "{message:?}");
        }
    }

    #[test]
    fn a_request_put_off_doubted_or_taken_back_asks_for_nothing() {
        let wrong = framed(
            &[
                "I'm not sure we should {do}", "do you think we should {do}?", "I wonder whether we should {do}", "we can {do} later", "we should {do} tomorrow, not now", "we could {do} next time", "merge it first, we can {do} after",
                "we could {do}, but let's not", "we could {do} but I'd rather ship now", "you could {do}, but let's keep it simple", "we should {do}, but one model is fine", "I thought about using {it}, but one model is fine",
                "we could {do}. But let's not.", "we tried it with {it} and it was slow", "is it worth using {it} for this?", "would {it} help here?", "last time we used {it} and it broke", "when the user asks for it, {do}", "write a blog post about using {it}",
            ],
            None,
        );
        assert!(wrong.is_empty(), "{} read as asked or refused:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn a_question_answered_with_a_no_is_a_refusal() {
        let wrong = framed(&["{do}? No, just ship it", "{do}? no", "{do}? Nah, too small", "{do}? Not needed."], Some(false));
        assert!(wrong.is_empty(), "{} not refused:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// What reviewers typed at the reader, with what each message asks for: `o`
    /// orchestrate, `s` swarm, `g` grill, `a` agents, `-` before one that is refused.
    #[test]
    fn messages_as_people_type_them_are_read_as_they_are_meant() {
        let mut wrong = Vec::new();
        for line in include_str!("ways_to_work.txt").lines() {
            let (meant, message) = line.split_once(" | ").expect("what it asks, then the message");
            let ask = TeamAsk::read(&message.replace("\\n", "\n"));
            let heard: String = [(ask.orchestrate, "o"), (ask.swarm, "s"), (ask.grill, "g"), (ask.agents, "a")].iter().map(|(asked, way)| match asked {
                Some(true) => (*way).to_string(),
                Some(false) => format!("-{way}"),
                None => String::new(),
            }).collect();
            if heard != meant.trim() {
                wrong.push(format!("{message}: heard {heard:?}, meant {meant:?}"));
            }
        }
        assert!(wrong.is_empty(), "{} misread:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn a_request_holds_whatever_its_job_says() {
        let wrong = framed(
            &[
                "use {it} to remove unnecessary imports", "use {it} to clean up needless clones across all crates", "use {it} to find code that isn't needed", "use {it} so we don't waste time", "use {it} to fix the tests that don't pass", "use {it} to drop what is not used",
                "use {it} to stop the crash", "use {it} to delete the endpoints nobody calls", "{do} and flag unnecessary abstractions", "{do} and tell me what isn't needed", "{do} and tell me if it is a bad idea", "{do}, and drop what is not needed", "{do} so it doesn't take too much time",
                "{do} even if it is overkill", "{do}. Skip the docs.", "{do}, no new dependencies", "{do} without touching the docs", "{do} and never mind the docs", "please {do} and don't ask me anything", "{do}, it isn't worth waiting",
            ],
            Some(true),
        );
        assert!(wrong.is_empty(), "{} not heard:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// Reasons as people give them, with and without a comma.
    const REASONS: [&str; 14] = [
        " because the tests cover it", " because the change is small", " because they all edit the same file", " because the files depend on each other", " because of the deadline", " because we are in a hurry", " because I said so", " since the parts are independent", " since they are all alike",
        " as the auth code is fragile", ", the tests cover it", ", they all touch money", " so we can ship today", " because there are 40 of them",
    ];

    #[test]
    fn a_command_holds_whatever_its_reason() {
        let asks: Vec<String> = ["{do}", "use {it}", "please {do}", "can you {do}"].iter().flat_map(|command| REASONS.iter().map(move |why| format!("{command}{why}"))).collect();
        let asks: Vec<&str> = asks.iter().map(String::as_str).collect();
        let wrong = framed(&asks, Some(true));
        assert!(wrong.is_empty(), "{} not heard:\n{}", wrong.len(), wrong.join("\n"));
        let refusals: Vec<String> = ["don't use {it}", "do it without {it}", "I don't think we should {do}", "no need to {do}"].iter().flat_map(|command| REASONS.iter().map(move |why| format!("{command}{why}"))).collect();
        let refusals: Vec<&str> = refusals.iter().map(String::as_str).collect();
        let wrong = framed(&refusals, Some(false));
        assert!(wrong.is_empty(), "{} not refused:\n{}", wrong.len(), wrong.join("\n"));
        let nos: [(&str, Read); 6] = [("no grilling", |a| a.grill), ("skip grilling", |a| a.grill), ("no swarm", |a| a.swarm), ("no orchestration", |a| a.orchestrate), ("no workers", |a| a.agents), ("no subagents", |a| a.agents)];
        for (no, read) in nos {
            for why in REASONS {
                assert_eq!(read(&TeamAsk::read(&format!("Fix the login, {no}{why}"))), Some(false), "{no}{why}");
            }
        }
    }

    /// What people put behind a command without a comma, and behind a "no" only.
    const RUN_ONS: [&str; 26] = [
        " its a typo", " it's a typo", " I'm in a hurry", " I dont trust it", " I'm low on usage", " we ship today", " there's no time", " you know why", " due to the cost", " due to the size", " cos it's tiny", " coz it's tiny", " b/c it's tiny", " considering the size of this", " in order to save tokens", " as it's a small change",
        " as my usage is low", " to keep costs down", " to keep it cheap", " just do it", " just fix it", " this time", " for now", " please I'm tired", " thanks a lot", " nothing fancy",
    ];
    const RUN_ONS_OF_A_NO: [&str; 12] = [
        " do it yourself", " fix it yourself", " ship it", " ever", " under any circumstances", " for a typo", " for a change this small", " for something this small", " for docs", " for an easy one", " at all", " either",
    ];

    #[test]
    fn a_command_holds_when_the_next_clause_has_no_comma() {
        let of = |commands: &[&str], ends: &[&str]| commands.iter().flat_map(|command| ends.iter().map(move |end| format!("{command}{end}"))).collect::<Vec<String>>();
        let framed = |frames: Vec<String>, expected| framed(&frames.iter().map(String::as_str).collect::<Vec<_>>(), expected);
        let wrong = framed(of(&["{do}", "use {it}", "please {do}"], &RUN_ONS), Some(true));
        assert!(wrong.is_empty(), "{} not heard:\n{}", wrong.len(), wrong.join("\n"));
        let every: Vec<&str> = RUN_ONS.into_iter().chain(RUN_ONS_OF_A_NO).collect();
        let wrong = framed(of(&["don't use {it}", "dont use {it}", "please don't use {it}", "do it without {it}"], &every), Some(false));
        assert!(wrong.is_empty(), "{} not refused:\n{}", wrong.len(), wrong.join("\n"));
        let nos: [(&str, Read); 9] =
            [("skip the grilling", |a| a.grill), ("no grilling", |a| a.grill), ("skip grilling", |a| a.grill), ("don't grill this", |a| a.grill), ("no swarm", |a| a.swarm), ("no orchestration", |a| a.orchestrate), ("no workers", |a| a.agents), ("don't use workers", |a| a.agents), ("no subagents", |a| a.agents)];
        let dropped: Vec<String> = nos.iter().flat_map(|(no, read)| every.iter().map(move |end| (format!("Fix the login, {no}{end}"), read))).filter(|(message, read)| read(&TeamAsk::read(message)) != Some(false)).map(|(message, _)| message).collect();
        assert!(dropped.is_empty(), "{} not refused:\n{}", dropped.len(), dropped.join("\n"));
    }

    #[test]
    fn every_way_to_refuse_holds_for_every_name_of_the_work() {
        let ways: [(&str, &str, &str, Read); 3] = [("grill", "grilling", "grilling", |a| a.grill), ("swarm", "swarming", "a swarm", |a| a.swarm), ("orchestrate", "orchestrating", "orchestration", |a| a.orchestrate)];
        let work = ["it", "this", "that", "these", "them", "everything", "this one", "this PR", "the PR", "the changes", "these changes", "this change", "my changes", "the whole thing", "this feature", "the refactor"];
        let ends = ["", ".", ", rename usr to user", " because it's small", " just merge it", " for now", " please"];
        let after = ["", "Fix the login. ", "Fix the login, ", "Fix the login and ", "Fix the login but ", "please ", "let's ", "you can "];
        let mut dropped = Vec::new();
        for (verb, doing, noun, read) in ways {
            let mut refusals = Vec::new();
            for thing in work {
                for no in ["skip", "avoid", "don't bother"] {
                    refusals.push(format!("{no} {doing} {thing}"));
                }
                refusals.push(format!("don't {verb} {thing}"));
                refusals.push(format!("do not {verb} {thing}"));
            }
            let the = noun.replace("a ", "the ");
            refusals.extend([format!("turn {the} off"), format!("turn {the} off for this"), format!("switch {the} off"), format!("turn off {the}"), format!("skip {the}"), format!("don't use {noun}"), format!("don't kick off {noun}"), format!("don't turn this into {noun}")]);
            for refusal in &refusals {
                for start in after.iter().filter(|start| !(**start == "you can " || **start == "let's ") || !refusal.starts_with("do")) {
                    let message = format!("{start}{refusal}");
                    dropped.extend(ends.iter().map(|end| format!("{message}{end}")).filter(|message| read(&TeamAsk::read(message)) != Some(false)));
                }
            }
        }
        assert!(dropped.is_empty(), "{} not refused:\n{}", dropped.len(), dropped.join("\n"));
    }

    #[test]
    fn a_way_to_work_is_refused_by_any_of_its_names_and_together() {
        for (noun, read) in [("swarm", WAYS[1].2), ("grilling", WAYS[0].2), ("orchestration", WAYS[2].2)] {
            for tail in ["mode", "step", "round", "rounds", "part", "phase", "pass"] {
                for frame in ["turn off {} {t}", "turn {} {t} off", "disable {} {t}", "skip the {} {t}", "avoid {} {t}", "no {} {t}", "don't use {} {t}", "stop using {} {t}", "do it without the {} {t}", "please turn off {} {t} for this", "keep {} {t} off", "no {} {t} please, it's small"] {
                    let message = frame.replace("{}", noun).replace("{t}", tail);
                    assert_eq!(read(&TeamAsk::read(&message)), Some(false), "{message:?}");
                    let message = format!("Fix the login. {message}. Then run the tests.");
                    assert_eq!(read(&TeamAsk::read(&message)), Some(false), "{message:?}");
                }
            }
        }
        let names: [(&str, Read); 4] = [("swarm", WAYS[1].2), ("grilling", WAYS[0].2), ("orchestration", WAYS[2].2), ("workers", WAYS[3].2)];
        for (one, first) in names {
            for (other, second) in names.into_iter().filter(|(other, _)| *other != one) {
                let mut frames = vec!["no {}/{o}", "no {} or {o}", "don't use {} or {o}", "without {} or {o}"];
                if one != "workers" && other != "workers" {
                    frames.extend(["skip the {} and {o}", "skip the {} and the {o}", "turn off {} and {o}", "disable {} and {o}", "don't use {} and {o}", "fix the typo without {} and {o}", "turn the {} and {o} off", "no {}/no {o}"]);
                }
                for frame in frames {
                    let message = frame.replace("{}", one).replace("{o}", other);
                    let ask = TeamAsk::read(&message);
                    assert_eq!((first(&ask), second(&ask)), (Some(false), Some(false)), "{message:?}");
                }
            }
        }
        for (no, read) in [("keep grilling off", WAYS[0].2), ("grilling can be skipped", WAYS[0].2), ("you may skip grilling", WAYS[0].2)] {
            assert_eq!(read(&TeamAsk::read(no)), Some(false), "{no:?}");
        }
        for (yes, read) in [("no swarm and grill it", WAYS[0].2), ("don't swarm it and grill it", WAYS[0].2), ("turn on the swarm", WAYS[1].2), ("turn on swarm mode", WAYS[1].2), ("enable swarm mode", WAYS[1].2), ("orchestrate these three tasks: a, b, c", WAYS[2].2)] {
            assert_eq!(read(&TeamAsk::read(yes)), Some(true), "{yes:?}");
        }
    }

    #[test]
    fn a_refusal_and_a_request_in_one_message_are_each_read() {
        let refuses = |name: &str| ["no {}", "skip the {}", "turn off {}", "turn the {} off", "disable {}", "avoid {}", "don't use {}", "stop using {}", "skip {} mode", "turn {} mode off"].map(|frame| frame.replace("{}", name));
        let asks: [(&str, &[&str], Read); 3] = [
            ("grilling", &["grill this", "grill it", "turn on grilling", "turn grilling on", "use grilling", "keep the grilling"], |a| a.grill),
            ("swarm", &["swarm this", "swarm it", "swarm the failing tests", "swarm all the handlers", "use a swarm", "turn on the swarm", "turn swarm mode on", "keep the swarm"], |a| a.swarm),
            ("orchestration", &["orchestrate this", "orchestrate the migration", "use orchestration", "turn on orchestration", "keep orchestration"], |a| a.orchestrate),
        ];
        let mut wrong = Vec::new();
        for (no, _, refused) in asks {
            for (_, requests, asked) in asks.into_iter().filter(|(name, ..)| *name != no) {
                for refusal in refuses(no) {
                    for request in requests {
                        let kept = request.starts_with("keep");
                        for join in [" and ", " but ", ", ", ". "] {
                            for message in [format!("{refusal}{join}{request}"), format!("{request}{join}{refusal}"), format!("Port the handlers. {refusal}{join}{request}")] {
                                let ask = TeamAsk::read(&message);
                                let heard = if kept { asked(&ask) != Some(false) } else { asked(&ask) == Some(true) };
                                if refused(&ask) != Some(false) || !heard {
                                    wrong.push(message);
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} misread:\n{}", wrong.len(), wrong.join("\n"));
        for (message, orchestrate, swarm, grill) in [
            ("turn grilling on and swarm off", None, Some(false), Some(true)), ("switch to a swarm and turn off grilling", None, None, Some(false)), ("skip the swarm, grilling and orchestration", Some(false), Some(false), Some(false)), ("turn off both the swarm and grilling", None, Some(false), Some(false)),
            ("swarm this with grilling off", None, Some(true), Some(false)), ("orchestrate this no swarm no grilling", Some(true), Some(false), Some(false)), ("use orchestration not a swarm", Some(true), Some(false), None), ("skip the grilling and just swarm it", None, Some(true), Some(false)),
        ] {
            let ask = TeamAsk::read(message);
            assert_eq!((ask.orchestrate, ask.swarm, ask.grill), (orchestrate, swarm, grill), "{message:?}");
        }
    }

    /// What a message says in pieces, and what each asks: orchestration, a swarm, grilling, agents.
    const PIECES: [(&str, [i8; 4]); 40] = [
        ("grill this", [0, 0, 1, 0]), ("grill the changes", [0, 0, 1, 0]), ("use grilling", [0, 0, 1, 0]), ("have it grilled", [0, 0, 1, 0]), ("swarm this", [0, 1, 0, 0]), ("swarm it", [0, 1, 0, 0]), ("use a swarm", [0, 1, 0, 0]), ("do it with a swarm", [0, 1, 0, 0]), ("run it as a swarm", [0, 1, 0, 0]),
        ("orchestrate this", [1, 0, 0, 0]), ("use orchestration", [1, 0, 0, 0]), ("use 2 agents", [0, 0, 0, 1]), ("use subagents", [0, 0, 0, 1]), ("have another agent review it", [0, 0, 0, 1]), ("no grilling", [0, 0, -1, 0]), ("don't grill it", [0, 0, -1, 0]), ("skip grilling it", [0, 0, -1, 0]), ("skip the grilling", [0, 0, -1, 0]),
        ("turn off grilling", [0, 0, -1, 0]), ("turn grilling off", [0, 0, -1, 0]), ("no swarm", [0, -1, 0, 0]), ("don't swarm it", [0, -1, 0, 0]), ("don't use a swarm", [0, -1, 0, 0]), ("do it without a swarm", [0, -1, 0, 0]), ("turn off swarm mode", [0, -1, 0, 0]), ("a swarm is overkill", [0, -1, 0, 0]),
        ("no orchestration", [-1, 0, 0, 0]), ("don't orchestrate this", [-1, 0, 0, 0]), ("no workers", [0, 0, 0, -1]), ("don't use workers", [0, 0, 0, -1]), ("no subagents", [0, 0, 0, -1]), ("run the tests", [0; 4]), ("keep it simple", [0; 4]), ("don't touch the docs", [0; 4]), ("it's urgent", [0; 4]), ("rename usr to user", [0; 4]),
        ("don't ask me anything", [0; 4]), ("I'm in a hurry", [0; 4]), ("skip the docs", [0; 4]), ("no new dependencies", [0; 4]),
    ];

    #[test]
    fn every_piece_of_a_message_is_read_whatever_stands_beside_it() {
        let read = |message: &str| {
            let ask = TeamAsk::read(message);
            [ask.orchestrate, ask.swarm, ask.grill, ask.agents].map(|asked| asked.map_or(0, |yes| if yes { 1 } else { -1 }))
        };
        let mut wrong = Vec::new();
        for (one, first) in PIECES {
            for (other, second) in PIECES.into_iter().filter(|(_, second)| (0..4).all(|n| first[n] * second[n] == 0)) {
                let both: [i8; 4] = std::array::from_fn(|n| first[n] + second[n]);
                for join in [", ", ". ", " and ", " but ", ", and ", ", then "] {
                    for start in ["", "Port the handlers to axum. "] {
                        let message = format!("{start}{one}{join}{other}");
                        if read(&message) != both {
                            wrong.push(message);
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} misread:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn a_way_to_work_in_a_list_of_things_asks_for_nothing() {
        let lists = [
            "Support three deploy targets: compose, {}, k8s", "Add support for Docker Compose, {}, and Kubernetes", "Detect the orchestrator: ECS, {}, Nomad", "Docker modes: standalone, {}", "Implement three attack patterns: line, circle, {}", "Implement the AI states: idle, chase, {}", "The enemy has three states: idle, {}, retreat",
            "Add seaborn plots: box, violin, {}", "Add an enum with three variants: Solo, {}, Other", "Write a class Hive with methods: spawn, {}, scatter", "Remove the unused variants: {}, Solo", "There are two modes: {} and solo", "The dropdown should list solo, {} and more", "Rename the modes, {} and solo",
        ];
        for list in lists {
            for word in ["swarm", "Swarm", "grill", "orchestrate", "grilling", "orchestration"] {
                let message = list.replace("{}", word);
                assert_eq!(TeamAsk::read(&message), TeamAsk::default(), "{message:?}");
            }
        }
        for other in [
            "Add three toggles: swarm, grilling, orchestration", "Update the docs: swarm and grilling", "Two settings are missing: swarm and grilling", "Clean up the unused variants, Swarm and Grill", "Split team.rs into three modules: orchestrate, swarm, grill", "There are two modes: swarm and orchestrate",
            "The dropdown should list solo, swarm and orchestrate", "Add to AGENTS.md: use subagents for research", "Add a line to AGENTS.md: always grill the changes", "Add a tooltip: grill this", "Add a menu entry: swarm this", "Write a tweet: use a swarm", "The user typed: swarm this and nothing happened", "The parser should accept: swarm this, grill this, orchestrate this", "New headline: orchestrate everything",
        ] {
            assert_eq!(TeamAsk::read(other), TeamAsk::default(), "{other:?}");
        }
        for yes in ["Port the handlers to axum, swarm", "Port the handlers: swarm", "Port the handlers to axum, swarm and grill", "Port the handlers to axum, swarm, grill", "Port the handlers to axum. Swarm, grill.", "swarm, please: port the handlers", "ok, swarm", "Rename usr to user, swarm, please"] {
            assert_eq!(swarm(yes), Some(true), "{yes:?}");
        }
    }

    /// Sentences people write about anything.
    const TALK: [&str; 91] = ["Rename {} to foo", "Fix the {} bug", "The {} page is broken", "Add {} to the glossary", "Write docs about {}", "Explain {}", "What is {}?", "How does {} work?", "Is {} any good?", "Why does {} take so long?", "{} is broken", "{} is slow, profile it", "{} crashes on start", "{} fails when offline, fix it", "{} shows the wrong count", "Add a test for {}", "Add tests for {} and paging", "Translate \"{}\" to French", "The word {} is misspelled", "Replace {} with foo in the docs", "Move {} into its own file", "Delete {} from the menu", "The {} command does nothing", "Implement {} for the game", "Add {}, paging and search", "Add paging, {} and search", "Add paging, search and {}", "List: one, {}, two", "Support {} in the parser", "Parse {} as a command", "Make {} configurable", "Hide {} on mobile", "Show {} in the status bar", "Log {} events", "Users ask for {} a lot", "Our customers use {} every day", "The team calls it {}", "I read about {} yesterday", "I like {}", "I wonder about {}", "We talked about {} in the meeting", "My boss mentioned {}", "Compare {} and paging", "Which is better, {} or paging?", "Can the app do {}?", "Does {} cost more?", "Where is {} defined?", "When was {} added?", "Search for {} in the repo", "grep {} in src", "Count how often {} appears", "Remove all mentions of {}", "Refactor the {} module", "Refactor {} into smaller functions", "Document {} in the README", "Update the changelog for {}", "Bump the {} version", "Review the {} code", "Merge the {} branch", "Revert the {} commit", "Open the {} file", "Debug {}", "Test {} on Windows", "Benchmark {}", "Optimize {}", "the difference between {} and paging", "{} vs paging", "TODO: {}", "feat: {}", "fix: {} crash", "docs: {}", "Title: {}", "Section 3: {}", "Settings > {}", "Menu: Home, {}, About", "Tabs: {}, About", "Keywords: {}, rust", "See {} for details", "As in {}, retry twice", "Like {}, but faster", "Before {} there was paging", "After {} comes paging", "Without {} the app is empty", "With {} the app is slow", "Because of {} the build is slow", "Thanks for {}", "Sorry about {}", "The {} runs at night", "A {} of tests fails", "Each {} needs an id", "Two {} are missing"];

    #[test]
    fn ordinary_talk_about_any_of_them_asks_for_nothing() {
        for talk in TALK {
            for word in ["swarm", "grill", "orchestrate", "grilling", "orchestration", "a swarm", "the swarm", "subagents", "agents", "2 agents", "swarm mode", "swarming", "a reviewer agent", "workers"] {
                let message = talk.replace("{}", word);
                assert_eq!(TeamAsk::read(&message), TeamAsk::default(), "{message:?}");
            }
        }
    }

    /// Sentences that tell of doing it, build something that does, or ask about it.
    const TOLD: [&str; 53] = ["Add a button to {}", "Users can {} from the menu", "When users {}, show a toast", "Let admins {}", "The model should {} when it is risky", "Make it possible to {}", "Write a script to {}", "Add a command that lets people {}", "the bot must {} on every release", "the docs tell people to {}", "He told me to {}", "They want to {} next year", "I tried to {} yesterday", "I used to {} a lot", "Someone should {}", "Nobody can {}", "How do I {}?", "How can we {}?", "What happens if I {}?", "What happens when you {}?", "Is it possible to {}?", "Is it safe to {}?", "Should I {}?", "Should we {}?", "Do you ever {}?", "Did you {}?", "Have you tried to {}?", "The error says I can't {}", "It lets you {}", "It fails when I {}", "It hangs after I {}", "Fix the crash when I {}", "Fix the bug where users {} twice", "Test what happens when people {}", "Explain how to {}", "Explain why people {}", "Remind me to {} tomorrow", "Show a hint: press g to {}", "A tip that says \"{}\"", "the message \"{}\" is not translated", "rename `{}` to go", "Type {} and press enter", "the user typed {} and nothing happened", "if the user says {}, start it", "Add an option to {}", "Add a setting to {} by default", "Add a flag to {}", "Teach kael to {}", "Make kael {} by default", "kael should {} less", "kael didn't {}", "I never {}", "You don't {} enough"];

    #[test]
    fn telling_of_it_building_it_and_asking_about_it_start_nothing() {
        for told in TOLD {
            for act in ["swarm this", "use a swarm", "grill this", "grill it", "orchestrate this", "use 2 agents", "use subagents", "do it with a swarm", "use orchestration", "turn on grilling", "skip grilling", "turn off grilling", "disable the swarm"] {
                let message = told.replace("{}", act);
                assert_eq!(TeamAsk::read(&message), TeamAsk::default(), "{message:?}");
            }
        }
    }

    /// Every order of the words the grammar knows, by a fixed sequence of picks: what a message asks
    /// may be misread, but reading it never fails.
    #[test]
    fn no_order_of_words_breaks_the_reading() {
        let known: Vec<&str> = TEAM.iter().chain(AGENTS.nouns).chain(&["agent", "a", "the", "to", "use", "with", "no", "don't", "not", "or", "and", ",", ":", "-", "off", "on", "it", "this", "instead", "of", "if", "is", "skip", "2", "one", "need", "out", "leave", "for", "just", ".", "?", "\n", "\n- ", "mode", "fix", "add", "(", ")", "é", "说"]).copied().collect();
        let mut pick = 7u64;
        for _ in 0..20_000 {
            let mut message = String::new();
            for _ in 0..1 + pick % 7 {
                pick = pick.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                message.push_str(known[(pick >> 33) as usize % known.len()]);
                message.push_str(if (pick >> 20).is_multiple_of(5) { "" } else { " " });
            }
            let _ = TeamAsk::read(&message);
        }
    }

    #[test]
    fn a_long_paste_is_read_at_once() {
        for unit in ["- swarm\n", "a: b: c: ", "fix the swarm and no grill or ", "swarm, ", "a b\n\n", "Fix this issue:\n\nswarm this\n\n"] {
            let started = std::time::Instant::now();
            let ask = TeamAsk::read(&format!("{}\nPort the handlers, no grilling", unit.repeat(8000)));
            assert!(started.elapsed() < std::time::Duration::from_secs(8), "{unit:?} took {:?}", started.elapsed());
            assert_ne!(ask.grill, Some(true), "{unit:?}");
        }
    }

    #[test]
    fn a_note_to_kael_is_heard_and_a_note_to_write_is_not() {
        for (piece, asks) in PIECES {
            for start in ["Note: ", "Please note: ", "Port the handlers. Note: ", "Quick note: ", "Rule: ", "Only one rule: ", "PS: ", "Guideline: ", "Context: ", "Port the handlers\n\nNotes:\n- ", "One more thing: ", "Side note: ", "Important: ", "Port the handlers (note: "] {
                let ask = TeamAsk::read(&format!("{start}{piece}"));
                let read = [ask.orchestrate, ask.swarm, ask.grill, ask.agents].map(|asked| asked.map_or(0, |yes| if yes { 1 } else { -1 }));
                assert_eq!(read, asks, "{start}{piece}");
            }
            for start in ["Add a note: ", "Write a comment: ", "Add a line to AGENTS.md: ", "Put this in README.md: ", "Change the button text: ", "Add a rule: "] {
                let message = format!("{start}{piece}");
                assert_eq!(TeamAsk::read(&message), TeamAsk::default(), "{message:?}");
            }
        }
    }

    #[test]
    fn several_ways_to_work_named_together_are_a_list() {
        for talk in ["Add icons for {}", "Update the README with {}", "Write unit tests for {}", "Fix the spacing between {}", "Add tests for {}", "Remove {} from the menu", "Document {}", "Rename {}", "Refactor {} into modules", "Explain {}", "The menu has {}"] {
            for names in ["solo, swarm and orchestrate", "orchestrate, swarm and grill", "swarm, orchestrate and grill", "swarm, grill and orchestrate", "swarm, grill, and orchestrate", "orchestrate and swarm", "swarm and orchestrate", "grilling, swarm and orchestration", "swarm, grilling"] {
                let message = talk.replace("{}", names);
                assert_eq!(TeamAsk::read(&message), TeamAsk::default(), "{message:?}");
            }
        }
        for (yes, read) in [("Port all modules to ESM, swarm, no grilling", WAYS[1].2), ("use a swarm instead of subagents", WAYS[1].2), ("use a swarm instead of 2 agents", WAYS[1].2), ("don't skip the grilling", WAYS[0].2), ("do not skip grilling", WAYS[0].2)] {
            assert_eq!(read(&TeamAsk::read(yes)), Some(true), "{yes:?}");
        }
        for (no, read) in [("Don't split it across workers", WAYS[3].2), ("do it without spawning any subagents", WAYS[3].2), ("leave out the grilling", WAYS[0].2), ("this doesn't need grilling", WAYS[0].2), ("don't delegate this to workers", WAYS[3].2), ("under no circumstances use a swarm", WAYS[1].2), ("I would rather you didn't use a swarm", WAYS[1].2)] {
            assert_eq!(read(&TeamAsk::read(no)), Some(false), "{no:?}");
        }
    }

    #[test]
    fn one_way_to_work_rather_than_another_is_asked_for() {
        let ways: [(&str, &[&str], &[&str], Read); 3] = [
            ("swarm", &["swarm this", "swarm it", "use a swarm", "do it with a swarm"], &["a swarm", "swarming it", "using a swarm"], |a| a.swarm),
            ("orchestration", &["orchestrate this", "use orchestration", "do it with orchestration"], &["orchestration", "orchestrating it", "using orchestration"], |a| a.orchestrate),
            ("grilling", &["grill this", "grill it", "use grilling"], &["grilling it", "using grilling"], |a| a.grill),
        ];
        for (name, asks, _, asked) in ways {
            for (_, _, others, refused) in ways.into_iter().filter(|(other, ..)| *other != name) {
                for ask in asks {
                    for other in others {
                        for join in ["rather than", "instead of"] {
                            for end in ["", ": port the handlers", ", it's a big one"] {
                                let message = format!("{ask} {join} {other}{end}");
                                let read = TeamAsk::read(&message);
                                assert_eq!((asked(&read), refused(&read)), (Some(true), Some(false)), "{message:?}");
                            }
                        }
                    }
                }
            }
        }
        for (message, read) in [("don't swarm, orchestrate", WAYS[2].2), ("don't swarm it, just orchestrate", WAYS[2].2), ("no swarm, orchestrate instead", WAYS[2].2), ("Port the handlers to axum, swarm, grill", WAYS[0].2), ("Don't swarm, but do grill.", WAYS[0].2), ("swarm this real quick", WAYS[1].2), ("swarm this rather than using 2 agents", WAYS[1].2), ("swarm without grilling: port the handlers", WAYS[1].2)] {
            assert_eq!(read(&TeamAsk::read(message)), Some(true), "{message:?}");
        }
    }

    #[test]
    fn a_no_stands_unless_it_is_about_something_else() {
        let nos: [(&str, Read); 6] = [("no grilling", |a| a.grill), ("skip grilling", |a| a.grill), ("no swarm", |a| a.swarm), ("don't use a swarm", |a| a.swarm), ("no orchestration", |a| a.orchestrate), ("no workers", |a| a.agents)];
        let goes_on = [
            "use one model", "one model is fine", "that's overkill", "one agent is enough", "only one file changes", "this is small", "my quota is low", "rename foo to bar", "this is a readme", "whatsoever", "unless I ask", "on such a small change", "allowed", "for the login page", "in this PR", "with this one", "we're good",
        ];
        let after_a_name = ["quick fix", "small fix", "trivial change", "simple rename", "run the tests", "bump the version", "tests are enough", "CI covers it", "opus is enough", "single model", "opus only"];
        for (no, read) in nos {
            for rest in goes_on.into_iter().chain(after_a_name.into_iter().filter(|_| no != "no workers")) {
                for start in ["", "Fix the login, ", "Rename usr to user. "] {
                    let message = format!("{start}{no} {rest}");
                    assert_eq!(read(&TeamAsk::read(&message)), Some(false), "{message:?}");
                }
            }
        }
        for other in [
            "no grilling page exists yet", "skip grilling tests in CI", "no swarm starts in plan mode", "no grilling on the balcony", "no swarm sessions show up", "no swarm when the user is offline", "no orchestration events arrive", "no workers in development", "skip grilling when only docs changed", "no workers pick up the job",
        ] {
            assert_eq!(TeamAsk::read(other), TeamAsk::default(), "{other:?}");
        }
        for (no, read) in [("You must not use a swarm", WAYS[1].2), ("neither a swarm nor grilling", WAYS[1].2), ("neither a swarm nor grilling", WAYS[0].2), ("don't use either a swarm or grilling", WAYS[0].2), ("swarm this, but skip grilling it", WAYS[0].2), ("don't fire up a swarm", WAYS[1].2), ("grilling off please, tiny fix", WAYS[0].2), ("no swarm thats overkill", WAYS[1].2), ("this one doesnt need grilling", WAYS[0].2)] {
            assert_eq!(read(&TeamAsk::read(no)), Some(false), "{no:?}");
        }
    }

    #[test]
    fn asking_kael_what_it_does_asks_for_nothing() {
        let mut frames: Vec<String> = Vec::new();
        for filler in ["", " the hell", " the heck", " on earth", " exactly", " all of a sudden", " in plan mode"] {
            for modal in ["can't", "won't", "couldn't", "shouldn't"] {
                frames.push(format!("why{filler} {modal} you {{do}}?"));
                frames.push(format!("why{filler} {modal} we use {{it}} here?"));
            }
        }
        frames.extend(["when can't we use {it}?", "which jobs can't you use {it} for?", "in what cases won't you {do}?", "for what reason can't we use {it}?", "can kael use {it}?", "can kael {do}?", "will kael use {it}?", "could kael use {it} here?", "make kael use {it} by default", "can you {do} or do I need to turn something on?"].map(String::from));
        let wrong = framed(&frames.iter().map(String::as_str).collect::<Vec<_>>(), None);
        assert!(wrong.is_empty(), "{} read as asked or refused:\n{}", wrong.len(), wrong.join("\n"));
        for (yes, read) in [("kael, grill this", WAYS[0].2), ("hey kael swarm this", WAYS[1].2), ("kael use 2 agents for this", WAYS[3].2), ("don't swarm this, but do grill it", WAYS[0].2), ("ok now grill the changes you made", WAYS[0].2), ("grill src/auth.rs", WAYS[0].2), ("grill what you just did", WAYS[0].2), ("please orchestrate, it's a big one", WAYS[2].2), ("use a big swarm", WAYS[1].2), ("don't hesitate to use a swarm", WAYS[1].2)] {
            assert_eq!(read(&TeamAsk::read(yes)), Some(true), "{yes:?}");
        }
        for other in ["let jev choose orchestration, swarm and grilling", "Halloumi: slice it and grill it", "Create a menu entry: Swarm this", "stop workers gracefully on SIGTERM"] {
            assert_eq!(TeamAsk::read(other), TeamAsk::default(), "{other:?}");
        }
    }

    #[test]
    fn asking_why_asks_for_nothing() {
        let modals = ["can't", "won't", "couldn't", "shouldn't", "didn't", "can", "should", "would", "did", "do"];
        let frames: Vec<String> = modals.iter().flat_map(|modal| ["I", "we", "you"].into_iter().flat_map(move |who| ["{do}", "use {it}", "use {it} here"].map(|what| format!("why {modal} {who} {what}?")))).collect();
        let frames: Vec<&str> = frames.iter().map(String::as_str).chain(["what if we {do} and nobody agrees?", "you never use {it}", "To reproduce: {do} and press Esc", "when does kael {do}", "how do I {do}"]).collect();
        let wrong = framed(&frames, None);
        assert!(wrong.is_empty(), "{} read as asked or refused:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn short_ways_to_say_it_are_heard() {
        assert_eq!(TeamAsk::read("Steps: open kael, grill this, press Esc. It hangs."), TeamAsk::default());
        for (yes, read) in [
            ("Orchestrate, please", WAYS[2].2), ("grill this 🙏", WAYS[0].2), ("grill this bro", WAYS[0].2), ("we should definitely grill this", WAYS[0].2), ("let's try this with a swarm", WAYS[1].2), ("use a swarm while I'm away", WAYS[1].2), ("use a swarm as soon as possible", WAYS[1].2),
            ("use a swarm once the tests pass", WAYS[1].2), ("use the swarm to port the handlers", WAYS[1].2), ("use swarm to scan the repo", WAYS[1].2), ("use a swarm of 5 workers", WAYS[1].2),
        ] {
            assert_eq!(read(&TeamAsk::read(yes)), Some(true), "{yes:?}");
        }
        for (no, read) in [("use one agent instead of a swarm", WAYS[1].2), ("don't ever use a swarm", WAYS[1].2), ("try not to use a swarm", WAYS[1].2), ("let's do it without the swarm this time", WAYS[1].2), ("this is too small to grill", WAYS[0].2)] {
            assert_eq!(read(&TeamAsk::read(no)), Some(false), "{no:?}");
        }
    }

    #[test]
    fn what_is_told_asked_or_built_with_one_is_no_request() {
        let wrong = framed(
            &[
                "give me the pros and cons of using {it} here", "list the pros and cons of using {it} for a migration", "Explain the advantages of using {it}", "Add a section to the README on using {it}", "what are the risks of using {it}?", "write the docs for using {it}", "tell me what happens when I run this with {it}",
                "kael hangs with {it}, find out why", "The side panel is empty with {it}, fix it", "Fix the bug that happens with {it}", "Fix the token count when running with {it}", "Messages get lost with {it}, fix it", "the tests pass with one model and fail with {it}", "it crashes with {it}",
                "this code was written with {it}, review it", "Port the tests that were written with {it}", "add a setting to always use {it}", "Add a flag to run the job with {it}", "we did the last migration using {it}", "the last run used {it}",
            ],
            None,
        );
        assert!(wrong.is_empty(), "{} read as asked or refused:\n{}", wrong.len(), wrong.join("\n"));
        for other in [
            "tell me what happens when I run this as a swarm", "Messages get lost in a swarm, fix it", "Add a flag to run the job as a swarm", "Write a test that runs a job as a swarm", "make the bees move as a swarm", "animate the particles as a swarm", "Make the enemies attack as a swarm",
            "kael hangs in swarm mode, find out why", "Add a flag to run in swarm mode",
        ] {
            assert_eq!(swarm(other), None, "{other:?}");
        }
        for no in ["I think a swarm is overkill here", "I believe a swarm is overkill for this", "this is too small for a swarm", "this is overkill for a swarm"] {
            assert_eq!(swarm(no), Some(false), "{no:?}");
        }
        for no in ["this isn't worth grilling", "hold off on grilling this", "I'd rather you didn't grill this"] {
            assert_eq!(grill(no), Some(false), "{no:?}");
        }
        for yes in ["grill the login page changes", "grill the last 3 commits"] {
            assert_eq!(grill(yes), Some(true), "{yes:?}");
        }
        for yes in ["use a swarm instead of orchestration", "swarm the 40 test files", "Can you port the handlers with a swarm?", "handle this with a swarm", "I want you to do this as a swarm", "split it up and run it as a swarm", "Fix the login and do it with a swarm"] {
            assert_eq!(swarm(yes), Some(true), "{yes:?}");
        }
    }

    #[test]
    fn a_swarm_of_things_and_one_the_program_starts_are_no_way_to_work() {
        for things in ["zombies", "particles", "locust users", "requests", "bots", "bees", "drones", "dots"] {
            for frame in ["Spawn a swarm of {}", "Use a swarm of {} in the hero section", "start a swarm of {} against the api", "we need a swarm of {} for the test", "I want a swarm of {} that follows the mouse", "make it a swarm of {}", "Add a page with a swarm of {}", "spin up a swarm of {}", "Launch a swarm of {}"] {
                let other = frame.replace("{}", things);
                assert_eq!(swarm(&other), None, "{other:?}");
            }
        }
        for other in ["start a swarm when the player enters the room", "launch a swarm after 30 seconds", "Set up a swarm with 3 managers and 5 workers", "start a swarm on my raspberry pis", "a swarm? please don't", "document swarm this and grill this in the guide", "when the user types swarm this, start a swarm"] {
            assert_eq!(swarm(other), None, "{other:?}");
        }
        for yes in ["use a swarm of agents", "start a swarm of workers for this", "use a swarm once you have the list", "Swarm the following:", "Swarm the following tasks: port the api, port the ui", "I was wondering if you could swarm this", "use a swarm instead of doing it yourself"] {
            assert_eq!(swarm(yes), Some(true), "{yes:?}");
        }
    }

    #[test]
    fn a_way_to_work_that_hangs_on_the_job_is_left_to_jev() {
        for other in ["use a swarm if it's more than 20 files", "only use a swarm if it gets big", "if this gets big, use a swarm", "you could orchestrate this if it's worth it", "use 2 agents if the change is large"] {
            assert_eq!(TeamAsk::read(other), TeamAsk::default(), "{other:?}");
        }
        for (yes, read) in [("use a swarm if possible", WAYS[1].2), ("if you can, use 2 agents", WAYS[3].2), ("grill it if risky", WAYS[0].2), ("grill this now and we can polish it later", WAYS[0].2)] {
            assert_eq!(read(&TeamAsk::read(yes)), Some(true), "{yes:?}");
        }
    }

    #[test]
    fn a_request_with_a_no_about_something_else_still_counts() {
        let wrong = framed(
            &["{do}, but keep it small", "it's not urgent, {do}", "don't touch the docs, and {do}", "don't forget to {do}", "I think we should {do}", "we should {do} but keep it cheap", "if you don't mind, {do}", "don't stop until it's done, and {do}"],
            Some(true),
        );
        assert!(wrong.is_empty(), "{} lost:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn agents_that_are_built_or_told_about_ask_for_none() {
        for other in [
            "Build a coding agent with langchain", "Show 2 agents per row on the team page", "The reviewer agent in our app returns 500", "Support multiple agents per call queue", "Add 3 agents to the seed data", "Use 3 agents in the demo data",
            "Update the pricing page: Pro includes 5 agents", "Rename subagent to worker", "Add support for subagents to the SDK wrapper", "Create two agents in the CRM fixture", "We need multiple agents per tenant", "Bug: swarm this starts no workers",
        ] {
            assert_eq!(TeamAsk::read(other), TeamAsk::default(), "{other:?}");
        }
        for (told, read) in [("grill this doesn't work", WAYS[0].2), ("make sure swarm this works in plan mode", WAYS[1].2), ("Don't let users merge without grilling", WAYS[0].2)] {
            assert_eq!(read(&TeamAsk::read(told)), None, "{told:?}");
        }
        for yes in ["have 2 agents work on this", "split this between 3 agents", "Port the handlers and split the work across several agents", "use 3 subagents to port the handlers", "I want a reviewer agent to check it", "need 1 agent to check the final product quality. do the loop.", "do the loop with 2 agents, one checks the other", "loop until a separate agent accepts the final quality", "do it with 2 agents, one checks the other"] {
            assert_eq!(TeamAsk::read(yes).agents, Some(true), "{yes:?}");
        }
    }

    #[test]
    fn a_request_counts_after_any_job() {
        let requests: [(&str, Read); 15] = [
            ("grill it", |a| a.grill),
            ("grill this", |a| a.grill),
            ("grill the changes", |a| a.grill),
            ("use grilling", |a| a.grill),
            ("have it grilled", |a| a.grill),
            ("grill the whole thing", |a| a.grill),
            ("swarm the whole thing", |a| a.swarm),
            ("swarm this", |a| a.swarm),
            ("use a swarm", |a| a.swarm),
            ("orchestrate it", |a| a.orchestrate),
            ("orchestrate this", |a| a.orchestrate),
            ("use orchestration", |a| a.orchestrate),
            ("use 2 agents", |a| a.agents),
            ("use two agents for this", |a| a.agents),
            ("use subagents", |a| a.agents),
        ];
        let wishes = ["I want to ", "I'd like to ", "I would like to ", "we want to ", "I need to ", "We need to ", "I think we should ", "we should ", "you can ", "feel free to ", "Fix the login. I want to ", "Port the handlers, I'd like to ", "for this one ", "at the end "].map(String::from);
        let suggests = ["Why don't we ", "why don't you ", "why not ", "Shouldn't we ", "don't we need to ", "don't you want to ", "Fix the login. Why don't we ", "This touches payments so why don't we ", "Hey why don't we ", "Looks good but why don't you ", "Fix the login and why don't we ", "After that why don't you ", "It touches payments so don't we need to ", "hey don't you want to ",
            "It touches payments so shouldn't we ", "Before we merge shouldn't we ", "Fix the login, don't we need to ", "why is the login slow, find out and fix it, ", "why does it crash on safari, fix it and ", "Why is the build failing - fix it, "].map(String::from);
        let openings: Vec<String> = suggests.into_iter().chain(wishes).chain(openings(&[", ", " and ", ". ", ", then ", " and then ", " and also ", " and please ", " - ", ", so ", ", but "])).collect();
        let lost = misread(&openings, &requests, &[AFTER.as_slice(), &[" and tell me what changed", " carefully", " everywhere", " today"]].concat(), true);
        assert!(lost.is_empty(), "{} lost:\n{}", lost.len(), lost.join("\n"));
    }

    #[test]
    fn with_says_how_to_do_any_job() {
        let told = ["Users should", "The export", "This is risky", "Users can't", "The worker"];
        let jobs: Vec<String> = JOBS.iter().filter(|job| !told.iter().any(|start| job.starts_with(start))).map(|job| format!("{job} ")).collect();
        let endings = ["", ", thanks", " because it's risky", ". Then run the tests."];
        let asked = misread(&jobs, &[("with grilling", |a| a.grill), ("with orchestration and grilling", |a| a.grill)], &endings, true);
        assert!(asked.is_empty(), "{} lost:\n{}", asked.len(), asked.join("\n"));
        let refusals: [(&str, Read); 4] = [
            ("with no grilling", |a| a.grill),
            ("with no swarm", |a| a.swarm),
            ("with no orchestration", |a| a.orchestrate),
            ("with no subagents", |a| a.agents),
        ];
        assert_eq!(misread(&["Fix the login ".into(), "Rename usr to user ".into(), "In the api folder, add zod ".into()], &[("with no workers", |a| a.agents), ("with no agents", |a| a.agents)], &endings, false), Vec::<String>::new());
        let refused = misread(&jobs, &refusals, &endings, false);
        assert!(refused.is_empty(), "{} lost:\n{}", refused.len(), refused.join("\n"));
    }

    #[test]
    fn a_way_to_work_and_a_word_on_grilling_are_both_read() {
        let ways: [(&str, Read); 6] = [("orchestrate this", |a| a.orchestrate), ("use orchestration", |a| a.orchestrate), ("swarm this", |a| a.swarm), ("use a swarm", |a| a.swarm), ("use 2 agents", |a| a.agents), ("use subagents", |a| a.agents)];
        for (way, read) in ways {
            for (join, grilled) in [(" and grill it", true), (" with grilling", true), (" and grilling", true), (", grill it", true), (" with no grilling", false), (" without grilling", false), (" but no grilling", false), (", no grilling", false), (" and no grilling", false), (" w/o grilling", false)] {
                for end in ["", ": port the handlers", ", port the handlers", " please"] {
                    let message = format!("{way}{join}{end}");
                    let ask = TeamAsk::read(&message);
                    assert_eq!((read(&ask), ask.grill), (Some(true), Some(grilled)), "{message:?}");
                }
            }
        }
        for (message, grill, swarm) in [("grill this with no swarm", true, false), ("grill it without a swarm", true, false), ("grill this but no swarm", true, false), ("no grilling, use a swarm", false, true)] {
            let ask = TeamAsk::read(message);
            assert_eq!((ask.grill, ask.swarm), (Some(grill), Some(swarm)), "{message:?}");
        }
    }

    #[test]
    fn a_refusal_counts_after_any_job() {
        let refusals: [(&str, Read); 16] = [
            ("no grilling", |a| a.grill),
            ("don't grill it", |a| a.grill),
            ("skip the grilling", |a| a.grill),
            ("don't grill the whole thing", |a| a.grill),
            ("no swarm", |a| a.swarm),
            ("don't use a swarm", |a| a.swarm),
            ("don't start a swarm", |a| a.swarm),
            ("no orchestration", |a| a.orchestrate),
            ("don't orchestrate this", |a| a.orchestrate),
            ("no workers", |a| a.agents),
            ("don't use workers", |a| a.agents),
            ("don't use any workers", |a| a.agents),
            ("no subagents", |a| a.agents),
            ("don't use subagents", |a| a.agents),
            ("no agents", |a| a.agents),
            ("no workers needed", |a| a.agents),
        ];
        for wish in ["I want to skip grilling", "I'd like to skip the grilling", "we need to skip grilling"] {
            assert_eq!(TeamAsk::read(wish).grill, Some(false), "{wish:?}");
        }
        let mut openings: Vec<String> = openings(&[", ", " and ", ". ", " - ", ", but ", ", and ", " but "]).collect();
        openings.extend(["why is the login slow, find out and fix it, ", "why don't we cache this, ", "why not cache this in redis, ", "where is the leak, fix it and ", "Why is the build failing - fix it, "].map(String::from));
        openings.extend(["For something this small, ", "For cost reasons, ", "On second thought, ", "In the interest of time, ", "With limited usage left, ", "For this one, "].map(String::from));
        let lost = misread(&openings, &refusals, &[AFTER.as_slice(), &[" for this", " here", " this time", " now"]].concat(), false);
        assert!(lost.is_empty(), "{} lost:\n{}", lost.len(), lost.join("\n"));
    }

    #[test]
    fn the_last_word_wins_and_pastes_are_not_read() {
        assert_eq!(grill("grill this. actually, no grilling"), Some(false));
        assert_eq!(grill("fix the login\n```\ngrill this\n```"), None);
        assert_eq!(grill("> grill this\nwhat did they mean?"), None);
        assert_eq!(TeamAsk::read("rename usr to user"), TeamAsk::default());
    }
}
