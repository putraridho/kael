# NEXT: Kael Party

A plan for the next Kael product, written before any code.

## 0. How to use this file

1. Read the whole file before you change anything.
2. Build one slice at a time, in order (section 7).
3. A slice is done only when every line of its "Done when" list is true.
4. Every fact in section 3 names a file. Open it and check the fact before you rely
   on it. If the code differs, the code is right: fix this file in the same change.
5. Names marked **new** do not exist yet. Create them with exactly that name.
6. If something is not decided here, or is listed in section 9, stop and ask the
   person. Do not guess.
7. Do not build anything listed in section 8.
8. Use the words of section 2 with exactly those meanings.

## 1. The goal

**Kael Party** is a board of tasks that keep working while the person is away. Each
task has its own chat. The agents ask the person only when a decision is needed. It
has the shape of Claude Duet and runs on Kael's engine.

The person runs `kael party` in as many terminals as they like. It opens into a
chat. The board is one key away. Everything runs on the person's machine.

**Must be true:** two terminals with the same task open show the same text, in the
same order, at the same moment, piece by piece as the model writes it. The daemon
pushes each piece. A terminal never asks "anything new?".

## 2. Words

| Word | Exact meaning |
| --- | --- |
| Task | What the person asked for. One card on the board. One chat. One saved conversation. |
| Plan | How a task will be done. The planner writes it. A small task has none. |
| Step | One piece of a plan, given to one worker. |
| Channel | The lasting chat of one repo. It hands work out to tasks. Its tasks are those in its folder. |
| Everything | The one chat above all channels and tasks. It hands work out too. |
| Board | The list of tasks, in groups: Important, Suggested, Resolved. |
| Question | Something only the person can decide. The task waits for the answer. |
| Party | The agents working on one task: a planner, its workers, a reviewer. |
| Daemon | Kael's background program (F1). |
| Terminal | One running `kael party`. A screen onto the daemon. |
| Event | One thing that happened in a task. Numbered per task from 1. |

Status of a task, exactly one:

| Status | True when |
| --- | --- |
| `working` | A turn of the task runs, or a worker of it runs. |
| `waiting for you` | A question of the task is open. Wins over `working`. |
| `stopped` | The person stopped it, or its last turn failed. |
| `ready for review` | Its last turn ended with an answer and nothing runs. |
| `resolved` | The person marked it resolved. |

A party has no fixed size and no fixed roles. Kael picks every worker. Never add a
limit on party size. No game words (quest, loot, tavern). Never show `quas`, `wex`
or `exort` to the person.

## 3. What exists today

Checked on 2026-12-26. Paths are from the repository root. `mcp/` means
`crates/wex/orchestration/src/interface/mcp/`.

- **F1. The daemon.** `mcp/daemon.rs`, `run()`. One per state folder. On by default.
  Listens on `127.0.0.1`, port chosen by the system. Writes its port and a secret
  token to `<state>/delegate-daemon-<env>.json`, readable by the owner only.
- **F2. Opening a connection.** Client sends one JSON line, `Hello`. Daemon answers
  one JSON line, `Welcome { ok, error }`. Then one JSON message per line, both ways,
  until closed. See `Host::serve` in `mcp/daemon.rs` and `knock` in `mcp/proxy.rs`.
- **F3. `Hello` gains fields with `#[serde(default)]`.** See `release` and
  `called_back`.
- **F4. The daemon hosts workers only**, one delegator per `(dir, conversation)`:
  `Host::by_conversation`.
- **F5. The daemon is `delegate_mcp --daemon`.** `src/bin/delegate_mcp.rs` calls
  `compose::run(policy_for, steps_for)` in `mcp/compose.rs`, passing parts from
  other crates as boxed functions. `start_daemon` in `mcp/proxy.rs` starts it from
  `std::env::current_exe()`, detached.
- **F6. `kael` finds the `delegate_mcp` binary** with `Setup::detect` in
  `crates/wex/orchestration/src/domain/orchestration_gate.rs` (used in F9).
- **F7. Turns run in the terminal program.** The terminal also gives the planner its
  next turn when workers end: `crates/common/tui/src/app/frontend_loop/call_back.rs`.
- **F8. The engine.** `Engine::run_cancellable(&mut self, prompt, ui: &mut dyn Ui,
  cancel: &Cancel) -> TurnReport` in
  `crates/common/turn/src/application/engine/run_turn.rs`.
- **F9. Building an engine with no terminal.** `build_desktop_engine(dir, mode,
  orchestrate, pin, routing_enabled)` in
  `crates/common/turn/src/infrastructure/desktop_engine.rs`.
- **F10. The trait `Ui`.** `crates/common/turn/src/application/ports.rs`. `event`
  gets each streamed piece. `ask_permission`, `ask_questions` and `elicit` ask the
  person. Their defaults refuse at once: nobody to ask.
- **F11. A working example to copy.** `kael-acp`:
  `crates/exort/acp/src/interface/server.rs` keeps one `Engine` per session behind a
  `tokio::sync::Mutex`, so prompts of one session run one after another.
  `crates/exort/acp/src/interface/ui.rs` has `AcpUi`, a `Ui` that sends every call
  to another program. `wire.rs` beside it is its JSON form.
- **F12. `Event`.** `crates/wex/backend/src/domain/event.rs`. `TextDelta` is one
  piece of the answer. `Text` is the whole answer, sent once after its pieces.
  `Event` has no `Serialize`.
- **F13. The terminal draws from `Event`.**
  `crates/common/tui/src/console/terminal_ui/turn_events.rs`.
- **F14. Answering from another program.**
  `crates/common/turn/src/application/remote_answers.rs`: `RemoteAnswers` wraps a
  `Ui` and also posts each question to an `AskBoard`. First answer wins. Files are
  in `<state>/asks/` (`crates/common/turn/src/infrastructure/ask_files.rs`). The
  desktop app answers there.
- **F15. Saved conversations.** `<state>/sessions.db`, SQLite:
  `crates/common/session/src/infrastructure/session_db.rs`. The desktop app shares
  the file. `SCHEMA` is its layout number; a program will not write a database with
  a higher number than it knows.
- **F16. A table can be added without raising `SCHEMA`.** `plan_db.rs` in the same
  folder does it with `CREATE TABLE IF NOT EXISTS`. Older programs ignore it.
- **F17. Reading saved turns with no terminal.** `saved_turns` and `saved_chat` in
  `crates/common/turn/src/infrastructure/desktop_history.rs`.
- **F18. The daemon exits when idle.** `may_exit` in `mcp/daemon.rs`: nobody
  connected, nothing running, quiet for `IDLE_EXIT` (10 minutes).
- **F19. More than one daemon can run.** `Host::admit` refuses a client whose
  token, Kael version or `env_print()` differs. `env_print()` is a hash of the
  settings and keys that shape workers.
- **F20. Crate rules.** `EDGES` in `tests/architecture.rs`. `orchestration` may use
  only `backend`, `providers`, `catalog`, `checks`, `judgment` and `shared`. So not
  `turn`, `session`, `approval` or `tui`. `turn` and `tui` may use `orchestration`.
- **F21. Adding a command to `kael`.** `agents` goes through three places:
  `Action` in `crates/common/tui/src/cli_args.rs`, the `match` in
  `crates/common/tui/src/app/code/entry.rs`, and `agents_command` in
  `crates/common/tui/src/app/code/shell_commands.rs`.
- **F22. Which program ran a turn** is `Surface` in
  `crates/common/shared/src/domain/audit.rs`. `kael-acp` sets `Surface::Acp`.

## 4. What is missing

- **G1.** The daemon cannot run a turn (F4, F7). **The main work.**
- **G2.** Events reach one terminal only.
- **G3.** No tasks, no status, no board.
- **G4.** A question lives in one terminal, and with nobody to ask it is refused
  (F10).
- **G5.** Nobody gives the planner its next turn once the terminal is closed (F7).
- **G6.** The daemon exits (F18). Two terminals may get different daemons (F19).

## 5. Rules every slice must keep

- **R1.** The daemon does the work. A terminal sends input and draws events.
  Closing a terminal stops nothing.
- **R2.** Only the daemon changes a task.
- **R3.** Every terminal on a task gets every event of it, in number order, as it
  happens.
- **R4.** A terminal that joins late first gets what it missed, then live events.
  No event missing. No event twice.
- **R5.** A question is answered once. The first answer counts. Later answers get
  `refused` with `already answered`.
- **R6.** Messages to one task are handled in order of arrival, one turn at a time.
- **R7.** A task is a saved conversation plus a row of status. No second store of
  conversations.
- **R8.** Events are plain JSON objects that do not mention the connection. A
  WebSocket must be able to carry them unchanged.
- **R9.** `kael` without `party` behaves as today. No existing test changes, except
  where a new argument was added to a function.
- **R10.** A question with no terminal connected waits. It is not refused.

## 6. The protocol

One JSON object per line. Every object has `"v": 1`. Unknown fields are ignored.
A terminal skips an unknown `type` or `kind`, never an error. The daemon answers a
command it cannot read, if it has an `id`, with `refused`: `unknown command` for an
unknown `type`, `malformed command` for a known one with missing or bad fields.

### 6.1 Hello

Add to `Hello` (F3), **new**:

```rust
#[serde(default, skip_serializing_if = "Option::is_none")]
pub(super) party: Option<PartyHello>,
```

```rust
/// New, public, in mcp/daemon.rs.
pub struct PartyHello {
    /// Number of the last event this terminal has. 0: none.
    pub after: u64,
    /// "ask", "edit", "plan" or "auto". Used only when the task is new.
    pub mode: String,
    /// The `epoch` of the last `joined`. Empty: not known (an older terminal).
    pub epoch: String,
}
```

A browser sends no hello. It watches over WebSocket `/ws?task=<key>&after=<u64>&epoch=<epoch>` (watch mode, read-only) and gets the same lines as 6.2.

`Hello::dir` is the project. `Hello::conversation` is the task's key. `None` means
the open task of that folder (slice 1), or the board (slice 2 on). `here` means the channel of the repo that
`Hello::dir` is in, or Everything outside a repo (slice 7).

### 6.2 Daemon to terminal

```json
{"v":1,"type":"joined","task":"<key>","dir":"/p","mode":"ask","first":1,"last":41,"terminals":2,"epoch":"9f2c41d07ab3e815"}
{"v":1,"type":"event","task":"<key>","n":42,"at_ms":1798250000000,"kind":"text_delta","answer":3,"text":"Hel"}
{"v":1,"type":"ack","id":"c7","n":43}
{"v":1,"type":"refused","id":"c8","why":"already answered"}
{"v":1,"type":"board","tasks":[{"task":"<key>","title":"…","dir":"/p","status":"working","group":"important","updated_ms":0}]}
```

`joined` comes first. Then every event with `n > after`, then live events.
`epoch` names the daemon run; event numbers start over in each. When the hello's
`epoch` is set and differs from the daemon's, `after` counts in another run, so the
daemon sends every event from the first. The terminal then draws the task again
from its first event, and says Kael restarted.
`web_link` answers a terminal's `web_link` command with the browser address and pairing
code. `bye` tells a terminal or tab the daemon is leaving; `why` is `"idle"` or
`"superseded"` (a newer daemon took over):

```json
{"v":1,"type":"web_link","id":"c14","url":"http://127.0.0.1:<port>/","code":"<8 chars>"}
{"v":1,"type":"bye","why":"idle"}
```

`board` is sent from slice 2: once after `joined`, and again whenever it changes.

### 6.3 Event kinds

| `kind` | Other fields | From |
| --- | --- | --- |
| `user` | `text` | A terminal's `send` was accepted. |
| `turn_started` | `turn` | A turn begins. `turn` counts from 1. |
| `route` | `text`, `provider`, `model` | `Ui::route_facts` |
| `text_delta` | `answer`, `text` | `Event::TextDelta` |
| `text` | `answer`, `text` | `Event::Text` |
| `thinking` | `text` | `Event::Thinking` |
| `tool` | `call`, `text` | `Event::Call` then `Event::Tool` |
| `edit` | `call`, `path`, `removed`, `added` | `Event::Edit` |
| `tool_result` | `call`, `ok`, `text`, `exit` | `Event::ToolResult` |
| `hint` | `text` | `Event::Hint` |
| `note` | `text` | `Ui::note`, `switch_cost` |
| `failover` | `text`, `will_retry`, `discarded`, `answer`, `provider`, `model` | `Ui::failover` |
| `moved` | `text`, `dropped` | `Ui::moved` |
| `sub_agent` | `agent_id`, `state`, `nickname`, `model`, `prompt`, `message` | `Event::SubAgent` |
| `background_group` | `pgid`, `command` | `Event::BackgroundGroup` |
| `todos` | `items: [{text, state}]` | `Event::Todos` |
| `steered` | `text` | `Event::Steered` |
| `turn_ended` | `turn`, `status`, `text` | The `TurnReport` |
| `terminals` | `count` | A terminal joined or left. |
| `question` | `id`, `ask`, `summary`, `choices` | Slice 3. |
| `answered` | `id`, `choice`, `by` | Slice 3. |
| `question_withdrawn` | `id` | Slice 3. |
| `status` | `status` | Slice 2. |

Optional fields (`call`, `exit`, `provider`, `model`, `answer` of a `failover`,
`dropped`, `nickname`, `model` and `prompt` and `message` of a `sub_agent`) are
left out when they have no value, and read back as absent. On a `failover` or
`moved` with `discarded` or `dropped`, the daemon keeps none of the answers from the
one named there on, so a terminal that joins later never sees them. A terminal that
already drew them does not erase them: it says the text above was taken back.
A terminal draws event text as text: escape sequences and control characters (but
newlines and tabs) are removed first.

`answer` counts the answers of a task from 1. All `text_delta` of one answer and
its closing `text` carry the same `answer`. On `text`, a terminal replaces the
pieces it drew for that `answer` with `text`.

### 6.4 Terminal to daemon

```json
{"v":1,"type":"send","id":"c7","text":"add dark mode"}
{"v":1,"type":"stop","id":"c8"}
{"v":1,"type":"answer","id":"c9","question":"q4","choice":"allow"}
{"v":1,"type":"new_task","id":"c10","dir":"/p","text":"add dark mode"}
{"v":1,"type":"open","id":"c11","task":"<key>"}
{"v":1,"type":"resolve","id":"c12","task":"<key>"}
{"v":1,"type":"reopen","id":"c13","task":"<key>"}
{"v":1,"type":"accept","id":"c14","task":"<key>"}
{"v":1,"type":"dismiss","id":"c15","task":"<key>"}
{"v":1,"type":"web_link","id":"c16"}
```

`id` is made by the terminal. Every command gets exactly one `ack` or `refused`
with the same `id`. A `refused` with an empty `id` answers the hello: a terminal that
joins straight into a suggested task gets the empty `joined`, then
`refused` `accept or dismiss the suggestion first`, then the board. Slice 1 has `send` and `stop`; slice 2 adds `new_task`, `open`, `resolve`, and `reopen`; slice 3 adds `answer`; slice 5 adds `accept` and `dismiss`; slice 6 adds `web_link`.

## 7. The slices

### Slice 1: two terminals, one turn

**Goal.** The daemon runs turns, and every terminal on the task shows them live.

**Built as (2026-12-26).** Done. Where the code differs from the steps below, the code
is right:

- `daemon::run` and `compose::run` keep their signatures. The door comes in through
  `daemon::run_with_party` and `compose::run_with_party`, so no existing test changed.
- `PartyHost` runs turns through a `TurnRunner` trait. `Engine` implements it; the host
  tests use a scripted runner over real loopback sockets. Each task has one queue and
  one worker, not a spawned turn per message: that is what keeps R6 exact.
- A failover or a moved turn takes back every answer from the first one its attempt
  wrote (`answer` / `dropped` = the first), not only the last.
- Step 8: `kael party` has its own line-based drawer (`crates/common/tui/src/app/party.rs`),
  not the session's console. The console's drawing is tied to the session's turn loop
  (live previews, key reader, flush points) and does not take events from outside.
  `/stop` stops the turn; Esc does not, since the terminal reads whole lines.
- `kael party` skips the layered settings (`--profile`, config files) of a session: the
  daemon it reaches must have the same settings print as the terminal.
- A daemon of the same Kael version built before the party door refuses party
  terminals and keeps its lock until it is idle. Only a development build meets this.

**Limits of this slice.**

- One open task per project folder. Two terminals in one folder share it.
- The task lives in the daemon's memory. Its conversation is saved as any Kael
  conversation is. Earlier turns are not shown after the daemon restarts.
- Build the engine with `orchestrate = false`.
- Questions are not asked: `Ui`'s defaults refuse (F10). Do not override them yet.
- The plan beside the chat (`Ui::plan`) is not sent yet. `no_route` and `cancelled`
  reach the terminal as `note`; the turn's real end is `turn_ended`. A turn whose
  runner panics ends that task's worker: its place is counted back, the daemon
  idles out, and the next `kael party` starts fresh.

**Files.**

| File | New? | Holds |
| --- | --- | --- |
| `mcp/daemon.rs` | edit | `PartyHello`, `PartyDoor`, the hand-over in `Host::serve` |
| `mcp/compose.rs` | edit | third argument of `run`: `Arc<dyn PartyDoor>` |
| `mcp/proxy.rs` | edit | `connect_party` |
| `src/bin/delegate_mcp.rs` | edit | passes `PartyHost` |
| `crates/common/turn/src/infrastructure/party_wire.rs` | **new** | the JSON of section 6 |
| `crates/common/turn/src/application/party_feed.rs` | **new** | `TaskFeed` |
| `crates/common/turn/src/application/party_ui.rs` | **new** | `PartyUi` |
| `crates/common/turn/src/infrastructure/party_host.rs` | **new** | `PartyHost` |
| `crates/common/tui/src/app/party.rs` | **new** | `party_command` |
| `crates/common/tui/src/cli_args.rs` and `app/code/entry.rs` | edit | `Action::Party` |
| `crates/common/shared/src/domain/audit.rs` | edit | `Surface::Party` |

**Steps.**

1. **`party_wire.rs`.** The pure types live in `domain/party_event.rs`
   (`PartyEvent`, `PartyLine`, `PartyCommand`, a `Translator` that turns the
   engine's `Event` stream into task events, one answer counter shared by the
   task); the JSON lives beside it in `infrastructure/party_wire.rs`:
   `write_line`/`parse_line`/`write_command`/`parse_command`, tagged by `type`
   and `kind`, `snake_case`, built with `json!` rather than serde derives (the
   types stay pure and `Event` has no serde). A `Translator` also maps an event
   back to the `Event`s the terminal's drawing code takes (`PartyEvent::
   to_events`). Test: every kind survives JSON and back.
2. **`TaskFeed`.** One per task.
   ```rust
   pub struct TaskFeed { inner: Mutex<Inner> }
   struct Inner { next: u64, kept: Vec<PartyLine>, subs: Vec<UnboundedSender<PartyLine>> }
   impl TaskFeed {
       /// Numbers the event, keeps it, sends it to every terminal. One lock.
       pub fn push(&self, event: PartyEvent) -> u64;
       /// The kept events with n > after, and a receiver of all later ones. One lock.
       pub fn join(&self, after: u64) -> (Vec<PartyLine>, UnboundedReceiver<PartyLine>);
   }
   ```
   `push` drops a sender whose receiver is gone. When a `text` event is pushed,
   remove the kept `text_delta` of the same `answer`: a late terminal gets the whole
   text once.
3. **`PartyUi`.** Holds `Arc<TaskFeed>` and the answer counter. Implements `Ui`:
   each method of the table in 6.3 pushes its event. `Event::Call(id)` is
   remembered and put in the next `tool`, `edit` or `tool_result`. Leave the asking
   methods at their defaults.
4. **`PartyDoor`**, in `mcp/daemon.rs`, **new**:
   ```rust
   pub trait PartyDoor: Send + Sync {
       /// Serve one terminal until it closes.
       fn serve(&self, dir: PathBuf, task: Option<String>, hello: PartyHello,
                read: BufReader<OwnedReadHalf>, write: OwnedWriteHalf) -> BoxFut<'static, ()>;
       /// Tasks that must keep the daemon running.
       fn busy(&self) -> usize;
   }
   ```
   In `Host::serve`, after `admit` and the `Welcome`: if `hello.party` is `Some`,
   call `serve` and return. In `run`, add `busy()` to `counts.running` before
   `may_exit`. Give `daemon::run` and `compose::run` the new argument.
5. **`PartyHost`** implements `PartyDoor`. Holds
   `Mutex<HashMap<PathBuf, Arc<PartyTask>>>`.
   ```rust
   struct PartyTask { engine: tokio::sync::Mutex<Engine>, feed: Arc<TaskFeed>,
                      running: Mutex<Option<Cancel>>, turns: AtomicU64, terminals: AtomicUsize }
   ```
   `serve`: find or make the task for `dir`. To make one:
   `build_desktop_engine(dir, mode, false, Pin::Auto, true)` then
   `.with_surface(Surface::Party)`. Call `feed.join(hello.after)`, write `joined`,
   write the kept lines, then loop on two things: a line from the feed (write it),
   a line from the terminal (handle it).
   - `send`: push `user`, write `ack`, then spawn the turn: lock `engine`, push
     `turn_started`, `run_cancellable` with a `PartyUi`, push `turn_ended`. The
     engine's lock gives R6.
   - `stop`: cancel `running`, write `ack`. With nothing running, `refused`.
   - Terminal closed: push `terminals`, return. The turn goes on.
   `busy()`: tasks with a turn running.
6. **`delegate_mcp.rs`.** Pass `Arc::new(PartyHost::default())`.
7. **`connect_party`**, in `mcp/proxy.rs`, **new**, public:
   `async fn connect_party(state, dir, task, hello: PartyHello, delegate_bin) ->
   Option<(BufReader<OwnedReadHalf>, OwnedWriteHalf)>`. Same as `connect`, with a
   `start_daemon` that takes the binary's path where it now uses `current_exe()`.
8. **`kael party`.** Add `Action::Party` and its usage line (F21). `party_command`:
   find the binary (F6), `connect_party`, then draw each `event` by turning it back
   into `Event` (`to_event`) and giving it to the drawing code the session already
   uses (F13). Write no new drawing code. A typed line becomes `send`. `Esc` during
   a turn becomes `stop`, as in a Kael session (`docs/shortcuts.md`). On a lost connection, reconnect with `after` set to the last `n`.
9. **`Surface::Party`.** Add the variant the way `Acp` was added. Old lines of
   `audit.jsonl` must still be read.
10. **Docs.** `docs/guide.md`: a section "Kael Party". `CHANGELOG.md`: a line under
    `## Unreleased`.

**Tests to write.**

- `party_feed`: two receivers get the same lines with the same `n`.
- `party_feed`: `join(after)` in the middle of pushes gives every `n > after`
  once, in order.
- `party_feed`: after `text`, a new `join(0)` gets no `text_delta` of that answer.
- `mcp/tests/daemon.rs`: a `Hello` with `party` reaches a fake `PartyDoor`; one
  without reaches a delegator as before; a daemon whose door is busy does not exit.
- `party_host`, with a fake provider as in
  `crates/common/turn/src/application/engine/tests/`: two terminals, one `send`,
  equal lines; a third joining halfway ends with the same answer text.

**Done when.**

- All tests above pass, and `scripts/check.sh` passes.
- By hand, in two terminals in one project: a message typed in the first shows in
  the second, and the answer is written in both at the same time.
- By hand: close the first terminal during an answer. The second goes on to the end.
- By hand: `kael` with no command works as before.

### Slice 2: the board

**Goal.** Every conversation started in `kael party` is a task with a status.

**Storage.** A table in `sessions.db`, added as F16 does, **new**:

```sql
CREATE TABLE IF NOT EXISTS tasks (
    key        TEXT PRIMARY KEY,   -- the saved conversation's key
    dir        TEXT NOT NULL,
    title      TEXT NOT NULL,
    status     TEXT NOT NULL,      -- the five of section 2
    grp        TEXT NOT NULL,      -- important | suggested | resolved
    updated_ms INTEGER NOT NULL
);
```

Do not raise `SCHEMA`. Code in **new** file
`crates/common/session/src/infrastructure/task_db.rs`. Only the daemon writes it.

**Steps.**

1. `PartyHost` keys tasks by the conversation's key, not by folder.
2. The daemon computes the status from the table in section 2, writes the row, and
   pushes a `status` event and a new `board` line on every change.
3. A terminal that joins a task whose turns are not in memory gets them from the
   saved conversation (F17), as `user` and `text` events, before live ones.
4. Commands `new_task`, `open`, `resolve`, `reopen` (6.4).
5. Board screen in `kael party`: one row per task, grouped. Enter opens a chat. A
   key toggles board and chat; take a free one from `docs/shortcuts.md`.
6. `title`: the first line of the first message, cut to 60 characters.

**Done when.**

- The board lists every task with its status under Important or Resolved.
- A status changes on the board of every terminal with no key pressed.
- Add a task, open it, go back, resolve it, reopen it: all work from the board.
- After the daemon and every terminal are closed and started again, the tasks and
  their chats are there.
- The desktop app still opens `sessions.db`.

### Slice 3: questions from anywhere

**Goal.** A question shows in every terminal on the task. Any of them answers it.

**Steps.**

1. `PartyUi` overrides `ask_permission`, `ask_questions` and `elicit`: push a
   `question` with a new `id`, keep a `oneshot::Sender` under that `id` in the task,
   return the receiving side as the future.
2. Command `answer`: take the sender out of the map. Found: send the choice, push
   `answered`, `ack`. Not found: `refused`, `already answered` (R5).
3. `permission_withdrawn` and `questions_withdrawn`: drop the sender, push
   `question_withdrawn`.
4. Wrap `PartyUi` in `RemoteAnswers` (F14), so the desktop app can still answer.
5. No terminal connected: the future stays open (R10). Status is `waiting for you`.
6. Find where a grilling asks before it merges, and send that through the same path.

`choices` for a permission: `allow`, `always` (only when the `Offer` is `Ok`),
`deny`.

**Done when.**

- A tool approval shows in two terminals. Answering in one closes it in the other
  with who answered.
- A second answer gets `refused`.
- With no terminal, the task is `waiting for you`; a terminal that connects later
  sees the question and can answer it.
- A grilling's question arrives the same way.

### Slice 4: it keeps going

**Goal.** With every terminal closed, a task finishes.

**Steps.**

1. Build the engine with `orchestrate = true`.
2. Move what `call_back.rs` (F7) does between turns into `PartyHost`: when the
   workers of a task have ended, run the planner's collecting turn.
3. `busy()` counts tasks that are `working` or `waiting for you`.
4. One daemon for all terminals: decided in section 9 first.
5. Tell the person when a task turns `waiting for you` or `ready for review` and
   no terminal is connected: decided in section 9 first.

**Done when.**

- A task whose plan has steps for workers reaches `ready for review` with every
  terminal closed.
- The daemon is still running an hour later while a task is `waiting for you`.
- Two terminals with different settings show the same board.

### Slice 5: tasks that arrive by themselves

**Goal.** The board suggests tasks.

**Done when.** An opened pull request, a failed check and a schedule each add a row
with `grp = suggested`. Nothing runs until the person accepts it. Accepting moves
it to `important` and sends its text as the first message.

**Built as (2026-12-26): schedules only.** The person chose schedules first (section 9).
Pull requests (only theirs or review requested) and failed checks come later; they bring
untrusted text, so they need a fixed prompt template, `ask` mode and redaction first.

- `<config_dir>/party-schedules.json`: `id`, `dir`, `every` (interval or UTC cron, read by
  `domain/schedule.rs`), `prompt`, optional `title`. Read by `party_schedules.rs`.
- `sessions.db` gains `suggestions` (unique `dedup`, `state` open, accepted or dismissed)
  and `schedule_marks`, with `CREATE TABLE IF NOT EXISTS` and no layout bump. A suggested
  row is a `tasks` row with `grp` and `status` both `suggested`: a sixth status, only for
  that group.
- A new schedule starts from now. After missed slots, only the newest is suggested. One
  open suggestion per schedule.
- `accept` and `dismiss` commands; a board task carries `prompt` while it is suggested.
  Accept claims the row in one transaction (one terminal wins, the other is refused
  `already accepted`), keeps the suggestion's key, queues the text before the task is on
  the board, and runs in the accepting terminal's mode (the person wrote the schedule).
- `open` and `reopen` are refused on a suggested row, so no terminal can send to it;
  `resolve` dismisses it, so an older terminal's `r` still does the right thing.
- `PartyDoor::start` starts the watcher once per daemon; `keeps_alive` holds off the idle
  exit while the file has a schedule, but never a newer daemon taking over.
- The board keeps its selection on the same task when rows arrive, shows the whole text of
  the selected suggestion, and only `a` accepts (`Enter` does not open a suggestion).

### Slice 6: other screens

**Goal.** A browser shows the same tasks.

**Done when.** A page connected by WebSocket to the daemon receives the lines of
section 6 unchanged and shows the same events as a terminal on the same task (R8).

**Built as (2026-12-26).** Done in two pull requests (6a, 6b). The browser is watch-only.

- A loopback Axum server binds lazily, on the first `web_link` command, to a random port
  on `127.0.0.1`. `kael party --web` asks for it, prints the URL and code, opens the browser.
- Pairing: the one-time code is posted to `/session`, which returns a token kept in
  `sessionStorage`; the WebSocket opens with subprotocol `kael.<token>`.
- Every request is checked for loopback `Host`, `Origin` and `Sec-Fetch-Site`; responses
  carry CORP and a strict CSP. The page renders with `textContent` only.
- `party_view.js` is a pure ES module; a golden test (`party_view.test.mjs`) keeps its
  output equal to `Drawer::draw` for the same events.
- A tab never keeps the daemon alive; the idle exit sends `bye` to open tabs.
- Threat model: local programs of the same user are trusted; the browser and pages are not.
  Extensions with access to `127.0.0.1` can still read the page or token.

### Slice 7: channels

**Goal.** `kael party` has the shape of Claude Duet: Everything, a channel for each repo, tasks in channels.

**Built as (2027-01-01).**

- A channel is a `tasks` row like Everything's, with the key `channel-<hash of the repo's folder>`. The key
  comes from the folder, so however many terminals start at once, there is one channel.
- A task has no stored link to its channel. The daemon works it out from the folders and sends it as
  `channel` in each task of `board`, so tasks from before channels are in them too.
- `PARTY_EVERYTHING_NOTE` and `PARTY_CHANNEL_NOTE` say how messages are sorted. Nothing in code sorts them.
- Only the person and Everything write to a channel, and only the person resolves one.
- `task_reports.told` is the chat that hears how a task went. What Everything passed on is told in both.

## 8. Not now

Phone app. Changes to the desktop app. Reaching the machine
from outside. More than one person. Anything hosted. A limit on party size.

**TOON on the wire.** The protocol's JSON is written only in
`crates/common/turn/src/infrastructure/party_wire.rs` (and read by its tests). When
the saved event log is replayed into a model's context (slices 2–3, a terminal that
joins late), a token-cheaper encoding such as TOON could cut what that costs. It is
a second pair of functions beside `write_line`/`parse_line` — nothing else changes.
Decide it when there is a log big enough to measure.

## 9. Not decided: ask the person

| Decision | Needed for |
| --- | --- |
| A message sent while the task's turn runs: queue it (slice 1 does) or add it to the running turn (`Ui::steering`)? | after slice 1 |
| Which permission mode a task has when no terminal is connected. | slice 3 |
| ~~How one daemon serves terminals whose settings or keys differ (F19).~~ Built in slice 4. | slice 4 |
| ~~How the person is told a task needs them.~~ Desktop notification or `ntfy` (slice 4). | slice 4 |
| ~~Where suggested tasks come from first~~: schedules first; later pull requests only when authored by the person or their review is requested (decided 2026-12-26). How GitHub reaches the machine is still open. | slice 5 |

## 10. Rules of this repository

From `AGENTS.md`.

- A fresh branch from `origin/main`. Reach `main` only by pull request.
- One slice is one or more pull requests. Slice 1 splits well into: steps 1–3,
  steps 4–7, steps 8–10.
- A line under `## Unreleased` in `CHANGELOG.md` for every change the person sees.
- `scripts/cached-test.sh changed` while working. `scripts/check.sh` before the
  pull request. Fix every warning.
- Tests use fake providers. No test needs a real account.
- `tests/architecture.rs` must pass (F20).
