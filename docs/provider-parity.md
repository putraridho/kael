# Provider feature parity audit

Status reflects the current provider backends. Kael runs each provider's CLI either
over a two-way protocol (Claude `stream-json` control protocol, Codex `app-server`, ACP for
Antigravity / `dsh` / worker Grok) or headless streaming (`gemini`, headless `grok`). Each gap is
one of three kinds:

- **Pass-through**: the CLI supports it, and Kael does not pass the flag or input.
- **Display**: the CLI already does it, and Kael drops the event, so the user never sees it.
- **Out of reach**: the feature exists only in a web app or an interactive UI.

## Already working

| Feature | Claude | Codex (`app-server`) | Gemini CLI / Antigravity (`agy acp`) | Grok (`grok` / `grok agent stdio`) | DeepSeek (`dsh --profile acp` / Claude fallback) |
| --- | --- | --- | --- | --- | --- |
| Session create & resume | `--resume` | `thread/start`, `thread/resume` | `--resume` / `session/load` | `--resume` / `session/load` | `session/resume` (fallback `session/new`) / `--resume` |
| Go on in a copy of a chat of its own app | `--resume` + `--fork-session` | `thread/fork` | none (chat as text) / `session/fork` (agy 1.5.23+) | `--resume` + `--fork-session` / `_x.ai/session/fork` | none (chat as text) |
| Permission modes & host approval | `--permission-mode` + `control_request` | `sandbox` + `approvalPolicy` + `approvals.rs` | `--approval-mode` / `session/set_mode` (`Edit` mapped) | `--permission-mode` + `--allow` / `session/set_mode` (`Edit` mapped) | `session/request_permission` (`Bash`/`Edit` mapped) |
| Streaming deltas | `--include-partial-messages` (`TextDelta`) | `item/agentMessage/delta` (`TextDelta` when enabled) | `message` delta / `agent_message_chunk` (`TextDelta`) | Headless: whole blocks / ACP: `agent_message_chunk` | `agent_message_chunk` (`TextDelta`) |
| Tool call & result pairing | `Event::Call` + `Tool` + `Edit` + `ToolResult` | `Event::Call` + `Tool` + `Edit` (unified diff) + `ToolResult` | `Event::Call` + `Tool` + `ToolResult` (+ error `Hint`) / ACP `Event::Call` + all `diff`s | `Event::Call` + `Tool` + `ToolResult` + `Thinking` / ACP `Event::Call` + all `diff`s | ACP `Event::Call` + all `diff`s + `ToolResult` |
| Image input | `stream-json` image blocks | `localImage` on new and resumed turns | Paths in prompt / ACP image blocks when advertised | Paths in prompt / ACP image blocks when advertised | ACP image blocks when advertised |
| Reasoning effort | `--effort` (Claude), `MAX_THINKING_TOKENS` (others) | `model_reasoning_effort` (`thread/start`/`resume`) + `CODEX_PERSISTENT` | — / ACP `thought_level` when advertised | `--reasoning-effort` / ACP `reasoning_effort` | ACP `reasoning_effort` (`low`/`high`/`max`) / `MAX_THINKING_TOKENS` |
| Extra directories | `--add-dir` | `writable_roots` in `sandbox_workspace_write` | `--include-directories` / `--add-dir` (+ `additionalDirectories` if advertised) | — / ACP `additionalDirectories` when advertised | ACP `additionalDirectories` when advertised |
| MCP attachment | `--mcp-config` + `ToolSearch` in `--tools` | `config.mcp_servers` | — / ACP `mcpServers` (with `mcp_refused` fallback) | — / ACP `mcpServers` (with `mcp_refused` fallback) | ACP `mcpServers` / `--mcp-config` |
| Compaction notice | `compact_boundary` -> `Event::Hint` | `thread/compacted` & `contextCompaction` -> `Event::Hint` | — | — | — |
| Native sub-agents | `parent_tool_use_id` isolation | `collabAgentToolCall` (all `receiverThreadIds` + `thread/read` nicknames) | — | — | — |
| User questions & elicitation | `AskUserQuestion` + `elicitation` | `requestUserInput` + `elicitation` | ACP `elicitation/create` | ACP `elicitation/create` | ACP `elicitation/create` |
| Plugins in `/plugins` | On, off, project's | On, off, project's, hooks that wait | Installed (on or off is not known) | Its own, the project's and Claude's | — |
| Adding and deleting a plugin | `claude plugin install`, `uninstall` | `codex plugin add`, `remove` | `agy plugin import` or `install`, `uninstall` | Claude's, or `grok plugin install`, `uninstall` | — |
| Updating a plugin | `claude plugin marketplace update`, `update` | `codex plugin marketplace upgrade`, `add` again | `agy plugin uninstall`, then `import` or `install` | `grok plugin update`, or `uninstall` and `install` | — |
| Turning a plugin on or off | `claude plugin enable`, `disable` | `enabled` in `config.toml` | Not in Kael: its state can't be read | `grok plugin enable`, `disable` for its own | — |
| A plugin's skills and commands | Text sent by Kael | Text sent by Kael | Text sent by Kael | Text sent by Kael | Text sent by Kael |
| Plugins that only a repo turns on | `enabledPlugins` in `--settings`, off until a yes | `config.plugins`, off until a yes (before 0.151 all plugins are off until then) | Told about, can't be held back | Grok's own folder trust | — |
| A plugin that changed since a yes | `enabledPlugins` in `--settings` | `config.plugins` (before 0.151 all are off) | — | `disabled` in a `GROK_HOME` of its own | — |
| User's own MCP, skills, hooks, plugins | `--setting-sources` | User config loaded | User config loaded | User config loaded | User config loaded |
| Web search | `WebSearch` tool | `webSearch` (`query`, `action`, `result`) | CLI default | CLI default | CLI default |

## Gaps

| # | Provider | Feature | Kind | Evidence | Effort |
| --- | --- | --- | --- | --- | --- |
| 1 | Codex | Web search calls captured | Display | Handled in `started_events` and `completed_events` (`webSearch` `query`, `action`, `result`) | Closed |
| 2 | Codex | MCP tool calls, sub-agent items captured | Display | `collabAgentToolCall` iterates all `receiverThreadIds` with `thread/read` nickname lookup into `Event::SubAgent` | Closed |
| 3 | Codex | Image generation (`image_generation` feature: stable, on) | Display | Output item type not yet mapped; the image file needs to be shown or its path printed | M |
| 4 | Codex | Images on resumed turns | Pass-through | `app-server` `turn/start` sends `localImage` blocks on both new and resumed threads | Closed |
| 5 | Claude | `--effort` flag & env preservation | Pass-through | `--effort <level>` on Claude; user `MAX_THINKING_TOKENS` preserved when Kael effort is unset; `ToolSearch` kept when MCP attached; unknown `control_request` returns JSON-RPC error | Closed |
| 6 | Claude | Claude in Chrome (`--chrome`) | Pass-through | Not passed; needs the extension, so opt-in only | S |
| 7 | All | The model's questions | Display | One question card in the full-screen UI and Turnout (`Questioner`): Claude's `AskUserQuestion` (`question_wire.rs`; switched off with `--disallowedTools` where nobody can answer), Codex's `request_user_input` (`app_server/approvals.rs`; its feature switch unchecked against a live codex), and an `ask_user` MCP tool for agy and dsh (`ask_mcp.rs`). Off where nobody can answer. Gemini CLI and headless Grok take no MCP; Grok over ACP does, but is not given the tool | Closed, except Grok and Gemini CLI |
| 8 | Claude | Sub-agent progress | Display | `--forward-subagent-text` not passed; sub-agent text is kept out of the answer | S–M |
| 9 | All | Extra directories (`--add-dir`) | Pass-through | Claude `--add-dir`, Codex `writable_roots`, Gemini CLI `--include-directories`, Antigravity `--add-dir`, Grok/DeepSeek ACP `additionalDirectories` when advertised | Closed for Claude, Codex, Gemini, Antigravity |
| 10 | agy | Image input | Pass-through | ACP `session/prompt` sends inline image blocks when `promptCapabilities.image` is advertised | Closed |
| 11 | agy | Effort | Pass-through | ACP `session/set_config_option` sets advertised `thought_level` option | Closed |
| 12 | agy | Plan updates | Display | `session/update` `plan` mapped to `Event::Todos`; `available_commands_update` still ignored | Partially closed |
| 13 | Gemini, Grok | Image input (CLI) | Pass-through | Paths in prompt text for headless CLIs; ACP Grok uses image blocks when advertised | Closed for ACP |
| 14 | All | Structured output (`--json-schema`, `--output-schema`) | Pass-through | Not exposed; useful for `-p` scripting | M |

## Out of reach

These exist only in a web app or an interactive UI. A headless CLI cannot provide them:

- Claude Artifacts, ChatGPT Sites/Canvas, Gemini Canvas. The nearest substitute is the model
  writing an HTML file and Kael opening it (a possible `/open` or preview command).
- ChatGPT and Gemini Deep Research, Claude Projects, memory in the web apps.
- Provider-only interactive slash commands. Kael already has its own `/skill`.
