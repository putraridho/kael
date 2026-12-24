//! Sample screens, for checking the window against the designs without signing in anywhere.
//! Built only with the `demo` feature: `TURNOUT_DEMO=<scene> turnout`.

use gpui::Context;
use turnout_core::application::{BackTo, Command, EnginePort, HistoryPort, Opened, PlanRow, PlanWindow, Provider, Update};
use turnout_core::domain::asks::{Approval, Choice, Question, Questions};
use turnout_core::domain::session::{Conversation, Pick, Session, SessionRow};
use turnout_core::domain::palette::find::Hit;
use turnout_core::domain::steer_menu::Sub;
use turnout_core::domain::transcript::{Edit, Route, Step, StepState, Switch, Turn, TurnEnd};
use turnout_core::infrastructure::engine::now_ms;

use crate::window::{Centre, Menu, Workspace};

/// An engine that hears every command and does nothing.
pub struct Quiet;

impl EnginePort for Quiet {
    fn send(&self, _: Command) {}
}

/// Gives every chat a [`Quiet`] engine.
pub fn quiet() -> crate::chats::StartEngine {
    std::rc::Rc::new(|| (Box::new(Quiet), tokio::sync::mpsc::unbounded_channel().1))
}

/// A few saved sessions for the sessions list.
pub struct Saved;

impl HistoryPort for Saved {
    fn sessions(&self, _: usize) -> Vec<SessionRow> {
        let now = now_ms();
        let row = |key: &str, title: &str, ago_min: u64, turns| SessionRow {
            also_open: None,
            runs_in: None,
            key: key.into(),
            title: title.into(),
            folder: "/tmp/parser".into(),
            saved_ms: now - ago_min * 60_000,
            turns,
            pinned: false,
            tags: vec![],
        };
        vec![
            row("a", "Docs for the router", 2, 4),
            row("b", "Retry on timeout", 5, 2),
            row("c", "Rename config keys", 60, 7),
            row("d", "Bump to 1.51.1", 26 * 60, 3),
            row("e", "Router retries", 30 * 60, 5),
        ]
    }

    fn deleted(&self, _: &str) -> bool {
        false
    }

    fn mark(
        &self,
        _: &[String],
        _: turnout_core::domain::session::SessionMark,
    ) -> Result<(), String> {
        Ok(())
    }

    fn restore(&self, _: &str) -> Result<bool, String> {
        Ok(false)
    }

    fn rename(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn fork(&self, _: &str, _: turnout_core::application::ForkEnd) -> Result<String, String> {
        Err("the demo saves nothing".into())
    }

    fn delete(&self, keys: &[String]) -> Result<usize, String> {
        Ok(keys.len())
    }

    fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let query = query.to_lowercase();
        let mut rows = self.sessions(limit);
        rows.retain(|r| r.title.to_lowercase().contains(&query));
        rows.into_iter().map(|row| Hit { row, said: None }).collect()
    }

    fn archived(&self, _: usize) -> Vec<SessionRow> {
        Vec::new()
    }

    fn open(&self, key: &str, _: Option<BackTo>) -> Option<Opened> {
        let row = self.sessions(usize::MAX).into_iter().find(|r| r.key == key)?;
        Some(Opened {
            conversation: Conversation {
                title: row.title,
                folder: row.folder,
                turns: vec![done_turn()].into(),
                ..Conversation::default()
            },
            older: None,
        })
    }
}

/// The scene named in `TURNOUT_DEMO`, if any.
pub fn scene() -> Option<String> {
    std::env::var("TURNOUT_DEMO").ok().filter(|s| !s.is_empty())
}

fn providers() -> Vec<Provider> {
    let p = |id: &str, name: &str, ready, detail: &str| Provider {
        id: id.into(),
        name: name.into(),
        ready,
        detail: detail.into(),
        back_ms: None,
        guess: false,
        set_up: ready,
        off: false,
        sign_in: None,
    };
    vec![
        p("claude", "Claude", true, "Max 5x"),
        p("codex", "Codex", true, "Plus"),
        p("antigravity", "Antigravity", false, "Not signed in"),
        p("deepseek", "DeepSeek", false, "No key yet"),
    ]
}

fn plans() -> Vec<PlanRow> {
    let now = now_ms();
    vec![
        PlanRow {
            provider: "Claude".into(),
            window: "5h".into(),
            used: 84,
            resets_ms: Some(now + 90 * 60_000),
            other: Some(PlanWindow {
                window: "7d".into(),
                used: 61,
                resets_ms: Some(now + 3 * 86_400_000),
            }),
        },
        PlanRow {
            provider: "Codex".into(),
            window: "7d".into(),
            used: 41,
            resets_ms: Some(now + 4 * 86_400_000),
            other: None,
        },
    ]
}

fn models() -> Vec<(String, String)> {
    ["claude-opus", "claude-sonnet", "claude-haiku"]
        .iter()
        .map(|m| ("claude".to_string(), m.to_string()))
        .chain(
            ["gpt-5-codex", "gpt-5"]
                .iter()
                .map(|m| ("codex".to_string(), m.to_string())),
        )
        .collect()
}

fn step(label: &str, state: StepState) -> Step {
    Step {
        label: label.into(),
        state,
        output: String::new(),
        edit: None,
    }
}

fn edit(path: &str, added: u32, removed: u32) -> Edit {
    Edit {
        path: path.into(),
        added,
        removed,
    }
}

/// The long-running turn from the "AI working" design: 120 steps, the 47th running.
fn working_turn() -> Turn {
    let mut steps: Vec<Step> = (1..=45)
        .map(|n| step(&format!("Read src/part_{n}.rs"), StepState::Done))
        .collect();
    let mut add = step("Write tests/empty.rs", StepState::Done);
    add.edit = Some(edit("tests/empty.rs", 17, 0));
    steps.push(add);
    steps.push(step("TodoWrite 3/5 Running the tests", StepState::Done));
    steps.push(step("Bash cargo test -p parser", StepState::Running));
    let mut fix = steps[3].clone();
    fix.label = "Edit src/parser.rs".into();
    fix.edit = Some(edit("src/parser.rs", 4, 1));
    steps[3] = fix;
    Turn {
        prompt: "Blank input should give a clear error, not a panic. Add tests for it.".into(),
        route: Some(Route {
            provider: "codex".into(),
            model: "gpt-5-codex".into(),
            reason: "Codex is handling this because Claude is past 80% of its limit.".into(),
            switched: false,
        }),
        steps,
        answer:
            "Blank and spaces-only input now return `ParseError::EmptyInput` instead of panicking. \
                 I added two tests for it and I'm running the parser's tests now"
                .into(),
        asked_ms: now_ms() - 42_000,
        ..Turn::default()
    }
}

fn done_turn() -> Turn {
    Turn {
        prompt: "Why does the lexer allocate on every token?".into(),
        route: Some(Route {
            provider: "claude".into(),
            model: "claude-opus".into(),
            reason: "Claude, because it's the default for this folder.".into(),
            switched: false,
        }),
        steps: vec![step("Read src/lexer.rs", StepState::Done), step("Grep to_string", StepState::Done)],
        answer: "It calls `to_string()` on each slice to build the token text. Borrowing the slice \
                 instead removes the allocation.\n\n- **Where:** `Lexer::next`, line 88\n- **Fix:** keep a `&str` in `Token`"
            .into(),
        end: Some(TurnEnd::Done),
        asked_ms: now_ms() - 9 * 60_000,
        took_ms: Some(51_000),
        ..Turn::default()
    }
}

fn failed_turn() -> Turn {
    let mut steps = vec![step("Write tests/empty.rs", StepState::Done)];
    let mut run = step("Bash cargo test -p parser", StepState::Failed);
    run.output = "running 41 tests\nok   parser::tests::trims_whitespace\nFAILED parser::tests::spaces_only_input\n\n\
                  thread 'spaces_only_input' panicked at src/parser.rs:31:9:\nassertion failed: matches!(err, ParseError::EmptyInput)\n\n\
                  test result: FAILED. 40 passed; 1 failed"
        .into();
    steps.push(run);
    Turn {
        prompt: "Blank input should give a clear error, not a panic. Add tests for it.".into(),
        route: Some(Route {
            provider: "claude".into(),
            model: "claude-opus".into(),
            reason: "Claude, because it's the default for this folder.".into(),
            switched: false,
        }),
        steps,
        answer:
            "One test still fails: spaces-only input reaches the tokenizer before the blank check."
                .into(),
        end: Some(TurnEnd::Failed(
            "The tests failed, so I stopped before the docs.".into(),
        )),
        asked_ms: now_ms() - 3 * 60_000,
        took_ms: Some(94_000),
        ..Turn::default()
    }
}

/// Puts a saved session with `turns` on screen.
fn open(ws: &mut Workspace, turns: Vec<Turn>) {
    let saved = Conversation {
        title: "Empty input error".into(),
        turns: turns.into(),
        ..Conversation::default()
    };
    ws.session = Session::reopened(Some("now".into()), "/tmp/parser".into(), saved);
}

/// Puts the window in the state `scene` names.
pub fn play(ws: &mut Workspace, scene: &str, cx: &mut Context<Workspace>) {
    for update in [
        Update::Providers(providers()),
        Update::Plans(plans()),
        Update::Models(models()),
    ] {
        ws.take(update, cx);
    }
    ws.welcome = false;
    let shown = now_ms();
    match scene {
        "first-run" => ws.welcome = true,
        "working" | "collapsed" | "large" | "small" | "menu-model" | "menu-effort" => {
            open(ws, vec![done_turn(), working_turn()]);
            ws.session.pick = Pick::Provider("codex".into());
        }
        "queue" => {
            open(ws, vec![working_turn()]);
            ws.session.queue = vec![
                turnout_core::domain::session::QueuedMessage::new(
                    "Then update the error docs",
                    vec![],
                ),
                turnout_core::domain::session::QueuedMessage::new(
                    "And check the lexer for the same bug",
                    vec![],
                ),
            ];
        }
        "switched" | "switch-details" => {
            let mut turn = working_turn();
            let deepseek = Route {
                provider: "DeepSeek".into(),
                model: "deepseek-chat".into(),
                reason: "DeepSeek is the next model that can debug. It's pay as you go.".into(),
                switched: true,
            };
            let codex = |at_ms, said: &str, to: Option<Route>| Switch {
                at_ms,
                at_step: 47,
                from: "Codex".into(),
                model: "gpt-5-codex".into(),
                what: "Server error".into(),
                how: "hit a server error".into(),
                said: said.into(),
                dropped: false,
                retry: true,
                to,
                back: None,
            };
            turn.switches = vec![
                codex(38_000, "503 Service Unavailable", None),
                codex(42_000, "connection reset", Some(deepseek.clone())),
            ];
            turn.route = Some(deepseek);
            open(ws, vec![turn]);
            if scene == "switch-details" {
                ws.open_switches.insert(0);
            }
        }
        "shared" => {
            use turnout_core::domain::elsewhere::{Elsewhere, Place, RunningThere};
            let mut first = working_turn();
            for step in &mut first.steps {
                step.state = StepState::Done;
            }
            first.end = Some(TurnEnd::Done);
            first.took_ms = Some(72_000);
            first.asked_ms = now_ms() - 6 * 60_000;
            let mut followed = done_turn();
            followed.prompt = "Make the error say which line was blank.".into();
            followed.typed_in = Some(Place::Terminal);
            followed.asked_ms = now_ms() - 3 * 60_000;
            open(ws, vec![first, followed]);
            ws.session.pick = Pick::Provider("codex".into());
            ws.take(
                Update::Elsewhere(Elsewhere {
                    open_in: Some(Place::Terminal),
                    turn: Some(RunningThere {
                        place: Place::Terminal,
                        prompt: "Also treat non-breaking spaces and tabs as empty.".into(),
                        doing: "Edit src/parser.rs".into(),
                        started_ms: now_ms() - 20_000,
                        by: "Codex".into(),
                    }),
                }),
                cx,
            );
        }
        "session-menu" | "rename" => open(ws, vec![failed_turn()]),
        "failed" | "command-menu" | "command-filter" => {
            open(ws, vec![done_turn(), failed_turn()]);
        }
        "no-route" => {
            let turn = Turn {
                prompt: "Write the release notes for 0.4".into(),
                end: Some(TurnEnd::NoRoute(
                    "[error] Every model you're signed in to is past its limit. Claude resets at 6 PM."
                        .into(),
                )),
                asked_ms: now_ms() - 20_000,
                took_ms: Some(300),
                ..Turn::default()
            };
            open(ws, vec![turn]);
        }
        "no-model" => {
            let mut turn = working_turn();
            let fail = |from: &str, what: &str| Switch {
                from: from.into(),
                what: what.into(),
                retry: true,
                ..Switch::default()
            };
            turn.switches = vec![
                fail("Codex", "Server error"),
                fail("Codex", "Server error"),
                fail("DeepSeek", "Network error"),
                Switch {
                    how: "hit its usage limit".into(),
                    back: Some((now_ms() / 1000 + 90 * 60).to_string()),
                    ..fail("Claude", "Usage limit")
                },
            ];
            turn.end = Some(TurnEnd::NoRoute(String::new()));
            turn.took_ms = Some(42_000);
            open(ws, vec![turn]);
        }
        "approval" | "narrow" => {
            open(ws, vec![working_turn()]);
            ws.take(
                Update::Approval(Approval {
                    id: 7,
                    tool: "Bash".into(),
                    summary: "cargo test -p parser".into(),
                    always: Some("cargo test".into()),
                    no_always: None,
                    shown_ms: shown,
                    ..Approval::default()
                }),
                cx,
            );
        }
        "question" => {
            open(ws, vec![working_turn()]);
            let choice = |label: &str, description: &str| Choice {
                label: label.into(),
                description: description.into(),
            };
            ws.take(
                Update::Questions(Questions {
                    id: 3,
                    questions: vec![
                        Question {
                            header: "Empty".into(),
                            text: "Which inputs should count as empty?".into(),
                            choices: vec![
                                choice("Nothing at all", ""),
                                choice("Only spaces and tabs", "Recommended"),
                                choice("Only blank lines", ""),
                            ],
                            multi: true,
                            field: None,
                            other: true,
                        },
                        Question {
                        header: "Error type".into(),
                        text: "Should blank input be its own error, or part of the existing syntax error?".into(),
                        choices: vec![
                            choice("Its own error", "ParseError::EmptyInput, easy to match on"),
                            choice("Part of SyntaxError", "One error type, with a message"),
                        ],
                        multi: false,
                        field: None,
                        other: true,
                    },
                    ],
                    shown_ms: shown,
                    ..Questions::default()
                }),
                cx,
            );
        }
        "form" => {
            open(ws, vec![working_turn()]);
            ws.take(
                Update::Questions(Questions {
                    id: 4,
                    questions: vec![Question {
                        header: "Environment".into(),
                        text: "Environment: Where the build goes".into(),
                        choices: vec![
                            Choice {
                                label: "staging".into(),
                                description: "Default".into(),
                            },
                            Choice {
                                label: "production".into(),
                                description: String::new(),
                            },
                        ],
                        multi: false,
                        field: None,
                        other: false,
                    }],
                    shown_ms: shown,
                    from: Some("deploy".into()),
                    note: Some("Pick where to deploy the parser fix.".into()),
                    retry: None,
                }),
                cx,
            );
        }
        "attachments" => {
            let mut turn = done_turn();
            turn.attachments = vec![
                "screenshot-error.png".into(),
                "parser-trace-with-a-long-name.log".into(),
            ];
            open(ws, vec![turn]);
            ws.attachments = vec![
                "/tmp/turnout-demo/Screenshot 4.38 PM.png".into(),
                "/tmp/turnout-demo/test-run.log".into(),
                "/tmp/parser/src/lexer.rs".into(),
            ];
        }
        "sent" | "preview" | "preview-text" | "sent-many" => {
            let d = "/tmp/turnout-demo";
            let mut turn = working_turn();
            turn.prompt = "This is what I get when I run it. The log has the full output, and the lexer might have the same bug.".into();
            turn.attachments = vec![
                format!("{d}/Screenshot 4.38 PM.png"),
                format!("{d}/parser-test-run-2026-12-13-full-output.log"),
                "/tmp/parser/src/lexer.rs".into(),
            ];
            if scene == "sent-many" {
                for f in [
                    "bug-repro.mov",
                    "bench-chart.png",
                    "design-v2.png",
                    "test-run.log",
                    "bench-before-lexer-rewrite-2026-12-13-run3.txt",
                    "bench-after-run1.txt",
                    "perf-notes.md",
                    "api-spec.pdf",
                    "fixtures/",
                    "Screenshot 4.38 PM.png",
                    "test-run.log",
                ] {
                    turn.attachments.push(format!("{d}/{f}"));
                }
            }
            open(ws, vec![done_turn(), turn]);
            match scene {
                "preview" => ws.preview = Some((1, 0)),
                "preview-text" => ws.preview = Some((1, 1)),
                _ => {}
            }
        }
        "attach-many" => {
            open(ws, vec![done_turn()]);
            let d = "/tmp/turnout-demo";
            ws.attachments = [
                "Screenshot 4.38 PM.png",
                "test-run.log",
                "bench-before-lexer-rewrite-2026-12-13-run3.txt",
                "bench-after-run1.txt",
                "perf-notes.md",
                "bug-repro.mov",
                "api-spec.pdf",
                "design-v2.png",
            ]
            .iter()
            .map(|f| format!("{d}/{f}"))
            .collect();
            ws.attachments.insert(2, "/tmp/parser/src/lexer.rs".into());
        }
        "workers" => {
            use turnout_core::domain::team::{Worker, WorkerState};
            let w = |id: &str,
                     role: &str,
                     provider: &str,
                     state,
                     doing: &str,
                     secs: u64,
                     from: Option<&str>| Worker {
                id: id.into(),
                role: role.into(),
                provider: provider.into(),
                state,
                doing: doing.into(),
                age_ms: secs * 1000,
                took_over_from: from.map(Into::into),
                files: if state == WorkerState::Done {
                    vec!["src/lexer.rs".into(), "tests/lexer.rs".into()]
                } else {
                    vec![]
                },
            };
            let mut turn = working_turn();
            turn.prompt = "Give blank input a clear error in the lexer, the parser and the CLI, with tests for each.".into();
            turn.steps.truncate(3);
            open(ws, vec![turn]);
            ws.session.orchestrate = true;
            ws.session.workers = vec![
                w(
                    "w1",
                    "Lexer",
                    "codex",
                    WorkerState::Done,
                    "Finished, merged into your files",
                    100,
                    None,
                ),
                w(
                    "w2",
                    "Parser",
                    "deepseek",
                    WorkerState::Running,
                    "Running cargo test -p parser",
                    125,
                    None,
                ),
                w(
                    "w3",
                    "CLI",
                    "grok",
                    WorkerState::Failed,
                    "This Grok model isn't on your plan",
                    8,
                    None,
                ),
                w(
                    "w4",
                    "CLI",
                    "antigravity",
                    WorkerState::Running,
                    "Took over from Grok · editing src/main.rs",
                    51,
                    Some("w3"),
                ),
            ];
        }
        "changes" | "cost" => {
            let mut last = working_turn();
            last.end = Some(TurnEnd::Done);
            last.took_ms = Some(252_000);
            open(ws, vec![done_turn(), last]);
            if scene == "changes" {
                ws.show_changes(cx);
            } else {
                ws.session.context = Some((124_000, 200_000));
                ws.session.spent = turnout_core::domain::session::Spent {
                    turns: 2,
                    input: 48_200,
                    output: 6_900,
                    unreported: 0,
                    ms: 303_000,
                };
            }
        }
        "settings" | "whats-new" => {
            open(ws, vec![done_turn()]);
            ws.centre = Centre::Settings;
            if scene == "whats-new" {
                ws.settings_page = crate::settings::Page::WhatsNew;
            }
        }
        _ => eprintln!("Turnout demo: no scene called {scene}"),
    }
    match scene {
        "collapsed" => {
            ws.left_open = false;
            ws.right_open = false;
        }
        "menu-model" => {
            ws.session.pick = Pick::Model {
                provider: "codex".into(),
                model: "gpt-5-codex".into(),
            };
            ws.session.effort = turnout_core::domain::session::Effort::High;
            ws.session.orchestrate = true;
            ws.show_steer(|menu| menu.inside(Sub::Models("codex".into()), 1), cx);
        }
        "menu-effort" => ws.show_steer(|menu| menu.inside(Sub::Efforts, 0), cx),
        "session-menu" => {
            ws.session.key = Some("a".into());
            ws.session.context = Some((124_000, 200_000));
            ws.menu = Some(Menu::Session);
        }
        "command-menu" => ws.composer.update(cx, |a, cx| a.set_text("/", cx)),
        "command-filter" => ws.composer.update(cx, |a, cx| a.set_text("/ch", cx)),
        _ => {}
    }
    cx.notify();
}

/// Presses the keys in `TURNOUT_DEMO_KEYS` ("down down enter"), a second apart, after the
/// window draws: for checking keys without a keyboard.
pub fn press_keys(window: &mut gpui::Window, cx: &mut gpui::App) {
    let Ok(keys) = std::env::var("TURNOUT_DEMO_KEYS") else {
        return;
    };
    // Parsing wants text that lives for the whole run; this is a demo, so it does.
    let keys: &'static str = Box::leak(keys.into_boxed_str());
    let strokes: Vec<gpui::Keystroke> = keys
        .split_whitespace()
        .filter_map(|k| gpui::Keystroke::parse(k).ok())
        .collect();
    window
        .spawn(cx, async move |cx| {
            for stroke in strokes {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(700))
                    .await;
                let _ = cx.update(|window, cx| window.dispatch_keystroke(stroke, cx));
            }
        })
        .detach();
}
