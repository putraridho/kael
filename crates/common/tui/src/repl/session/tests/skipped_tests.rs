//! `/skipped`, and what a turn says at its end about what auto mode left out.

use super::diff_tests::run_with;
use super::*;
use kael_approval::domain::auto_skip::{Refusal, Skipped, Why};
use kael_approval::domain::mode::Mode;
use kael_approval::domain::permission_request::PermissionRequest;
use kael_approval::domain::tool_input::{InputValue, ToolInput};

fn skipped(command: &str) -> Skipped {
    let input = ToolInput::from_fields(vec![("command".into(), InputValue::Text(command.into()))]);
    let req = PermissionRequest { id: "1".into(), tool: "Bash".into(), summary: command.into(), input, blocked_path: None };
    Skipped::of(&req, &Refusal::new(Why::CannotUndo, "force-pushes"))
}

/// Keeps what it was sent, and makes no call.
const KEEPS_THE_PROMPT: &str = "printf '%s' \"$FAKE_PROMPT\" > prompt.txt; printf 'FIN:done\\n'";

#[tokio::test]
async fn the_list_names_every_call_and_a_yes_goes_to_the_model_as_a_message() {
    let mut r = rig("skipped-run", KEEPS_THE_PROMPT);
    run(&mut r, "/skipped").await;
    assert!(r.out.text().contains("Nothing was skipped"), "{}", r.out.text());

    r.repl.add_skipped(vec![skipped("git push --force"), skipped("npm publish").by_worker("Release")]);
    assert!(r.err.text().contains("2 things skipped in auto · /skipped"), "{}", r.err.text());
    r.out.clear();
    run(&mut r, "/skipped").await;
    let text = r.out.text();
    assert!(text.contains("━━ SKIPPED ─") && text.contains("git push --force") && text.contains("worker Release") && text.contains("/skipped <number>"), "{text}");

    for (line, says) in [("/skipped 9", "There is no 9"), ("/skipped 2", "cannot be run from here")] {
        r.out.clear();
        run(&mut r, line).await;
        assert!(r.out.text().contains(says) && !r.dir.join("prompt.txt").exists(), "{line}: {}", r.out.text());
    }
    r.repl.engine.set_mode(Mode::Plan);
    r.out.clear();
    run(&mut r, "/skipped 1").await;
    assert!(r.out.text().contains("Plan mode changes nothing") && !r.dir.join("prompt.txt").exists(), "{}", r.out.text());

    r.repl.engine.set_mode(Mode::Auto);
    r.out.clear();
    run(&mut r, "/skipped 1").await;
    let sent = std::fs::read_to_string(r.dir.join("prompt.txt")).unwrap();
    assert!(sent.contains("Make exactly this call once") && sent.contains("git push --force"), "{sent}");
    assert!(r.out.text().contains("still 1 on the /skipped list"), "the model did something else: {}", r.out.text());
    assert_eq!(r.repl.log.turns().last().unwrap().prompt, "/skipped 1");

    r.out.clear();
    run(&mut r, "/skipped clear").await;
    assert!(r.out.text().contains("(2 dropped)") && r.repl.engine.skips().rows().is_empty(), "{}", r.out.text());
}

#[tokio::test]
async fn a_call_too_long_for_the_picker_is_shown_whole_and_asked_about() {
    let mut r = rig("skipped-long", KEEPS_THE_PROMPT);
    let long = (0..9).map(|n| format!("step {n}")).collect::<Vec<_>>().join("\n");
    r.repl.add_skipped(vec![skipped(&long)]);
    assert_eq!(run_with(&mut r, "/skipped 1", false).await, ["Run this once? [y/N] "]);
    assert!(r.out.text().contains("step 8") && !r.dir.join("prompt.txt").exists(), "{}", r.out.text());
    run_with(&mut r, "/skipped 1", true).await;
    assert!(r.dir.join("prompt.txt").exists());
}

#[tokio::test]
async fn the_end_of_a_turn_says_what_was_skipped_and_a_one_shot_run_lists_it() {
    let mut r = rig("skipped-end", ANSWER);
    let TurnEnd::Done(mut report, elapsed) = judged_turn(&mut r, "ship it").await else { panic!() };
    r.err.clear();
    r.repl.finish(&report, elapsed);
    assert!(!r.err.text().contains("skipped"), "{}", r.err.text());
    report.skipped = vec![skipped("git push --force")];
    r.repl.finish(&report, elapsed);
    assert!(r.err.text().contains("1 thing skipped in auto · /skipped"), "{}", r.err.text());
    r.err.clear();
    r.repl.one_shot = true;
    r.repl.finish(&report, elapsed);
    let text = r.err.text();
    assert!(text.contains("1 thing skipped in auto:") && text.contains("Bash: git push --force — it force-pushes") && !text.contains("/skipped"), "{text}");
}

#[tokio::test]
async fn an_ai_that_starts_kael_in_its_turn_cannot_say_yes_for_the_person() {
    let mut r = rig("in-a-turn", KEEPS_THE_PROMPT);
    r.repl.in_a_turn = true;
    r.repl.add_skipped(vec![skipped("git push --force")]);
    for line in ["/hooks trust", "/mcp approve evil", "/mcp add evil https://x.example", "/permissions allow Bash(git push:*)", "/plugins add evil", "/skipped 1", "!touch ran.txt"] {
        r.out.clear();
        run(&mut r, line).await;
        assert!(r.out.text().contains("only you can say yes"), "{line}: {}", r.out.text());
    }
    assert!(!r.dir.join("ran.txt").exists() && !r.dir.join("prompt.txt").exists() && !r.dir.join(".claude").exists());
    for line in ["/hooks", "/permissions", "/skipped", "/mcp list"] {
        r.out.clear();
        run(&mut r, line).await;
        assert!(!r.out.text().contains("only you can say yes"), "{line}: {}", r.out.text());
    }
}
