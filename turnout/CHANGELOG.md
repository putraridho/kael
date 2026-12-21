# Turnout changelog

Turnout is jev-code in a desktop window. It uses jev-code's engine, sessions, sign-ins and
settings, so the terminal and the window work on the same things.

## 0.1.0

The first release.

- **One session in both places.** A session open in jev-code and in Turnout follows new turns
  live in both, shows where a turn is running, and lets only one of them send at a time.
- **Questions and approvals wherever you are.** Claude, Codex, Antigravity and DeepSeek can ask
  you questions, and MCP servers can ask for a form; each shows on one card with buttons, ticks
  for several answers, an Other box and Skip. A turn running in the terminal shows its
  approvals and questions in Turnout too: answer in either place and the first answer counts.
- **The same choices as jev-code.** Mode (ask, edit, plan, auto), model, effort and helpers are
  kept in jev-code's own files, so a change in one is the other's next default. "Always allow"
  saves the same rules jev-code does.
- **Everything a turn does, readable.** What you sent, where it was routed and why, each tool
  step with lines added and removed, failed steps, the answer as it streams and how the turn
  ended. Review changes file by file and undo the last turn's edits.
- **Commit and open a pull request from the Changes view.** The AI does the git work with the
  same instructions as jev-code's /commit and /pr: it commits in the repository's own style,
  never pushes a commit on its own, and opens the pull request with gh when gh is signed in.
- **Plans, context and cost in the side panel.** Each plan's use and reset time, how full the
  chat is with a Compact button, and the tokens and time this window's turns used. Panels fold
  away, and a narrow window folds the panel into one line.
- **Attachments.** Add files and pictures, preview them, and see them on the message you sent.
- **Mouse first, standard keys.** Enter sends, Shift-Enter adds a line, Esc stops, Cmd-N (Ctrl-N)
  starts a session, Cmd-, (Ctrl-,) opens settings. Text size is a setting, with Cmd-+ and Cmd--.
- **Your look.** Text size, a separate size for code and commands, a light or dark theme (or
  the system's), and compact or comfortable spacing, all in Settings.
- **Progress you can read.** When the AI keeps a plan, the running turn shows "Step 4 of 5"
  with a progress line. The side panel folds into Usage, Workers and Files, and the sessions
  list counts active sessions and has a search.
- **A queue you can change.** Each queued message has a pencil that takes it back into the
  message box to edit, and an X to drop it.
- **When no model can finish.** The card lists each model that was tried and what went wrong,
  and the models skipped because they aren't ready.
- **More in the session menu.** Add a tag (the same tags as jev-code's /sessions), show the
  model's reasoning, choose how each turn's changes are checked (Auto or Off, as /verify), and
  open the session's folder in jev-code in a terminal. A new session starts on Ask.
- **Calm motion.** The side panels slide open and shut, menus, cards, new turns and notes fade
  and settle into place, and switching views or settings pages fades over. Each move plays once
  and takes about a fifth of a second; nothing loops.
- **Installers** for macOS (Apple Silicon and Intel), Windows (64-bit) and Linux (x86_64 and
  ARM64: .deb, .rpm and AppImage).
