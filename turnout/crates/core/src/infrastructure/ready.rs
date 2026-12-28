//! Which AIs can take a turn now, and in the window's words why the others can't.

use kael_embed as engine;

use crate::application::Provider;
use crate::domain::session::Pick;
use crate::domain::transcript::{join_and, Switch, TurnEnd};
use crate::infrastructure::engine::{now_ms, provider_name};

/// Every AI, as the engine itself would use it now.
pub(super) fn providers(eng: &engine::Engine) -> Vec<Provider> {
    let now = now_ms();
    engine::provider_readiness(eng)
        .into_iter()
        .map(|r| {
            let left = eng.runtime.cooldown_left(r.provider, now);
            // Signed in and installed isn't all: it may be turned off, or have failed since.
            let why_not = match left {
                Some(_) => eng.runtime.exclusion(r.provider, now),
                None => eng.runtime.pin_exclusion(r.provider, now),
            };
            let off = eng.runtime.switched_off(r.provider);
            let p = provider(r, left, why_not, now);
            let detail = if off { "turned off".to_owned() } else { p.detail };
            Provider { off, detail, ..p }
        })
        .collect()
}

/// Whether the program that `r` is about isn't on this computer.
fn is_missing(r: &engine::ProviderReadiness) -> bool {
    !r.ready && ["PATH", "no installed"].iter().any(|word| r.detail.contains(word))
}

/// Whether none of the AIs that read the settings of `program` is on this computer, as far as `eng`
/// knows by now.
pub(super) fn nobody_reads(eng: &engine::Engine, program: engine::workspace::McpProvider) -> bool {
    let readers = engine::workspace::mcp_readers(program);
    let known: Vec<_> = engine::provider_readiness(eng).into_iter().filter(|r| readers.contains(&r.provider)).collect();
    !known.is_empty() && known.iter().all(is_missing)
}

/// How long after the very moment an AI hit its limit the engine tries it again, when the AI didn't
/// say when that is over. What one does say is mostly in whole seconds, or further off.
const GUESS_MS: u64 = 60 * 60 * 1000;

/// One AI, whose usage limit is over in `left_ms`, if it is past one, and that the engine leaves
/// out for `why_not`.
fn provider(r: engine::ProviderReadiness, left_ms: Option<u64>, why_not: Option<String>, now_ms: u64) -> Provider {
    let id = r.provider.to_string();
    // One that isn't there at all has nothing to sign in to yet.
    let missing = is_missing(&r);
    let sign_in = engine::login_command(r.provider).filter(|_| !r.ready && !missing);
    let why_not = why_not.filter(|_| r.ready).map(|why| reason(&why));
    let back_ms = left_ms.map(|left| now_ms.saturating_add(left));
    let guess = back_ms.is_some_and(|back| back % 1000 != 0) && left_ms.is_some_and(|left| left <= GUESS_MS);
    Provider {
        name: provider_name(&id),
        ready: r.ready && why_not.is_none(),
        detail: match missing {
            // Some work by way of Claude Code, and are never installed themselves.
            true if r.detail.starts_with("needs ") => "needs Claude Code installed on this computer".to_owned(),
            true => "not installed on this computer".to_owned(),
            false => why_not.or(r.plan).unwrap_or(r.detail),
        },
        guess,
        set_up: r.ready,
        back_ms,
        id,
        off: false,
        sign_in,
    }
}

/// The engine's reason to leave an AI out, short and without its own terms.
fn reason(why: &str) -> String {
    if why.starts_with("you turned it off") {
        return "turned off".to_owned();
    }
    if why.starts_with("paused after repeated errors") || why.starts_with("being tried") {
        return "failed several times, so Kael waits a while before the next try".to_owned();
    }
    if why.starts_with("transient network error") {
        return "couldn't be reached, so Kael waits a moment before the next try".to_owned();
    }
    if why.starts_with("below the ") {
        return "not ready to take a turn yet".to_owned();
    }
    // "held at the entitled rung: what it is (until ...). What to do"
    let held = why.strip_prefix("held at the ").and_then(|rest| rest.split_once(" rung: "));
    match held {
        Some((_, rest)) => in_the_window(rest.split(" (until ").next().unwrap_or(rest)),
        None => in_the_window(why),
    }
}

/// The terminal's commands an engine's message may name, which the window doesn't have.
const COMMANDS: [&str; 5] = ["/providers", "/model", "/failover", "/settings", "/privacy"];

/// The engine's `message` without the terminal's commands: each goes with the clause it is in.
pub(super) fn in_the_window(message: &str) -> String {
    // "pinned provider claude cannot be used: why"
    let picked = message.strip_prefix("pinned provider ").and_then(|rest| rest.split_once(" cannot be used: "));
    let message = &picked.map_or_else(
        || message.to_owned(),
        |(id, why)| format!("You picked {}, which can't take turns now: {why}", provider_name(id)),
    );
    let mut said = message
        .replace(
            " A /model pin is never swapped for another model: use /model auto, or /providers to see what is available.",
            " You picked this model, so no other one was tried.",
        )
        .replace(", the /failover max-attempts cap", "")
        .replace(" or see /providers", "");
    if let Some(at) = said.find(" /providers shows what can run") {
        said.truncate(at);
    }
    while let Some(at) = command_in(&said) {
        let clause = ["; ", ". ", " (", ", ", ": "].iter().filter_map(|sep| Some((said[..at].rfind(sep)?, *sep)));
        let (from, sep) = clause.max().unwrap_or((0, ""));
        let to = at + clause_end(&said[at..], sep == " (");
        if from == 0 && to == said.len() {
            // Better one that isn't here than no reason at all.
            break;
        }
        said.replace_range(from..to, "");
    }
    if let Some((from, to)) = limit_end(&said) {
        said.replace_range(from..to, "");
    }
    said
}

/// What the engine says in a running turn that only helps in the terminal, and what helps here.
const HERE: [(&str, &str); 7] = [
    (" /thinking off stops asking.", " To stop asking, turn off \u{201c}Show the model's reasoning\u{201d} in the \u{2026} menu."),
    ("; review with /hooks and run /hooks trust again", ". In the terminal, `/hooks` shows them, and `/hooks trust` says yes to them again"),
    (" (/settings grilling)", ""),
    (", /providers shows why", ""),
    (", then /providers refresh", ""),
    (". Then run /providers refresh", ""),
    (", /providers refresh tries it now", ""),
];

/// `note`, which the engine writes for the terminal, as it is of use here. It can name a command of
/// the AI's, so only the engine's own words are touched.
pub(super) fn said_here(note: &str) -> String {
    HERE.iter().fold(note.to_owned(), |note, (there, here)| note.replace(there, here))
}

/// How far the clause at the start of `rest` goes: to the end of its sentence, to the next one
/// after a semicolon, or to the bracket that closes it, with it when the clause is all that is
/// `bracketed`. A dot in a name, as in gpt-6.1, ends nothing.
fn clause_end(rest: &str, bracketed: bool) -> usize {
    let mut open = 0;
    for (i, c) in rest.char_indices() {
        let next = rest[i + c.len_utf8()..].chars().next();
        match c {
            '(' => open += 1,
            ')' if open > 0 => open -= 1,
            ')' => return if bracketed { i + 1 } else { i },
            ';' if open == 0 && !bracketed => return i,
            '.' if open == 0 && !bracketed && next.is_none_or(char::is_whitespace) => return i,
            _ => {}
        }
    }
    rest.len()
}

/// Where `said` has the end of a limit the way Claude Code writes it, "limit reached|1798095514",
/// with the mark before it.
fn limit_end(said: &str) -> Option<(usize, usize)> {
    /// The digits of a time in seconds, from 2001 to 2286.
    const DIGITS: usize = 10;
    said.match_indices('|').find_map(|(at, mark)| {
        let digits = said[at + mark.len()..].bytes().take_while(u8::is_ascii_digit).count();
        (digits == DIGITS).then_some((at, at + mark.len() + digits))
    })
}

/// The usage limit that `said`, a CLI's own words for why a turn failed, tells of: when it is
/// over, in seconds since the epoch, if they have that. `None` when they are about something else.
pub(super) fn limit_said(said: &str) -> Option<Option<String>> {
    const LIMITS: [&str; 3] = ["usage limit", "hour limit", "weekly limit"];
    let end = limit_end(said).map(|(from, to)| said[from + 1..to].to_owned());
    let words = said.to_ascii_lowercase();
    (end.is_some() || LIMITS.iter().any(|limit| words.contains(limit))).then_some(end)
}

/// `said`, "2h15m" or "52h58m49s", as the time that is after `now_ms`, in seconds since the
/// epoch; as it is when it says something else.
pub(super) fn end_after(said: &str, now_ms: u64) -> String {
    let mut rest = said.strip_prefix("in ").unwrap_or(said).trim();
    let mut secs: u64 = 0;
    while !rest.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (n, after) = rest.split_at(digits);
        let word = after.trim_start();
        let letters = word.bytes().take_while(u8::is_ascii_alphabetic).count();
        let unit = match word[..letters].chars().next() {
            Some('d') => 86_400,
            Some('h') => 3_600,
            Some('m') => 60,
            Some('s') => 1,
            _ => return said.to_owned(),
        };
        let Ok(n) = n.parse::<u64>() else { return said.to_owned() };
        secs = secs.saturating_add(n.saturating_mul(unit));
        rest = word[letters..].trim_start_matches([',', ' ']);
    }
    if secs == 0 { said.to_owned() } else { (now_ms / 1000).saturating_add(secs).to_string() }
}

/// Where `said` names a command, and not a path that starts like one.
fn command_in(said: &str) -> Option<usize> {
    let named = |command: &&str| {
        said.match_indices(*command).map(|(at, _)| at).find(|at| {
            let mut after = said[at + command.len()..].chars();
            let ends = match after.next() {
                None => true,
                // The end of a sentence, not of "/settings" in "/settings.json".
                Some('.') => after.next().is_none_or(char::is_whitespace),
                Some(c) => !(c.is_alphanumeric() || matches!(c, '/' | '-' | '_')),
            };
            let before = said[..*at].chars().next_back();
            ends && before.is_none_or(|c| c == ' ' || c == '(')
        })
    };
    COMMANDS.iter().filter_map(named).min()
}

/// How a turn of `report`, sent to `pick`, ended, and what kept it from the models that weren't
/// tried. `limited`: the last thing to go wrong in it was a limit an AI hit.
pub(super) fn ended(
    report: &engine::TurnReport,
    limited: bool,
    known: &[Provider],
    pick: &Pick,
    now_ms: u64,
) -> (Vec<Switch>, TurnEnd) {
    let said = in_the_window(&report.message);
    let end = match report.status {
        engine::TurnStatus::Answered => TurnEnd::Done,
        engine::TurnStatus::Cancelled => TurnEnd::Stopped,
        engine::TurnStatus::NoRoute => TurnEnd::NoRoute(said),
        // Which AI, and until when, is known from its failure; the engine's words are its CLI's.
        engine::TurnStatus::Failed if limited => TurnEnd::NoRoute(String::new()),
        engine::TurnStatus::Failed => TurnEnd::Failed(said),
    };
    // No model was even tried: say which limits are why, and until when.
    let refused = report.message.contains("Nothing was sent");
    if report.status == engine::TurnStatus::NoRoute && report.attempts == 0 && !refused {
        let limits = limits_in_the_way(known, pick, now_ms);
        if !limits.is_empty() {
            let end = end_at(&limits, pick);
            return (limits, end);
        }
    }
    (Vec::new(), end)
}

/// The usage limits that kept a message sent to `pick` from every model, each as the model that
/// failed at `now_ms`: of all the AIs that are ready but for it, or of the one picked. None when
/// one of them is free, for then something else is why it wasn't tried.
fn limits_in_the_way(providers: &[Provider], pick: &Pick, now_ms: u64) -> Vec<Switch> {
    let asked = |p: &&Provider| p.ready && picked(pick).is_none_or(|id| id == p.id);
    if providers.iter().filter(asked).any(|p| p.limited(now_ms).is_none()) {
        return Vec::new();
    }
    providers
        .iter()
        .filter(asked)
        .filter_map(|p| Some((p, p.limited(now_ms)?)))
        .map(|(p, back)| Switch {
            back: (!p.guess).then(|| back.div_ceil(1000).to_string()),
            ..limit_switch(p.name.clone(), "was past its usage limit")
        })
        .collect()
}

/// A model of `from` that a usage limit stopped.
pub(super) fn limit_switch(from: String, how: &str) -> Switch {
    Switch {
        from,
        what: "Usage limit".to_owned(),
        how: how.to_owned(),
        ..Switch::default()
    }
}

/// The provider `pick` is of; none for any.
fn picked(pick: &Pick) -> Option<&str> {
    match pick {
        Pick::Auto => None,
        Pick::Provider(p) | Pick::Model { provider: p, .. } => Some(p),
    }
}

/// What ended a turn that `limits` kept from every model.
fn end_at(limits: &[Switch], pick: &Pick) -> TurnEnd {
    let mut words = limit_words(limits);
    if picked(pick).is_some() {
        words.push_str(" You picked it, so no other AI was tried.");
    }
    TurnEnd::NoRoute(words)
}

/// "Claude was past its usage limit."
fn limit_words(limits: &[Switch]) -> String {
    let names: Vec<&str> = limits.iter().map(|l| l.from.as_str()).collect();
    match names.as_slice() {
        [one] => format!("{one} was past its usage limit."),
        many => format!("{} were past their usage limits.", join_and(many)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ai(id: &str, ready: bool, back_ms: Option<u64>) -> Provider {
        Provider {
            id: id.into(),
            name: provider_name(id),
            ready,
            detail: String::new(),
            back_ms,
            guess: false,
            set_up: ready,
            off: false,
            sign_in: None,
        }
    }

    #[test]
    fn a_limit_that_keeps_every_model_away_is_named_with_its_end() {
        let all = [ai("claude", true, Some(9_000_500)), ai("codex", true, Some(1_000)), ai("grok", false, Some(9_000_000))];
        let named = |pick: &Pick| -> Vec<(String, Option<String>)> {
            limits_in_the_way(&all, pick, 5_000).into_iter().map(|s| (s.from, s.back)).collect()
        };
        // Codex is back already, so with any AI it wasn't a limit.
        assert_eq!(named(&Pick::Auto), []);
        assert_eq!(named(&Pick::Provider("codex".into())), []);
        assert_eq!(named(&Pick::Provider("claude".into())), [("Claude".to_owned(), Some("9001".to_owned()))]);
        // Grok couldn't take it anyway.
        assert_eq!(limits_in_the_way(&[all[0].clone(), all[2].clone()], &Pick::Auto, 5_000).len(), 1);
        // A time the AI never gave isn't passed off as one.
        let guess = [Provider { guess: true, ..ai("claude", true, Some(9_000_500)) }];
        assert_eq!(limits_in_the_way(&guess, &Pick::Auto, 5_000)[0].back, None);
    }

    #[test]
    fn a_turn_limits_kept_away_says_whose_and_that_it_was_the_pick() {
        let all = [ai("claude", true, Some(9_000)), ai("codex", true, Some(9_000))];
        let end = |pick: Pick| match end_at(&limits_in_the_way(&all, &pick, 1), &pick) {
            TurnEnd::NoRoute(words) => words,
            other => format!("{other:?}"),
        };
        assert_eq!(end(Pick::Auto), "Claude and Codex were past their usage limits.");
        assert_eq!(
            end(Pick::Provider("codex".into())),
            "Codex was past its usage limit. You picked it, so no other AI was tried."
        );
    }

    #[test]
    fn a_turn_that_failed_names_no_command_of_the_terminal() {
        let said = [
            (
                "[error] Nothing can take this explain turn. Providers able to run now: none. /providers shows what can run and why the others cannot (not installed, not logged in, cooling down after a limit, refused); fix that, /providers refresh, and send it again.",
                "[error] Nothing can take this explain turn. Providers able to run now: none.",
            ),
            (
                "[error] claude hit its usage limit (cooling down for 2h). A /model pin is never swapped for another model: use /model auto, or /providers to see what is available.",
                "[error] claude hit its usage limit (cooling down for 2h). You picked this model, so no other one was tried.",
            ),
            (
                "[error] It broke. (stopped after 2 attempts, the /failover max-attempts cap; tried: claude claude-opus-5-5 (network); try again or see /providers)",
                "[error] It broke. (stopped after 2 attempts; tried: claude claude-opus-5-5 (network); try again)",
            ),
            ("the account has no credit left (0). Top it up, then /providers refresh", "the account has no credit left (0). Top it up"),
            (
                "pinned provider codex cannot be used: you turned it off; /providers codex on turns it back on. You picked it.",
                "You picked Codex, which can't take turns now: you turned it off. You picked it.",
            ),
            (
                "Nothing was sent: you asked for it (say \"back to auto\" or /model asks clear to let routing use it again).",
                "Nothing was sent: you asked for it.",
            ),
            ("use your saved Grok login. Then run /providers refresh", "use your saved Grok login"),
            ("not logged in (log in to Claude again, then /providers refresh)", "not logged in (log in to Claude again)"),
            ("Claude AI usage limit reached|1798095514", "Claude AI usage limit reached"),
            (
                "[error] claude failed: usage limit reached|1798095514 (stopped after 1 attempt; try again)",
                "[error] claude failed: usage limit reached (stopped after 1 attempt; try again)",
            ),
            (
                "pinned codex was rerouted (it served a different model); /model gpt-6.1-sol again to retry it, or use /model auto",
                "pinned codex was rerouted (it served a different model)",
            ),
            (
                "local-only mode is on and no local provider is set up (see /privacy). It stays here.",
                "local-only mode is on and no local provider is set up. It stays here.",
            ),
            ("only paid models are left (/failover)", "only paid models are left"),
            ("m failed this turn: ask again, pick another model in /settings, or ask without it", "m failed this turn: ask again"),
            ("/providers shows why", "/providers shows why"),
            ("see src/settings.rs and /settings.json", "see src/settings.rs and /settings.json"),
            ("a|7 and b|12345678901", "a|7 and b|12345678901"),
            ("the files /etc/hosts and /models/a.bin | 12", "the files /etc/hosts and /models/a.bin | 12"),
        ];
        for (message, shown) in said {
            assert_eq!(in_the_window(message), shown);
        }
    }

    #[test]
    fn a_note_of_the_engine_says_what_helps_here() {
        let engine = [
            include_str!("../../../../../crates/wex/backend/src/infrastructure/codex/codex_cli/app_server.rs"),
            include_str!("../../../../../crates/common/approval/src/application/extension_hooks.rs"),
            include_str!("../../../../../crates/common/turn/src/domain/team_choice.rs"),
            include_str!("../../../../../crates/common/turn/src/application/engine/scout.rs"),
            include_str!("../../../../../crates/quas/providers/src/application/provider_registry/react.rs"),
            include_str!("../../../../../crates/quas/providers/src/application/provider_registry/health.rs"),
        ];
        for (there, here) in HERE {
            assert!(engine.iter().any(|source| source.contains(there.trim_start_matches([',', ' ']))), "the engine no longer says {there:?}");
            assert_eq!(said_here(&format!("Before{there}")), format!("Before{here}"));
        }
        let ran = "\u{2713} auto-allowed grep -r /settings; review with /model auto (/hooks), /providers";
        assert_eq!(said_here(ran), ran, "a command stays as it ran");
    }

    #[test]
    fn a_limits_end_is_read_from_a_clis_words() {
        assert_eq!(limit_said("Claude AI usage limit reached|1798095514"), Some(Some("1798095514".to_owned())));
        assert_eq!(limit_said("5-hour limit reached ∙ resets 3pm"), Some(None));
        assert_eq!(limit_said("connection reset"), None);
        assert_eq!(limit_said("the limits of this file"), None);
        assert_eq!(end_after("52h58m49s", 1_000_500), (1_000 + 52 * 3_600 + 58 * 60 + 49).to_string());
        assert_eq!(end_after("in 2 hours, 5 min", 0), "7500");
        for other in ["5pm", "1798095514", "Dec 21st, 2026 9:00 AM", "5:00 PM", "over a rolling 24-hour window", ""] {
            assert_eq!(end_after(other, 0), other);
        }
    }

    fn readiness(ready: bool) -> engine::ProviderReadiness {
        engine::ProviderReadiness {
            provider: "claude".parse().unwrap_or(engine::ProviderId::Claude),
            ready,
            detail: "not installed".into(),
            plan: Some("Max".into()),
        }
    }

    #[test]
    fn an_ai_is_ready_only_when_the_engine_would_use_it() {
        let words = |p: Provider| (p.ready, p.detail);
        assert_eq!(words(provider(readiness(true), None, None, 0)), (true, "Max".to_owned()));
        let off = provider(readiness(true), None, Some("you turned it off; /providers claude on".into()), 0);
        assert_eq!(words(off), (false, "turned off".to_owned()));
        // One that isn't there says what it needs, not what else is wrong.
        let gone = provider(engine::ProviderReadiness { plan: None, ..readiness(false) }, None, Some("held".into()), 0);
        assert_eq!(words(gone), (false, "not installed".to_owned()));
    }

    #[test]
    fn a_limit_is_kept_with_its_end_and_whether_the_ai_gave_it() {
        let at = |left| {
            let p = provider(readiness(true), left, None, 1_500);
            (p.ready, p.back_ms, p.guess, p.limited(1_500))
        };
        assert_eq!(at(None), (true, None, false, None));
        assert_eq!(at(Some(3_500)), (true, Some(5_000), false, Some(5_000)));
        assert_eq!(at(Some(3_600_000)), (true, Some(3_601_500), true, Some(3_601_500)));
        // Further off than the engine's own wait: the AI said it, as a while from then.
        assert_eq!(at(Some(7_200_000)), (true, Some(7_201_500), false, Some(7_201_500)));
        assert!(provider(readiness(true), None, Some("you turned it off".into()), 0).set_up);
    }

    fn report(status: engine::TurnStatus, message: &str, attempts: u32) -> engine::TurnReport {
        engine::TurnReport {
            status,
            text: String::new(),
            last_piece: None,
            message: message.into(),
            provider: None,
            model: None,
            requested_model: None,
            usage: None,
            attempt_usage: vec![],
            attempts,
            tool_calls: 0,
            changes: None,
            verification: None,
            quality: Default::default(),
            route: None,
            skipped: Vec::new(),
        }
    }

    #[test]
    fn a_turn_ends_with_the_limits_that_stopped_it() {
        use engine::TurnStatus as S;
        let known = [ai("claude", true, Some(9_000))];
        let end = |report: engine::TurnReport, limited| {
            let (limits, end) = ended(&report, limited, &known, &Pick::Auto, 1);
            (limits.into_iter().map(|l| (l.from, l.back)).collect::<Vec<_>>(), end)
        };
        let claude = vec![("Claude".to_owned(), Some("9".to_owned()))];
        assert_eq!(
            end(report(S::NoRoute, "[error] Nothing can take this turn.", 0), false),
            (claude, TurnEnd::NoRoute("Claude was past its usage limit.".into()))
        );
        // Turned down before any model was asked, or after some were: the engine's own words.
        assert_eq!(
            end(report(S::NoRoute, "Nothing was sent: see /privacy", 0), false),
            (vec![], TurnEnd::NoRoute("Nothing was sent".into()))
        );
        assert_eq!(end(report(S::NoRoute, "No more.", 2), false), (vec![], TurnEnd::NoRoute("No more.".into())));
        // One that hit its limit in the turn, with no other tried, is told of as well.
        assert_eq!(
            end(report(S::Failed, "[error] claude failed: limit|1798095514", 1), true),
            (vec![], TurnEnd::NoRoute(String::new()))
        );
        assert_eq!(end(report(S::Failed, "It broke.", 1), false), (vec![], TurnEnd::Failed("It broke.".into())));
        assert_eq!(end(report(S::Answered, "", 1), false), (vec![], TurnEnd::Done));
        assert_eq!(end(report(S::Cancelled, "", 1), false), (vec![], TurnEnd::Stopped));
    }

    #[test]
    fn why_an_ai_is_left_out_is_in_plain_words() {
        assert_eq!(reason("you turned it off; /providers codex on turns it back on"), "turned off");
        assert_eq!(
            reason("held at the logged in rung: the login failed (until the CLI, login, backend or folder changes, or 23h). Log in: claude"),
            "the login failed"
        );
        assert_eq!(reason("below the entitled rung it needs"), "not ready to take a turn yet");
        let paused = reason("paused after repeated errors (retrying in 9m)");
        assert_eq!(paused, "failed several times, so Kael waits a while before the next try");
        let unreached = reason("transient network error (retrying in 25s)");
        assert_eq!(unreached, "couldn't be reached, so Kael waits a moment before the next try");
        assert_eq!(reason("not logged in (log in to Claude again, then /providers refresh)"), "not logged in (log in to Claude again)");
    }
}
