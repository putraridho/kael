# Kael terminal: the look

The terminal follows Flashboard's palette and a few shapes. The designs live in Lunagraph (Terminal folder:
System, Chat, Orchestration, Models & usage, MCP & skills, Sessions & changes). Screenshots of every screen
are in `/home/claude/terminal-design/v2/*.png` (main screens) and `/home/claude/terminal-design/orch/*.png`
(orchestration) while this work is in progress.

## Rules

- **Ink is the only accent.** Nothing is filled except two faint bands in the chat (your message on
  `panel`, a shell command on `raised`): no filled badges. A selected row gets `▸ `
  and full ink; the rest stay secondary.
- **Colour marks status only.** Rust (`alert`) = stopped or failed. Amber (`decide`) = the person decides or
  waits (approval, review, log in, limits, `ASK`/`AUTO`/`SHELL` modes). Green (`added`) = done: added lines,
  passes, `✓ exit 0`. Nothing else is coloured; structure comes from weight (bold verbs and speakers),
  italic-underlined paths and the `panel`/`raised` bands. Providers are named, never coloured.
- **Rules carry structure.**
  - Header: `KAEL ── ~/folder ── branch ──────────── 14:02`.
  - Section titles are spaced capitals set into a faint rule: `TEAM ──────────── 2 LIVE`.
  - A menu or sheet opens with a short bright edge, then its title (strong) set into a faint rule with faint
    meta: `━━ MODEL ──────── now opus` (not a heavy rule across the width), details
    below a dashed rule `┄┄┄`.
- **Speakers sit in a left column** (7 columns), in bold ink: `you`, `opus`, `codex`, `w1`. Your message row
  sits on a faint `panel` band across the whole chat width (only where a background can be painted: none at
  16 colours or with colour off), with the time it was sent faint and flush right.
- **Step rows** sit under an empty gutter: a faint `→`, the verb in bold ink in a 7-column verb column, the
  detail in ink and meta faint: `→ route  codex · gpt-6.1-sol   review · first turn`. A run of tool calls
  prints as one row (`→ read   9 files · searched 1 · ran 1 command`): the verb is bold, grouped action
  details are secondary, and its status sits flush right at the full chat width: `● reading 1` (faint)
  while calls are out, then `✓ all exit 0` (added) when commands ran, or `· 1 failed` (alert) when a
  call failed. While it runs the row is drawn under the chat (inline: above the
  working row) and enters the transcript once the run is over. Hand-offs are `⇉ tests for the empty case`
  with the worker under them (`w1 codex · done`, `· took over from w2 agy` on a retry).
- **Shell commands the model runs.** Commands that only look (`sed`, `nl`, `cat`, `head`, `tail`, `wc`, `rg`,
  `grep`, `find`, `ls`, `git show/diff/log/status`, `gh pr view/diff`, …, every part of a pipe or `&&` chain)
  are counted in the run's row. Any other command is one row on the `raised` band across the chat width:
  `$ cargo test -p watch   ✗ exit 101 · 2.3s`, a faint `$`, the command in ink cut to fit, the real exit status
  right (`✓ exit 0 · 0.1s` added; `✗ exit N · time` bold alert, only when the command as a whole exited
  non-zero). No output in the chat; it goes to the model.
- **Narration between tool calls** sits under an empty gutter in secondary ink: readable, but quieter
  than the answer that follows.
- **Thoughts** stay out of the transcript: the latest shows faint italic on the working row
  (`● thinking · …`), and the closing row counts them: `Worked for 3m 04s · ✓ codex · 8 thoughts hidden by /thinking off`.
  `/thinking on` prints them instead. Claude and Codex are asked for theirs only then.
- **Paths and links** are italic and underlined, in ink (no colour): in answers (markdown links, bare
  `https://` links, backticked words that look like files), step rows, the changed-files list, the side
  panel and the startup line.
- **Answers**: headings, `**labels**` and list numbers bold; code spans keep the raised tint. Prose, your
  messages and thoughts wrap to the full available chat width; there is no fixed reading-width
  cap. The speaker gutter is included in that width. Answer prose is painted in ink, never the terminal's own
  foreground.
- **A `!command`** prints as one block once it ends: its head on the raised band, `$ cmd ┄┄┄ ✓ exit 0 · 0.1s`
  (or a solid rule and a bold alert `✗ exit 101 · 48s`), `⋮ N lines above` when only the tail is kept, the
  output, then what goes with the next message (the log file as a link). No `you` row repeats it; while it
  runs its newest line is the working row's activity.
- **The `/` menu** rows are a few words (at most 40 columns, no backticks) with the command flush right; the
  input line under it is the filter, the key row ends with the live count (`61 commands`).
- **Input** is a `›` prompt on an underline (empty colour), not a box. Shell input uses an amber `$`.
- **Status line**: the mode word in spaced capitals (`EDIT`; `ASK`/`AUTO`/`SHELL` amber), what's happening,
  and keycaps on the right: `[shift+tab] mode   [/] commands   [?] keys` (`[esc] stop` while a turn runs).
  Keycaps are only for keys the screen handles right now; a slash command is written in ink, not on a
  keycap (`/model auto  router picks`), and a sheet printed into the chat shows no keys at all.
- **Sheets on the full screen** (`/cost`, `/context`, `/why`, `/config`, `/status`, `/model`, … any output
  that opens under the bright `━━` edge) are a centred box on the panel colour over the screen dimmed to the
  empty ink (blanked with colour off), ending with `[esc] close` (and `[↑↓] scroll` when taller than the
  room). Esc or `q` closes it and the screen is as it was. Inline, in pipes and with `-p` they are printed.
- **`/agents`** (full screen) takes the chat's place: the list with the switch on top, and what the selected
  worker does beside it, from 116 columns, or under it. A question gets its room first, and it is answered
  from the list only when all of it shows. Rows that are left out are counted (`↓ 4 more`).
- **Meters are dots**: `●●●●●●○○○○` style (filled in ink, the rest in the empty colour).
- **Side panel** (full screen, ≥110 columns): 34 columns behind a dashed rule, sections THIS TURN / TEAM /
  PLANS / CONTEXT. Under 110 columns it folds into one-line strips above and below the chat. While a card
  waits THIS TURN reads `◆ waiting for you · 0:06` (amber); the planner row is `● planner  claude` (`✓` once
  its turn ended); a provider cooling down is a full alert meter with `cools in 1h 12m`; the plan row is the
  turn's share (`+2% of codex 5h`) when a reading from before the turn exists.
- **Marks** (never colour alone): `→` step (`→ route` for where a turn went), `⇉` handed to a worker, `»` a CLI's own native sub-agent
  (not Kael's tracked worker: no worktree, merge or cost tracking), `●` working, `▶` worker running,
  `◆` ready to review / needs you (`◆ waiting for you`), `?` a worker's question, `✓` done, `✗` failed, `■` limit/stopped, `↻` retrying, `◌` needs login,
  `○` off, not checked or a note. In the chat, a `▾` header opens a block that folds (long thinking, a long edit preview or tool output) and `▸ … (N lines)` is one folded; a click or `Alt-E` (the newest) flips it. Outside the chat `▸ ` still marks the selected row.
- **Motion**: under a third of a second, only on change, whole cells only (colour steps empty → faint →
  secondary → final, rules drawn a group of cells at a time). Review blink ×2 and limit blink ×3 are the only
  attention motions. Off under reduced motion, in a pipe, with `-p`, and with `NO_COLOR`. Timings
  (`render::motion`): ink-in 3 × 40 ms; rows of one block start 18 ms apart (the last by 130 ms); a rule draws
  in 12 steps over 180 ms (from the left for cards and sections, from the centre for sheets and menus); a sheet
  first dims the screen in two 40 ms steps (secondary, faint, then empty); a new team row flashes in reverse
  video for 70 ms; blinks are 110 ms off, 110 ms on; a plan meter moves a dot per 45 ms; the mode word erases at
  8 ms and types at 10 ms a letter; the working meter fills a dot per 90 ms, empties and loops; a running step's
  `●` pulses ink/faint every 110 ms; the side panel folds in four 40 ms steps (whole, ¾, ½, ¼, gone) as the
  terminal narrows below 110 columns, then its strips ink in (it unfolds the same way as the terminal widens);
  the header's rules draw in from the left over 180 ms on the full screen's first frames. Closing is instant. Frames are capped at 30 a second and asked for only
  while a motion plays (`App::observe` notes changes before each draw, `Moments` says when the last one ends);
  a late frame skips ahead. Inline, only the live area moves; the scrollback is never redrawn.

## Palette

`render::look::{DARK, LIGHT}`. Dark: bg `#151517`, panel `#1D1D20`, raised `#262529`, ink `#F2EFE8`,
secondary `#B3ACA0`, faint `#8A8478`, empty `#4A4844`, rule `#34332F`, alert `#EF7D61`, decide `#E2AE4C`,
added `#9CCB8A`, diff tints `#33201B` / `#1F2A1C`. Light: bg `#FAF8F4`, ink `#1E1E22`, secondary `#55504A`,
faint `#7A7468`, empty `#CFC9BC`, rule `#DDD7CB`, alert `#A8331A`, decide `#8A5A00`, added `#2F6B27`.
16-colour terminals: ink = default fg, secondary/faint/empty/rule = dim, alert red, decide yellow, added green,
keycaps in reverse video.

## Building blocks (`crates/common/tui/src/render/look.rs`)

Use these, don't re-implement them:

- `Look::new(style)`, with painters: `ink`, `secondary`, `faint`, `empty`, `rule_ink`, `alert`, `decide`,
  `added`, `strong`, `strong_alert`, `link` (italic underline), `keycap`, `on_raised`, `on_panel`,
  `band(row, width, bg)` (a row on a tint across the width), `del_line`, `add_line`.
- `turn_width(width)` (the full available chat width).
- Turn rows: `render::roles` (`sent`, `tool`, `group`, `shell`, `prose`, `result`).
- `header(brand, parts, right, width, lk)`.
- `section(label, right, width, lk)`.
- `gutter(speaker, lines, width, lk)`, `GUTTER`.
- `menu_top(title, right, width, lk)`, `dashed(width, lk)`.
- `marker(selected)`, `list_row(selected, text, width, lk)`.
- `keys(pairs, width, lk)`. Key names come from `kael_shared::domain::kbd`, never from a string of your own:
  `kbd::cap::ESC` on a keycap (`esc`), `kbd::word::ESC` in a sentence (`Esc`), `kbd::text!(…)` for fixed text with
  a key in it. Names are words, not signs (`enter`, not `⏎`), but for the arrows, and follow the system (`return` on
  a Mac). `tests/key_names.rs` fails on a key that is spelled anywhere else.
- `dots(filled, total, role, lk)`, `meter(pct, lk)`.
- `mode_word(name, lk)`.
- `input_line(prompt, text, placeholder, width, focused, lk)`.

All are width-safe (cut to `width`, never wrap) and plain text with colour off.

## Must keep

- No escape bytes under pipes, `-p`, `--no-color`, `NO_COLOR` (bold, italic and underline are SGR too: they
  go with colour); respect `KAEL_THEME` (light/dark/mono). Inline matches the full screen.
- Every row cut to the width given; nothing wraps.
- Keyboard shortcuts never take keys the input box uses (Ctrl-A, B, C, D, E, F, H, J, K, L, R, U, W) or keys
  terminals send as others (Ctrl-M = Enter, Ctrl-I = Tab).
- Behaviour stays the same unless a screen adds a feature; this is a visual revamp first.
