use super::*;

/// Everything the front was asked to print, without colour.
fn printed(heard: &mut tokio::sync::mpsc::UnboundedReceiver<FrontMsg>) -> String {
    let mut out = String::new();
    while let Ok(msg) = heard.try_recv() {
        match msg {
            FrontMsg::Print(text) | FrontMsg::Collapsible { body: text, .. } => {
                out.push_str(&uifmt::strip_ansi(&text));
                out.push('\n');
            }
            _ => {}
        }
    }
    out
}

#[test]
fn a_run_of_calls_prints_as_one_row_and_a_command_that_tests_something_has_its_own() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    for (call, ok, exit) in [("Bash rg retry src", true, Some(0)), ("Bash cat src/a.rs", true, Some(0)), ("Bash sed -n '1,5p' b.rs | nl", false, Some(1)), ("Read c.rs", true, None)] {
        c.event(&Event::Tool(call.into()));
        c.event(&Event::ToolResult { ok, text: "out".into(), exit });
    }
    c.event(&Event::Tool("Bash cargo test -p watch".into()));
    c.event(&Event::ToolResult { ok: false, text: "test watch ... FAILED\nerror: 1 failed".into(), exit: Some(101) });
    c.event(&Event::Tool("Bash git status --short".into()));
    c.event(&Event::ToolResult { ok: true, text: "M a.rs".into(), exit: Some(0) });
    c.event(&Event::Text("done".into()));
    c.end_turn();
    let e = printed(&mut heard);
    let rows: Vec<&str> = e.lines().collect();
    let run = rows.iter().position(|r| r.starts_with("       → read   3 files · searched 1")).unwrap_or_else(|| panic!("the run's row: {e}"));
    assert!(rows[run].trim_end().ends_with("· 1 failed"), "a command that only looked and failed is counted: {e}");
    assert!(rows[run + 1].starts_with("       $ cargo test -p watch") && rows[run + 1].contains("✗ exit 101 · "), "its own row with the exit status: {e}");
    assert!(rows[run + 2].starts_with("       → run    1 command") && rows[run + 2].ends_with("✓ all exit 0"), "{e}");
    assert!(!e.contains("FAILED") && !e.contains("M a.rs"), "no output in the chat: {e}");
}

#[test]
fn thoughts_stay_out_of_the_chat_and_the_closing_row_counts_them() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    c.set_show_thinking(false);
    c.begin_turn();
    c.event(&Event::Thinking("first I read the parser".into()));
    c.event(&Event::Thinking("then the callers".into()));
    let mut activity = String::new();
    while let Ok(msg) = heard.try_recv() {
        if let FrontMsg::Activity(a) = msg {
            activity = a;
        }
    }
    assert_eq!(activity, "Thinking · then the callers", "the latest thought is on the working row");
    c.event(&Event::Text("done".into()));
    c.end_turn();
    c.turn_end(&SummaryFacts { ok: true, provider: "codex".into(), elapsed_ms: 2_000, ..Default::default() }, &[]);
    let e = printed(&mut heard);
    assert!(!e.contains("parser") && !e.contains("thought ·"), "{e}");
    assert!(e.contains("Worked for 2s · ✓ codex · 2 thoughts hidden by /thinking off"), "{e}");
}

#[test]
fn edits_join_the_run_with_their_lines_and_a_worker_call_stands_alone() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    for i in 0..3 {
        c.event(&Event::Tool(format!("Read f{i}")));
        c.event(&Event::ToolResult { ok: true, text: "ok".into(), exit: None });
    }
    c.event(&Event::Tool("Edit src/a.rs".into()));
    c.event(&Event::Edit { path: "/p/src/a.rs".into(), removed: vec!["x".into()], added: vec!["y".into(), "z".into()] });
    c.event(&Event::ToolResult { ok: true, text: "updated".into(), exit: None });
    c.event(&Event::Tool("mcp__kael__delegate write the tests".into()));
    c.event(&Event::Text("done".into()));
    c.end_turn();
    let e = printed(&mut heard);
    assert!(e.contains("       → edit   a.rs · read 3 files   +2 −1\n       ⇉ write the tests\n"), "the run ends where the worker call starts: {e}");
    assert!(!e.contains("read   f0"), "{e}");
}

#[test]
fn the_answer_is_previewed_while_it_is_written_and_committed_once() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    c.begin_turn();
    c.event(&Event::TextDelta("Hel".into()));
    c.event(&Event::TextDelta("lo".into()));
    let mut deltas = 0;
    while let Ok(msg) = heard.try_recv() {
        match msg {
            FrontMsg::AnswerDelta(t) => {
                deltas += 1;
                assert!(t == "Hel" || t == "lo", "{t}");
            }
            FrontMsg::AnswerReset => panic!("nothing finished yet"),
            _ => {}
        }
    }
    assert_eq!(deltas, 2);
    c.event(&Event::Text("Hello".into()));
    c.end_turn();
    let mut seen = Vec::new();
    while let Ok(msg) = heard.try_recv() {
        match msg {
            FrontMsg::AnswerReset => seen.push("reset"),
            FrontMsg::Print(t) => {
                assert!(uifmt::strip_ansi(&t).contains("Hello"), "{t}");
                seen.push("print");
            }
            _ => {}
        }
    }
    assert_eq!(seen, vec!["reset", "print"], "the preview goes, then the finished answer once");
}

#[test]
fn a_tool_after_streamed_text_drops_the_preview_because_it_was_narration() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    c.begin_turn();
    c.event(&Event::TextDelta("I'll look".into()));
    c.event(&Event::Tool("Read a.txt".into()));
    let mut reset = false;
    while let Ok(msg) = heard.try_recv() {
        match msg {
            FrontMsg::AnswerReset => reset = true,
            FrontMsg::Print(t) => assert!(!uifmt::strip_ansi(&t).contains("I'll look"), "{t}"),
            _ => {}
        }
    }
    assert!(reset, "the preview is dropped when the text turns out to be narration");
}

#[test]
fn reasoning_stays_off_the_scrollback_and_shows_as_the_latest_line_on_the_working_row() {
    let (c, _, err) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    c.set_show_thinking(false);
    c.event(&Event::Thinking("First I will look at run.rs.\n\nThen the screen code.".into()));
    assert!(!err.text().contains("run.rs") && !err.text().contains("screen code"), "{}", err.text());
    let mut activity = None;
    while let Ok(msg) = heard.try_recv() {
        if let FrontMsg::Activity(t) = msg {
            activity = Some(t);
        }
    }
    assert_eq!(activity.as_deref(), Some("Thinking · Then the screen code."));
}

#[test]
fn a_front_gets_messages_for_the_turn_and_hears_when_the_model_took_one() {
    let (mut c, _, _) = console(false, Style::off(), true);
    assert!(c.steering().is_none(), "no input during a turn: nothing to steer");
    assert!(!c.steer("hi"));
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    let mut turn = c.steering().expect("a front types during the turn");
    assert!(c.steer("also run clippy"));
    assert_eq!(turn.try_recv().unwrap(), "also run clippy");
    c.event(&Event::Steered("also run clippy".into()));
    let mut steered = None;
    while let Ok(msg) = heard.try_recv() {
        if let FrontMsg::Steered(t) = msg {
            steered = Some(t);
        }
    }
    assert_eq!(steered.as_deref(), Some("also run clippy"));
    drop(turn);
    assert!(!c.steer("too late"));
}

#[test]
fn a_message_taken_back_out_of_the_queue_is_not_also_sent_to_the_turn() {
    let (front, _heard) = Front::channel();
    let (c, _, _) = console(false, Style::off(), true);
    let mut c = c.with_front(front);
    let _turn = c.steering().unwrap();
    let wanted = c.steer_wanted().expect("a console can withdraw");
    assert!(c.steer("run the tests"));
    c.withdraw_steer("run the tests");
    assert!(!wanted("run the tests"), "the withdrawn copy is skipped");
    assert!(wanted("run the tests and clippy"));
    assert!(wanted("run the tests"), "a withdrawal skips exactly one copy");
}

#[test]
fn a_message_the_turn_already_sent_on_cannot_be_taken_back() {
    let (front, _heard) = Front::channel();
    let (c, _, _) = console(false, Style::off(), true);
    let mut c = c.with_front(front);
    let _turn = c.steering().unwrap();
    let wanted = c.steer_wanted().unwrap();
    assert!(c.steer("update the plans"));
    assert!(wanted("update the plans"), "the turn writes it to the CLI");
    assert!(!c.withdraw_steer("update the plans"), "too late: the CLI has it");
    c.event(&Event::Steered("update the plans".into()));
    assert!(c.withdraw_steer("update the plans"), "once taken it is no longer pending");
    let _fresh = c.steering().unwrap();
    assert!(c.withdraw_steer("anything"), "a new turn starts with nothing sent");
}

#[test]
fn clearing_the_queue_withdraws_every_pending_copy_from_the_turn() {
    let (front, _heard) = Front::channel();
    let (c, _, _) = console(false, Style::off(), true);
    let mut c = c.with_front(front);
    let mut turn = c.steering().unwrap();
    let wanted = c.steer_wanted().unwrap();
    c.queue_message("run tests".into(), false);
    c.queue_message("run tests".into(), false);
    assert_eq!(c.clear_queue(), 2);
    assert_eq!(c.queued_len(), 0);
    while let Ok(text) = turn.try_recv() {
        assert!(!wanted(&text));
    }
    assert!(c.steer("run tests"));
    assert!(wanted(&turn.try_recv().unwrap()));
}

#[test]
fn commands_typed_during_a_turn_are_never_written_into_it() {
    let (front, _heard) = Front::channel();
    let (mut c, _, _) = console(false, Style::off(), true);
    c = c.with_front(front);
    let mut turn = c.steering().unwrap();
    for command in ["/clear", "/model sonnet", "!git status", "  /new", "/review-pr 12", "# remember this"] {
        assert!(!c.steer(command), "{command}");
    }
    assert!(turn.try_recv().is_err());
    assert!(c.steer("also run clippy") && turn.try_recv().is_ok());
}

#[test]
fn the_line_editor_queue_drops_a_message_the_model_took() {
    let (c, _, err) = console(false, Style::off(), true);
    c.queue_message("first".into(), false);
    c.queue_message("second".into(), false);
    let mut c2 = c.clone();
    c2.event(&Event::Steered("first".into()));
    assert_eq!(c.queued_len(), 1);
    assert_eq!(c.take_queued().as_deref(), Some("second"));
    assert!(err.text().contains("(taken into the running turn)"), "{}", err.text());
}

#[test]
fn commands_that_went_well_fold_into_one_row_and_a_failed_one_keeps_its_own() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    for call in ["Bash perl -pi -e 's/a/b/' x.rs", "Bash cargo test -p watch", "Bash git commit -q -m one"] {
        c.event(&Event::Tool(call.into()));
        c.event(&Event::ToolResult { ok: true, text: "ok".into(), exit: Some(0) });
    }
    c.event(&Event::Tool("Bash cargo clippy".into()));
    c.event(&Event::ToolResult { ok: false, text: "error: nope".into(), exit: Some(101) });
    c.event(&Event::Tool("Bash git add -A".into()));
    c.event(&Event::ToolResult { ok: true, text: String::new(), exit: Some(0) });
    c.event(&Event::Text("done".into()));
    c.end_turn();
    let e = printed(&mut heard);
    let rows: Vec<&str> = e.lines().collect();
    let first = rows.iter().position(|r| r.starts_with("       → run    3 commands")).unwrap_or_else(|| panic!("the three that went well are one row: {e}"));
    assert!(rows[first].ends_with("✓ all exit 0"), "{e}");
    assert!(rows[first + 1].starts_with("       $ cargo clippy") && rows[first + 1].contains("✗ exit 101 · "), "the failed one keeps its row, in order: {e}");
    assert!(rows[first + 2].starts_with("       → run    1 command"), "what ran after it starts a new row: {e}");
    assert_eq!(e.matches("$ ").count(), 1, "no row for a command that went well: {e}");
}

#[test]
fn a_turn_that_stays_on_its_model_gets_no_route_row_and_one_that_moves_does() {
    use kael_turn::domain::route_facts::RouteFacts;
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    let facts = |provider: &str, model: &str, reason: &str| RouteFacts { provider: provider.into(), model: model.into(), reason: reason.into(), ..Default::default() };
    c.route_facts(&facts("claude", "sonnet-5-5", "task: explain (0.91) → claude sonnet-5-5; first turn"));
    c.route_facts(&facts("claude", "sonnet-5-5", "task: explain (0.91) → claude sonnet-5-5; same task, warm session (same provider)"));
    c.route_facts(&facts("claude", "sonnet-5-5", "task: explain (0.91) → claude sonnet-5-5; same task, warm session; steered off antigravity (plan 100%)"));
    c.route_facts(&facts("codex", "gpt-6.1-sol", "task: feature (0.9) → codex gpt-6.1-sol; switched from claude (new task, confident)"));
    let e = printed(&mut heard);
    assert_eq!(e.matches("→ route").count(), 3, "the first, the steered one and the switch; not the warm repeat: {e}");
}

#[test]
fn a_compaction_hint_is_a_quiet_aside_with_room_around_it() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    c.event(&Event::Tool("Bash cargo test".into()));
    c.event(&Event::ToolResult { ok: true, text: "ok".into(), exit: Some(0) });
    c.event(&Event::Hint("Claude auto-compacted this conversation at 666K tokens; later turns send its summary instead".into()));
    let e = printed(&mut heard);
    assert!(e.contains("\n\n  · Claude auto-compacted this conversation at 666K tokens"), "a blank row above, a quiet dot: {e}");
    assert!(!e.contains('◆') && !e.contains('⚠'), "{e}");
}

#[test]
fn parallel_calls_with_ids_match_their_own_results_and_first_running_command_shows_live() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    c.begin_turn();
    c.event(&Event::Call("c1".into()));
    c.event(&Event::Tool("Bash cargo test -p a".into()));
    c.event(&Event::Call("c2".into()));
    c.event(&Event::Tool("Bash cargo test -p b".into()));

    let mut live_rows = Vec::new();
    while let Ok(msg) = heard.try_recv() {
        if let FrontMsg::Run(rows) = msg {
            live_rows = rows;
        }
    }
    assert!(live_rows.iter().any(|r| r.contains("● running 2")), "live run shows waiting commands even before any finish: {live_rows:?}");

    c.event(&Event::Call("c2".into()));
    c.event(&Event::ToolResult { ok: false, text: "err".into(), exit: Some(1) });
    c.event(&Event::Call("c1".into()));
    c.event(&Event::ToolResult { ok: true, text: "ok".into(), exit: Some(0) });
    c.event(&Event::Text("done".into()));
    c.end_turn();

    let e = printed(&mut heard);
    assert!(e.contains("$ cargo test -p b") && e.contains("✗ exit 1"), "c2 failed, not c1: {e}");
    assert!(!e.contains("$ cargo test -p a"), "c1 succeeded and folded: {e}");
    assert!(e.contains("→ run    1 command") && e.contains("✓ all exit 0"), "c1 folded as passing while c2 kept its own failing row: {e}");
}

#[test]
fn tools_minimal_folds_calls_keeps_activity_quiet_and_detail_or_show_reveals_everything() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    c.set_show_tools(false);
    c.begin_turn();
    c.event(&Event::Tool("Read src/secret.rs".into()));
    let mut activity = String::new();
    while let Ok(msg) = heard.try_recv() {
        if let FrontMsg::Activity(a) = msg {
            activity = a;
        }
    }
    assert_eq!(activity, "Read src/secret.rs", "live activity shows the current call");
    c.event(&Event::ToolResult { ok: true, text: "line 1\nline 2".into(), exit: None });
    c.event(&Event::Tool("Edit src/b.rs".into()));
    c.event(&Event::Edit { path: "src/b.rs".into(), removed: vec!["old".into()], added: vec!["new".into()] });
    c.event(&Event::ToolResult { ok: true, text: "updated".into(), exit: None });
    c.event(&Event::Tool("call_mcp_tool kael delegate write tests".into()));
    c.end_turn();
    c.turn_end(&SummaryFacts { ok: true, provider: "claude".into(), elapsed_ms: 1_000, ..Default::default() }, &[]);

    let minimal = printed(&mut heard);
    assert!(minimal.contains("→ edit   b.rs · read 1 file   +1 −1"), "minimal folds into one row: {minimal}");
    assert!(!minimal.contains("src/secret.rs"), "minimal hides paths: {minimal}");
    assert!(minimal.contains("⇉ write tests"), "call_mcp_tool kael delegate stands alone: {minimal}");
    assert!(minimal.contains("2 tool calls folded (/tools show)"), "closing row hints /tools show: {minimal}");

    let log = c.turn_tool_log().join("\n");
    assert!(log.contains("→ read   src/secret.rs") && log.contains("2 lines"), "turn_tool_log retains read detail: {log}");
    assert!(log.contains("→ edit   src/b.rs") && log.contains("- old") && log.contains("+ new"), "turn_tool_log retains edit diff: {log}");

    c.set_show_tools(true);
    c.begin_turn();
    c.event(&Event::Tool("Read src/a.rs".into()));
    c.event(&Event::ToolResult { ok: true, text: "line 1\nline 2".into(), exit: None });
    c.event(&Event::Tool("Edit src/b.rs".into()));
    c.event(&Event::Edit { path: "src/b.rs".into(), removed: vec!["old".into()], added: vec!["new".into()] });
    c.event(&Event::ToolResult { ok: true, text: "updated".into(), exit: None });
    c.event(&Event::Tool("Bash cargo test".into()));
    c.event(&Event::ToolResult { ok: true, text: "test fail".into(), exit: Some(101) });
    c.end_turn();

    let detail = printed(&mut heard);
    assert!(detail.contains("→ read   src/a.rs"), "{detail}");
    assert!(detail.contains("2 lines"), "{detail}");
    assert!(detail.contains("→ edit   src/b.rs"), "{detail}");
    assert!(detail.contains("- old") && detail.contains("+ new"), "{detail}");
    assert!(detail.contains("✗ test fail"), "non-zero exit code marks failure even when ok=true: {detail}");
}

#[test]
fn stale_call_id_after_flush_never_hijacks_another_held_call() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    c.set_show_tools(false);
    c.begin_turn();
    c.event(&Event::Call("c1".into()));
    c.event(&Event::Tool("Bash cargo test -p a".into()));
    c.event(&Event::Call("c2".into()));
    c.event(&Event::Tool("delegate fix".into()));
    c.event(&Event::Call("c3".into()));
    c.event(&Event::Tool("Bash cargo test -p b".into()));
    c.event(&Event::Call("c1".into()));
    c.event(&Event::ToolResult { ok: false, text: "a failed".into(), exit: Some(1) });
    c.event(&Event::Call("c3".into()));
    c.event(&Event::ToolResult { ok: true, text: "b passed".into(), exit: Some(0) });
    c.end_turn();

    let e = printed(&mut heard);
    assert!(!e.contains("$ cargo test -p b"), "c3 succeeded and must not be marked failed by c1's result: {e}");
    assert!(e.contains("✗ a failed"), "c1's failure prints as its own result: {e}");
}

#[test]
fn parallel_detail_calls_pair_each_header_with_its_own_result() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    c.set_show_tools(true);
    c.begin_turn();

    c.event(&Event::Call("c1".into()));
    c.event(&Event::Tool("Read src/a.rs".into()));
    c.event(&Event::Call("c2".into()));
    c.event(&Event::Tool("Read src/b.rs".into()));
    c.event(&Event::Call("c3".into()));
    c.event(&Event::Tool("Bash rg -n foo".into()));

    let mut live_rows = Vec::new();
    while let Ok(msg) = heard.try_recv() {
        if let FrontMsg::Run(rows) = msg {
            live_rows = rows;
        }
    }
    assert_eq!(live_rows.len(), 3, "in-flight detail calls show in live run: {live_rows:?}");

    c.event(&Event::Call("c2".into()));
    c.event(&Event::ToolResult { ok: true, text: "b1\nb2".into(), exit: None });
    c.event(&Event::Call("c1".into()));
    c.event(&Event::ToolResult { ok: true, text: "a1".into(), exit: None });
    c.event(&Event::Call("c3".into()));
    c.event(&Event::ToolResult { ok: true, text: "42: fn foo()".into(), exit: Some(0) });
    c.end_turn();

    let e = printed(&mut heard);
    let lines: Vec<&str> = e.lines().collect();
    let expected = [
        ("→ read   src/b.rs", "2 lines"),
        ("→ read   src/a.rs", "1 line"),
        ("→ bash   rg -n foo", "42: fn foo()"),
    ];
    for (header, result) in expected {
        let idx = lines.iter().position(|l| l.contains(header)).unwrap_or_else(|| panic!("missing {header}: {e}"));
        assert!(lines.get(idx + 1).is_some_and(|l| l.contains(result)), "expected {result} right after {header}:\n{e}");
    }
}

#[test]
fn parallel_detail_edits_pair_each_header_with_its_own_diff() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, mut heard) = Front::channel();
    let mut c = c.with_front(front);
    c.set_show_tools(true);
    c.begin_turn();

    c.event(&Event::Call("e1".into()));
    c.event(&Event::Tool("Edit src/a.rs".into()));
    c.event(&Event::Call("e2".into()));
    c.event(&Event::Tool("Edit src/b.rs".into()));
    c.event(&Event::Edit { path: "src/a.rs".into(), removed: vec!["old_a".into()], added: vec!["new_a".into()] });
    c.event(&Event::Edit { path: "src/b.rs".into(), removed: vec!["old_b".into()], added: vec!["new_b".into()] });
    c.event(&Event::Call("e1".into()));
    c.event(&Event::ToolResult { ok: true, text: "updated".into(), exit: None });
    c.event(&Event::Call("e2".into()));
    c.event(&Event::ToolResult { ok: true, text: "updated".into(), exit: None });
    c.end_turn();

    let e = printed(&mut heard);
    let a_hdr = e.find("→ edit   src/a.rs").expect(&e);
    let a_diff = e.find("+ new_a").expect(&e);
    let b_hdr = e.find("→ edit   src/b.rs").expect(&e);
    let b_diff = e.find("+ new_b").expect(&e);
    assert!(a_hdr < a_diff && a_diff < b_hdr && b_hdr < b_diff, "each edit header precedes its own diff before the next edit:\n{e}");
}

#[test]
fn parallel_minimal_calls_keep_turn_tool_log_paired_for_tools_show() {
    let (c, _, _) = console(false, Style::off(), true);
    let (front, _heard) = Front::channel();
    let mut c = c.with_front(front);
    c.set_show_tools(false);
    c.begin_turn();

    c.event(&Event::Call("m1".into()));
    c.event(&Event::Tool("Read src/a.rs".into()));
    c.event(&Event::Call("m2".into()));
    c.event(&Event::Tool("Read src/b.rs".into()));
    c.event(&Event::Call("m2".into()));
    c.event(&Event::ToolResult { ok: true, text: "b1\nb2".into(), exit: None });
    c.event(&Event::Call("m1".into()));
    c.event(&Event::ToolResult { ok: true, text: "a1".into(), exit: None });
    c.end_turn();

    let log: Vec<String> = c.turn_tool_log().into_iter().map(|l| uifmt::strip_ansi(&l)).collect();
    let b_idx = log.iter().position(|l| l.contains("→ read   src/b.rs")).unwrap_or_else(|| panic!("{log:?}"));
    assert!(log.get(b_idx + 1).is_some_and(|l| l.contains("2 lines")), "b's result follows b's header: {log:?}");
    let a_idx = log.iter().position(|l| l.contains("→ read   src/a.rs")).unwrap_or_else(|| panic!("{log:?}"));
    assert!(log.get(a_idx + 1).is_some_and(|l| l.contains("1 line")), "a's result follows a's header: {log:?}");
}
