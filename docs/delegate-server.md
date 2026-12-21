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
kael-delegate-mcp [--dir <project>] [--planner <provider:model>] [--avoid <provider:model>,...] [--conversation <key>]
```

| Option | What it does |
| --- | --- |
| `--dir` | The project the workers work in. Default: the folder it was started in. |
| `--planner` | The planner's own `provider:model`, written beside each worker in the orchestration log. |
| `--avoid` | Models no worker may use, comma separated (`codex:gpt-5,grok:grok-4`). |
| `--conversation` | The conversation the workers belong to: `/agents` and the side panel of that conversation list them, and no other does. |

The handshake is instant: providers are looked at on the first call that needs them. A client that takes the usual `mcpServers` entry can attach it like this:

```json
{ "mcpServers": { "kael": { "command": "kael-delegate-mcp", "args": ["--dir", "/path/to/project"] } } }
```

Workers answer to the privacy policy, routing rules and budget in your state folder and the
project, as `kael`'s workers do, and run on your providers' own logins. Your client
decides whether it asks you before each tool call.

## Tools

| Tool | Input | What it does |
| --- | --- | --- |
| `list_models` | none | The models Kael can pick a worker from now (logged in, not cooling down, plan not spent, billing allowed), with each plan's usage and how many workers it runs. For information only: the planner cannot choose from it. |
| `delegate` | `brief` (required), `files`, `read_only`, `review`, `part`, `effort` | Starts one worker on the brief and returns its task id at once; the worker runs in the background. |
| `wait` | `task_ids`, `timeout_seconds`, `any` | Collects workers that ended, with each one's result. An editing worker's changes are merged here, never while the planner works. |
| `show_diff` | `worker_id` (required), `file`, `offset` | Pages a worker's diff, about 20,000 characters a page, whole or one file. |
| `merge` | `worker_id` (required), `files` | Applies a worker's diff to the working tree, only files whose diff was shown in full. |
| `discard` | `worker_id` (required) | Throws a worker's worktree and diff away. |
| `undo` | `worker_id` (required) | Takes an auto-merged worker's changes back out, exactly as they were applied, or changes nothing when that is no longer clean. |

`delegate`'s inputs:

- `brief`: the whole task. The worker sees nothing else: not the planner's conversation, not
  its uncommitted edits (an editing worker starts from the last commit).
- `files`: paths to look at first. Hints, not limits.
- `read_only`: `true` for research and lookups. The worker runs in your folder in plan mode
  and changes nothing.
- `review`: `true` to get the diff to read even when the tests pass.
- `part`: a short name for the piece (`tests for the empty case`), shown beside the worker.
- `effort`: `low`, `medium` or `high`, for harnesses that support it.

Kael always picks the worker's provider and model, by the same rules whichever client is
planning: no planner gets to choose, and none is treated as first-class. A call that still
passes `provider` or `model` is refused with a message saying so, rather than quietly ignored.

## When an editing worker ends

Kael runs the project's tests in the worker's worktree. When `wait` collects it, the tests
passed and the changes apply cleanly, they are merged into your working tree and `wait`
lists every file changed; `undo` takes them out. Otherwise (no test command, failing tests,
a conflict, `review: true`, or `JEV_AUTO_MERGE=off`) `wait` gives the reason and the diffs
that fit. Read a file it did not show with `show_diff`, `merge` what you checked, and
`discard` the rest.

## Settings

| Variable | Default | What it does |
| --- | --- | --- |
| `JEV_AUTO_MERGE` | `on` | `off`: every editing worker's diff comes back for review. |
| `JEV_DELEGATE_DAEMON` | `on` | Workers run in a background process, so they keep running when the client closes, and the next planner of the same conversation collects them. `off`: they run inside this server and stop with it. |
| `JEV_DELEGATE_LOG` | `orchestration.jsonl` in the state folder | The file each worker attempt is written to. |

Every setting is also read from the key file, as for `kael`; see
[configuration](configuration.md).
