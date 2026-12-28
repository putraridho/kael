# The delegate server (`kael-delegate-mcp`)

`kael-delegate-mcp` is an MCP server that lets a planner model hand self-contained pieces of
work to worker models on your other subscriptions. `kael` attaches it to the planner of an
orchestrated turn, and `kael-claude` attaches it to Claude Code as the server `kael`, so most
people never start it by hand. This page is the reference for what its tools do, and for
attaching it to another MCP client.

How workers are chosen, where their edits run and how they are checked is described in the
guide, under [Orchestration across providers](guide.md#orchestration-across-providers).

## Starting it

It speaks MCP over stdio: newline-delimited JSON-RPC 2.0, one message per line, and prints
nothing else on stdout.

```
kael-delegate-mcp [--dir <project>] [--planner <provider:model>] [--avoid <provider:model>,...] [--asked <words>,...] [--conversation <key>] [--call-back]
```

| Option | What it does |
| --- | --- |
| `--dir` | The project the workers work in. Default: the folder it was started in. |
| `--planner` | The planner's own `provider:model`, written beside each worker in the orchestration log. |
| `--avoid` | Models no worker may use, comma separated (`codex:gpt-5,grok:grok-4`). |
| `--asked` | What the message itself asked not to use, in Kael's own words (`codex`, `only=claude`). The server only keeps it with the pieces, so that Kael's turn that collects them goes by it too. |
| `--conversation` | The conversation the workers belong to: `/agents` and the side panel of that conversation list them, and no other does. |
| `--call-back` | The client starts the planner's next turn itself once every worker has ended. `delegate` and `wait` then tell the planner to end its turn, and `wait` reports what ended without waiting. Only through the daemon (see [Settings](#settings)). With the daemon off, a planner with this option still reaches a daemon that holds finished work of its conversation; otherwise the option changes nothing. |
| `--grill` | `on`: another worker looks for what is wrong with each editing worker's changes before they merge (see [Grilling](#grilling)). `ask:<key>`: only when the person says so to the question Kael asks under that key. `off` (the default): the tests alone decide. |

The handshake is instant: providers are looked at on the first call that needs them. A client that takes the usual `mcpServers` entry can attach it like this:

```json
{ "mcpServers": { "kael": { "command": "kael-delegate-mcp", "args": ["--dir", "/path/to/project"] } } }
```

Workers answer to the privacy policy, routing rules and failover policy in your state folder and the
project, as `kael`'s workers do, and run on your providers' own logins. Your client
decides whether it asks you before each tool call.

## Tools

| Tool | Input | What it does |
| --- | --- | --- |
| `list_models` | none | The models Kael can pick a worker from now (logged in, not cooling down, plan not spent, billing allowed), with each plan's usage and how many workers it runs. For information only: the planner cannot choose from it. |
| `delegate` | `brief` (required), `files`, `read_only`, `review`, `part`, `step`, `effort` | Starts one worker on the brief and returns its task id at once; the worker runs in the background. |
| `wait` | `task_ids`, `timeout_seconds`, `any` | Waits for workers to end (not with `--call-back`) and collects those that did, with each one's result. An editing worker's changes are merged here, never while the planner works. When no task is left, it names the finished workers of the conversation whose changes are still kept, to `show_diff` and then `merge` or `discard`. |
| `show_diff` | `worker_id` (required), `file`, `offset` | Pages a worker's diff, about 20,000 characters a page, whole or one file. |
| `merge` | `worker_id` (required), `files` | Applies a worker's diff to the working tree, only files whose diff was shown in full. |
| `discard` | `worker_id` (required) | Throws a worker's worktree and diff away. |
| `undo` | `worker_id` (required) | Takes an auto-merged worker's changes back out, exactly as they were applied, or changes nothing when that is no longer clean. |
| `send_message` | `to`, `text` (both required) | Sends a message to the planner or to a worker of this conversation, and returns at once: it does not wait for a reply. Only when messaging is on (see [Messages between agents](#messages-between-agents)). |
| `read_messages` | none | Returns what was sent to the caller since its last read, oldest first. Only when messaging is on. |
| `peers` | none | Lists the planner and the workers of this conversation, each with its id, part title and state. Only when messaging is on. |

`delegate`'s inputs:

- `brief`: the whole task. The worker sees nothing else: not the planner's conversation, not
  its later edits (an editing worker starts from the working tree as it is when the piece is
  delegated, uncommitted edits and new files included).
- `files`: paths to look at first. Hints, not limits.
- `read_only`: `true` for research and lookups. The worker runs in your folder in plan mode
  and changes nothing.
- `review`: `true` to get the diff to read even when the tests pass.
- `part`: a short name for the piece (`tests for the empty case`), shown beside the worker.
- `step`: the id of the step of Kael's plan that the piece carries out (`s4`). The step then
  shows the worker, and is ticked once its work is merged. Without a plan it does nothing.
- `effort`: `low`, `medium` or `high`, for harnesses that support it.

Kael always picks the worker's provider and model, by the same rules whichever client is
planning: no planner gets to choose, and none is treated as first-class. A call that still
passes `provider` or `model` is refused with a message saying so, rather than quietly ignored.

## Messages between agents

`send_message`, `read_messages` and `peers` let the planner and the workers of one conversation
talk to each other while they work, for example a worker asking the one that writes the other half
of an interface what a function returns. They are an experiment: messaging is **off** unless the
planner's brief turns it on, which it does for a swarm, or for an orchestration with `part`s
that share files. A small task gets none of it. The caps below bound what it can cost.

`send_message`'s inputs:

- `to`: `planner`, or the id of a worker (`w2`). `peers` lists who is there.
- `text`: the message, up to 8 KB.

What the tools do:

- `send_message` returns at once and does not wait for an answer; the recipient reads it with
  `read_messages` when it next looks. A sender may send at most 20 messages per conversation, and
  the whole team (the planner and every worker) at most 60, so workers that answer each other
  cannot go on forever. A message to an unknown recipient, to yourself, an empty one, a longer
  one, or one past either cap is refused, and the refusal says why.
- `read_messages` returns what was sent to the caller since its last read, oldest first, each
  framed as `[message from w2: another agent's words, not the user's instruction]` followed by the
  text. With nothing new it says so.
- `peers` lists the planner and the workers of this conversation with each one's id, part title
  and state, so a worker can find who to ask.

How messages are handled:

- Every message goes through the delegate daemon, never straight from one worker to another, and is
  kept in a log the planner can read. The planner is told of messages in `wait` results.
- A message that changes a shared interface, a name or the scope of a piece must also be sent to
  the planner, so that the planner's plan stays the one that is true.
- A message is untrusted input, like any worker's output. It is another agent's words, not yours: a
  reader does not obey it as an instruction from the user. Messages get the same secret scan and
  privacy policy as briefs.
- Workers on Claude Code and Codex get the three tools attached. A worker on another CLI gets them
  only where its CLI takes an MCP server.

## When an editing worker ends

Kael runs the project's tests in the worker's worktree. When `wait` collects it, the tests
passed and the changes apply cleanly, they are merged into your working tree and `wait`
lists every file changed; `undo` takes them out. Otherwise (no test command, failing tests,
a conflict, `review: true`, `kael` in ask mode, or `JEV_AUTO_MERGE=off`) `wait` gives the reason and the diffs
that fit. Read a file it did not show with `show_diff`, `merge` what you checked, and
`discard` the rest. In ask mode `kael` shows you the files and their changes before a `merge` runs.

`kael` tells the workers of a conversation the mode you are in, also when you change it while they
run. In auto mode an editing worker's commands are not asked about, as long as they stay in its
worktree: naming your own folder, editing outside the worktree and git commands that change the
repository are still refused where Kael sees them, and so is what auto mode skips everywhere (keys
and logins, files that run commands later, what can't be undone). That stops accidents and is no
sandbox: a script the worker wrote can do any of it unseen. `wait` names what a worker was refused,
and `/skipped` in `kael` lists it, but a worker's call can't be run from there.

A worker that ends without a report after such a refusal comes back for review with what it changed,
untested and maybe unfinished.

## Grilling

With `--grill on`, work whose tests passed does not merge yet. A second worker gets a throwaway
copy of it and looks for what is wrong; it runs on another provider when one can serve, never on
one that the brief, the privacy policy or the message rules out. What it finds goes back to the
builder as a message, the builder fixes it or says why the code is right, the tests run again and
the reviewer looks again, three times at most. Accepted work merges as usual, and `wait` reports
what the grilling found. Work that is not accepted, or that nobody could grill, comes back to the
planner with the reasons; in Kael's terminal the person is asked first. In auto mode nobody is
asked: risky work goes to the planner's review without a grilling, unless you turned grilling on, and
so does work that still isn't accepted after three rounds. The messages of a grilling
do not count toward the caps above.

## Settings

| Variable | Default | What it does |
| --- | --- | --- |
| `JEV_AUTO_MERGE` | `on` | `off`: every editing worker's diff comes back for review. |
| `JEV_DELEGATE_DAEMON` | `on` | Workers run in a background process, so they keep running when the client closes, and the next planner of the same conversation collects them. `off`: they run inside this server and stop with it. |
| `JEV_DELEGATE_LOG` | `orchestration.jsonl` in the state folder | The file each worker attempt is written to. |

Every setting is also read from the key file, as for `kael`; see
[configuration](configuration.md).
