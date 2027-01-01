# Shortcut reference

`/help` shows the same table; it is generated from one list in `crates/common/shared/src/domain/kbd/shortcuts.rs`.

Kael names keys as the keyboard of your system does. This page uses the names on Windows and Linux; on a Mac
Kael shows `Return` for Enter, `Option` for Alt, `Delete` for Backspace and `Fn-Delete` for Delete. Ctrl, Shift, Tab and
Esc are the same everywhere (Kael never uses Command). Over SSH you see the names of the system that Kael runs on.

| Key                            | What it does                                                                                                                                  |
| ------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------- |
| Enter                          | Send; while a turn runs, a message waits for it and a command runs at once                                                                    |
| Shift-Enter                    | New line inside the message (also Alt-Enter, Ctrl-J, or `\` then Enter; `/terminal-setup` makes Shift-Enter work in your terminal)            |
| `/`                            | Command menu: Up/Down choose, Tab complete, Enter run, Esc close                                                                              |
| Ctrl-P                         | Command menu, as `/` on an empty box                                                                                                          |
| Ctrl-N                         | New session, as `/new`                                                                                                                        |
| Ctrl-T                         | Full screen: watch the worker that needs you, else the newest; again for the next that needs you, or back                                     |
| Ctrl-. (or Alt-.)              | Full screen (Alt-. where the terminal can't send Ctrl-.): jump to what needs you: a hidden question, a worker that needs you, then `/skipped`                                              |
| Alt-E                          | Full screen: fold or unfold the newest collapsible block (a click on its ▸ or ▾ row does it too)                                              |
| In a picker or list            | Up/Down or Ctrl-P/Ctrl-N move, PageUp/PageDown, Home/End, Enter choose, Esc close (Ctrl-P and Ctrl-N move here; `/resume` differs, below)      |
| `/resume` list (full screen)   | Type to search; Ctrl-P pins or unpins, Ctrl-T tags, Delete archives the selected session                                                      |
| `/agents` list (full screen)   | Up/Down choose, Enter opens a worker or flips the switch, `y`/`n` answer its question, `s` and `s` again stops it, `/` finds, Esc closes           |
| `@`                            | Pick a file or folder to point the agent at                                                                                                   |
| Esc                            | Stop the running turn; what you typed is sent right after. While workers run (full screen) it opens a STOP menu; Esc again stops the turn     |
| Esc on an empty box, no turn   | While workers run: the STOP menu in the full screen, otherwise Esc again within 5 seconds stops them                                          |
| Ctrl-C                         | Stop the running turn and drop the queue; clears the box; twice on an empty box exits                                                         |
| Ctrl-D                         | Exit (empty box)                                                                                                                              |
| Up / Down                      | Earlier and later messages                                                                                                                    |
| Ctrl-R                         | Search earlier messages                                                                                                                       |
| Right                          | Take the dim suggestion: the next step the last answer offered (empty box), or the rest of an earlier message that starts with what you typed |
| PageUp / PageDown, mouse wheel | Scroll the chat back and forward (full-screen layout)                                                                                         |
| Ctrl-Home / Ctrl-End           | Jump to the start / the end of the chat                                                                                                       |
| Ctrl-L                         | Clear the screen                                                                                                                              |
| Ctrl-O                         | Go to the plan beside the chat: Up/Down choose, `e` edit, `a` add, `d` remove, Space done, `s` skip, `J`/`K` move, Esc back                   |
| Ctrl-G                         | Start building the plan: leaves plan mode for the mode you were in before                                                                     |
| Alt-G                          | Auto-build the plan across turns until done (press again to stop)                                                                             |
| Alt-O                          | Open the first link from the last answer in your browser                                                                                      |
| Shift-Tab                      | Cycle the mode: ask, edit, plan, auto                                                                                                         |
| `!command`                     | Run in the shell; the output goes with your next message                                                                                      |
| Mouse drag / Shift-drag        | Full screen: drag selects and copies text; hold Shift while dragging to bypass Kael's mouse capture and use your terminal's own selection      |

## Commands added in 1.0.0

`/profile [name]`, `/team`, `/audit [n]`, `/history`, `/bench`, `/replay [n]`.
