# Configuration reference

Every setting Kael and its tools read, grouped by what it changes. You need none of them to
start: [`.kael.env.example`](../.kael.env.example) has the keys, and `kael doctor`
says what is ready and what is missing. Everyday choices are not settings: change them inside
Kael with `/provider`, `/agents on|off`, `/settings grilling`, `/verify` and `/mode` (or Shift-Tab), and each is kept
for the next session.

## Where settings live

- **`~/.kael.env`**: one `KEY=VALUE` per line. Lines starting with `#` are ignored, quotes
  are optional, and a leading `export ` is allowed. Keep it private with `chmod 600`, because it
  holds keys. `KAEL_ENV` (or the older `JEV_ROUTER_ENV`), exported in your shell, names a
  different file. An older `~/.jev-router.env` is still read, after `~/.kael.env`.
- **Older names**: every setting here was called `JEV_` before the rename, and the `JEV_` name
  still works, in your shell, in `~/.kael.env` and in the layered files below. In your shell and
  in `~/.kael.env`, the `KAEL_` name wins when both are set. Some names stay as they are:
  `JEV_API_KEY` is TypeSafe's Jev key, not a Kael setting, and `JEV_MODEL`, `JEV_TYPESAFE_URL`
  and `JEV_TIMEOUT_MS` are about TypeSafe's Jev service.
- **Your shell**: a variable set in the environment wins over the file. A few settings are read
  from the shell only; they are listed under [Shell only](#shell-only).
- **Layered files**: `~/.config/kael/config.env` (your defaults),
  `~/.config/kael/profiles/<name>.env` (chosen with `--profile <name>` or `KAEL_PROFILE`) and a
  project's `.kael/config.env` (only `KAEL_BELL`, `DOWNGRADE_AFTER` and `CODE_STRONG_THRESHOLD`).
  These win over `~/.kael.env`, and the shell wins over them. Keys never go in them.
  `config.env` may name the profile too, with a `KAEL_PROFILE=<name>` line.
  `/config` shows the effective settings and the file each one came from. Turnout and `kael-acp`
  (Kael in an editor) read these files when they start, so restart them after a change. For
  `kael-acp` the project is the folder the editor starts it in. Opened from a menu, they may not
  see what your shell exports, so what must hold there belongs in `config.env`.
- **Older folders**: on Linux and macOS, the first start moves `~/.config/jev-code` to
  `~/.config/kael` and `~/.local/state/jev-router` to `~/.local/state/kael`, leaving a link at
  each old name so older versions still find them. On Windows they stay where they are. A
  project's `.jev` folder keeps working: Kael still reads it, a file in `.kael` wins over the
  same file in `.jev`, and a project with only `.jev` gets its new files there too. Rename it
  to `.kael` once everyone on the project uses Kael.

Login-based providers (Claude, Codex, Grok, Gemini) need nothing here: log in with that tool's
own command.

## Keys

| Setting | Default | What it does |
| --- | --- | --- |
| `JEV_API_KEY` | unset | Jev judges each request (task type, difficulty, security). Without it nothing is sent to api.typesafe.ai: local keyword rules judge each request on this machine (a lookup goes to the cheapest good-enough model, a change to the everyday one, a long failure report or review to the top one, a short follow-up stays put). |
| `TYPESAFE_API_KEY` | unset | Accepted alias of `JEV_API_KEY`. Set one of the two, not both. |
| `JEV_MODEL` | `jev-1.16.0` | The Jev model routing asks for. The default is TypeSafe's long-term-support model (supported through at least 2028-12-16), pinned so routing does not change when TypeSafe moves its `jev-latest` alias. `jev-1.14.0` goes back to the model the routing thresholds were first tuned on; `cargo run --bin tune` compares them. |
| `JEV_TYPESAFE_URL` | `https://api.typesafe.ai/v1/systemone` | Another Jev endpoint: a proxy, a test server, or `https://api.us.typesafe.ai/v1/systemone` to keep Jev's processing in the United States (billed at 1.1x the model's rate). |
| `DEEPSEEK_API_KEY` | unset | Enables DeepSeek, paid per token with no subscription. Setting the key is your agreement to pay, so it is used only for work the router judges safe for it (never security). |
| `OPENCODE_API_KEY` | unset | Turns on `opencode-go`: the open coding models of OpenCode's Go plan, a flat price a month. Sent only to OpenCode: to run turns, to ask whether the key has the plan (when Kael checks your providers), and, after OpenCode turned a turn down, to ask when a limit ends or whether it takes the key. The list of the plan's models is asked without it. What it is used for, and what Kael keeps from it: [OpenCode Go](guide.md#opencode-go). |
| `OATHBREAKER_API_KEY` | unset | Lets a message ask for an uncensored model on Oathbreaker, paid per token to Oathbreaker. Sent only to Oathbreaker (to check account balance and run turns on Oathbreaker). See [uncensored turns](guide.md#uncensored-turns). |
| `KAEL_UNCENSORED_CATALOG` | unset | `off` keeps the uncensored model pick from fetching NanoGPT's model list; the uncensored models built into Kael and any list kept from before are shown. See [uncensored turns](guide.md#uncensored-turns). |
| `NANOGPT_API_KEY` | unset | Lets a message ask for an uncensored model on NanoGPT, paid per token to NanoGPT. Sent only to NanoGPT (to check account balance and run turns on NanoGPT). See [uncensored turns](guide.md#uncensored-turns). |
| `XAI_API_KEY` | unset | Grok with an API key. Optional when you use `grok login`. API-key authentication is not proof that a turn uses your subscription quota. |
| `GEMINI_API_KEY`, `GOOGLE_API_KEY` | unset | Gemini with an API key, instead of `gemini` or `agy` login. |
| `GOOGLE_GENAI_USE_VERTEXAI`, `GOOGLE_GENAI_USE_GCA` | unset | Set one to `1` for Vertex AI or Google Cloud auth with Gemini. |

### Adding the Jev key

`kael key` is the easy way to set `JEV_API_KEY`. Get a key at
console.typesafe.ai, under API Keys, then run it and paste the key:

- The key shows as dots with a count, never as text, and Enter checks it with Jev before saving
  (one small test request; no prompt or file is sent). A key Jev turns down is not saved and you
  can paste again. A paste of several lines is refused rather than joined into one key. If Jev
  can't be reached, the key is saved anyway and marked as not checked; `kael doctor` checks
  it later. Esc while Jev checks stops the check and saves nothing.
- It is saved as `JEV_API_KEY` in `~/.kael.env` (or the file `KAEL_ENV` names). Other lines in the
  file stay as they are, an older `TYPESAFE_API_KEY` line is replaced, and the file is written in
  one step and kept readable by you only (on Windows, by your user only).
- Enter with nothing typed keeps the current key; Esc cancels and changes nothing (exit 130).
- `kael key status` shows whether a key is set, its last four characters (none for a key
  shorter than 12) and where it comes from. It exits 1 when no key is set, so scripts can check.
- `kael key remove` asks, then takes the line out of the file. `--yes` skips the question,
  which is needed when no terminal can answer.
- Piped in (`echo "$KEY" | kael key`), it checks and saves without questions; a refused key
  or an empty pipe exits 2 and nothing is saved. A key on the command line itself is refused, so
  it never lands in your shell history.
- A key your shell sets (`JEV_API_KEY` or `TYPESAFE_API_KEY`) is read before the file. The screens
  say so when that is the case.

The first interactive start with no key and no key file shows a welcome screen that asks for the
key once. Enter skips, and the skip is remembered. Scripts, `-p` runs and the editor bridge are
never asked. The screens follow `NO_COLOR` and `--no-color`, and fall back to plain lines on a
`TERM=dumb` terminal.

## Routing

| Setting | Default | What it does |
| --- | --- | --- |
| `KAEL_CHAINS` | unset | A JSON file that replaces the model order for some task types, for example `{ "hard_debug": ["codex:gpt-6.1-sol", "claude:claude-opus-5-5"] }`. |
| `KAEL_LEARNED_ROUTING` | `on` | Lets accepted outcomes (checked turns that held up) reorder models of the same tier in a task's chain once each has at least 5 checked turns. Pins, your own chains, security rules and quota steering are never overridden. With no data nothing changes. |
| `KAEL_PROMPT_ROUTE` | `on` | Follows a model or provider named in a message ("use claude", "don't use codex") for that turn. `off` ignores it; kael-gateway reads it too. |
| `KAEL_CASCADE` | `on` | A short plain follow-up ("ok", "go on", "yes do it") stays on the current model without asking Jev, so it never waits on the network. `off` asks Jev about every message. |
| `KAEL_UPGRADE_WAITS` | `on` | With a large warm cache (100k tokens or more), an upgrade Jev suggests for a non-security turn waits: the current model takes the turn at high effort and moves up only when a check fails or you correct it. `off` upgrades at once. |
| `JEV_TIMEOUT_MS` | `3000` | Longest wait for Jev before a turn goes ahead on its current model. |
| `KAEL_LOCAL_ONLY` | `0` | Prevents prompts from leaving this machine. Any value but `0`, `off`, `no`, `false` or nothing turns it on; a note after ` #` is no part of it. The current providers are cloud-based, so this can leave no route rather than silently sending the prompt elsewhere. It holds in every Kael program, wherever it is set (the environment, `config.env`, a profile, `~/.kael.env` or `privacy.rules`): `kael-ask` and `kael-chat` send nothing, `kael-delegate-mcp` starts no worker, `kael-claude` doesn't start Claude Code, and `kael-gateway` answers its requests with the reason. `kael-claude` and `kael-gateway` go by the files: `0` in your shell doesn't turn the mode off there. When a line that doesn't count, or a profile or file that can't be read, may have been meant to turn it on, nothing is sent until you correct it or set this to `0`. |
| `KAEL_PROBE_CACHE` | on | `off` skips the cached provider readiness snapshot and probes again at startup. |
| `KAEL_GEMINI_USAGE` | on | Reads Gemini plan usage from `agy -p /usage`. `off` stops it. |
| `DOWNGRADE_AFTER` | `2` | With routing off (`/provider off`), or in the gateway: easier turns before stepping back to Sonnet. Automatic provider routing uses task-specific chains instead. |
| `CODE_STRONG_THRESHOLD` | `0.85` | With routing off (`/provider off`), or in the gateway: the Jev reasoning confidence for Opus. |

## Big tasks and workers

| Setting | Default | What it does |
| --- | --- | --- |
| `KAEL_ORCH_TRIGGER_P` | `0.60` | A request is orchestrated when Jev scores it multi-part at this cutoff or above (0 to 1). |
| `KAEL_ORCH_REQUIRE_TOP` | `on` | Orchestrates only turns normal routing already sends to a top model, so planning never costs a tier the turn would not have paid for. `off`: a multi-part request on an everyday route is planned by a top model instead. |
| `KAEL_AUTO_MERGE` | `on` | Merges eligible workers after checks pass. `off` requires explicit review and merge. |
| `KAEL_PLAN_LIST` | `on` | `off` keeps no plan beside the chat, and gives no model the tool for it. |
| `KAEL_DELEGATE_DAEMON` | `on` | A background process keeps workers running after Kael or the terminal closes. `off` runs workers inside the planner's own delegate tool, so they stop with it. |
| `KAEL_DELEGATE_BIN` | next to `kael` | The delegate tool orchestration uses, if it is not next to `kael`. |

## After a turn

| Setting | Default | What it does |
| --- | --- | --- |
| `KAEL_VERIFY_REUSE` | `off` | Experimental: reuses a check reported by the model. Tool results are not correlated with calls, so concurrent or background tools can cause an incorrect pass. |
| `KAEL_DIGEST` | `on` | Keeps long outputs whole: a long `!command` output is saved to `<project>/.kael/outputs/`, and a shortened catch-up for another provider writes the missed turns to `<project>/.kael/handoff/`; the message names the file and carries a digest. `off` keeps only what fits. |
| `KAEL_AUTOCOMPACT` | `90` | Compacts before a message when reported context occupancy reaches this percent. `50` to `99`, or `off`. Unknown occupancy never triggers auto-compaction. |
| `KAEL_BELL` | `on` | Rings the terminal bell after turns taking at least 15 seconds, and in a session when something new waits on you (an approval, a question, a worker's question) after 15 seconds without a key. `off` disables it. |
| `CODE_IDLE_TIMEOUT_SECS` | `900` | Stops a turn when the tool prints nothing for this long. |

## Routing trial

A trial compares auto routing with the model you would pick yourself, on your own work. It is
off unless you set it, and nothing is ever sent anywhere: you export the numbers and decide.

| Setting | Default | What it does |
| --- | --- | --- |
| `KAEL_TRIAL` | unset | Your usual model, written as `/model` takes it (`codex`, `sonnet`, `claude:<model>`). At the first turn of each session a coin flip puts the session on that model or on auto; you never choose, and the screen never says which. `/model` still works, and is recorded as you overriding the side. `off` or unset ends the trial. `auto` is not accepted, since it is one of the two sides. |

Each turn in a trial is logged to `audit.jsonl`, from the terminal and from the editor bridge
alike: which front end ran it, the side, whether Jev or the local rules judged it, whether the
provider changed from the turn before, and whether you overrode the side (with `/model`, or by
naming or ruling out a provider in the message).

A folder is measured when it holds `.kael/trial-check`: its first line that is not blank or a
`#` comment is the command that checks a turn's changes (for example `cargo test -q`). In a trial
it runs after each turn that changed files, in place of `/verify`, even when verify is off. A
folder without it is counted as unmeasured, so its pass rate is not mistaken for one.

- `kael trial export [file]` writes the trial's turns to `file` (or prints them), one JSON
  line each: days since the first trial turn, session and folder as plain numbers, front end,
  side, judge, override, provider switch, provider name, outcome, check verdict, acceptance,
  time, tokens and tool calls. No prompts, answers, folder names or model names. Read it before
  you share it.
- `kael trial report [exports...]` compares the two sides: sessions, turns, answered share,
  overrides by turn and by session, provider switches, check pass rate in measured folders,
  accepted share, median time and tokens per turn, split by front end, and auto's overrides in
  the first three days against later ones. With no files it reads this machine's log; several
  exports are counted together with their sessions kept apart.

## Tool permissions

The first session on a machine starts in `ask` mode, which asks before every edit and command.
`/mode` changes the mode (`ask`, `edit`, `plan`, `auto`), Shift-Tab goes round `ask`, `plan` and
`auto`, and the last one is kept; `--mode` sets it for one session. If you used Kael before this
and never picked a mode, you stay in `edit`. So does a one-shot run (`kael -p`), where nobody can
be asked.

`edit` mode changes files without asking. Which commands it asks about is up to each CLI: Claude
Code runs common file commands in the project without asking, `rm` too, and Codex runs whatever its
sandbox holds. Use it inside a git repository.

In `plan` mode nothing is changed. Reading the project goes ahead, reading outside it or on the web
asks, and everything else is refused without asking: edits, shell commands that do more than read,
and every tool of an MCP server, since Kael can't tell which of them only read. Rules you saved
earlier, `CODE_ALLOWED_TOOLS` and your Claude Code `allow` rules don't change that. To have a plan
carried out, leave the mode first.

`auto` never waits for you: a call runs or is skipped at once, and `/skipped` lists what was skipped.
See [Auto mode](guide.md#auto-mode).

| Setting | Default | What it does |
| --- | --- | --- |
| `CODE_ALLOWED_TOOLS` | unset | Tools that may be used without asking, for example `"Bash(cargo test) Bash(git status)"`. In `auto` it (and saved `/permissions` rules) allow commands that can't be undone, but no keys and no settings. |
| `KAEL_AUTO_GUARD` | `on` | `off` disables auto mode's tool guardrail (`auto_guard`) and allows Codex sandbox retries so calls run without skipping. |
| `CODE_CLAUDE_TOOLS` | a lean coding set | Claude Code's built-in tools offered to the model. Unset: Bash, Read, Edit, Write, Glob, Grep, WebFetch and WebSearch (plus AskUserQuestion and ExitPlanMode where they are needed), which sends about 8k fewer tokens with every Claude turn. `all` restores Claude Code's default set (Agent, Skill, ...), or list the tools, for example `Bash,Read,Edit,Write,Glob,Grep,Agent,Skill`. |
| `CODEX_SANDBOX` | `workspace-write` | The Codex sandbox: `read-only` or `workspace-write`. Anything else is ignored. |
| `CODEX_NETWORK` | `on` | Lets Codex commands use the network and open local ports (vitest, dev servers, `gh`, `git push`). The workspace-write sandbox still confines file writes. `off` closes them. |
| `CODEX_GIT_WRITE` | `on` | Lets Codex write the repository's git folder, so `git add` and `git commit` work without hitting sandbox retries (`off` keeps `.git` read-only). |
| `CODEX_PERSISTENT` | `off` | Codex persistent mode: GPT-6.3 Astra keeps working on one request for hours, up to a day, in place of the `/effort` level, and Kael waits up to 24 hours for a quiet Codex turn instead of `CODE_IDLE_TIMEOUT_SECS`. A model without the mode uses its default effort. `/persistent on\|off` changes it for one session. |

## Programs and updates

| Setting | Default | What it does |
| --- | --- | --- |
| `CLAUDE_BIN`, `CODEX_BIN`, `GROK_BIN`, `GEMINI_BIN`, `AGY_BIN`, `DSH_BIN` | found on `PATH` | Paths, only if a tool is not on your `PATH`. |
| `KAEL_GEMINI_CLI`, `GEMINI_FLAVOR` | automatic (`agy` when installed, else `gemini` if configured) | Overrides which Gemini CLI runs: `gemini` (`gemini-cli`) or `agy` (`antigravity`). `KAEL_GEMINI_CLI` wins when both are set. |
| `PAGER` | `less -R` | What `/diff` pipes long output through on a terminal. |
| `VISUAL`, `EDITOR` | `vi` | The editor of `/edit` and `/init`. `VISUAL` wins over `EDITOR`. |
| `KAEL_UPDATE_CHECK` | `on` | Says at startup when a newer Kael is on main (checked at most once a day). `off` disables it. |
| `KAEL_SOURCE_DIR` | found automatically | The checkout `/update` uses, only if it cannot locate the installed source. |

## Logs

All are JSON lines in `~/.local/state/kael` unless you name another file.

| Setting | Default file | What it holds |
| --- | --- | --- |
| `KAEL_CODE_LOG` | `code-turns.jsonl` | Kael's turns. |
| `KAEL_FAILURE_LOG` | `provider-failures.jsonl` | Provider failure messages and raw lines. |
| `KAEL_DELEGATE_LOG` | `orchestration.jsonl` | Delegated worker attempts. |
| `KAEL_GATEWAY_LOG` | `gateway.jsonl` | Gateway routing decisions. |
| `KAEL_USAGE_LOG` | `usage.jsonl` | Gateway request and response usage. |
| `KAEL_TURNS_LOG` | `turns.jsonl` | Gateway aggregated turns. |
| `KAEL_ORCH_LOG` | `orch.jsonl` | Gateway orchestration decisions. |

## Shell only

These are read from the process environment, not from `~/.kael.env`. Export them in your
shell; a line in the file alone has no effect.

### Display and files

| Setting | What it does |
| --- | --- |
| `KAEL_ENV` | Uses another settings file instead of `~/.kael.env`. Must be exported before startup. |
| `KAEL_PROFILE` | The profile in `~/.config/kael/profiles/<name>.env`, like `--profile`. |
| `KAEL_THEME` | `light` or `dark` palette (default: the terminal's background); `mono` for no colour. |
| `NO_COLOR` | Set to turn colours off. |
| `KAEL_REDUCED_MOTION`, `REDUCE_MOTION` | `1` keeps the screen still (no animated meter, blink or eased scroll). |
| `KAEL_VIM` | `1` for vim keys in the input box (Esc enters normal mode for h j k l; i, a or o to type again; while a turn is running, Esc still stops the turn). |
| `KAEL_INLINE` | `1` keeps the conversation in the terminal's scrollback with no side panel (easier for screen readers). |
| `KAEL_CLASSIC_UI` | Set to anything to use the plain line-by-line interface instead of the full screen. MCP forms can't be answered there. |
| `KAEL_SHOW_NARRATION` | `1` prints what the model says between tool calls into the scrollback. |
| `KAEL_CODE_GUTTER` | `1` adds the speaker column beside an answer printed outside the interactive screen (pipes, `-p`). Off so plain output stays flush left. |
| `KAEL_KEYBINDINGS` | Your keybindings file. The default is `~/.config/kael/keybindings`; an older `~/.config/jev-router/keybindings` is still read when that one is missing. |
| `KAEL_LOG_MAX_MB` | Log rotation size in MB. Default `50`; `0` disables rotation. |
| `CODEX_HOME` | Codex's home folder, so both the CLI and its telemetry reader see it. |
| `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` | Where config, data and state folders go. |

### Gateway (`kael-claude`, `kael-gateway`)

Export these before starting the gateway; a running gateway keeps its startup settings.
The Claude mod starts with orchestrate mode off unless `KAEL_ORCH_DEFAULT` is on.

| Setting | Default | What it does |
| --- | --- | --- |
| `KAEL_GATEWAY_ADDR` | `127.0.0.1:18780` | The address the gateway listens on. |
| `KAEL_GATEWAY_ALLOW_REMOTE` | `0` | Only `1` permits a non-loopback bind. Keep it off unless exposure is intentional. |
| `KAEL_GATEWAY_TOKEN`, `JEV_GATEWAY_TOKEN` | generated on non-loopback bind | Bearer token required by the gateway (except `/healthz`). When unset on a remote/non-loopback bind, a random token is generated and saved to `gateway.token` in the state directory. `KAEL_GATEWAY_TOKEN` wins over `JEV_GATEWAY_TOKEN`. |
| `KAEL_GATEWAY_MAX_INFLIGHT` | `32` | Most requests in flight at once. |
| `KAEL_GATEWAY_UPSTREAM` | `https://api.anthropic.com` | Where the gateway forwards requests. |
| `KAEL_DELEGATE` | `on` | `off` starts `kael-claude` without the delegate tool (the MCP server `kael`). |
| `KAEL_ORCH_DEFAULT` | `off` | `on` starts a `kael-claude` session with orchestrate mode on. |
| `ORCH_TRIGGER_P` | `0.70` | The gateway orchestrates a prompt Jev scores multi-part at this cutoff or above. |
| `ORCH_PLANNER` | `claude-opus-5-6` | The gateway's planner model. |
| `ORCH_REQUIRE_OPUS` | `on` | Orchestrates only a prompt normal routing would have sent to Opus. `0` or `off` disables it. |
| `KAEL_FABLE` | `on` | The gateway's Fable tier. `off` disables it. |
| `FABLE_THRESHOLD` | `0.90` | The very-hard score at or above which a turn bound for Opus goes to Fable instead. Not calibrated yet. |
| `WORKER_CHEAP_P` | unset | Optional worker simple-task confidence override. Unset, workers never get Haiku. |
| `KAEL_CORRECTION_CHECK` | `0` | `1` adds a judgment of whether each turn corrects the last one. Off because it has not proved useful yet. |
| `DOWNGRADE_AFTER`, `CODE_STRONG_THRESHOLD` | `2`, `0.85` | Shared with routing-off Kael, but the gateway reads them from the shell only. |

### Evaluation tools

`chat` uses your Claude Code login, not an `ANTHROPIC_API_KEY` from the settings file. Confidence
defaults vary by command; calibrate before changing them.

| Setting | Example | What it does |
| --- | --- | --- |
| `CHEAP_THRESHOLD` | `0.50` | `chat` and `route`: the Jev simple confidence for Haiku. `tune` suggests a value. |
| `STRONG_THRESHOLD` | `0.85` | `chat`: the Jev reasoning confidence for Opus. |
| `MISS_BUDGET` | `0.05` | `tune`: the miss rate its suggested cutoff must stay within. |
| `ASK_IDLE_SECS` | `600` | `ask`'s silent-turn timeout in seconds (separate from Kael's idle timeout). |
| `ROUTE_MODE` | `code` | `route`: `code` uses code mode's tiers, `provider` measures the multi-provider router's judgment. |
| `ROUTE_SIGNALS` | `1` | `route` in code mode: print the signals too. |
| `ROUTE_JSON` | `1` | `route`: print one JSON object per prompt. |
| `ROUTE_CREDITS` | `1` | `route`: allow pay-as-you-go models such as Fable. |
| `ROUTE_CODEX_MODELS` | `gpt-6.1-sol,gpt-6.1-terra,gpt-6-luna` | `route`: the Codex models it treats as usable. None of these `route` settings change live provider entitlements. |

## Settings that were removed

Kael no longer reads these. It starts with the default instead, and `kael doctor` and
`/settings` say when one is still set.

| Setting | Use instead |
| --- | --- |
| `JEV_PROVIDERS` | `/provider on\|off` in a session; routing is on by default. |
| `JEV_ORCHESTRATE` | `/agents on\|off` in a session; on by default, off in one-shot runs. |
| `JEV_VERIFY` | `/verify off\|auto\|<command>` in a session; `auto` by default. |
| `CODE_PERMISSION_MODE` | `/mode` or Shift-Tab in a session, or `--mode`; `ask` in a first session. |
| `JEV_ALLOW_CREDITS` | Nothing: Fable is used on a Claude Max or Ultra plan, which include it, and not on Pro. |
