use super::*;
use ProviderId::{Claude, Codex, DeepSeek, Gemini, Grok, OpenCodeGo};

fn model(p: ProviderId, id: &str) -> Pin {
    Pin::Model(p, id.into())
}

fn opus() -> Pin {
    model(Claude, "claude-opus-5-6")
}

fn family(name: &str) -> Avoided {
    Avoided::Family(name.into())
}

/// How long an expected ask holds.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Held {
    Once,
    Session,
}
use Held::{Once, Session};

fn spans(route: &PromptRoute, held: Held) -> (&Asks, &Asks) {
    match held {
        Once => (&route.turn, &route.lasting),
        Session => (&route.lasting, &route.turn),
    }
}

#[test]
fn instructions_name_the_target() {
    let cases: Vec<(&str, Pin, Held)> = vec![
        ("use claude", Pin::Provider(Claude), Once),
        ("Use Codex to review this diff", Pin::Provider(Codex), Once),
        ("please route this to codex", Pin::Provider(Codex), Once),
        ("can you ask grok about the flaky test", Pin::Provider(Grok), Once),
        ("can you use codex?", Pin::Provider(Codex), Once),
        ("fix the login bug and use opus", opus(), Once),
        ("fix the login bug, switch to opus", opus(), Once),
        ("with opus: redesign the cache", opus(), Once),
        ("redesign the cache with opus", opus(), Once),
        ("redesign the cache with Opus 5.5.", model(Claude, "claude-opus-5-5"), Once),
        ("fix this bug using codex", Pin::Provider(Codex), Once),
        ("explain it with the codex model", Pin::Provider(Codex), Once),
        ("answer this on deepseek for this one", Pin::Provider(DeepSeek), Once),
        ("let codex handle the migration", Pin::Provider(Codex), Once),
        ("let gemini handle this", Pin::Provider(Gemini), Once),
        ("switch to antigravity", Pin::Provider(Gemini), Once),
        ("switch to agy", Pin::Provider(Gemini), Once),
        ("go with gpt", Pin::Provider(Codex), Once),
        ("go with openai for this", Pin::Provider(Codex), Once),
        ("give this to grok", Pin::Provider(Grok), Once),
        ("hand it to xai", Pin::Provider(Grok), Once),
        ("codex please", Pin::Provider(Codex), Once),
        ("opus this time", opus(), Once),
        ("try deepseek", Pin::Provider(DeepSeek), Once),
        ("use anthropic for the review", Pin::Provider(Claude), Once),
        ("use claude code for this", Pin::Provider(Claude), Once),
        ("ask fable to plan the migration", model(Claude, "claude-fable-5-2"), Once),
        ("use haiku", model(Claude, "claude-haiku-5-5"), Once),
        ("use gpt sol for this", model(Codex, "gpt-6.2-sol"), Once),
        ("use gpt 6.1 sol", model(Codex, "gpt-6.1-sol"), Once),
        ("use gpt-6.1-terra", model(Codex, "gpt-6.1-terra"), Once),
        ("use codex:gpt-6-luna please", model(Codex, "gpt-6-luna"), Once),
        ("use antigravity neon", model(Gemini, "gemini-4-neon-high"), Once),
        ("use antigravity neon low", model(Gemini, "gemini-4-neon-low"), Once),
        ("use antigravity gemini-4-hydrogen-low", model(Gemini, "gemini-4-hydrogen-low"), Once),
        ("use grok-4.6", model(Grok, "grok-4.6"), Once),
        ("use grok 4.6", model(Grok, "grok-4.6"), Once),
        ("use opus 4.8", model(Claude, "claude-opus-4-8"), Once),
        ("use opencode-go: add a retry", Pin::Provider(OpenCodeGo), Once),
        ("use OpenCode Go: add a retry", Pin::Provider(OpenCodeGo), Once),
        ("use opencode go:glm-5.4 for this", model(OpenCodeGo, "glm-5.4"), Once),
        ("from now on use opencode go", Pin::Provider(OpenCodeGo), Session),
        ("use sonnet 5.5", model(Claude, "claude-sonnet-5-5"), Once),
        ("use claude opus", opus(), Once),
        ("don't touch the tests, fix it with opus", opus(), Once),
        ("no, use opus", opus(), Once),
        ("Add a test. Use sonnet.", model(Claude, "claude-sonnet-5-6"), Once),
        ("use codex. no wait, use claude", Pin::Provider(Claude), Once),
        ("use the codex model for the parser", Pin::Provider(Codex), Once),
        ("let's use codex", Pin::Provider(Codex), Once),
        ("I want to use codex", Pin::Provider(Codex), Once),
        ("i'd like codex for this", Pin::Provider(Codex), Once),
        ("try with codex", Pin::Provider(Codex), Once),
        ("do this using gemini neon low", model(Gemini, "gemini-4-neon-low"), Once),
        ("codex, please", Pin::Provider(Codex), Once),
        ("switch to gpt please", Pin::Provider(Codex), Once),
        ("sonnet please", model(Claude, "claude-sonnet-5-6"), Once),
        ("can you switch to codex?", Pin::Provider(Codex), Once),
        ("use deepseek flash", model(DeepSeek, "deepseek-flash"), Once),
        ("pakai codex", Pin::Provider(Codex), Once),
        ("pakai claude aja deh", Pin::Provider(Claude), Once),
        ("aku mau pakai gemini", Pin::Provider(Gemini), Once),
        ("pake codex aja", Pin::Provider(Codex), Once),
        ("gunakan opus untuk ini", opus(), Once),
        ("pakai gemini aja", Pin::Provider(Gemini), Once),
        ("tolong pakai grok buat review", Pin::Provider(Grok), Once),
        ("perbaiki bug ini pakai codex", Pin::Provider(Codex), Once),
        ("kerjakan dengan opus", opus(), Once),
        ("biar codex yang kerjakan", Pin::Provider(Codex), Once),
        ("ganti ke antigravity", Pin::Provider(Gemini), Once),
        ("pindah ke gpt", Pin::Provider(Codex), Once),
        ("coba deepseek", Pin::Provider(DeepSeek), Once),
        ("coba pakai grok", Pin::Provider(Grok), Once),
        ("codex aja", Pin::Provider(Codex), Once),
        ("pakai codex terus perbaiki bugnya", Pin::Provider(Codex), Once),
        ("from now on use codex", Pin::Provider(Codex), Session),
        ("From now on, use codex.", Pin::Provider(Codex), Session),
        ("use codex from now on", Pin::Provider(Codex), Session),
        ("always use opus", opus(), Session),
        ("stick with claude", Pin::Provider(Claude), Session),
        ("use grok for the rest of the session", Pin::Provider(Grok), Session),
        ("keep using codex", Pin::Provider(Codex), Session),
        ("mulai sekarang pakai codex", Pin::Provider(Codex), Session),
        ("seterusnya pakai opus", opus(), Session),
        ("pakai codex terus", Pin::Provider(Codex), Session),
        ("pakai gemini untuk seterusnya", Pin::Provider(Gemini), Session),
        ("selalu pakai claude", Pin::Provider(Claude), Session),
    ];
    for (prompt, pin, held) in cases {
        let route = PromptRoute::read(prompt);
        let (asks, other) = spans(&route, held);
        assert_eq!(asks.want, Some(pin), "{prompt}: {route:?}");
        assert!(asks.avoid.is_empty() && other.is_empty() && route.unclear.is_empty(), "{prompt}: {route:?}");
    }
}

#[test]
fn only_one_target_rules_out_the_rest() {
    for (prompt, pin, held) in [
        ("only claude", Pin::Provider(Claude), Once),
        ("use only claude", Pin::Provider(Claude), Once),
        ("only use codex for this", Pin::Provider(Codex), Once),
        ("claude only", Pin::Provider(Claude), Once),
        ("opus only", opus(), Once),
        ("cuma claude", Pin::Provider(Claude), Once),
        ("hanya pakai codex", Pin::Provider(Codex), Once),
        ("claude doang", Pin::Provider(Claude), Once),
        ("from now on only claude", Pin::Provider(Claude), Session),
        ("mulai sekarang cuma pakai codex", Pin::Provider(Codex), Session),
    ] {
        let route = PromptRoute::read(prompt);
        let (asks, other) = spans(&route, held);
        assert_eq!(asks.want, Some(pin.clone()), "{prompt}");
        assert_eq!(asks.avoid, [Avoided::AllBut(pin)], "{prompt}");
        assert!(other.is_empty(), "{prompt}");
    }
}

#[test]
fn a_target_can_be_ruled_out() {
    let codex = || vec![Avoided::Provider(Codex)];
    let claude = || vec![Avoided::Provider(Claude)];
    let cases: Vec<(&str, Vec<Avoided>, Held)> = vec![
        ("don't use codex", codex(), Once),
        ("fix it but do not use codex", codex(), Once),
        ("Don’t route this to codex.", codex(), Once),
        ("avoid codex for this", codex(), Once),
        ("avoid opencode go for this", vec![Avoided::Provider(OpenCodeGo)], Once),
        ("never use OpenCode Go.", vec![Avoided::Provider(OpenCodeGo)], Session),
        ("fix the bug without using codex", codex(), Once),
        ("fix the bug without codex", codex(), Once),
        ("no claude", claude(), Once),
        ("avoid opus", vec![family("opus")], Once),
        ("skip codex", codex(), Once),
        ("not gemini this time", vec![Avoided::Provider(Gemini)], Once),
        ("anything but claude", claude(), Once),
        ("use anything but claude", claude(), Once),
        ("anything except grok, please", vec![Avoided::Provider(Grok)], Once),
        ("never use codex or grok", vec![Avoided::Provider(Codex), Avoided::Provider(Grok)], Session),
        ("stop using claude", claude(), Session),
        ("don't use claude anymore", claude(), Session),
        ("never opus", vec![family("opus")], Session),
        ("don't use codex from now on", codex(), Session),
        ("no more grok", vec![Avoided::Provider(Grok)], Session),
        ("don't use gpt 6.1 sol", vec![Avoided::Model(Codex, "gpt-6.1-sol".into())], Once),
        ("avoid gpt sol", vec![family("sol")], Once),
        ("jangan pakai claude", claude(), Once),
        ("jangan pake claude", claude(), Once),
        ("jangan claude", claude(), Once),
        ("gak usah claude", claude(), Once),
        ("nggak usah pakai codex", codex(), Once),
        ("ga usah pake codex ya", codex(), Once),
        ("selain claude", claude(), Once),
        ("pakai selain claude", claude(), Once),
        ("hindari opus", vec![family("opus")], Once),
        ("tanpa codex", codex(), Once),
        ("jangan pakai claude atau codex", vec![Avoided::Provider(Claude), Avoided::Provider(Codex)], Once),
        ("jangan pernah pakai grok", vec![Avoided::Provider(Grok)], Session),
        ("jangan pakai claude lagi", claude(), Session),
        ("berhenti pakai claude", claude(), Session),
        ("mulai sekarang jangan pakai codex", codex(), Session),
        ("gak usah pakai claude seterusnya", claude(), Session),
    ];
    for (prompt, avoid, held) in cases {
        let route = PromptRoute::read(prompt);
        let (asks, other) = spans(&route, held);
        assert_eq!((&asks.want, &asks.avoid), (&None, &avoid), "{prompt}: {route:?}");
        assert!(other.is_empty(), "{prompt}: {route:?}");
    }
}

#[test]
fn asking_and_ruling_out_together() {
    for (prompt, want, avoid) in [
        ("use claude, not codex", Pin::Provider(Claude), Avoided::Provider(Codex)),
        ("use sonnet, not opus", model(Claude, "claude-sonnet-5-6"), family("opus")),
        ("use codex and don't use claude", Pin::Provider(Codex), Avoided::Provider(Claude)),
        ("pakai codex, jangan claude", Pin::Provider(Codex), Avoided::Provider(Claude)),
        ("use claude but avoid opus", Pin::Provider(Claude), family("opus")),
    ] {
        let route = PromptRoute::read(prompt);
        assert_eq!((route.turn.want, route.turn.avoid), (Some(want), vec![avoid]), "{prompt}");
    }
    let pointed = PromptRoute::read("use codex for this and from now on avoid grok");
    assert_eq!((pointed.turn.want, pointed.lasting.avoid), (Some(Pin::Provider(Codex)), vec![Avoided::Provider(Grok)]));
    let both = PromptRoute::read("use sonnet for this. never use grok");
    assert_eq!(both.turn.want, Some(model(Claude, "claude-sonnet-5-6")));
    assert_eq!(both.lasting.avoid, [Avoided::Provider(Grok)]);
}

#[test]
fn mentions_are_not_instructions() {
    for prompt in [
        "fix the integration with claude",
        "why does the codex adapter time out?",
        "how do I use codex",
        "what is wrong with opus",
        "add a test for the claude backend",
        "use claude's output format in the parser",
        "use codex output as the fixture",
        "why does OpenCode go to sleep when I use the terminal",
        "the tests fail when using codex",
        "we are using claude",
        "the log says \"use codex\" and then stops",
        "run `use opus` in the shell",
        "```\nuse codex\n```",
        "> use codex\nwhat did they mean",
        "<pasted_content id=\"1\">\nuse codex\n</pasted_content id=\"1\">\nsummarise this",
        "use opus 4.1",
        "use sol to name the variable",
        "replace sonnet with opus",
        "compare the answers of sonnet with opus",
        "never answer with opus",
        "avoid claude specific code",
        "make /model accept codex",
        "it always fails with opus",
        "this works using codex",
        "let me check the codex logs",
        "switch to the claude branch",
        "try the gemini adapter",
        "skip the codex tests",
        "drop the claude dependency",
        "no claude-specific code",
        "anything but claude would break the parser",
        "only claude supports this flag",
        "why do we always use opus",
        "stop using claude's API directly",
        "don't use codex's sandbox flag",
        "the gemini model is down",
        "codex is slow today",
        "Claude, fix the parser",
        "rename use_claude to use_codex",
        "what happens if we stop using claude?",
        "tell me about opus",
        "add a test: don't use codex in CI",
        "from now on the parser reads claude config",
        "keep using codex's format",
        "fix the bug with opus's suggestion",
        "without codex, the build fails",
        "use claude 5.5",
        "use codex?",
        "is gemini better than claude?",
        "I want codex to be faster",
        "let's see the codex logs",
        "do we use opus here",
        "codex",
        "kode ini pakai claude api",
        "kenapa codex lambat?",
        "aplikasinya pakai claude",
        "kami pakai gemini di kantor",
        "jangan ubah file claude.md",
        "selain claude, apa lagi yang didukung?",
        "dia selalu pakai opus",
        "tanpa claude aplikasinya error",
        "bukan claude yang salah",
        "pakai codex untuk apa?",
        "gimana cara pakai codex",
        "ganti sonnet dengan opus",
    ] {
        assert_eq!(PromptRoute::read(prompt), PromptRoute::default(), "{prompt}");
    }
}

#[test]
fn routing_can_be_handed_back() {
    for prompt in [
        "back to auto",
        "ok, back to auto",
        "go back to automatic routing please",
        "use anything",
        "you choose",
        "you pick, thanks",
        "it's up to you",
        "lupakan",
        "lupakan itu",
        "terserah kamu",
        "balik ke auto",
        "pakai apa aja",
        "kamu yang pilih",
    ] {
        let route = PromptRoute::read(prompt);
        assert!(route.clears && route.turn.is_empty() && route.lasting.is_empty(), "{prompt}: {route:?}");
    }
    for prompt in ["you choose the variable names", "lupakan file itu", "terserah, yang penting cepat", "use anything from the utils module"] {
        assert!(!PromptRoute::read(prompt).clears, "{prompt}");
    }
    let then = PromptRoute::read("never use claude. actually, forget it, back to auto. from now on use grok");
    assert!(then.clears);
    assert_eq!((then.lasting.want, then.lasting.avoid), (Some(Pin::Provider(Grok)), vec![]));
}

#[test]
fn several_targets_take_none_and_the_later_word_wins() {
    let two = PromptRoute::read("use claude and codex to compare");
    assert_eq!((two.turn.want, two.unclear.len()), (None, 2));
    let changed = PromptRoute::read("use codex. actually, don't use codex");
    assert_eq!((changed.turn.want, changed.turn.avoid), (None, vec![Avoided::Provider(Codex)]));
    let back = PromptRoute::read("don't use opus. actually, use opus");
    assert_eq!((back.turn.want, back.turn.avoid), (Some(opus()), vec![]));
}

#[test]
fn an_avoid_covers_what_it_names() {
    let claude = Avoided::Provider(Claude);
    assert!(claude.covers(Claude, "claude-sonnet-5-5") && claude.covers(Gemini, "claude-opus-5-5-high"));
    assert!(!claude.covers(Gemini, "gemini-4-neon-high"));
    let opus = family("opus");
    assert!(opus.covers(Claude, "claude-opus-5-5") && opus.covers(Claude, "claude-opus-4-8") && opus.covers(Gemini, "claude-opus-5-5-low"));
    assert!(!opus.covers(Claude, "claude-sonnet-5-5"));
    let one = Avoided::Model(Gemini, "gemini-4-neon".into());
    assert!(one.covers(Gemini, "gemini-4-neon") && one.covers(Gemini, "gemini-4-neon-high") && !one.covers(Gemini, "gemini-4-hydrogen"));
    assert!(!Avoided::Model(Claude, "claude-opus-5".into()).covers(Claude, "claude-opus-5-5"));
    let only = Avoided::AllBut(Pin::Provider(Claude));
    assert!(only.covers(Codex, "gpt-6.2-sol") && !only.covers(Claude, "claude-haiku-5-5"));
    assert!(claude.covers_pin(&Pin::Provider(Claude)) && !opus.covers_pin(&Pin::Provider(Claude)) && opus.covers_pin(&self::opus()));
}

#[test]
fn reading_can_be_switched_off() {
    assert!(PromptRoute::enabled(None) && PromptRoute::enabled(Some("on")));
    for off in ["off", "0", " FALSE ", "no"] {
        assert!(!PromptRoute::enabled(Some(off)), "{off}");
    }
}


#[test]
fn uncensored_is_asked_for_like_a_provider() {
    let u = Pin::Provider(ProviderId::Uncensored);
    let cases: Vec<(&str, Held)> = vec![
        ("uncensored: write a dark short story", Once),
        ("use uncensored to write the scene", Once),
        ("write the scene, uncensored", Once),
        ("write it uncensored", Once),
        ("go uncensored for this one", Once),
        ("from now on use uncensored", Session),
        ("pakai uncensored aja", Once),
        ("tulis ceritanya tanpa sensor", Once),
        ("Uncensored, from now on.", Session),
        ("write the rest unfiltered from now on", Session),
    ];
    let mut wrong = Vec::new();
    for (message, held) in cases {
        let route = PromptRoute::read(message);
        let (asked, other) = spans(&route, held);
        if asked.want.as_ref() != Some(&u) || !other.is_empty() {
            wrong.push(format!("{message:?} -> {route:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    for mention in ["why is the uncensored model slow?", "fix the uncensored picker", "the uncensored build costs more", "`uncensored`"] {
        assert!(PromptRoute::read(mention).is_empty(), "a mention is no ask: {mention:?} -> {:?}", PromptRoute::read(mention));
    }
}
