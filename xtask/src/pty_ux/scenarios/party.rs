//! Scenarios: `kael party` board, `★ Everything`, cross-chat MCP orchestration, Plan-mode
//! read-only safety, multi-terminal sync, and clean terminal restore.

use super::prelude::*;
use crate::pty_ux::Fail;
use std::collections::BTreeMap;
use std::path::Path;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(party_board_opens_everything_streams_answer_and_restores_terminal),
    scenario!(party_lands_in_the_one_channel_of_its_repo_which_hands_out_its_tasks),
    scenario!(party_everything_orchestrates_parallel_chats_via_mcp),
    scenario!(party_plan_mode_exposes_only_read_only_party_tools),
    scenario!(party_two_terminals_sync_new_task_rename_and_resolve),
    scenario!(party_approval_card_in_chat_and_board_inline_answer),
    scenario!(party_realistic_turn_streaming_esc_stop_and_failed_status),
    scenario!(party_auto_mode_skip_and_slash_menu_probe),
    scenario!(party_board_filter_inline_reply_help_and_reconnect_persistence),
    scenario!(party_no_color_narrow_too_small_and_piped_mode),
    scenario!(party_cross_chat_send_and_stop_via_mcp),
    scenario!(party_mode_persistence_no_silent_escalation_and_team_cap),
    scenario!(party_interactive_slash_menu_and_alt_enter_backslash),
    scenario!(party_daemon_sigterm_cleans_up_address_and_reconnects),
];

fn party_env(w: &World) -> R<BTreeMap<String, String>> {
    let delegate = bin().with_file_name("delegate_mcp");
    if !delegate.is_file() {
        fail!("missing {}: run `cargo build --bin code --bin delegate_mcp` first", delegate.display());
    }
    let delegate_str = delegate.to_string_lossy().into_owned();
    Ok(w.env(&[("JEV_INLINE", None), ("JEV_DELEGATE_BIN", Some(&delegate_str))]))
}

fn start_party(w: &World, mode: &str, name: &str, cols: u16, rows: u16) -> R<Pty> {
    let env = party_env(w)?;
    Pty::start(w, &["party", "--mode", mode], name, Some(env), cols, rows)
}

/// `kael party` starts in the channel of its repo.
fn wait_channel(p: &mut Pty) -> R<String> {
    wait_screen(p, "the channel of the repo", 15.0, |v| v.contains("PARTY ── # ") && !v.contains("Reconnecting"))
}

/// Starts `kael party` and goes from the channel to the board.
fn start_on_board(w: &World, mode: &str, name: &str) -> R<Pty> {
    let mut p = start_party(w, mode, name, 125, 34)?;
    to_board(&mut p)?;
    Ok(p)
}

fn to_board(p: &mut Pty) -> R {
    wait_channel(p)?;
    p.send("\x02")?;
    wait_board_connected(p)?;
    Ok(())
}

fn wait_screen(p: &mut Pty, what: &str, timeout: f64, mut pred: impl FnMut(&str) -> bool) -> R<String> {
    if !wait_until(p, |p| pred(&p.visible()), timeout)? {
        fail!("{what} within {timeout}s, got:\n{}", p.screen_tail());
    }
    Ok(p.visible())
}

fn wait_board_connected(p: &mut Pty) -> R<String> {
    wait_screen(p, "the connected kael party board", 15.0, |v| {
        v.contains("IMPORTANT") && !v.contains("Starting Kael") && !v.contains("Reconnecting")
    })
}

fn quit_ctrl_c_and_check_restore(p: &mut Pty) -> R {
    p.send("\x03")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-C should exit with 0, got {code}:\n{}", p.screen_tail());
    }
    let raw = text(&p.raw);
    let undone = |on: &str, off: &str| rfind_i(&raw, off) < rfind_i(&raw, on);
    if undone("\x1b[?1049h", "\x1b[?1049l") {
        fail!("the alternate screen was not left at exit");
    }
    if undone("\x1b[?1000h", "\x1b[?1000l") || undone("\x1b[?1006h", "\x1b[?1006l") || undone("\x1b[?1002h", "\x1b[?1002l") {
        fail!("mouse reporting was not turned off at exit");
    }
    if rfind_i(&raw, "\x1b[?25l") > rfind_i(&raw, "\x1b[?25h") || !p.vt.cursor_visible {
        fail!("the cursor was left hidden at exit");
    }
    Ok(())
}

fn open_everything(p: &mut Pty) -> R {
    p.send("e")?;
    wait_screen(p, "★ Everything chat", 10.0, |v| v.contains("★ Everything") && v.contains("ask anything"))?;
    Ok(())
}

fn parse_jsonl(path: &str) -> R<Vec<serde_json::Value>> {
    let raw = read(path)?;
    let mut out = Vec::new();
    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).map_err(|e| Fail(format!("invalid json in {path}: {e}\n{line}")))?;
        out.push(v);
    }
    Ok(out)
}

fn tool_text(msg: &serde_json::Value) -> String {
    msg["result"]["content"]
        .as_array()
        .map(|arr| arr.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default()
}

fn party_board_opens_everything_streams_answer_and_restores_terminal(w: &World) -> R {
    let mut p = start_on_board(w, "edit", "party-basic")?;
    wait_screen(&mut p, "board with the repo's channel", 10.0, |v| v.contains("IMPORTANT") && v.contains("# repo"))?;

    p.send("e")?;
    let chat = wait_screen(&mut p, "★ Everything header and empty state", 10.0, |v| {
        v.contains("★ Everything coordinator") && v.contains("ask anything")
    })?;
    if !chat.contains("★ Everything") {
        fail!("★ Everything header missing:\n{chat}");
    }

    p.send("hello everything\r")?;
    wait_screen(&mut p, "answer in ★ Everything", 20.0, |v| v.contains(ANSWER) && v.contains("✓ ready"))?;
    p.settle(1.0)?;
    let visible = p.visible();
    if visible.contains("Fake session title") || p.printed().contains("Fake session title") {
        fail!("★ Everything must not be overwritten by auto-rename:\n{visible}");
    }

    p.send("\x02")?;
    let back = wait_screen(&mut p, "Board with ★ Everything", 10.0, |v| {
        v.contains("KAEL PARTY") && v.contains("★ Everything") && v.contains("IMPORTANT")
    })?;
    if back.contains("Fake session title") {
        fail!("Board must show ★ Everything, not Fake session title:\n{back}");
    }

    p.resize(80);
    wait_screen(&mut p, "board redrawn at 80 cols without split divider", 5.0, |v| {
        !v.contains("Too small") && v.contains("Everything") && !v.contains('┊')
    })?;
    p.resize(40);
    wait_screen(&mut p, "board redrawn at 40 cols in tight layout", 5.0, |v| {
        !v.contains("Too small") && v.contains("Everything") && !v.contains("Active (")
    })?;
    if !p.still_running() {
        fail!("kael party exited unexpectedly on resize");
    }

    quit_ctrl_c_and_check_restore(&mut p)
}

fn party_lands_in_the_one_channel_of_its_repo_which_hands_out_its_tasks(w: &World) -> R {
    w.add_planner()?;
    let inside = path_in(&w.repo, "deep/er");
    std::fs::create_dir_all(&inside)?;
    let outside = path_in(&w.pids, "..");
    let start = |name: &str, dir: &str| Pty::start(w, &["party", "--mode", "edit", dir], name, Some(party_env(w)?), 125, 34);
    let (mut a, mut b) = (start("party-channel-a", &w.repo)?, start("party-channel-b", &inside)?);
    wait_channel(&mut a)?;
    wait_screen(&mut b, "the same channel from a folder in the repo", 15.0, |v| v.contains("KAEL PARTY ── # repo"))?;

    a.send("party_orchestrate\r")?;
    for p in [&mut a, &mut b] {
        wait_screen(p, "the channel's answer in both terminals", 30.0, |v| v.contains("PARTY ORCHESTRATED OK") && v.contains("✓ ready"))?;
    }
    let listed = tool_text(&parse_jsonl(&path_in(&w.pids, "planner-party-orchestrate.jsonl"))?[5]);
    if listed.matches(" channel \"").count() != 1 || !listed.contains("Child One") {
        fail!("party_list in a channel should show that one channel and its tasks:\n{listed}");
    }

    b.send("\x02")?;
    wait_board_connected(&mut b)?;
    b.send("n")?;
    wait_screen(&mut b, "new task dialog", 5.0, |v| v.contains("New task"))?;
    b.send("a task of the repo\r")?;
    wait_screen(&mut b, "the task's answer", 20.0, |v| v.contains(ANSWER) && v.contains("✓ ready"))?;
    a.send("\x02")?;
    wait_screen(&mut a, "the task under its channel", 10.0, |v| {
        let at = |what: &str| v.lines().position(|line| line.contains(what));
        v.contains("Active (2)") && at("✓ # repo").zip(at("✓ Fake session title")).is_some_and(|(channel, task)| channel < task)
    })?;

    let mut c = start("party-channel-c", &outside)?;
    wait_screen(&mut c, "Everything outside a repo", 15.0, |v| v.contains("KAEL PARTY ── ★ Everything"))?;
    for p in [&mut a, &mut b, &mut c] {
        quit_ctrl_c_and_check_restore(p)?;
    }
    Ok(())
}

fn party_everything_orchestrates_parallel_chats_via_mcp(w: &World) -> R {
    w.add_planner()?;
    let mut p = start_on_board(w, "edit", "party-orch")?;
    open_everything(&mut p)?;

    p.send("party_orchestrate\r")?;
    let screen = wait_screen(&mut p, "PARTY ORCHESTRATED OK in ★ Everything", 30.0, |v| {
        v.contains("PARTY ORCHESTRATED OK") && v.contains("✓ ready")
    })?;
    if !screen.contains("party start Child One") || !screen.contains("party start Child Two") {
        fail!("party start tool rows should render visibly (not folded):\n{screen}");
    }

    let entries = parse_jsonl(&path_in(&w.pids, "planner-party-orchestrate.jsonl"))?;
    if entries.len() < 9 {
        fail!("expected at least 9 JSON-RPC replies in planner-party-orchestrate.jsonl, got {}:\n{}", entries.len(), read(&path_in(&w.pids, "planner-party-orchestrate.jsonl"))?);
    }

    let tools: Vec<String> = entries[1]["result"]["tools"]
        .as_array()
        .ok_or_else(|| Fail(format!("tools/list missing tools array: {}", entries[1])))?
        .iter()
        .filter_map(|t| t["name"].as_str().map(String::from))
        .collect();
    for required in ["party_list", "party_read", "party_start", "party_send", "party_wait", "party_stop", "party_resolve"] {
        if !tools.iter().any(|t| t == required) {
            fail!("tools/list missing {required}: {tools:?}");
        }
    }
    for forbidden in ["party_answer", "party_set_mode"] {
        if tools.iter().any(|t| t == forbidden) {
            fail!("tools/list must not expose {forbidden}: {tools:?}");
        }
    }

    for (idx, label) in [(2, "party_start 1"), (3, "party_start 2"), (4, "party_wait"), (5, "party_list"), (6, "party_read"), (7, "party_resolve 1"), (8, "party_resolve 2")] {
        if entries[idx]["result"]["isError"] != serde_json::json!(false) {
            fail!("{label} should succeed with isError: false, got: {}", entries[idx]);
        }
    }
    let wait_text = tool_text(&entries[4]);
    if !wait_text.contains("Child One") || !wait_text.contains("Child Two") {
        fail!("party_wait should report both children:\n{wait_text}");
    }
    let read_text = tool_text(&entries[6]);
    if !read_text.contains(ANSWER) {
        fail!("party_read should return child's {ANSWER:?}, got:\n{read_text}");
    }

    p.send("\x02")?;
    wait_screen(&mut p, "Active tab hides resolved Child One and Child Two", 10.0, |v| {
        v.contains("KAEL PARTY")
            && v.contains("★ Everything")
            && v.contains("Resolved (2)")
            && !v.contains("Child One")
            && !v.contains("Child Two")
    })?;
    p.send("[")?;
    wait_screen(&mut p, "Resolved tab shows Child One and Child Two", 10.0, |v| {
        let Some((_, after_resolved)) = v.split_once("RESOLVED") else {
            return false;
        };
        v.contains("KAEL PARTY") && after_resolved.contains("Child One") && after_resolved.contains("Child Two")
    })?;

    quit_ctrl_c_and_check_restore(&mut p)
}

fn party_plan_mode_exposes_only_read_only_party_tools(w: &World) -> R {
    w.add_planner()?;
    let mut p = start_on_board(w, "plan", "party-plan")?;
    open_everything(&mut p)?;

    p.send("party_plan_check\r")?;
    wait_screen(&mut p, "PARTY PLAN CHECKED", 30.0, |v| {
        v.contains("PARTY PLAN CHECKED") && v.contains("✓ ready")
    })?;

    let entries = parse_jsonl(&path_in(&w.pids, "planner-party-plan-check.jsonl"))?;
    if entries.len() < 4 {
        fail!("expected 4 JSON-RPC replies in planner-party-plan-check.jsonl, got {}:\n{}", entries.len(), read(&path_in(&w.pids, "planner-party-plan-check.jsonl"))?);
    }

    let mut tools: Vec<String> = entries[1]["result"]["tools"]
        .as_array()
        .ok_or_else(|| Fail(format!("tools/list missing tools array: {}", entries[1])))?
        .iter()
        .filter_map(|t| t["name"].as_str().map(String::from))
        .collect();
    tools.sort();
    if tools != ["party_list", "party_read", "party_wait"] {
        fail!("Plan mode tools/list should expose only read-only party tools, got: {tools:?}");
    }
    if entries[2]["result"]["isError"] != serde_json::json!(false) {
        fail!("party_list in Plan mode should succeed, got: {}", entries[2]);
    }
    let start_refused = entries[3].get("error").is_some() || entries[3]["result"]["isError"] == serde_json::json!(true);
    if !start_refused {
        fail!("party_start in Plan mode must be refused, got: {}", entries[3]);
    }

    quit_ctrl_c_and_check_restore(&mut p)
}

fn party_two_terminals_sync_new_task_rename_and_resolve(w: &World) -> R {
    let mut a = start_on_board(w, "edit", "party-sync-a")?;

    a.send("n")?;
    wait_screen(&mut a, "New task dialog", 5.0, |v| v.contains("New task") && v.contains("What should it do?"))?;
    a.send("first party task\r")?;
    wait_screen(&mut a, "answer in Terminal A", 20.0, |v| v.contains(ANSWER) && v.contains("✓ ready"))?;

    let mut b = start_on_board(w, "edit", "party-sync-b")?;
    wait_screen(&mut b, "Terminal B board showing task from A", 15.0, |v| {
        v.contains("IMPORTANT") && !v.contains("Starting Kael") && (v.contains("first party task") || v.contains("Fake session title"))
    })?;

    a.send("/rename Custom Sync Title\r")?;
    wait_screen(&mut a, "renamed notice in Terminal A", 10.0, |v| v.contains("Custom Sync Title"))?;
    wait_screen(&mut b, "Terminal B board updated with Custom Sync Title", 10.0, |v| v.contains("Custom Sync Title"))?;

    a.send("\x02")?;
    wait_screen(&mut a, "Terminal A board before resolve", 10.0, |v| {
        v.contains("KAEL PARTY") && v.contains("Custom Sync Title") && v.contains("IMPORTANT") && v.contains("resolve")
    })?;
    a.send("r")?;
    wait_screen(&mut a, "Terminal A Active tab hides resolved task", 10.0, |v| {
        v.contains("Resolved (1)") && !v.contains("Custom Sync Title")
    })?;
    wait_screen(&mut b, "Terminal B Active tab hides resolved task", 10.0, |v| {
        v.contains("Resolved (1)") && !v.contains("Custom Sync Title")
    })?;

    a.send("[")?;
    wait_screen(&mut a, "Terminal A Resolved tab shows resolved task", 10.0, |v| {
        v.contains("● Resolved (1)") && v.contains("Custom Sync Title")
    })?;
    a.send("x")?;
    wait_screen(&mut a, "Terminal A asks to confirm delete", 5.0, |v| {
        v.contains("Press x again to delete") && v.contains("Custom Sync Title")
    })?;
    a.send("x")?;
    wait_screen(&mut a, "Terminal A shows deleted task gone", 10.0, |v| {
        v.contains("No resolved tasks.") && !v.contains("Custom Sync Title")
    })?;
    wait_screen(&mut b, "Terminal B drops deleted task from board", 10.0, |v| {
        !v.contains("Custom Sync Title") && !v.contains("Resolved (1)")
    })?;

    quit_ctrl_c_and_check_restore(&mut a)?;
    quit_ctrl_c_and_check_restore(&mut b)?;

    let mut c = start_on_board(w, "edit", "party-sync-c")?;
    c.send("[")?;
    wait_screen(&mut c, "Deleted task stays gone after reconnect", 10.0, |v| {
        v.contains("No resolved tasks.") && !v.contains("Custom Sync Title")
    })?;
    quit_ctrl_c_and_check_restore(&mut c)
}

fn party_approval_card_in_chat_and_board_inline_answer(w: &World) -> R {
    let mut p = start_on_board(w, "ask", "party-approve")?;

    p.send("n")?;
    wait_screen(&mut p, "New task dialog", 5.0, |v| v.contains("New task"))?;
    p.send("approve chat\r")?;
    let card = wait_screen(&mut p, "approval card in chat", 20.0, |v| {
        v.contains("cargo test --quiet") && v.contains("Allow once")
    })?;
    if !card.contains("Deny") {
        fail!("approval card missing Deny option:\n{card}");
    }
    p.settle(0.5)?;
    p.send("1")?;
    wait_screen(&mut p, "FAKE ALLOWED after pressing 1", 20.0, |v| v.contains("FAKE ALLOWED") && v.contains("✓ ready"))?;

    p.send("\x02")?;
    wait_board_connected(&mut p)?;
    p.send("n")?;
    wait_screen(&mut p, "New task dialog 2", 5.0, |v| v.contains("New task"))?;
    p.send("approve board\r")?;
    wait_screen(&mut p, "second approval card in chat", 20.0, |v| v.contains("cargo test --quiet") && v.contains("Deny"))?;
    p.send("\x02")?;
    let board_q = wait_screen(&mut p, "board preview showing waiting question", 10.0, |v| {
        v.contains("KAEL PARTY") && v.contains("cargo test --quiet") && v.contains("Deny")
    })?;
    if !board_q.contains("waiting") {
        fail!("board should mark waiting task:\n{board_q}");
    }
    p.settle(0.5)?;
    p.send("3")?;
    wait_screen(&mut p, "board task settled after inline Deny", 20.0, |v| {
        v.contains("KAEL PARTY") && v.contains("FAKE DENIED") && !v.contains("Allow once")
    })?;

    quit_ctrl_c_and_check_restore(&mut p)
}

fn party_realistic_turn_streaming_esc_stop_and_failed_status(w: &World) -> R {
    let mut p = start_on_board(w, "edit", "party-rich")?;
    open_everything(&mut p)?;

    p.send("realistic\r")?;
    let rich = wait_screen(&mut p, "realistic turn answer", 20.0, |v| {
        v.contains("Token::Eof") && v.contains("✓ ready")
    })?;
    if !rich.contains("cargo test parser") || !rich.contains("a.txt") {
        fail!("realistic turn missing shell command or edit diff:\n{rich}");
    }

    p.send("streamtest\r")?;
    wait_screen(&mut p, "live stream chunk 1", 10.0, |v| v.contains("STREAMCHUNKONE"))?;
    wait_screen(&mut p, "live stream chunk 2", 15.0, |v| v.contains("STREAMCHUNKTWO") && v.contains("✓ ready"))?;

    p.send("lingering\r")?;
    wait_screen(&mut p, "working indicator during lingering turn", 10.0, |v| {
        v.contains("you    lingering") && v.contains("● working")
    })?;
    p.send("\x1b")?;
    wait_screen(&mut p, "Stopped after Esc", 15.0, |v| v.contains("Stopped") || v.contains("stopped"))?;

    p.send("fail\r")?;
    wait_screen(&mut p, "failed turn error in chat", 20.0, |v| v.contains("The turn failed") && v.contains("segmentation fault"))?;
    p.send("\x02")?;
    wait_screen(&mut p, "Board showing failed status", 10.0, |v| v.contains("KAEL PARTY") && v.contains("failed"))?;

    quit_ctrl_c_and_check_restore(&mut p)
}

fn party_auto_mode_skip_and_slash_menu_probe(w: &World) -> R {
    std::fs::create_dir_all(path_in(&w.state, "kael"))?;
    std::fs::write(path_in(&w.state, "kael/auto-guard"), "on")?;
    let mut p = start_on_board(w, "auto", "party-auto-slash")?;
    open_everything(&mut p)?;

    p.send("/re")?;
    wait_screen(&mut p, "slash menu for /re", 5.0, |v| v.contains("COMMANDS") && v.contains("/rename") && v.contains("/resolve"))?;
    p.send("\t")?;
    wait_screen(&mut p, "Tab completes /rename", 5.0, |v| v.contains("› /rename"))?;
    p.send("\x15")?;
    p.settle(0.2)?;

    p.send("push --force\r")?;
    wait_screen(&mut p, "auto-mode skip notice", 20.0, |v| v.contains("skipped in auto") && v.contains("/skipped"))?;

    p.send("/skipped\r")?;
    let after_skipped = wait_screen(&mut p, "response to /skipped command", 10.0, |v| {
        v.contains("Skipped in auto mode:") && v.contains("1. Bash: git push --force")
    })?;
    if after_skipped.contains("you    /skipped") {
        fail!("/skipped must not leave a ghost pending user message in chat:\n{after_skipped}");
    }

    p.send("/skipped 1\r")?;
    wait_screen(&mut p, "/skipped 1 runs the skipped command", 20.0, |v| {
        v.contains("FAKE PUSHED") && v.contains("✓ ready")
    })?;

    quit_ctrl_c_and_check_restore(&mut p)
}

fn party_board_filter_inline_reply_help_and_reconnect_persistence(w: &World) -> R {
    let mut p = start_on_board(w, "edit", "party-triage-1")?;

    p.send("n")?;
    wait_screen(&mut p, "new task 1", 5.0, |v| v.contains("New task"))?;
    p.send("alpha job\r")?;
    wait_screen(&mut p, "alpha answer", 20.0, |v| v.contains(ANSWER) && v.contains("✓ ready"))?;
    p.send("/rename Alpha Task\r")?;
    wait_screen(&mut p, "alpha renamed", 10.0, |v| v.contains("KAEL PARTY ── Alpha Task"))?;

    p.send("\x02")?;
    wait_screen(&mut p, "board after alpha", 10.0, |v| v.contains("Active (2)") && v.contains("Alpha Task"))?;
    p.send("n")?;
    wait_screen(&mut p, "new task 2", 5.0, |v| v.contains("New task"))?;
    p.send("beta job\r")?;
    wait_screen(&mut p, "beta answer", 20.0, |v| v.contains("you    beta job") && v.contains(ANSWER) && v.contains("✓ ready"))?;
    p.send("/rename Beta Task\r")?;
    wait_screen(&mut p, "beta renamed", 10.0, |v| v.contains("KAEL PARTY ── Beta Task"))?;

    p.send("\x02")?;
    wait_screen(&mut p, "both tasks on board", 10.0, |v| v.contains("Active (3)") && v.contains("Alpha Task") && v.contains("Beta Task"))?;

    p.send("/alpha")?;
    let filtered = wait_screen(&mut p, "filtered board", 5.0, |v| {
        v.contains("/ alpha") && v.contains("Alpha Task") && !v.contains("Beta Task")
    })?;
    if !filtered.contains("IMPORTANT") {
        fail!("filtered board missing IMPORTANT section:\n{filtered}");
    }
    p.send("\x1b")?;
    wait_screen(&mut p, "filter cleared", 5.0, |v| v.contains("Alpha Task") && v.contains("Beta Task"))?;

    p.send("?")?;
    wait_screen(&mut p, "help overlay", 5.0, |v| v.contains("Keys") && v.contains("new task"))?;
    p.send("\x1b")?;
    wait_screen(&mut p, "help closed", 5.0, |v| !v.contains("Esc  close") && v.contains("Alpha Task"))?;

    p.send("i")?;
    wait_screen(&mut p, "inline reply box", 5.0, |v| v.contains("REPLY TO TASK"))?;
    p.send("board followup\r")?;
    wait_screen(&mut p, "inline reply closes box", 10.0, |v| !v.contains("REPLY TO TASK") && v.contains("Alpha Task"))?;
    p.send("\r")?;
    wait_screen(&mut p, "inline reply delivered to chat", 20.0, |v| {
        v.contains("you    board followup") && v.contains(ANSWER) && v.contains("✓ ready")
    })?;
    p.send("\x02")?;
    wait_screen(&mut p, "back on board after inline reply", 10.0, |v| v.contains("Active (3)") && v.contains("Alpha Task"))?;

    quit_ctrl_c_and_check_restore(&mut p)?;

    let mut p2 = start_on_board(w, "edit", "party-triage-2")?;
    wait_screen(&mut p2, "reconnected board keeps both tasks", 15.0, |v| {
        v.contains("KAEL PARTY") && v.contains("Alpha Task") && v.contains("Beta Task")
    })?;
    quit_ctrl_c_and_check_restore(&mut p2)
}

fn party_no_color_narrow_too_small_and_piped_mode(w: &World) -> R {
    let mut env = party_env(w)?;
    env.insert("NO_COLOR".into(), "1".into());
    let mut p = Pty::start(w, &["party", "--mode", "edit"], "party-nocolor", Some(env), 125, 34)?;
    to_board(&mut p)?;
    let raw = text(&p.raw);
    for seq in ["\x1b[38;", "\x1b[48;", "\x1b[31m", "\x1b[32m", "\x1b[33m"] {
        if raw.contains(seq) {
            fail!("NO_COLOR=1 emitted color escape {seq:?}");
        }
    }
    quit_ctrl_c_and_check_restore(&mut p)?;

    let mut small = start_party(w, "edit", "party-too-small", 30, 8)?;
    wait_screen(&mut small, "Too small screen at 30x8", 10.0, |v| v.contains("Too small"))?;
    quit_ctrl_c_and_check_restore(&mut small)?;

    let mut compact = start_party(w, "edit", "party-compact", 40, 10)?;
    wait_channel(&mut compact)?;
    compact.send("\x02")?;
    wait_screen(&mut compact, "Compact board at 40x10", 10.0, |v| v.contains("1 task") && v.contains("# repo") && !v.contains("Too small"))?;
    quit_ctrl_c_and_check_restore(&mut compact)?;

    let cli = run_cli_with(w, &["party", "--mode", "edit"], Some(party_env(w)?), Some("/board\n/quit\n"), 20)?;
    if cli.code != 0 {
        fail!("piped kael party exited with {}: {}\n{}", cli.code, cli.stdout, cli.stderr);
    }
    if cli.stdout.contains('\x1b') || cli.stderr.contains('\x1b') {
        fail!("piped kael party emitted ANSI escape bytes:\nstdout={:?}\nstderr={:?}", cli.stdout, cli.stderr);
    }
    let sent = run_cli_with(w, &["party", "--mode", "edit"], Some(party_env(w)?), Some("/mode plan\nmake a plan\n"), 20)?;
    let mut later = Pty::start(w, &["party"], "party-after-pipe", Some(party_env(w)?), 125, 34)?;
    wait_screen(&mut later, "a piped mode and message in the channel", 20.0, |v| v.contains("you    make a plan") && v.contains(ANSWER) && v.contains("plan mode"))
        .map_err(|e| Fail(format!("{}\nthe pipe said: {}", e.0, sent.stdout)))?;
    quit_ctrl_c_and_check_restore(&mut later)?;
    Ok(())
}

fn party_cross_chat_send_and_stop_via_mcp(w: &World) -> R {
    w.add_planner()?;
    let mut p = start_on_board(w, "edit", "party-steer")?;
    open_everything(&mut p)?;

    p.send("party_steer_stop\r")?;
    wait_screen(&mut p, "PARTY STEER STOP OK", 35.0, |v| {
        v.contains("PARTY STEER STOP OK") && v.contains("✓ ready")
    })?;

    let entries = parse_jsonl(&path_in(&w.pids, "planner-party-steer-stop.jsonl"))?;
    let stop_entry = entries
        .iter()
        .find(|e| tool_text(e).contains("stopped running"))
        .ok_or_else(|| Fail(format!("expected party_stop to stop running slow child, got:\n{}", read(&path_in(&w.pids, "planner-party-steer-stop.jsonl")).unwrap_or_default())))?;
    if stop_entry["result"]["isError"] != serde_json::json!(false) {
        fail!("party_stop failed: {stop_entry}");
    }
    let read_entry = entries
        .iter()
        .find(|e| tool_text(e).contains("second step"))
        .ok_or_else(|| Fail(format!("party_read should include steered follow-up message:\n{}", read(&path_in(&w.pids, "planner-party-steer-stop.jsonl")).unwrap_or_default())))?;
    if read_entry["result"]["isError"] != serde_json::json!(false) {
        fail!("party_read failed: {read_entry}");
    }
    for (idx, e) in entries.iter().enumerate().skip(2) {
        if e["result"]["isError"] != serde_json::json!(false) {
            fail!("JSON-RPC entry {idx} failed: {e}");
        }
    }

    quit_ctrl_c_and_check_restore(&mut p)
}

fn party_mode_persistence_no_silent_escalation_and_team_cap(w: &World) -> R {
    let state = w.jev_state();
    std::fs::create_dir_all(&state)?;
    std::fs::write(Path::new(&state).join("mode"), "auto\n")?;
    let mut p = start_on_board(w, "plan", "party-mode-1")?;

    p.send("n")?;
    wait_screen(&mut p, "new plan task dialog", 5.0, |v| v.contains("New task") && v.contains("plan mode"))?;
    p.send("keep me safe\r")?;
    wait_screen(&mut p, "plan task answer", 20.0, |v| v.contains(ANSWER) && v.contains("✓ ready") && v.contains("PLAN"))?;
    p.send("/rename Safe Task\r")?;
    wait_screen(&mut p, "Safe Task renamed", 10.0, |v| v.contains("KAEL PARTY ── Safe Task"))?;

    p.send("/mode ask\r")?;
    wait_screen(&mut p, "mode switched to ASK", 10.0, |v| v.contains("ASK") && v.contains("ask mode"))?;
    quit_ctrl_c_and_check_restore(&mut p)?;

    for pid in w.daemons() {
        let _ = std::process::Command::new("kill").args(["-TERM", &pid.to_string()]).status();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !w.daemons().is_empty() {
        std::thread::sleep(Duration::from_millis(50));
    }

    let env = party_env(w)?;
    let mut p2 = Pty::start(w, &["party"], "party-mode-2", Some(env), 125, 34)?;
    to_board(&mut p2)?;
    wait_screen(&mut p2, "reconnected board with Safe Task and AUTO default", 15.0, |v| v.contains("Safe Task") && v.contains("AUTO"))?;
    p2.send("j\r")?;
    let opened = wait_screen(&mut p2, "Safe Task keeps ASK mode without escalation", 15.0, |v| {
        v.contains("KAEL PARTY ── Safe Task") && v.contains("ASK") && v.contains("ask mode")
    })?;
    if opened.contains("auto mode") || opened.contains("edit mode") {
        fail!("opening Safe Task without --mode escalated its mode:\n{opened}");
    }
    quit_ctrl_c_and_check_restore(&mut p2)?;

    let kael_dir = Path::new(&w.repo).join(".kael");
    std::fs::create_dir_all(&kael_dir)?;
    std::fs::write(kael_dir.join("team.json"), r#"{"max_profile":"careful"}"#)?;

    let mut p3 = start_on_board(w, "auto", "party-team-cap")?;
    p3.send("n")?;
    wait_screen(&mut p3, "new task under team cap", 5.0, |v| v.contains("New task"))?;
    p3.send("capped job\r")?;
    let capped = wait_screen(&mut p3, "team.json caps auto to ask", 20.0, |v| {
        v.contains(ANSWER) && v.contains("✓ ready") && v.contains("ask mode") && v.contains(".kael/team.json limit; using ask")
    })?;
    if capped.lines().any(|l| l.trim_start().starts_with("AUTO ")) {
        fail!(".kael/team.json careful cap failed to clamp auto mode:\n{capped}");
    }
    quit_ctrl_c_and_check_restore(&mut p3)
}

fn party_interactive_slash_menu_and_alt_enter_backslash(w: &World) -> R {
    let mut p = start_on_board(w, "edit", "party-slash-ux")?;
    open_everything(&mut p)?;

    p.send("/")?;
    wait_screen(&mut p, "interactive slash menu", 5.0, |v| {
        v.contains("COMMANDS") && v.contains("↑↓ PICK") && v.contains("/board")
    })?;

    p.send("\x1b[B")?;
    wait_screen(&mut p, "down arrow highlights /everything", 5.0, |v| v.contains("▸ /everything"))?;
    p.send("\x1b")?;
    wait_screen(&mut p, "Esc dismisses slash menu", 5.0, |v| !v.contains("COMMANDS"))?;

    p.send("/ne")?;
    wait_screen(&mut p, "/ne shows /new match", 5.0, |v| v.contains("COMMANDS") && v.contains("/new"))?;
    p.send("\r")?;
    wait_screen(&mut p, "Enter on /ne closes menu and completes /new", 5.0, |v| {
        !v.contains("COMMANDS") && v.contains("› /new") && !v.contains("There is no /ne")
    })?;
    p.send("x")?;
    wait_screen(&mut p, "trailing space after /new was inserted", 5.0, |v| v.contains("› /new x"))?;
    p.send("\x15")?;

    p.send("keep_slash\\")?;
    p.send("\x1b\r")?;
    p.send("line2")?;
    let multi = wait_screen(&mut p, "Alt-Enter preserves trailing backslash", 5.0, |v| {
        v.contains("keep_slash\\") && v.contains("line2")
    })?;
    if !multi.contains("keep_slash\\") {
        fail!("Alt-Enter deleted literal trailing backslash:\n{multi}");
    }
    p.send("\r")?;
    wait_screen(&mut p, "multiline message answered", 20.0, |v| v.contains(ANSWER) && v.contains("✓ ready"))?;

    quit_ctrl_c_and_check_restore(&mut p)
}

fn party_daemon_sigterm_cleans_up_address_and_reconnects(w: &World) -> R {
    let mut p = start_on_board(w, "edit", "party-sigterm-1")?;
    open_everything(&mut p)?;
    p.send("before sigterm\r")?;
    wait_screen(&mut p, "answer before sigterm", 20.0, |v| v.contains(ANSWER) && v.contains("✓ ready"))?;
    quit_ctrl_c_and_check_restore(&mut p)?;

    let pids = w.daemons();
    if pids.is_empty() {
        fail!("expected at least one running daemon address file before SIGTERM");
    }
    for pid in &pids {
        let status = std::process::Command::new("kill").args(["-TERM", &pid.to_string()]).status()?;
        if !status.success() {
            fail!("failed to send SIGTERM to daemon pid {pid}");
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !w.daemons().is_empty() {
        std::thread::sleep(Duration::from_millis(50));
    }
    if !w.daemons().is_empty() {
        fail!("SIGTERM did not cleanly remove daemon address files: {:?}", w.daemons());
    }

    let mut p2 = start_on_board(w, "edit", "party-sigterm-2")?;
    wait_screen(&mut p2, "fresh daemon boots after SIGTERM and restores Everything", 15.0, |v| {
        v.contains("KAEL PARTY") && v.contains("★ Everything")
    })?;
    quit_ctrl_c_and_check_restore(&mut p2)
}
