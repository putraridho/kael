//! The lists of shortcuts Kael shows: `/keys` and `/help`, and the two of `kael party`.

use crate::domain::kbd::{cap, text, word};

/// The chat's keys, as `(key, what it does)`.
pub const KEYS: [(&str, &str); 27] = [
    (word::ENTER, "send; while a turn runs, a message waits for it and a command runs at once"),
    (word::SHIFT_ENTER, text!("new line inside your message (also ", word::ALT_ENTER, ", ", word::CTRL_J, ", or \\ then ", word::ENTER, ")")),
    ("/", text!("open the command menu, with your custom commands after Kael's: ", cap::UP_DOWN, " choose, ", word::TAB, " complete, ", word::ENTER, " run, ", word::ESC, " close")),
    (word::CTRL_P, "open the command menu (on an empty box, as / does)"),
    (word::CTRL_N, "start a new session (as /new does)"),
    (word::LEFT, text!("full screen, on an empty box: go to your workers (`/agents` lists them all); ", cap::UP_DOWN, " choose, ", word::ENTER, " open, ", word::ESC, " back")),
    (word::CTRL_T, "full screen: watch the worker that needs you, else the newest; again for the next that needs you, or back"),
    (word::CTRL_DOT, text!("full screen (", word::ALT_DOT, " where the terminal can't send ", word::CTRL_DOT, "): jump to what needs you: a hidden question, a worker that needs you, then `/skipped`")),
    (word::ALT_E, "full screen: fold or unfold the newest collapsible block (a click on its ▸ or ▾ row does it too)"),
    (word::CTRL_O, text!("go to the plan beside the chat: ", cap::UP_DOWN, " choose, e edit, a add, d remove, ", word::SPACE, " done, s skip, J/K move, ", word::ESC, " back")),
    (word::CTRL_G, "start building the plan: leaves Plan mode for the mode you were in before"),
    (word::ALT_G, "auto-build the plan across turns until done (again to stop)"),
    (word::ALT_O, "open the first link from the last answer in your browser"),
    ("@", "pick a file or folder to point the agent at"),
    (word::ESC, "stop the running turn; what you typed is sent right after (queue kept); on an empty box, stop your workers"),
    (word::CTRL_C, "stop the running turn and drop the queue; on the box, clear it; twice on an empty box to exit"),
    (word::CTRL_D, "exit (on an empty box)"),
    (word::CTRL_V, "paste a copied image, file selection or text (Linux: wl-clipboard or xclip)"),
    (text!(word::UP, " / ", word::DOWN), "earlier and later messages"),
    (word::CTRL_R, "search earlier messages for what is typed"),
    (word::RIGHT, "take the dim suggestion: the step the last answer offered, or the rest of an earlier message"),
    (word::CTRL_L, "clear the screen"),
    (word::SHIFT_TAB, "cycle the mode: ask, plan, auto"),
    ("!command", "run it in the shell; the output goes with your next message"),
    ("?", "on an empty box: the key cheat sheet (also /keys)"),
    (text!(word::ESC, ", then h j k l"), "vim input mode (start with JEV_VIM=1): normal-mode keys, i/a/o to type again"),
    ("drop a file", "drag a file or image into the terminal to attach it"),
];

/// The keys of `kael party`'s board.
pub const BOARD: &[(&str, &str)] = &[
    (text!(cap::UP_DOWN, " j k"), "move"),
    ("[ ] h l", "switch tab"),
    ("/", "filter tasks"),
    (word::ENTER, "open the task"),
    ("i", "reply to task"),
    ("1-9", "answer question"),
    ("n", "new task"),
    ("e", "Everything coordinator"),
    ("a", "accept a suggestion"),
    ("x x", "dismiss or delete resolved"),
    ("r", "resolve or reopen"),
    (word::SHIFT_TAB, "mode for new tasks"),
    ("w", "watch in a browser"),
    (text!(word::CTRL_B, " ", word::ALT_B), "back to the task"),
    ("q", "leave, tasks keep running"),
];

/// The keys of an open task in `kael party`.
pub const TASK: &[(&str, &str)] = &[
    (text!(word::CTRL_B, " ", word::ALT_B), "board (or /board)"),
    ("/everything", "coordinator chat"),
    (word::ALT_A, "inspect sub-agents"),
    (word::ALT_UP_DOWN, "switch task"),
    ("1-9", "answer the question"),
    ("/answer", "answer in your words"),
    (word::SHIFT_TAB, "change this task's mode"),
    ("/mode", "ask, edit, plan or auto"),
    ("/skipped", "calls skipped in auto"),
    (word::ESC, "stop the turn"),
    (word::CTRL_V, "paste text or image"),
    ("/copy", "copy last answer"),
    (word::ALT_ENTER, "new line"),
    (word::UP, "your last messages"),
    (text!(word::PAGE_UP, " ", word::PAGE_DOWN), "scroll"),
    ("/new /open", "another task"),
    ("/rename", "rename this task"),
    ("/resolve", "mark it done"),
    ("/delete", "delete a resolved task"),
    ("/quit", "leave, it keeps running"),
];
