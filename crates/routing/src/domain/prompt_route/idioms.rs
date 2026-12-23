//! The many ways people say the same few things about how to work, put in plain words: "throw a
//! swarm at it" is "use a swarm for it", "just one agent" is "no subagents", "leave the grilling
//! out" is "skip grilling". What reads a sentence then needs to know the plain words only.

use super::team::{names_a_way, LEADS};

/// The noun a way to work is refused by.
fn noun(way: &str) -> Option<&'static str> {
    Some(match way {
        "swarm" | "swarming" => "swarm",
        "grill" | "grilling" | "grilled" => "grilling",
        "orchestrate" | "orchestration" | "orchestrating" => "orchestration",
        "subagents" | "subagent" | "agents" | "sub-agents" | "sub-agent" => "subagents",
        _ => return None,
    })
}

const ARTICLES: [&str; 6] = ["a", "an", "the", "any", "another", "all"];

/// `rest` after an article, when it starts with one.
fn past_article<'a, 'w>(rest: &'a [&'w str]) -> &'a [&'w str] {
    match rest {
        [first, more @ ..] if ARTICLES.contains(first) => more,
        _ => rest,
    }
}

/// Whether nothing, or nothing but courtesies and the work, follows.
fn closes(rest: &[&str]) -> bool {
    match rest {
        [] | [",", ..] => true,
        ["for" | "on" | "with", next, ..] => ["this", "it", "that", "now", "these", "a", "such", "one", "something", "docs"].contains(next),
        [next, ..] => ["please", "pls", "thanks", "this", "it", "that", "here", "though", "today", "because", "but", "and", "is", "needed", "so", "unless", "now", "just", "anymore", "again"].contains(next),
    }
}

/// `words` with each of these sayings in its plain words.
pub(super) fn plainly<'w>(words: &[&'w str]) -> Vec<&'w str> {
    let mut out: Vec<&str> = Vec::with_capacity(words.len() + 4);
    let mut at = 0;
    while at < words.len() {
        let clause = out.iter().rposition(|w| *w == ",").map_or(0, |cut| cut + 1);
        let opens = out[clause..].iter().all(|w| LEADS.contains(w));
        let (taken, plain) = saying(&words[at..], &out, opens).unwrap_or((1, vec![words[at]]));
        out.extend(plain);
        at += taken;
    }
    out
}

/// The saying that `rest` starts with, by how many words it takes, and its plain words. `before`
/// is what was said until then; `opens` when a clause starts here.
fn saying<'w>(rest: &[&'w str], before: &[&'w str], opens: bool) -> Option<(usize, Vec<&'w str>)> {
    let last = before.last().copied().unwrap_or(",");
    let refused = ["don't", "dont", "not", "never", "no"].contains(&last);
    if let ["use" | "just" | "only", many, end @ ..] = rest {
        let agents = before.contains(&"agents") && many.parse::<u8>().is_ok_and(|n| n > 1) && matches!(end, [] | [",", ..] | ["instead", ..]);
        if agents && opens {
            return Some((2, vec!["use", many, "agents"]));
        }
    }
    refusals(rest, last, opens).or_else(|| if opens || refused || last == "to" { requests(rest, opens) } else { None })
}

fn refusals<'w>(rest: &[&'w str], last: &'w str, opens: bool) -> Option<(usize, Vec<&'w str>)> {
    match rest {
        ["leave" | "keep", more @ ..] => {
            let named = past_article(more);
            let way = noun(named.first()?)?;
            (named.get(1) == Some(&"out")).then(|| (rest.len() - named.len() + 2, vec!["skip", way]))
        }
        ["zero" | "sans" | "omit" | "ditch" | "lose" | "forgo" | "enough" | "hold" | "nix" | "minus", more @ ..] if opens || matches!(rest[0], "sans" | "minus" | "zero") => {
            let named = past_article(more);
            let way = noun(named.first()?)?;
            closes(&named[1..]).then(|| (rest.len() - named.len() + 1, vec!["no", way]))
        }
        ["nothing", "to" | "needs", way @ ("grill" | "swarm" | "orchestrate" | "grilling"), ..] => Some((3, vec!["no", noun(way)?])),
        ["i", "didn't" | "never", "ask" | "asked" | "want" | "wanted", more @ ..] | ["who", "asked" | "wants", more @ ..] if opens => {
            let named = past_article(more.strip_prefix(&["for"]).unwrap_or(more));
            let way = noun(named.first()?)?;
            closes(&named[1..]).then(|| (rest.len() - named.len() + 1, vec!["no", way]))
        }
        ["start" | "spawn" | "launch" | "use" | "run" | "have" | "want" | "starting" | "spawning" | "launching" | "using", more @ ..] if ["don't", "dont", "not", "never", "to", "stop", "quit", "no"].contains(&last) => workers(rest, more),
        ["spin" | "kick" | "fire" | "spinning" | "kicking" | "firing", "up" | "off", more @ ..] if ["don't", "dont", "not", "never", "to", "stop", "quit"].contains(&last) => workers(rest, more),
        ["hand", "this" | "it" | "that", "to" | "off", more @ ..] if ["don't", "dont", "not", "never", "to"].contains(&last) => workers(rest, more.strip_prefix(&["to"]).unwrap_or(more)),
        ["no", "agent" | "worker" | "second" | "other", more @ ..] if closes(more) || matches!(more, ["agent" | "worker" | "needed", ..]) => Some((2 + usize::from(!more.is_empty() && !closes(more)), vec!["no", "subagents"])),
        ["doesn't" | "don't" | "dont" | "doesnt", "need" | "require", more @ ..] if !["i", "we", "you", "who", "that", "which", "this", "it", "to", "if", "they"].contains(&last) => {
            let named = past_article(more);
            let way = noun(named.first()?)?;
            let of = if last == "," || opens { vec![",", "no", way] } else { vec![",", "no", way, "for", "the", last] };
            closes(&named[1..]).then(|| (rest.len() - named.len() + 1, of))
        }
        ["too", _, "for" | "to", more @ ..] if opens => {
            let named = past_article(more);
            let way = noun(named.first()?)?;
            Some((rest.len() - named.len() + 1, vec!["no", way]))
        }
        ["stop" | "quit" | "without", "delegating", more @ ..] if closes(more) => Some((2, vec!["no", "subagents"])),
        ["delegate", more @ ..] if closes(more) && !more.contains(&"to") && ["don't", "dont", "not", "to", "never"].contains(&last) => {
            let work = usize::from(more.first().is_some_and(|w| ["this", "it", "that"].contains(w)));
            Some((1 + work, vec!["use", "subagents"]))
        }
        ["no", "grilling" | "grill", "except", "for", ..] => Some((4, vec!["use", "grilling", "for"])),
        ["don't" | "dont" | "never", "grill", "anything", "except" | "but", ..] => Some((4, vec!["grill"])),
        ["don't" | "dont" | "never" | "not", "skip" | "stop" | "drop" | "forget", more @ ..] => {
            let named = past_article(more);
            let way = *named.first()?;
            (noun(way) == Some("grilling")).then(|| (rest.len() - named.len() + 1, vec!["use", "grilling", "for"])).filter(|_| named.get(1).is_some_and(|w| ["it", "this", "that"].contains(w)))
        }
        ["no", "orchestrate" | "grill", more @ ..] if closes(more) || more.first() == Some(&"no") || more.first() == Some(&"or") => Some((2, vec!["no", noun(rest[1])?])),
        ["no", way, "no", more, ..] if names_a_way(way) && noun(more).is_some() => Some((2, if last == "," { vec!["no", way, ","] } else { vec![",", "no", way, ","] })),
        ["i" | "i've", "said" | "told" | "already" | "just" | "asked", more @ ..] if opens && !rest.iter().any(|w| ["but", "anyway", "and", "still", "when", "yet"].contains(w)) => {
            let skip = more.iter().take_while(|w| ["said", "told", "you", "already", "just", "asked"].contains(w)).count();
            more.get(skip).is_some_and(|w| ["don't", "dont", "no", "not", "never"].contains(w)).then(|| (2 + skip, vec![]))
        }
        ["only", verb, more @ ..] if opens && (noun(verb).is_some() || *verb == "use") => {
            let when = more.windows(3).position(|three| matches!(three, ["if" | "when" | "once", "i", "ask" | "tell" | "say" | "want" | "request" | "explicitly"]))?;
            let way = if *verb == "use" { noun(past_article(more).first()?)? } else { noun(verb)? };
            Some((2 + when + 3, vec!["no", way]))
        }
        ["do" | "fix" | "handle" | "make", it @ ("it" | "this" | "that"), "alone", ..] if !["don't", "dont", "not", "never"].contains(&last) => Some((3, vec![rest[0], it, ",", "no", "subagents"])),
        ["instead", "of", more @ ..] if opens => {
            let named = past_article(more);
            let way = noun(named.first()?)?;
            named.get(1).is_some_and(|w| ["use", "do", "just", "run", "start", "have"].contains(w)).then(|| (rest.len() - named.len() + 1, vec!["no", way, ","]))
        }
        _ => one_agent(rest, opens),
    }
}

/// "Don't start any workers for this", "no need to spawn an agent": a refusal of helpers, where
/// "don't start workers for paused queues" is about the program.
fn workers<'w>(rest: &[&'w str], more: &[&'w str]) -> Option<(usize, Vec<&'w str>)> {
    let named = past_article(more);
    let helper = named.first().is_some_and(|w| ["agent", "agents", "worker", "workers", "subagent", "subagents"].contains(w));
    if !helper || matches!(named, ["workers"] | ["workers", ",", ..]) {
        return None;
    }
    let of_this = match &named[1..] {
        ["for" | "on", next, ..] => ["this", "it", "that", "these", "such", "docs"].contains(next) || (["a", "something"].contains(next) && named.iter().any(|w| ["fix", "small", "change", "typo", "one-line", "tiny", "simple"].contains(w))),
        rest => closes(rest) && !matches!(rest, ["because", "they", ..]),
    };
    of_this.then(|| (rest.len() - named.len() + 1, vec!["use", "subagents"]))
}

/// "Just one agent", "use a single agent for this", "one agent is enough": no others.
fn one_agent<'w>(rest: &[&'w str], opens: bool) -> Option<(usize, Vec<&'w str>)> {
    if !opens && !matches!(rest, ["with" | "in" | "using" | "as" | "to", ..]) {
        return None;
    }
    let lead = rest.iter().take_while(|w| ["use", "just", "only", "with", "a", "need", "it's", "keep", "it", "to", "stick", "in", "using", "max", "i", "prefer", "want", "do", "this", "maximum", "as", "at", "most", "i'd", "like", "can", "you"].contains(w)).count();
    let more = &rest[lead..];
    let counted = more.iter().take_while(|w| ["one", "1", "single", "lone"].contains(w)).count();
    let after = more.get(counted..)?;
    let agent = usize::from(after.first().is_some_and(|w| ["agent", "worker", "subagent"].contains(w)));
    let after = &after[agent..];
    let enough = match after {
        [] | [",", ..] => 0,
        ["is" | "will", "enough" | "fine" | "plenty" | "do" | "ok", ..] | ["for", "this" | "it" | "that", ..] | ["on", "this" | "it", ..] => 2,
        ["please" | "only" | "here" | "thanks", ..] => 1,
        _ => return None,
    };
    let alone = agent == 1 || (rest[..lead].iter().any(|w| ["just", "only"].contains(w)) && enough == 0) || (enough == 2 && after[0] == "is");
    let of_agents = after.get(enough).is_none_or(|w| [",", "please", "thanks", "for", "and"].contains(w));
    (counted > 0 && alone && of_agents).then(|| (lead + counted + agent + enough, vec!["no", "subagents"]))
}

fn requests<'w>(rest: &[&'w str], opens: bool) -> Option<(usize, Vec<&'w str>)> {
    match rest {
        ["use" | "with" | "in" | "enable", way @ ("orchestrate" | "grill"), "mode", ..] => Some((3, vec!["use", noun(way)?])),
        ["go", "full", way @ ("swarm" | "orchestration"), ..] if opens => Some((3, vec!["use", way])),
        ["this" | "it", "needs", "a", "swarm", more @ ..] if opens && closes(more) => Some((4, vec!["use", "a", "swarm"])),
        ["release" | "unleash", "the" | "a", "swarm", more @ ..] if opens && closes(more) => Some((3, vec!["use", "a", "swarm"])),
        ["throw" | "put" | "unleash" | "set" | "send" | "get" | "sic", "a" | "the" | "another", "swarm", "at" | "on" | "loose" | "to", more @ ..] if !more.is_empty() => {
            let to = if rest[3] == "to" { "to" } else { "for" };
            Some((if rest[3] == "loose" && more[0] == "on" { 5 } else { 4 }, vec!["use", "a", "swarm", to]))
        }
        ["let" | "have", "the" | "a", "swarm", "handle" | "take" | "do" | "deal" | "tackle" | "work", ..] => Some((3, vec!["use", "a", "swarm", "to"])),
        ["this" | "that" | "it", "is", "a", more @ ..] | ["this's" | "it's" | "that's" | "sounds" | "looks", "like" | "a", more @ ..] => job_for(rest, more, "use"),
        ["this" | "that" | "it", "isn't", "a", more @ ..] | ["not", "a", more @ ..] => job_for(rest, more, "no"),
        ["go", way @ ("swarm" | "orchestrate"), ..] if opens => Some((2, vec![way])),
        ["go", "grill", ..] if opens => Some((2, vec!["grill"])),
        ["swarm", "on", next, ..] if opens && ["these", "this", "the", "all", "it", "them", "those"].contains(next) => Some((2, vec!["swarm"])),
        ["grill", "when" | "once" | "before" | "after" | "afterwards" | "afterward" | "first" | "at" | "hard" | "good", ..] if opens => Some((1, vec!["grill", "it"])),
        ["needs" | "need" | "requires", "grilling" | "a", more @ ..] if opens && rest.contains(&"grilling") && more.len() < 3 => Some((rest.len(), vec!["grill", "it"])),
        ["must" | "should" | "to", "be", "grilled", ..] if opens => Some((3, vec!["grill", "it"])),
        ["grilling", "please" | "pls" | "too" | "on" | "afterwards" | "after", ..] if opens => Some((2, vec!["use", "grilling"])),
        _ => None,
    }
}

/// "This is a job for a swarm": `more` from the job on.
fn job_for<'w>(rest: &[&'w str], more: &[&'w str], said: &'static str) -> Option<(usize, Vec<&'w str>)> {
    let more = if more.first() == Some(&"a") { &more[1..] } else { more };
    let job = more.iter().take(3).position(|w| ["job", "task", "case", "one"].contains(w))?;
    let named = past_article(more.get(job + 1..)?.strip_prefix(&["for"])?);
    let way = noun(named.first()?)?;
    let plain = if said == "no" { vec!["no", way] } else if way == "swarm" { vec!["use", "a", "swarm"] } else { vec!["use", way] };
    closes(&named[1..]).then(|| (rest.len() - named.len() + 1, plain))
}
