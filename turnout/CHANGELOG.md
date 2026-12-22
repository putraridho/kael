# Turnout changelog

Turnout is Kael (formerly jev-code) in a desktop window. It uses Kael's engine, sessions,
sign-ins and settings, so the terminal and the window work on the same things.

## Unreleased

- **Several chats work at once.** Go to another chat, start a new one or open another folder while a turn runs: it goes on behind, and what it writes, asks or fails at lands in its own chat. Each chat keeps its own queue, draft, attached files, half-given answers, mode and model, notices and place in the conversation, and Stop ends only the chat you are in. An approval or question asked behind waits for you, and a press meant for something else as you arrive doesn't answer it. A mode or model you pick is what the next new chat starts with; chats already going keep theirs.
- **A saved chat opens at once.** Its turns show from the store in the next frame, without waiting for every AI's sign-in check, which took up to five seconds. A message you send before the AIs are checked waits for them, says so after a moment, and can be stopped. One slow check no longer fails your first message, and opening more chats doesn't run the checks again.
- **"Put files back" never undoes another chat's work.** When two chats changed the same file at the same time it changes nothing and names the file, and while another chat is still working in the folder it asks you to wait.
- **Closing Turnout ends what it started.** Running turns and `!commands` in every chat are stopped when the window closes or the computer logs out, with nothing left running, and the chats say they were stopped.
- **Your chats are sorted by folder, and you can find any of them.** The panel at the left has a search field (Ctrl+F or Cmd+F) that looks through titles, folders and tags as you type, and through everything said in the chats. Chats that run, wait for you or ended while you were in another one come first, under Active, with what each is doing; then the ones you pinned; then one group for each folder, the newest five of each until you ask for the rest. Folders of the same name show the folder they are in. Opening a chat moves nothing in the list, rows are all the same height, and a closed folder, the panel's width and whether it's open are kept for next time.
- **Rename, pin, archive and delete any chat from the list, one or many.** Every row has a menu, behind "…", a right-click or the menu key. Ctrl- or Cmd-click, Shift-click or Select picks several, with Archive and Delete under the list. Archiving can be undone, archived chats wait under Archived to be restored or deleted, and Delete asks once first. A chat that is still running is left alone. The whole list works from the keyboard: the arrows, Enter, F2 to rename, Delete, and Shift with the arrows to pick.
- **Streaming text reads calmly again.** Words fade in over 400 ms instead of 90 and come in at a steadier pace. While an answer comes in, some room is kept free under it: the text fills it with nothing moving, then the conversation goes up once to make more. New words are always in view, and the end of an answer moves nothing.
- **`!command` runs a shell command from the message box, as in the terminal.** Type `!git status` and Enter: the command runs in the session's folder as a turn of one step, its output (stdout and stderr together) streams under the row as it prints, Stop ends it with everything it started, and a failed one shows its exit state. What it printed goes ahead of your next message so the AI knows. It needs no approval, since you typed it. `!!` at the start is an ordinary message. A shell run is not saved with the session yet, so a reopened session doesn't show it.
- **Selecting text no longer closes the app, and Stop always stops.** Dragging a selection near the top or bottom of the conversation scrolls it as meant instead of closing Turnout. Stop ends the turn on the first press whatever is selected or open. Esc still lets go of selected text first, but a plain click no longer counts as a selection.
- **Re-opening a session from the left panel shows it at once.** Switching sessions no longer fades the conversation in from invisible, keeps each visited session's laid-out turns and parsed answers so coming back is instant, opens where you left off without flashing the bottom first, and scrolls straight to the end when you click the session that's already open. The chat header (session title, tags, start time and `…` menu) now stays pinned at the top of the conversation instead of scrolling out of view, and "Put files back to before this turn" sits flush left instead of leaving a gap for the hidden Copy button.
- **You can see at a glance that a turn is running.** Three small dots beside the working line ride a slow wave, one round every 3.7 seconds, and a soft light crosses the words of what is running in the same time. When the turn ends the dots draw together and the mark for how it ended takes their place in half a second. Scrolled up while a turn runs, the round arrow shows three slow dots until you point at it. Everything keeps that one slow pace, the light changes too little to count as a flash, and with reduced motion it all stands still.
- **A session opens where you left it.** Go to another session and back, and the conversation is where you were reading. If something came in there since, from another window or the terminal, a "New" line sits above it, and a session you left at its end opens on that line. A session you haven't opened in this window still opens at its end.
- **The working line rolls over instead of flipping.** The words above the message box and at the top of the step list roll up to the next ones in a fifth of a second, at most twice a second, and only the part that changed moves. Between two steps the last one stays named, so the line no longer blinks back to a bare "Working". A think longer than half a minute reads "Still thinking". The time sits at the right end, where it never shifts, and messages you queue grow in.
- **Buttons come in when you need them.** Copy under an answer and on a code block fades in once the pointer rests there, and leaves quickly; its room is always kept, so nothing shifts, and Tab shows it at once. Put files back always shows. When you scroll up, a round arrow over the conversation takes you back to the newest text in one short glide. Stop fades in and out, and every button looks pressed while you hold it.
- **New words fade in.** An answer comes in a whole word at a time, and each word goes from invisible to full once, in under half a second, without moving. The fade goes by time, so a pause in the answer no longer leaves its last words faint, and it covers headings, quotes, code and tables too. A word no longer starts on one line and jumps to the next.
- **Your message pops in and stays near the top.** A message you send comes up into place in under half a second, a hair past its size and back, and glides to near the top of the view. The room below it is for the reply, so text comes in without pushing anything up until it fills the view. The conversation's moves take the same time on a 60 Hz and a 120 Hz screen, and another session fades in once as one piece.
- **You can see when the AI has finished.** A status line sits just above the message box, under the newest text and always in view: "Thinking", "Working" with the step it's on, or "Writing" with the time so far while a turn runs; "Needs you" when a question or approval waits below; and once the turn ends, "Done · Your turn", "Stopped" or "Failed" with the reason, until the next message. It never moves or blinks.
- **Streaming text holds still.** While an answer comes in, the conversation no longer nudges the whole text up for every new line, which at Claude's speed moved it about 16 times a second and could read as flicker. It now holds still until about a third of a screen is waiting below, then glides down once (jumps, with reduced motion). The bright block that hopped along the line being written is gone. A question or approval card that docks is still brought into view at once.
- **Rows and blocks open the way Claude's own app opens them.** Reasoning, a step's details, a folded list of steps and a model switch's details grow and fade together in a fifth of a second, and close the same way, instead of appearing in one jump. A new step, a note and the files a turn changed grow in, and older steps fold away as new ones come. A step that ran opens on a click to its whole command and the last lines it printed, not only a failed one. The thought on the live reasoning line rolls over to the next one, at most twice a second, and a finished one reads "Thought for 12s". The plan's thin line glides to its new length.
- **Motion follows your computer.** Settings > Appearance > Motion has a System choice, now the default: when your computer asks for less motion, Turnout shows everything at once. Full and Reduced work as before, and a choice you already made is kept.
- **Reasoning shows the way Claude's own app shows it.** Every turn with reasoning has a small Reasoning row above its steps. While the model thinks it reads "Thinking" with the thought it's on; once it answers it reads "Reasoning" with where it started, and stays closed. A click opens the whole text, each block under its bold title, and another click closes it. "Open the model's reasoning" in the session menu (the terminal's `/thinking`) now only decides whether the rows start open. A reopened session keeps its turns' reasoning, split back into paragraphs.
- **Page Up and Page Down scroll.** Page Up and Page Down (Fn-Up and Fn-Down on a Mac) move the conversation, the Changes view or Settings a screen at a time, even while you're typing a message. Paging up stops following new text; paging back to the end follows it again.
- **Fixes from the third check.** The Changes view scrolls again, so long diffs, their "Show more lines" and the files after them can be reached, and a file row, file chip or edit step opens Changes at that file's diff; in a narrow window its buttons move under the title instead of breaking the word "Changes". A draft typed in a new session is kept when you open another session: the new session stays in the list as "Draft: …" until you go back to it. One Esc closes Settings however you opened it. After Skip, Next or Back the keyboard is in the message box, so a second Enter can no longer decline a whole form. A reopened Commit or Open PR turn shows "Commit the changes" or "Open a pull request", as it did while it ran.
- **Reopened sessions look as they did.** Steps keep their names instead of showing raw tool output, a turn you stopped reads as stopped (not failed, with no made-up time), and the Cost and Context panels stay. Changed-line counts come from the real diff, so they no longer grow every turn and a file you put back drops out. A retried answer no longer keeps text from the model that failed, step paths are relative to the folder, and text with letters like "ï" inside `code` no longer closes the app while it streams. A reopened session counts the tokens each turn spent and how full the context was, shows a turn that failed on two models once with the reason it failed, step and file counts match the Changes view, and "Put files back" is only offered while there is something to put back.
- **Stop and approvals never wait.** Approving, answering or stopping a turn now works at once, even after you rename or reopen the session while it runs.
- **Your draft is safe.** Ctrl+K and arrowing through past messages no longer wipe what you're typing, Ctrl+Z and Ctrl+Shift+Z undo and redo, and typing always lands in the message box after a click, closing Settings or a new session; Tab moves between controls. Stop stops the text at once, Esc cancels a rename, file chips and failed steps open what they name, code blocks have a Copy button, and the sun/moon button switches light and dark. Each session keeps its own unsent draft; Undo goes back a word or a pause at a time and Up/Down no longer swap an answer for an old message; Enter runs a /command only when you typed its name (/changes opens Changes, it never starts a commit); a rename is kept when you click or Tab away and long titles scroll on one line; Tab also reaches Ask, session rows, the folder and Details rows, shows a clear ring, scrolls what it reaches into view, and Esc gives typing back to the message box.
- **Forms from connected tools work by clicking.** Picking a labelled or multi-choice answer sends what the tool asked for, each answer is checked as you give it with the reason beside it, a wrong answer no longer clears the others, Skip skips just that question, and a form that had to be cancelled says why. Back, Alt-Left or a click on the dashes at the top shows an earlier question with its answer kept; Tab, Up, Down and Space reach every choice and button on a question or approval card; a click on a choice replaces a typed answer; a closed list no longer offers "Something else"; Always allow says what it allows in plain words; and what you tell the AI with a no, or a form a tool takes back, shows in the turn.
- **Cards and menus that match.** Approval, question and form cards share one layout with one main button, disabled buttons look disabled, menus have a visible shadow, corners follow one scale and What's new shows formatted text. The model line says plainly why a model was picked (the details are in Details > Why this model), the usage-limit card says once that Claude hit its limit, which AIs were skipped and when Claude is back, and Details opens in narrow windows. The conversation keeps its newest lines in view above a docked card or the workers panel, and follows quick turns to their end; notes read in plain words; every AI shows on the "No model" card; the Sessions count matches the list; menus open beside their row and inside the window, Esc closes only the menu, tooltips stay out of open menus, pinned sessions show a pin, and file rows and links light up under the pointer.
- **Smoother long answers, and no pictures fetched behind your back.** Earlier answers are drawn from a cache and files are read off the screen's thread, so streaming stays smooth in long sessions. A picture from the web in an answer loads only when you press Load picture, and never from this computer or your local network. Turns far off screen are no longer drawn each frame, so a session with many long turns streams as smoothly as a new one. A picture inside a sentence shows as a chip you press to see it, under the same rules; a missing picture says which file it looked for; file sizes read the same before and after sending; the Attach button says when the file picker can't open; a step cut off by Stop shows as stopped, and the session list says Thinking, Working or Writing like the conversation does.
- **A tidier step list.** Every row uses the same columns, the folded "2 steps done" row
  included, so the numbers and words line up. Rows differ only by their mark: a diamond while a
  step runs, a clearer check when it's done and a cross when it failed, all in the same dot glyphs.
  A failed step's words no longer turn orange; its last output lines sit under it in the same
  mono text instead of a bordered box, without the "Command exited" and "Command output:"
  headings, and its last line is red until the AI moves past it. The list has one expand control
  at a time: the folded row opens it, and "Fold steps" closes it.
- **Calmer turns.** An answer coming in now eases onto the screen a few characters a frame, its
  newest words fading in, instead of landing in bursts. The conversation glides down to the newest
  line instead of jumping a line at a time, new steps fade in, and the caret no longer pops in and
  out as its own block. A step that starts and ends at once no longer flips the steps header for a
  single frame, and what the AI says after a step starts its own paragraph instead of running on
  from the sentence before. Settings > Appearance > Motion: Reduced shows everything at once with no
  fading or gliding.
- **A streaming line cut off inside a marker shows its words.** While an answer streams, a last
  line that stops inside bold text, code or a link (`**[QAD-204](https://lin`) shows the words
  so far, formatted, instead of the half-written marks.
- **Quieter steps.** The "auto-allowed" lines that repeated each tool call's whole input (a JSON
  object or a whole Python script) are gone, since the step list shows the call. A call to a
  connected tool reads as "Use linear · list_issues" when the engine names the server and tool,
  and a long script shows on one line. A failed step the AI then moved past keeps only its last
  line, in grey, and the "1 failed" count turns grey with it.
- **Says Kael, not jev-code.** The new-session card, settings, the session menu and the
  installers' descriptions use the new name, and "Open in terminal" runs `kael -c`.
- **Plan use is never from before a reset.** A plan reading whose window has reset since it came
  in (which showed as "resets now" beside an old share) is left out, and Turnout asks the engine
  for its freshest reading. The Cost fold shows the tokens spent ("48k tokens") instead of the
  time, which read like a cost.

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
