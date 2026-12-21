# Kael guide

The complete reference: every command, setting, log field and the data behind the routing
defaults. For an overview, installation and quick start, see the [README](../README.md).

## Getting started without coding

Kael does not need a coding background. It works in any folder.

1. Sign in to at least one provider (`claude auth login`, `codex login`). Run `kael doctor` to see which are ready and how to fix the rest.
2. Open a terminal in the folder you want to work on and run `kael`.
3. Describe what you want in plain words. Kael picks a model for each request and switches provider if one hits a usage limit.

At the start of each session Kael prints a one-line hint (just type what you want, `/help`, `/undo`). Errors say what happened in plain words, then list the next steps under "Try:".

Outside a git repository, Kael works, but `/undo` and the change summary are unavailable, and Codex and Gemini skip the folder. Run `git init` in the folder to turn them on.

## Overview

Kael is an LLM router for coding agents, in Rust. It used to be called jev-code: the old
command names still work, and the first start carries your settings, key and sessions over.
Its three parts are named after the orbs:

- **Quas**, the router, decides which model takes each turn ([How Kael chooses a
  model](#how-kael-chooses-a-model)).
- **Wex** is the workers: the provider CLIs that do the work, one per turn, or several at once
  when a big task is split up ([Orchestration across providers](#orchestration-across-providers)).
- **Exort** is the bridges to other apps: `kael-claude` and its gateway for Claude Code, the
  `kael-delegate-mcp` tool, and `kael-acp` for editors ([Editors over
  ACP](#editors-over-acp-kael-acp-experimental)).

Jev (TypeSafe System One) judges each request when you have a Jev key, and local rules judge it
when you do not; code maps the judgment to a model and gates the cheap route on confidence. The
gateway, started by `kael-claude`, sits in front of Claude Code and routes each turn between
Claude models, and in orchestrate mode splits a big task across workers. `kael` is a
terminal coding agent that routes each turn across Claude, Codex, Gemini, Grok and DeepSeek,
using only the providers you can really use right now and failing over when one cannot take
the turn (see [Code mode](#code-mode-kael)). A chat REPL and the `tune` calibration
sweep complete the set. The router fixes the two things that make routers bad:

1. **Memory across switches.** The model has no memory — the _transcript_ does.
   One canonical history (`Transcript`) is sent in full to whichever model a turn
   routes to, so continuity survives every switch. (You lose the prompt _cache_
   when you switch models — that's cost, not memory.)
2. **Guessed thresholds.** The cheap-route confidence cutoff is **calibrated from a
   labeled set**, not guessed. `tune` sweeps it and prints the savings/miss curve.

## Design

- **Judge the task, not the model.** Jev returns a `Choice` over `{simple, standard,
reasoning, unclear}` with described criteria — never "which model".
- **Code owns policy.** Three tiers: cheap (`claude-haiku-5-5`) when `simple` AND
  `confidence ≥ CHEAP_THRESHOLD`; strong (`claude-opus-5-5`) when `reasoning` AND
  `confidence ≥ STRONG_THRESHOLD`; mid (`claude-sonnet-5-5`) for everything else
  (`standard`, `unclear`, or a low-confidence judgment). Defaults 0.50 / 0.85 come
  from `tune` plus a 1000-prompt run: Haiku answers were checked at the cheap boundary,
  and Sonnet matched Opus on all 52 sampled prompts below the strong one (Opus-graded).
- **Hard rules before the gate** (`router::route_turn`): security-sensitive requests
  (auth, passwords, tokens, crypto, sanitizing, CORS…) always go strong, whatever Jev
  says; a short follow-up Jev isn't confident about ("go on", "why?") stays on the
  model that answered the previous turn. `tune` calibrates Jev's judgment only and
  ignores these rules.
- **Verify variant** (recommended, in `router::answer_is_adequate`): run cheap, then
  ask Jev a `Noul` "does this fully answer it?" and escalate if low — the cutoff then
  tracks answer quality, which is far more stable than predicting difficulty up front.

## Calibration and the chat REPL

```bash
export TYPESAFE_API_KEY=...        # optional: Jev judgment (JEV_API_KEY also works)
# Claude runs through Claude Code (`claude -p`) on your subscription — no API key.

# 1) Calibrate the threshold from your labeled cases (no guessing)
cargo run --bin tune                # reads eval/cases.json; prints the sweep + a suggested cutoff

# 2) Chat with the router at that threshold
kael-chat                           # after scripts/install.sh; or: cargo run --bin chat
```

### Claude Code interface (`kael-claude`)

```bash
./scripts/install.sh
cd ~/some-project && kael-claude     # normal Claude Code, with "Kael" selected in /model
```

`kael-claude` starts `kael-gateway` (a local Anthropic-format gateway on
127.0.0.1:18780) if needed, then runs `claude` with `ANTHROPIC_BASE_URL` pointing at
it and a custom `/model` entry, **Kael** (`ANTHROPIC_CUSTOM_MODEL_OPTION`, the model `kael`; `jev-code` still works). Your
claude.ai / Max login passes through unchanged; plain `claude` is unaffected. The gateway
answers only local callers: a request with an `Origin` header (any web page) or a `Host` that
is not `localhost`/`127.0.0.1`/`[::1]` gets 403, a request without credentials is passed on
without being routed, at most `KAEL_GATEWAY_MAX_INFLIGHT` (32) requests run at once, and a
non-loopback `KAEL_GATEWAY_ADDR` is refused unless `KAEL_GATEWAY_ALLOW_REMOTE=1`.

**Delegate tool.** When `kael-delegate-mcp` is installed, `kael-claude` also attaches it to Claude
Code as the MCP server `kael` (`mcp__kael__list_models`, `delegate`, `wait`, `show_diff`, `merge`, `discard`, `undo`, and `send_message`, `read_messages`, `peers` when messaging is on): Claude can
hand a self-contained piece of work to a worker on your other subscriptions (Codex, Antigravity,
Grok and DeepSeek); edits run in their own git worktree and are auto-merged when the project's tests pass
(otherwise Claude reads the diff and merges it), exactly as in `kael`
(see "Orchestration across providers"; Kael picks every worker, and Claude cannot choose its
provider or model). [The delegate server](delegate-server.md) lists every tool and input.
Claude Code asks before each use like any MCP tool. The server's config is written to
`<state dir>/mcp-delegate-claude-<folder hash>.json` (0600) at each start. `KAEL_DELEGATE=off`
starts `kael-claude` without it.

- The gateway forwards every request to Anthropic byte-for-byte and streams the
  response back. It changes only the `model` field, and only when it is `kael` (or the older `jev-code`).
- It decides once per user prompt (Claude Code's `x-claude-code-prompt-id` hint
  header, enabled with `CLAUDE_CODE_GATEWAY_HINT_HEADERS=1`), so all API calls in a
  turn use one model, with code mode's policy: Sonnet by default; Opus for confident
  reasoning, security work (keywords or Jev's `security_review`), or edits to auth
  code; slow downgrades (a tier is held for at most 4 easier turns, even vague ones:
  a cache rebuild pays for itself in about 3 turns against Opus's premium).
  Small background requests (titles, summaries) go to Haiku, with the settings Haiku
  rejects removed (long-context beta, adaptive thinking, effort, system-role messages;
  logged as `adapted`). Background forks of the conversation (they carry the tool
  list) and compaction stay on the turn's model, which also keeps the
  prompt cache warm and avoids Haiku's 200k limit. Subagents that arrive as `kael`
  run on Sonnet for the whole run; a model set explicitly on the `Agent` tool is
  forwarded as is.
- Jev judges only what you typed. Local command echoes (`/cockpit`), `!` shell
  output and background-task notices keep the current model without a Jev call. A
  skill command counts as its name and arguments, and pasted text counts as yours.
- A routing judgment takes about 0.5 s. If Jev doesn't answer within
  `JEV_TIMEOUT_MS` (default 3000), the turn goes ahead on its current model.
- Picking Sonnet or Opus in `/model` bypasses routing for that session.
- With **Kael** selected, naming a Claude model in a message ("use opus", "don't use
  opus", "never use opus") applies to that turn (see
  [Asking in your message](#asking-in-your-message)). The gateway only answers with Claude;
  asking for another provider changes nothing here.
- Logs are in `~/.local/state/kael/` (see [Usage log](#usage-log)); gateway
  output is in `gateway.out`. Stop it with `pkill kael-gateway`; `kael-claude` restarts it.
- Claude Code prints an "unrecognized model" note for `kael`; it is harmless.
  The `[1m]` suffix tells Claude Code the context window is 1M, like Sonnet and Opus.

#### Orchestrate mode

Off by default; `/orchestrate on` enables it for a session in `kael-claude`. A large prompt that splits into separate pieces of
work ("add X across the API, the UI and the tests") is planned and reviewed by the
strong model and carried out by Sonnet subagents. Everything else routes as above.

- **How Jev decides.** (1) The prompt is orchestrated only if `multi_part` is at the cutoff
  or above **and** normal routing would have sent it to Opus anyway
  (`ORCH_REQUIRE_OPUS`, on by default; `off` restores the multi-part rule alone). In a
  benchmark, five small edits that Sonnet handles alone cost ~8.5x more orchestrated, while
  a hard redesign that routing sent to Opus cost ~21% less orchestrated and finished 35%
  faster (Opus priced at 2x Sonnet, Fable 4x). Skipped prompts are logged with `skipped` and `route_tier`.
  (2) If not, normal routing picks the model. If so, Jev also picks the planner: a turn
  routing escalates as `very_hard` (`FABLE_THRESHOLD`, 0.90) gets Fable, otherwise Opus
  (`ORCH_PLANNER` pins it). (3) Each worker's model is chosen by Jev from the worker's own
  task, as the planner spawns it (`POST /kael/worker`), from Jev's own judgments (security
  review, reasoning, edits) and not the security keyword lists: a worker's brief is long and
  full of incidental words, and on a concurrency redesign the keyword rule tagged every
  worker security-sensitive. Fable is never a worker. Opus can be
  one only when Fable is the planner, for a task Jev judges security-sensitive or hard;
  under an Opus planner every worker is Sonnet (a security task included, which gets the
  planner's closest review). Haiku is for a read-only `simple` task, and only if
  `WORKER_CHEAP_P` is set (off by default, uncalibrated). The planner's own `model` choice stands only if
  Jev can't be reached. (4) The planner reviews the results itself: reads the diffs, runs
  the checks, and sends short steps back out before reporting.
- **Trigger.** The `kael-orchestrate` mod (`mods/kael-orchestrate`, loaded by
  `kael-claude` with `--plugin-dir`) sends each typed prompt to the gateway's
  `POST /kael/orchestrate`, which asks Jev a `multi_part` Noul. At `ORCH_TRIGGER_P`
  (0.70) or above, the mod attaches a brief the user doesn't see: plan, delegate every
  edit to the Agent tool, one subagent per step and independent steps in parallel, each
  with `model: "sonnet"` (`"opus"` for security steps), review,
  and make no edits itself. The gateway sees the brief's `<kael-orchestrate>` marker and
  runs the turn's main thread on `ORCH_PLANNER` (default `claude-opus-5-5`;
  `claude-fable-5-2` also works). Subagents name their own model, so they pass through.
- **Cache-safe.** The brief is part of Claude Code's own transcript, so later requests
  carry it unchanged; the gateway never edits a request to orchestrate.
- **Swarm.** Put the word `swarm` in a prompt ("swarm: rename this field everywhere") to
  orchestrate that one turn wide. It works in `kael` across any MCP-capable provider (not
  just Claude Code) as well as in `kael-claude`. It skips the multi-part gate and works
  even while `/orchestrate` is off (though never in Plan mode). The planner attaches
  `delegate_mcp` and gets a swarm brief that splits the work into the smallest independent
  steps, launches them in parallel with `messaging: true` (enabling the worker mailbox:
  `send_message`, `read_messages`, `peers`), and reviews the diffs as usual; in
  `kael-claude` it falls back to the built-in `Agent` tool only if `kael-delegate-mcp` is
  not attached. Workers are still picked by Jev. "docker swarm" does not count.
- **Toggle.** `/orchestrate` toggles it for the current session; `/orchestrate on` and
  `/orchestrate off` set it. New sessions start off. The status line shows
  `orchestrate: on`, `orchestrate: off`, or `orchestrating` during a triggered turn.
- **Failure is a normal prompt.** If the gateway is down, slow (5 s) or Jev fails, the
  prompt goes through unchanged. Other models, slash commands and messages delivered
  into a running turn are never checked.
- **Cutoff.** `orch_tune` scored 1,551 distinct logged prompts: 12 (0.8%) were at 0.70
  or above, all but one real multi-part work; 0.60-0.70 mixes in follow-ups and single
  asks. The gateway log keeps only 200 characters of a prompt, so long prompts were
  scored on their start.
- **Cost.** Off by default, and gated on normal routing choosing Opus, because on work
  Sonnet handles alone it only adds an expensive planner. Two benchmarks, one run per arm,
  all results passing `cargo test`, priced at Claude Code's own estimate (Opus 2x Sonnet,
  Fable 4x, measured with `claude -p`; an estimate, not a bill):
  - Five small edits across five files: orchestrated ~2.9x a Sonnet-only run in the first
    benchmark and ~8.5x in the second (the Sonnet baseline itself varied 2x), and not faster.
  - A hard gateway-concurrency redesign that normal routing sent to Opus: orchestrated cost
    ~21% less and finished 35% faster (Opus planner, Sonnet workers).
    The Fable-planner and Opus-worker path is unmeasured. `cargo xtask orch-report` prices real
    tasks. Turn it on per session with `/orchestrate on`.
- **Sequences are not orchestrated.** The same Jev request also asks whether the prompt is
  a sequence of dependent steps ("run the tests, then check the report, then refactor",
  "do 1 -> 2 -> 3"); at `sequential_p` 0.70 or more the check is vetoed, because parallel
  workers gain nothing there. The veto is its own decision, not a lowered score: the gate
  refuses a vetoed prompt whatever `ORCH_TRIGGER_P` is, and `multi_part_p` is never rewritten.
  Measured on 1,651 logged prompts: every parallel task kept its score, and the one clearly
  sequential trigger (0.76) was held back.
- **Logs.** `orch.jsonl` (`KAEL_ORCH_LOG`): one line per check (the raw `multi_part_p` (what the cutoff
  is compared with), `sequential_p`, `vetoed` (a sequence, never orchestrated), `trigger`, `cutoff`,
  `planner`, `hard_p`, prompt start; rows from before the veto have only `multi_part_p`, and
  rows from the first veto version also an `orch_score` that is no longer written) and one per worker
  (`kind: "worker"`, `model`, `planner`, `prompt_id`, `tool_use_id`, `reason`, `signals`).
  Every `usage.jsonl` row has `orch_planner`, set while the session's turn is orchestrated
  (workers' rows included). `cargo xtask orch-report --exclude PREFIX` skips test sessions. Each turn's `decision.orchestrate`
  in `turns.jsonl`/`usage.jsonl` carries the check, triggered or not, and an
  orchestrated turn has `reason: "orchestrate"`. An orchestrated turn with no `Agent`
  call in `tools` is a planner that didn't delegate; an untriggered turn just under the
  cutoff with many tool calls is a likely miss. Both feed the next retune.

#### Usage log

The gateway writes three JSON-lines files (mode 0600) for later analysis. They cover
every `/v1/messages` request, including ones you send to Sonnet or Opus directly
(`routed: false`), which gives you a baseline to compare routing against.

- `gateway.jsonl`: one line per routing decision: `ts`, `session`, `prompt_id`,
  `model`, `reason`, `signals`, `route`, and the first 200 characters of the prompt. It is the
  only file with any prompt text.
- `usage.jsonl`: one line per request.
  - **Who/where:** `ts_ms`, `session`, `prompt_id`, `class` (`main`, `auxiliary`,
    subagent…), `cwd`, `project`, `client`.
  - **Routing:** `requested_model`, `model`, `routed`, `adapted`, `new_turn`, `decision` (`tier`,
    `reason`, `confident`, Jev's `signals`: `choice`, `confidence`, `edit_p`, `sec_p`,
    `security`; the same for every request of a turn). `decision.route` names the rule that
    picked the tier (`first_turn`, `upgrade`, `warm_session`, `held_for_cache`,
    `stepped_down`, `asked` or `orchestrated`; `by: ["asked"]` when your message capped it) and
    the Claude quota the account's last response reported before the turn, in the same shape as
    `kael`'s audit log: `"quota":[{"provider":"claude","window":"five_hour","used":42,"resets_at":1766451600}]`.
    `turns.jsonl` carries the same `decision`, so each turn's outcome sits beside its rule.
  - **Request shape:** `params` (`max_tokens`, `thinking`, `context_management`, …),
    `beta`, `stream`, `messages`, `tools`, `req_bytes`.
  - **Result:** `status`, `request_id`, `message_id`, `response_model`, `stop_reason`,
    `error`, `complete` (false if the client aborted mid-stream), `content_encoding`
    (set only if a response was compressed and so couldn't be read).
  - **Cost:** `usage`, exactly as Anthropic returns it (`input_tokens`,
    `output_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`,
    `output_tokens_details.thinking_tokens`, …).
  - **Quota:** `ratelimit`: the `anthropic-ratelimit-*` response headers (on a Max
    login, 5-hour and 7-day utilization and reset times) and `retry-after`.
  - **Behavior:** `blocks` (counts by type: text, thinking, tool_use…),
    `tools_called` (tool names only, no arguments), `ttfb_ms`, `latency_ms`,
    `resp_bytes`.
- `turns.jsonl`: one line per user turn, summing its requests (`requests`, `by_class`,
  `models`, `tokens`, `tools`, `errors`, `wall_ms`, `ended`: `end_turn`, `max_tokens`,
  `aborted`, `error` or `superseded`; `stopped_by`: `user`, `session` or `system` when a Stop
  ended it, as the kael-orchestrate mod heard it; `tokens.cache_creation_1h_input_tokens`: the
  cache writes kept for an hour) plus the **outcome signals**, in `followup`,
  describing how the user reacted to the _previous_ turn:
  - `gap_ms`: time from the previous answer to this prompt.
  - `similarity`: word overlap with the previous prompt (near 1 = asked again).
  - `model_switched`, `prev_requested_model`: you changed `/model` between turns.
  - `correction_p` (opt-in, `KAEL_CORRECTION_CHECK=1`): Jev's probability that the
    prompt reacts to the last answer as wrong or incomplete (a background call; never
    used for routing). Off by default: on 276 logged turns it did not track aborts,
    gaps or model switches, so it needs real labels before it is worth a call per turn.

  To judge routing, read turn _n+1_'s `followup` as a verdict on turn _n_. An `aborted`
  turn means you interrupted it. Turns with no `prompt_id` header are not rolled up.

The tap reads the usage events as the response streams past and never changes what the
client receives. It does remove `Accept-Encoding` from logged requests so responses
arrive uncompressed. Join files on `(session, prompt_id)`. Example:

```bash
jq -s 'group_by(.model)[] | {model: .[0].model, requests: length,
  out: (map(.usage.output_tokens // 0) | add)}' ~/.local/state/kael/usage.jsonl
```

`prefix` says how a request's cache prefix compares with its closest predecessor:
`intact` (the predecessor is wholly contained), `tail_only` (only its last message
changed: cheap, ~6k tokens rebuilt), or a real break with `first_diff` naming the
block, plus `system_changed` / `tools_changed`. Count only non-intact, non-`tail_only`
requests as cache breaks.

Paths: `KAEL_USAGE_LOG`, `KAEL_TURNS_LOG`, `KAEL_GATEWAY_LOG`. A file over
`KAEL_LOG_MAX_MB` (default 50, 0 = never) is moved to `<name>.1`, replacing the previous
one.

Failed requests print a `[warn]` line to `gateway.out`, with the full cause chain (DNS, refused
connection, TLS). A connection that can't be established is retried twice (250 ms, then 1 s);
the usage row records `retries`. Nothing is retried once a request has reached Anthropic. If Haiku rejects a background
request (400/413/422), rate-limits it (429) or is overloaded (5xx, 529), the gateway retries it once on Sonnet as the
client sent it. A routed request on Sonnet or Opus that gets a 429, 5xx or 529 is retried once on the other one
(Sonnet to Opus, Opus to Sonnet; one-shot auxiliary requests never move up to Opus), so Claude Code sees an error only
when both fail. Nothing has streamed at that point and Claude Code runs every tool itself, so a retry repeats no work.
Either way the usage row records `fallback_from` (model, status, error) and `gateway.out` says
`rerouted from <model> to <model>`.

One-shot auxiliary requests also pause each model that returns 429 across sessions and turns.
The local pause defaults to 60 seconds, or uses a numeric `Retry-After` bounded to 1–300 seconds;
it is a retry backoff, not a claim about when your provider quota resets. During Haiku's pause,
requests go directly to Sonnet without Haiku adaptation. When both are paused, the gateway
returns 429 with `Retry-After` without making another upstream request. Concurrent requests
share rejection and fallback handling, and a Sonnet-first request never retries Sonnet again.
Main requests, tool-using auxiliary forks, subagents and explicit model requests are unchanged.

### Code mode (`kael`)

A coding agent that uses whichever AI coding tools you already have (Claude Code, Codex,
Gemini, Grok, and DeepSeek through its own harness `dsh`). Every turn runs one provider's CLI in your
project with tools on. Jev says what kind of task the turn is (security, hard debugging,
review, feature, frontend, docs, explain, current info, simple edit, unclear); a catalog maps
that to an ordered list of models; the router takes the first one you can use right now, and
moves to the next one if it hits a limit.

#### Install

```bash
./scripts/install.sh          # builds release; installs kael, kael-ask, kael-delegate-mcp,
                              # kael-chat, kael-gateway and kael-claude into ~/.local/bin
kael key                      # optional: save a Jev key in ~/.kael.env (the first start also asks)
```

`kael-delegate-mcp` is the tool `/orchestrate` hands to a planner model; `kael` finds it next
to itself (or at `KAEL_DELEGATE_BIN`). Re-run `scripts/install.sh` after changing the code.

To skip the build, install a release. Every release attaches, for each platform, a native installer
and a portable archive, each with a `.sha256` (the release notes have a table of which file is for
which system):

| System                                          | Installer                        | Installs to                           | Portable archive                  |
| ----------------------------------------------- | -------------------------------- | ------------------------------------- | --------------------------------- |
| Debian, Ubuntu (x86_64, ARM64)                  | `kael-vX.Y.Z-linux-<arch>.deb`   | `/usr/bin`                            | `kael-vX.Y.Z-linux-<arch>.tar.gz` |
| Fedora, RHEL, openSUSE (x86_64, ARM64)          | `kael-vX.Y.Z-linux-<arch>.rpm`   | `/usr/bin`                            | the same `.tar.gz`                |
| macOS (Intel `x86_64`, Apple Silicon `aarch64`) | `kael-vX.Y.Z-macos-<arch>.pkg`   | `/usr/local/bin`                      | `kael-vX.Y.Z-macos-<arch>.tar.gz` |
| Windows 10/11 (64-bit `x86_64`, 32-bit `i686`)  | `kael-vX.Y.Z-windows-<arch>.msi` | `Program Files\Kael`, added to `PATH` | `kael-vX.Y.Z-windows-<arch>.zip`  |

The `.deb` and `.rpm` are the package `kael`, and installing one replaces the `jev-code` package
of a release from before the rename; the Kael MSI likewise replaces the jev-code MSI and its
`Program Files\jev-code`. Releases also carry `jev-code-vX.Y.Z-*` copies of the archive and the
macOS `.pkg`, which only the `/update` of 1.58 and earlier uses. Releases up to 1.58.0 have only
the `jev-code-vX.Y.Z-*` files, with the package `jev-code` and the `jev-code` command.

Each installer carries all six programs; the packages put the orchestrate mod in
`<prefix>/share/kael/mods` (beside the programs on Windows), where `kael-claude` finds it when
there is no copy in your own data folder. There is no AppImage: Kael is a set of command-line
programs that already run from any folder, so the `.tar.gz` is the portable option.

The install scripts pick the right file for you:
`curl -fsSL https://raw.githubusercontent.com/putraridho/kael/main/scripts/install-release.sh | sh`
(Linux, macOS) installs the `.deb`, `.rpm` or `.pkg` with `sudo`; `sh install-release.sh --portable [dest]`
unpacks the archive into `dest` (default `~/.local/bin`) without root instead, which is also what
happens when no package fits or `sudo` is missing. On Windows,
`irm https://raw.githubusercontent.com/putraridho/kael/main/scripts/install-release.ps1 | iex` runs the
MSI for your Windows (asking for administrator approval); `-Portable` or `-Dest <folder>` unpacks the zip
into `%USERPROFILE%\.local\bin` (or the folder) instead. Every download's SHA-256 is checked first.

The macOS `.pkg` is unsigned unless the release workflow has signing secrets (see the top of
`.github/workflows/release.yml`); for an unsigned one opened from Finder, allow it in System Settings ›
Privacy & Security (the install script's `installer -pkg` is not affected). Uninstall a package with
`sudo apt remove kael`, `sudo dnf remove kael` (`jev-code` for a package from before the rename), Windows'
Installed apps, or on macOS
`sudo rm /usr/local/bin/{kael,kael-ask,kael-delegate-mcp,kael-chat,kael-gateway,kael-claude} /usr/local/bin/jev-{code,ask,delegate-mcp,chat,gateway,claude}; sudo rm -r /usr/local/share/kael /usr/local/share/doc/kael /usr/local/share/doc/jev-code; sudo pkgutil --forget dev.jev.code`.
A source checkout or portable copy is removed by `/uninstall` inside Kael (or `kael uninstall`),
`scripts/install.sh --uninstall [dest]`, or `scripts/install-release.sh --uninstall [--portable] [dest]`;
on Windows, `install-release.ps1 -Uninstall [-Portable] [-Dest <folder>]`. These remove the programs and
the kael-orchestrate mod, and keep your settings, API key, sessions and audit log.

To get a new version, run `/update` in a session (or `kael update [--yes]` in a shell; `kael -u`, `--update` and `--upgrade` do the same). What it
updates depends on how Kael was installed:

- **A native package** (`.deb`, `.rpm`, `.pkg`, `.msi`) belongs to the package manager, so `/update`
  shows the new version and its page but leaves the programs alone: install the new package (running the
  install script again does that). The package marks itself with `<prefix>/share/kael/package`
  (`package` in the install folder on Windows).
- **A downloaded archive** (the portable install, or a release binary) looks at the newest GitHub
  release, shows the version change, and after you confirm downloads the tarball for your platform,
  verifies its SHA-256, and replaces the programs. Everything is staged next to its final place before
  anything is replaced, so a failed download, a bad checksum or an unwritable folder changes nothing.
  The programs are replaced where the running `kael` lives (`KAEL_INSTALL_DIR` names another folder).
- **A build from a checkout** (`scripts/install.sh`) updates the checkout Kael was built from
  (`KAEL_SOURCE_DIR` names another one, and always selects this mode): it fetches the branch's upstream,
  lists the new commits and the version change, and after you confirm, fast-forwards and reinstalls. It
  never merges or discards anything: changes to tracked files, a detached head or a branch that has
  diverged from its upstream stop it, with what to do.

Either way a running session keeps the old program until you restart it, and installing stops a running
`kael-gateway`. A release is published by pushing a `vX.Y.Z` tag (or with the `release` workflow's button);
it builds the six platforms above and attaches each archive and installer with its `.sha256`. Its
`dry_run` option builds everything as workflow artifacts on any branch without tagging or publishing.

You are also told when a version is waiting: an interactive session checks the same source in the
background at most once a day (the answer is kept in `<state dir>/update-check`) and prints
`Kael X is available (you have Y): run /update` before a prompt. It only reads; nothing is
installed. A failed check (offline, no upstream) is silent, and `KAEL_UPDATE_CHECK=off` turns it off.

#### First run

```bash
cd ~/some-project && kael     # inside a git repository: edits are applied without asking
kael doctor                   # checks the setup, says exactly what to run for each gap
```

You need at least one provider that is installed and logged in; you do not need all of them,
and the Jev key is optional (without it nothing goes to `api.typesafe.ai` and routing uses local
rules only; see the README's data-flow section). The first time you start with fewer than two providers ready, a short hint
says what to run; it is shown once per machine (marker file `first-run-done` in the state
directory) and `/doctor` always has the full story. Start-up is one line: the version, the
providers that are ready, named in words (`claude, codex ready`; `no provider ready ·
/doctor` when none is), `by tier` when routing is off, and the project folder.

#### Using it

Type at the `›` prompt at the bottom and press Enter. Kael fills the terminal: a header row on
top, the chat under it, and the input at the bottom. Nothing is boxed or filled: rows of text are
set apart by thin rules, space and weight, and ink (the brightest text) is the only accent. Scroll the chat with the
mouse wheel (it eases to a stop; under reduced motion it jumps) or PageUp/PageDown; Ctrl-Home and Ctrl-End jump to the start and the end. New output
does not move you while you read back. Because the app draws the screen, the terminal's own
scrollback does not apply; Kael handles the mouse itself instead. Drag to select text and
it is copied when you let go (`pbcopy`, `wl-copy`/`xclip`, else the terminal's OSC 52, which
also works over SSH); double-click copies a word or path; click a link to open it; any key
clears the highlight. Holding Shift still hands the mouse to the terminal's own selection. While a planner has workers out, the side panel (or the strip above the chat) lists them and the status line says `← workers`: press ← on an empty box to go to the list, ↑ and ↓ to choose a worker and Enter (or →) to watch it live in the chat's place; Esc there comes back to the list and Esc again to the box. Clicking anywhere on a worker's row, or typing `/worker [id]`, opens it too (every tool call, the start of what each returned, its reasoning and what it wrote; arrows and PageUp/PageDown scroll, Esc goes back). Inline, `/worker` prints the steps so far. A worker's step log is kept for a day under `<state dir>/workers/logs/`. `KAEL_INLINE=1` starts the inline layout instead: the conversation goes
into the terminal's own scrollback (scroll, search and copy work as usual) and only the area
under it is redrawn. Each kind of thing in a turn has its own look, so a glance tells them
apart:

```
KAEL ── ~/proj ── main ±3 ─────────── auto · claude 32% · codex 71% · context 12%   ← the header row

you    fix the empty-input crash in the parser                       ← what you sent
       → codex · gpt-6.1-sol   feature · switched from claude        ← where the router sent it, and why
       → edited parser.rs, explored 3 files, ran 2 commands   +3 −1  ← a run of tool calls as one row
       ✗ Bash cargo test parser                                      ← a call that went wrong keeps its own rows
       ⇉ write tests for the empty case   w1 gemini                  ← a piece handed to a worker
codex  Fixed: an empty input now yields Token::Eof.                  ← the answer, plain bright text
       Worked for 14s · ✓ codex · 2 files +9 −1                      ← how it ended
```

Speakers sit in a 7-column column on the left (`you`, the model's short name, a worker's id),
and tool steps sit under the empty gutter: `→ read   src/lib.rs`, `→ ran    cargo test`.
A run of tool calls prints as one row once it is over: what was edited (with the lines added
and taken out), how much was explored, how many commands ran, and how many failed. While it
runs, the working row says what is running now. `/diff` shows the edits line by line, and
`KAEL_TOOL_ROWS=all` prints every call as it comes, with its result and an edit's diff.
Between tool calls only the calls show: what the model says in between (and the last line of
its thinking) is on the working row while it is the latest thing. `KAEL_SHOW_NARRATION=1`
prints that text into the conversation. The answer is drawn as it is written on Claude,
DeepSeek, Gemini and Antigravity (Codex and Grok deliver it when the turn is done); the
finished answer replaces the preview. `/thinking on` prints the model's whole reasoning for
the turn and keeps the choice for the next session (`/thinking off` goes back to the one-line
trace; `KAEL_SHOW_THINKING=1` seeds it).

The header row says where you are (the folder, the git branch and how many files differ, the
session's name) and, on the right, what the router has: how turns are routed, how much of each
subscription's plan window is used and how full the context window is; on a narrow terminal it
drops whole facts rather than cutting them. Under the conversation: a working row while a model
works (`● running cargo test  ●●●○○  12s     codex · gpt-6.1-sol  [esc] stop`), messages queued
for after the turn, the `›` prompt on an underline (a `$` in amber for a `!` shell command), and
the status line: the permission mode in capitals (`EDIT`; `ASK`, `AUTO` and `SHELL` in amber),
the route, and on the right the keys that work right now (`[⇧⇥] mode   [/] commands   [?] keys`,
or `[⏎] queue` during a turn). Token counts are in `/cost`, the router's full reasoning in
`/why`. When files changed, `/diff` shows them and `/undo` puts them back.

A turn lists only its own changes. Two conversations open in the same folder (two terminals, or
one terminal and the workers a background process lands for another conversation) change the
same working tree, and a turn that ran a shell command cannot tell their changes apart by
itself. So every conversation writes down the files it changed (its edits, each turn's files,
what its `/undo`, `/rewind` and `/redo` put back, and what its workers merge) in
`<state dir>/claimed-changes.jsonl`, and a turn leaves out the files another conversation
wrote down while it ran, unless its own edit tools named them. Those files are shown as
`N files changed outside this turn (another conversation in this folder)`, are not in
`/diff`, and `/undo` never touches them. The record keeps the last day once it passes 256 KB.

On a terminal 110 columns wide or more, a side panel sits right of the chat behind a dashed
rule `┊`: 34 columns, and past 150 a column more for each three, up to 48. When anything waits
on you it starts with NEEDS YOU: a worker's question, what it would run and how long until its
rule answers it, workers that ran on or finished while you were away, and files two workers
both changed (the box's `⚑ N need you` counts the same). Then come THIS TURN (the model, the
task and how sure the router was, time, tokens, cache, plan use) or, while a planner has
workers out, TEAM (the planner and each worker with its state and time), PLANS (each provider's
plan window as a meter) and CONTEXT (how full the window is, and as it fills, that Kael
compacts it at 90% or before your next message, or, with `KAEL_AUTOCOMPACT=off`, `/compact`).
When rows run short the team gives way first; NEEDS YOU never does. Narrower, it folds into
one-line strips: the team above the chat, with what needs you on a second row, and the plans
below it. Meters are dots, filled in ink and empty as `○`: `●●●●●●○○○○` (with colour
off the empty dots still read as `○`). Every state has a mark as well as a colour, so nothing
is told by colour alone: `→` step, `⇉` handed to a worker, `●` working, `▶` worker running,
`◆` ready to review or needs you, `✓` done, `✗` failed, `■` limit or stopped, `↻` retrying,
`◌` needs login, `○` off. Colour means one thing each: rust for stopped or failed, amber for
something you decide (approvals, review, log in, the `ASK`/`AUTO`/`SHELL` modes), green for added
lines and passes. Providers are named, never coloured.

While a planner has workers out, TEAM lists each worker by its short id (`w1 codex`) with the
part of the plan it carries (`tests`, `docs`: the planner names it with the delegate tool's
`part`, else it is the brief's first words) and its state: `◌ starting` until its CLI makes a
first call, `▶` running with its clock and latest step, `◆ done` while its work waits for the
planner, `✗ failed` struck through (with the worker that took the part over right under it,
`try 2 · took over from w2 agy`), `■ stopped` when its turn ended while it ran. Two finished
workers that changed one file are flagged (`◆ w1 and w2 both changed`), since only one of them
can merge cleanly. In the worker view, ←/→ on an empty box go to the worker before or after
(← from the first goes back to the chat; the key is offered only when there is another worker).
While you watch a running worker, the box talks to it. Enter sends what you typed to that worker,
shown in its log under `you`. A Claude or Codex worker has the message at its next step, as a
chat turn does (`· it has your message`). An Antigravity, Grok, DeepSeek or Gemini worker cannot
take a message mid-turn, so once you have been quiet for 2 seconds its turn is cut and run again
from its brief with your messages and a recap of its last steps; what it already changed stays in
its worktree and it is told to carry on from there. A message that arrives as a worker finishes,
too late for it to read, runs it once more to carry on with it. `/restart` starts it again (with
any words after it as a message), and `/stop`, typed twice within 10 seconds, ends the worker:
nothing of its work is kept, no other model takes the part over, and the planner is told you
stopped it. Both work in any case. A line that starts with a path (`/src/main.rs is the one`) is
a message; another `/` command goes back to the chat and runs there, and a mistyped one is kept
in the box. A message can be 32 KB at most. A tool call the worker's rules would refuse is put
to you while you watch (`w3 asks to run`, `y` allows it, `n` refuses it, with caps lock too);
while it waits, the panel's NEEDS YOU card shows the question, what it runs and how long until
the rule answers it (`? w3 asks · Bash … no in 0:24`), and Ctrl-T opens it. Once you leave the
view for 30 seconds, the rule answers. Only workers whose CLI asks Kael about tool calls (Antigravity,
and Grok over ACP) can ask; Claude Code and Codex workers decide inside their own CLI. The privacy policy and the secret scan apply to every message, as to a brief.
A turn given a team shows the gate's score and the planner under its route row
(`→ route orchestration ●●●●●●●│●●● 0.78 ≥ 0.60`), `/why` draws the team score against the
orchestration line for every turn, and when the turn ends a `✓ TEAM DONE` table lists each part,
who did it and how long it took. Esc while workers run opens a STOP menu (stop everything, or
keep going; Esc again stops everything).

Typing `/` opens a menu of every command with what it does, under a bright rule
(`━━ COMMANDS ─── 1/61`) above the prompt; typing narrows it (`/re` →
`/resume`, `/review`), ↑/↓ choose (the chosen row gets `▸`), Tab completes, Enter runs, Esc closes. After a command, its
choices are listed (`/mode ` → ask, edit, plan, auto). `@` opens the same menu over the
project's files. Reports such as `/cost`, `/context`, `/why`, `/config` and the setting
sheets (`/model`, `/effort`, `/orchestrate`) share that shape: a bright rule with the title, the
rows, and details below a dashed rule `┄┄┄`. On the full screen they open as a box over the dimmed
screen: ↑/↓ and PageUp/PageDown scroll a long one, Esc or `q` closes it (any other key closes it
and goes on to the input box). Inline and in pipes they are printed into the conversation.

A few commands open an interactive view over the full screen instead (inline and in pipes they
print what they always did):

- `/diff`: the changed files on the left (and `BY TURN` under them), the selected file's diff on
  the right. ↑/↓ or `j`/`k` scroll, PageUp/PageDown page, ←/→ or Tab change file, Esc or `q` closes.
- `/commit [hint]`: a read-only turn proposes a message, shown in a card with the files. Enter
  commits them (staged by name; files that look like secrets are left out), `p` commits and then
  runs `/pr`, `e` edits the message in place (Enter commits, Shift-Enter or Ctrl-J starts a new
  line, Esc stops editing), Esc commits nothing.
- `/mcp add`: a form with the URL or command, the name (filled in from what you paste) and
  `KEY=value` environment; Tab moves between fields, Enter saves the server to the project's
  `.mcp.json`, Esc cancels. `/mcp add <name> <url | command…>` does the same in one line anywhere.
- `/mcp remove <server>` (or `rm`): takes the server out of `.mcp.json`, or runs
  `claude mcp remove` / `codex mcp remove` for one in their own config. A server configured in
  several places needs the place (`/mcp remove <server> project|claude|codex`) or `all`. A gemini
  server is removed by editing `~/.gemini/config/mcp_config.json`.
- `/mcp reload`: reads the configs again and checks every server afresh, for after you edit a
  config or start a server. The next turn connects with the new configuration.
- `/skill`: the skill library, with a filter, tabs by where each skill comes from (←/→) and the
  selected skill's detail beside it (its usage and the whole prompt it runs); Enter runs it.
  The most installed skills on skills.sh follow your own (tab `skills.sh`); Enter installs one.
  `KAEL_SKILLS_REGISTRY=off` lists only local skills, without going online.
- `/skill add [search]`: search the skills.sh registry (or browse the popular ones) and install the
  skill chosen into `.kael/skills/<name>/`, ready to run as `/<name>`.
- `/resume`: the session list with a preview of the selected session (turns per provider and the
  last exchanges). Ctrl-P pins or unpins it, Ctrl-T tags it, Delete archives it (`/sessions
archived` finds it again).

`KAEL_CLASSIC_UI=1` starts the previous
line-editor interface instead.

Asked without an argument, `/model`, `/mode`, `/effort`, `/orchestrate`, `/thinking`,
`/permissions`, `/providers` and `/rewind` open as a picker on the full screen: the cursor `▸`
starts on the current choice (marked `now`), ↑/↓ or j/k move, Enter chooses, Esc closes with
nothing changed, `/` closes it and starts a command. `/model` has a `›` filter line (type to narrow
it), `/mode` and `/effort` take 1-5 to choose by number, `/permissions` has tabs (←/→; ⌫ removes one
of this project's rules, `n` starts a new rule in the box), `/providers` uses a ready provider or
runs `/doctor` for one that is not (`t` turns the selected one off or back on, `r` checks them
again), and `/rewind` asks before it rewinds.
Choosing runs the same command as typing it (`/model claude:claude-opus-5-5`), and the typed
arguments work everywhere; inline, in pipes and with `-p` the sheet is printed as before.

Shortcuts: Ctrl-P opens the command menu (on an empty box), Ctrl-N starts a new session,
← on an empty box (full screen) goes to the list of workers, and Ctrl-T (full screen) watches
the worker that needs you, else the newest, and goes back.

The theme follows the terminal's background: `KAEL_THEME=light` or `dark` sets it (else
`COLORFGBG`, else the terminal is asked; inside tmux or screen, where it cannot be asked, dark is
assumed, so set `KAEL_THEME` there). `KAEL_THEME=mono` turns colour off, like `NO_COLOR=1`.
Truecolor, 256 and 16-colour terminals are detected; on 16 colours the greys become dim and
keycaps reverse video. With colour off (`NO_COLOR`, `--no-color`, `KAEL_THEME=mono`, a pipe) the
same rows are drawn as plain text, with no escape bytes and no motion. `KAEL_REDUCED_MOTION=1`
keeps the working meter, blinks and scrolling still. For a screen reader or braille display,
`KAEL_INLINE=1` keeps the side panel off the chat rows and leaves the conversation in the
terminal's own scrollback. `KAEL_CODE_GUTTER=1` puts the speaker (`opus`, `codex`) in a left
column beside answers printed outside the interactive screen too. Providers are named, never
coloured.

Every session is named on its own, the same way in the terminal, `-c -p` and Turnout. Sending the first message gives it a name at once, read from the message without a
model: a link becomes what it points at (`jitera-boost PR #1171`, `CORE-426`, `Slack thread`), a
pasted chat line drops its `Name [time]` header, pasted JSON or a stack trace is passed over for
the first line of prose, and a greeting (`hi`, `yo`) or a `/compact` summary gives no name. After
the first answer, a cheap model rewrites it from the first message and the start of the answer
(two to six words). That request is routed like a turn: the cheapest usable light model, then an
everyday one, never a top model; your privacy rules decide what may leave and to whom (secrets
blanked, the audit log told, and with `local-only` nothing is sent and the first name stays); the
budget holds it; it runs in plan mode in an empty folder with no saved CLI session; and a failure
fails over to the next model or is tried again after the next turn. It is in the turn log as
`naming the session`. The name is saved with the session, together with where it came from, so a
name you give with `/rename` is never replaced. Sessions saved before this release keep a name you
gave them; one that was only cut from the first message is named properly the next time it is used.

| command                                               | what it does                                                                                                                                                                                                                                                                                                                                                              |
| ----------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `/model [target]`                                     | pin a model or provider, or `auto` to let the router choose. `target` is `auto`, `<provider>`, `<provider>:<model>` or `sonnet`/`opus`/`haiku`; with no argument, show the pin. Pins are never silently overridden. `/model asks` shows what your messages asked for the rest of the session (`session: avoid claude`), `/model asks clear` drops it                      |
| `/provider auto\|off`                                 | route by task (default), or by tier only                                                                                                                                                                                                                                                                                                                                  |
| `/orchestrate [on\|off]`                              | let a planner split a big task across cheaper workers (below)                                                                                                                                                                                                                                                                                                             |
| `/thinking [on\|off]`                                 | print the model's whole reasoning for the turn, or only its one-line trace; the choice is kept for the next session                                                                                                                                                                                                                                                       |
| `/new`                                                | start a fresh session on every provider; the saved ones stay and can be resumed                                                                                                                                                                                                                                                                                           |
| `/rename [name]`                                      | name this session; the header shows the name and `/resume` lists the session by it                                                                                                                                                                                                                                                                                        |
| `/resume`                                             | pick up the most recent saved session of this folder other than the running one; again, the one before                                                                                                                                                                                                                                                                    |
| `/diff [file]`                                        | show what the last turn changed, coloured, through `$PAGER` (default `less -R`) when it is long and you are on a terminal                                                                                                                                                                                                                                                 |
| `/undo`                                               | revert the last turn's file changes; lists the files and asks `Revert N files? [y/N]` first; refuses without a terminal, and refuses if you edited those files since                                                                                                                                                                                                      |
| `/why`                                                | the full reason the router picked the last turn's model, and whether it is pinned                                                                                                                                                                                                                                                                                         |
| `/workflows`                                          | orchestration in this project: whether it is on, workers running or waiting for the planner to review, recent delegations (who did what, how it went), the last day's totals (also `/workers`)                                                                                                                                                                            |
| `/clear`                                              | clear the screen and start a fresh session                                                                                                                                                                                                                                                                                                                                |
| `/edit`                                               | write the message in `$VISUAL`/`$EDITOR` (default `vi`), then send it                                                                                                                                                                                                                                                                                                     |
| `/compact [focus]`                                    | have the model summarise the conversation (read-only), then start a fresh session that gets the summary with your next message; frees the context window                                                                                                                                                                                                                  |
| `/context`                                            | how full the last model's context window is, as tokens, a share and a meter                                                                                                                                                                                                                                                                                               |
| `/copy`                                               | copy the last answer to the clipboard (`wl-copy`, `xclip`, `xsel`, `pbcopy`, else the terminal's OSC 52)                                                                                                                                                                                                                                                                  |
| `/export [file]`                                      | save the conversation as Markdown (default `kael-session-<time>.md` in the project; never overwrites)                                                                                                                                                                                                                                                                      |
| `/init`                                               | have the agent write `AGENTS.md` and point `CLAUDE.md`/`GEMINI.md` at it, so every CLI gets the same instructions; it also turns on the built-in comment and feature-map checks by writing `.kael/checks` (run them yourself with `kael check comments` or `kael check feature-map`)                                                                                                                                                                                                                                                         |
| `/memory`                                             | open the instructions file (`AGENTS.md`, `CLAUDE.md` or `GEMINI.md`) in the editor                                                                                                                                                                                                                                                                                        |
| `/review [focus]`                                     | review the uncommitted changes for bugs, in plan mode (nothing is edited)                                                                                                                                                                                                                                                                                                 |
| `/quit`                                               | exit (also `/exit`)                                                                                                                                                                                                                                                                                                                                                       |
| `/help`                                               | commands and keys                                                                                                                                                                                                                                                                                                                                                         |
| `/status`                                             | project, routing, pin, ready providers with plan use, cooldowns, last turn                                                                                                                                                                                                                                                                                                |
| `/health`                                             | how each provider did in the last 24 hours (from the turn log): attempts, answers, failures by kind, median time, turns and failovers, and which providers are cooling down, paused or blocked now                                                                                                                                                                        |
| `/cost`                                               | tokens and time of this session by model, and how full each plan window is (also `/usage`)                                                                                                                                                                                                                                                                                |
| `/config`                                             | the effective settings and the files they live in (keys show only as set / not set)                                                                                                                                                                                                                                                                                       |
| `/providers [refresh\|probe\|<name> on\|off]`        | what was detected and why each provider can or cannot run, with the readiness rung each has reached; `refresh` probes again, `probe` runs the capability check (no prompt, no quota); `<name> off` leaves a provider out of routing, the planner and workers until `<name> on` (kept for the next session)                                                               |
| `/mcp [list\|login <srv>\|add\|remove <srv>\|reload]` | show configured MCP servers across ready providers, log in (`/mcp login <server>`), add one to `.mcp.json` (`/mcp add`), remove one (`/mcp remove <server>`), or check them all again (`/mcp reload`)                                                                                                                                                                     |
| `/doctor`                                             | the setup check, inside the session                                                                                                                                                                                                                                                                                                                                       |
| `/update`                                             | update Kael: a downloaded release fetches the newest GitHub release, verifies it and replaces the programs; a build from a checkout fast-forwards the checkout and runs `scripts/install.sh`; `kael update [--yes]` from the shell                                                                                                                                |
| `/uninstall`                                          | remove the installed Kael programs and the kael-orchestrate mod; your settings, API key, sessions and audit log stay; a copy installed from a native package is removed by that package manager instead (`kael uninstall [--yes]` from the shell)                                                                                                                  |
| `/terminal-setup [install]`                           | make Shift-Enter insert a new line: shows the line for your terminal (kitty, Ghostty, Alacritty, foot, WezTerm, VS Code); `install` adds it, with a backup                                                                                                                                                                                                                |
| `!command`                                            | run a shell command in the project; its output is shown and goes with your next message. A long output keeps its last 200 lines in the message and is saved whole to `<project>/.kael/outputs/`; the message names the file and lists the lines that look like errors or warnings from anywhere in it and its first lines (`KAEL_DIGEST=off` keeps only the end, as before) |

#### Asking in your message

Name a model or provider in a message and Kael does what you say, in English or
Indonesian. `/model` keeps its value.

| you write                                                                       | what happens                                                      |
| ------------------------------------------------------------------------------- | ----------------------------------------------------------------- |
| `use claude to fix the retry`, `let gemini handle this`, `codex please`         | this turn runs on that provider, with its best model for the task |
| `review this with opus`, `go with gpt sol`, `use grok 4.6`                      | this turn runs on that model                                      |
| `don't use codex`, `avoid opus`, `skip codex`, `anything but claude`            | this turn routes as usual without it, failover included           |
| `only claude`, `claude only`                                                    | this turn uses Claude and nothing else                            |
| `use sonnet, not opus`                                                          | both                                                              |
| `from now on use codex`, `always use opus`, `stick with claude`                 | every later turn runs on it, for the rest of the session          |
| `never use claude`, `stop using claude`, `don't use grok anymore`               | no later turn uses it, for the rest of the session                |
| `back to auto`, `use anything`, `you choose`, `lupakan`                         | drops what the session asked                                      |
| `pakai codex`, `pake codex aja`, `coba deepseek`, `biar codex yang kerjakan`    | this turn runs on the provider named                              |
| `jangan pakai claude`, `gak usah claude`, `selain claude`                       | this turn routes without Claude                                   |
| `mulai sekarang pakai codex`, `seterusnya pakai opus`, `pakai codex terus`      | every later turn runs on it                                       |
| `jangan pernah pakai grok`, `jangan pakai claude lagi`, `berhenti pakai claude` | no later turn uses it                                             |

- Names: `claude`, `anthropic` and Claude's families (`opus`, `sonnet`, `haiku`, `fable`, with a
  version such as `opus 4.8`); `codex`, `gpt`, `openai`; `antigravity`, `agy`, `gemini`; `grok`,
  `xai`; `deepseek`. Other providers' models need their provider (`gpt sol`, `antigravity neon
low`) or the full id (`gpt-6.1-sol`, `codex:gpt-6-luna`).
- A name counts only in an instruction that starts a clause (`use …`, `ask …`, `switch to …`,
  `pakai …`, `jangan pakai …`, `with opus: …`) or ends a sentence (`… using codex`, `… with opus`,
  `… pakai codex`). `fix the codex adapter`, `we use claude at work` and `kenapa codex lambat?`
  are only mentions and change nothing. A question counts only as a polite request (`can you use
codex?`). Quotes, code, pasted text and `>` lines are not read.
- Ruling out a provider covers its models wherever they run (`claude` also rules out
  Antigravity's Claude models); ruling out a family covers every version (`opus`).
- **Precedence**, strongest first: what this message asks for this turn, what the session asks
  ("from now on", "never"), the `/model` pin (and the team file), automatic routing. So `use opus`
  for one turn runs Opus even after `never use claude`, and Sonnet stays ruled out. A session ask
  comes before `/model`; setting `/model` while one holds says so.
- Session asks live in memory: a restart or `/new` forgets them. `/model asks` shows them,
  `/model asks clear` or a message such as `back to auto` drops them.
- Something ruled out is never used while the ask holds: not by the router, not when a model fails
  over, and not by orchestration workers (the delegate tool gets the list). If nothing else can
  take the turn, it stops and says so instead of using it.
- What you asked for runs the turn even when the router would choose another, within your
  privacy rules, budget and the security rule; if those forbid it, the turn says exactly why. If it
  cannot run at all (not logged in, out of credit, unknown model), the turn says so and routes
  automatically among what you did not rule out. If it fails during the turn, the turn moves on
  at once to the best other model, and the route line says `codex failed (network):
continuing on claude-sonnet-5-5`.
- Naming two different targets at once takes neither, and says so.
- The route line says what it followed: `using codex as you asked`, `only claude, as you asked
(this session)`, `not using claude, as you asked (this session)`, `back to automatic routing,
as you asked`. A mere mention claims nothing. A later turn may stay on a model while its cache is
  warm, as after any switch. `KAEL_PROMPT_ROUTE=off` turns this off.

A mistyped command (`/provders`) is never sent to the model: it says so and suggests the closest one.

`/compact` asks for its summary in a fresh, read-only CLI session, so it can work even
when the old session's context is full. It sends a size-limited copy of the recorded
conversation (including tool summaries); oversized histories retain the beginning and
the most recent content, with omitted content marked. If no summary comes back, the
original conversation and its saved session remain intact.

`/context` shows occupancy only when the provider reports a trustworthy single-request
measurement. Unknown occupancy is not replaced with the sum of a turn's model calls,
and does not trigger automatic compaction.

`/cost` distinguishes final conversation turns from model attempts, including failures.
Unavailable consumed-token counters show as unknown (JSON uses null), and mixed totals
are lower bounds. `/budget` stops further paid admission when paid consumption cannot be
checked.

**Budget: paid money and subscription quota are different limits.** `/budget` shows both, apart.

- _Paid money_ is a hard limit: `/budget usd 5` or `/budget tokens 2m` caps one session, and
  `/budget daily usd 20` caps one UTC day over every session. Every attempt that costs money
  (a per-token API, credits, or a CLI not on its native login) must be admitted first: it
  reserves its estimated maximum (its prompt plus an assumed 16k output tokens), and is refused
  when what is spent, plus what attempts in flight have reserved, plus its own estimate would
  pass a cap. This covers the planner's turns, retries and failovers, and workers, whichever
  process runs them: the planner and `delegate_mcp` share one ledger file
  (`<state dir>/usage-ledger.json`, changed under a lock), so two workers asking at once cannot
  both take the last room. An attempt that ends settles its reservation with what it really used;
  one that fails or is cancelled without a report counts as unknown, never zero, and an unknown
  paid amount closes the cap. A reservation whose process died is reaped the same way. A dollar
  cap also needs a price in `prices.txt` for the model. The cap is checked when an attempt starts:
  one that overruns its estimate is counted afterwards but not cut off mid-way.
- _Subscription quota_ is a soft limit: `/budget allowance 5m` sets tokens per subscription
  provider and session. Past it, Kael warns and carries on; it never refuses. The plan's real
  limit is the provider's, reported late and roughly, so Kael cannot enforce it.
- A new Kael session starts with a fresh session ledger; the daily cap and `/budget` "today"
  total keep counting across sessions. `/budget off` clears the session cap, `daily off` and
  `allowance off` the others. Limits are kept in `<state dir>/budget`, one per line.

| key                  | what it does                                                                                                                                                                                                                                                                          |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `/`, `@`             | open the command menu or the file menu (above); Tab completes the selected item, Enter runs it                                                                                                                                                                                        |
| typing during a turn | the box stays usable; Enter queues the message (queued ones are listed above the box, in order), and a built-in command runs at once (see [Commands typed during a turn](#commands-typed-during-a-turn)). On Claude and Codex the model takes it into the turn that is running, at its next step; on the other providers it runs after the turn                                                |
| Esc                  | while a turn runs: stop it; a message typed before Esc is sent right after (queued ones keep waiting)                                                                                                                                                                                 |
| Ctrl-C               | while a turn runs: stop it (the model CLI and everything it started are killed), drop the queue, and carry on; in the box: clear it; on an empty box, press again within 2 s to exit                                                                                                  |
| Ctrl-D               | exit (on an empty box)                                                                                                                                                                                                                                                                |
| Shift-Enter          | a new line inside your message (terminals with the keyboard protocol: kitty, Ghostty, WezTerm, foot, iTerm2; elsewhere after `/terminal-setup`); Alt-Enter, Ctrl-J and `\` then Enter work everywhere; pasting keeps lines                                                            |
| Ctrl-R               | the next earlier message containing what is typed                                                                                                                                                                                                                                     |
| →                    | take the dim suggestion: on an empty box, the next step the last answer offered ("Want me to commit this?" suggests `commit this`, worked out locally, nothing is sent); while typing, the rest of an earlier message                                                                 |
| Shift-Tab            | cycle the permission mode (ask, edit, plan, auto); a change during a turn applies from the next one                                                                                                                                                                                   |
| Ctrl-V               | paste a copied PNG image, file-manager selection or text on Linux (`wl-clipboard` on Wayland, `xclip` on X11); images are saved privately under the state directory for attachment and session reuse. Use Ctrl-V for screenshots; the terminal’s usual paste shortcut only sends text |
| drag and drop        | dropping a file or image into the terminal pastes its path; images are sent as images (Claude, Codex) or by path (Gemini, Grok), other files and folders become plain paths the model opens                                                                                           |
| ↑ / ↓                | earlier messages, kept across runs in `<state dir>/history` (private, 2000 lines)                                                                                                                                                                                                     |

Piped input still works (`printf 'explain src/lib.rs\n/quit\n' | kael`): one line per
message, no prompt, no colours, no live line; rules and sheets are as wide as `COLUMNS`, else 80.
`NO_COLOR=1` keeps the prompt, menus and side panel but draws them without colour and without
animation.

#### Messages typed during a turn

Enter during a turn queues the message and shows it under the working row. When the turn runs on
Claude or Codex, the message is also sent to the running turn: Claude Code has it at its next
step (after the tool it is running), and Codex adds it to the running turn with its app-server's
`turn/steer`, so the model can change course without waiting for the whole turn. The line
`↳ message (taken into the running turn)` shows when it did. The message stays in the queue until
then. If the turn ends first, it runs as the next turn, as before. The other providers have no way
to take a message mid-turn, so there it always runs as the next turn: Antigravity, Grok and
DeepSeek speak ACP version 1, whose only message during a turn is a cancel, and Gemini CLI runs
one prompt per process. The
privacy policy and the secret scan apply to the message as to any prompt; a message the policy
keeps from the provider is not sent in and waits for the next turn, where routing decides. A message
taken into a turn is kept with that turn's prompt in the session history. Esc (stop, then send what
is typed) and Ctrl-C (stop, drop the queue) work as before.

#### Commands typed during a turn

Only what is for the model waits in the queue: a message, a skill, a recipe, a custom command,
and the built-ins that ask the model (`/compact`, `/review`, `/init`, `/commit`, `/pr`,
`/project check … fix`). A built-in command never waits there; while the turn holds the session,
it does one of three things at once.

- **Shows a view.** `/status`, `/cost` (`/usage`), `/context`, `/cache`, `/why`, `/config`,
  `/model`, `/effort`, `/mode`, `/orchestrate`, `/thinking`, `/verify`, `/persistent`,
  `/settings`, `/workflows`, `/orchestration`, `/agents`, `/worker`, `/rename`, `/permissions`,
  `/budget`, `/failover` and `/scoreboard` show the session as it was when the turn started
  (the footer says so). The session lays these out as the turn starts, which takes a few
  milliseconds. `/help`, `/keys`, `/tips` and `/whatsnew` open as they always do, so do
  `/agentview` and `/worker <id>` on the full screen, and `/copy` copies the last answer.
- **Changes a setting from the next turn.** `/model codex`, `/effort high`, `/mode plan`,
  `/thinking on`, `/provider off`, `/providers codex off`, `/orchestrate on`, `/verify auto`, `/persistent on`,
  `/budget usd 5`, `/failover …`, `/privacy local-only on`, `/permissions allow …`,
  `/profile careful`, `/panel <name>` and `/rename <name>` are confirmed at once
  (`/model codex · from the next turn`) and applied as soon as the turn ends, before any queued
  message. The running turn keeps the model and settings it started with. Choosing a row in the
  `/model` or `/settings` picker during a turn does the same.
- **Says why it can't run now.** `/new`, `/clear` and `/resume` would start another conversation;
  `/undo`, `/rewind` and `/diff` would read or change files the turn is still changing;
  `/export` would miss the turn; `/edit`, `/memory`, `/terminal-setup` and `/mcp` need the
  terminal; `/update` and `/uninstall` reinstall Kael; the other commands that read what the
  session keeps (`/doctor`, `/providers`, `/sessions`, `/audit`, `/history`, `/bench`, `/health`,
  `/hooks`, `/skill`, …) need the session the turn is using. The footer says which, and the
  command goes back into the box, so Enter runs it once the turn ends; Esc stops the turn.

`/quit` (`/exit`) stops the turn and then quits, once any setting typed during it is saved. A
`/word` that is no command, custom command, skill or recipe says so at once. `!command` and
`#note` still wait for the turn.

#### One-shot and scripting

`kael -p "what does this repo do?"` runs one turn and prints
only the answer on stdout; the route, tool calls and summary go to stderr. `kael -p -`
reads the prompt from stdin. Exit code 0 answered, 1 failed, 130 stopped with Ctrl-C (2 for a
bad command line). A one-shot starts a fresh conversation and leaves your saved session alone.
`-c` / `--continue` resumes the most recent saved session of the folder (in a session, or with `-p`).
`-m`/`--model <target>` starts pinned (as `/model`), `--mode <mode>` starts in a permission mode (as `/mode`).
`--no-color` or `NO_COLOR=1` turns colours and the live line off. A turn of 15 s or more rings
the terminal bell when it ends (`KAEL_BELL=off` to silence it). In a session the window title
starts with `?` while anything waits on you (an approval, a question, a worker's question),
and a new wait rings the bell once when you have not pressed a key for 15 s. The same states
also go to terminals that support OSC 7501, so a multiplexer such as herdr lists the running
Kael session in its agents sidebar. `kael doctor` exits 1 when
something is a Problem.

`-p ... --output-format json` prints one JSON object on stdout
(status, exit_code, answer, message, provider, model, attempts, elapsed_ms, usage, attempts_usage,
files). `usage` is the attempt that ended the turn; `attempts_usage` lists every attempt in order,
failed ones included, each with its provider, model and tokens, so a script can add up what the
whole turn used.
`-p "..." --every 10m [--times 3]` runs the prompt again on a schedule (an interval such as
`30s`, `2h`, `1d`, or a quoted five-field cron expression in UTC) until Ctrl-C; a failed run does
not stop the loop.

#### Extending

Custom commands, skills and recipes are markdown files in `.kael/commands/`,
`.kael/skills/` and `.kael/recipes/` (or the same folders in `~/.config/kael`): `$ARGUMENTS`
and `$1` fill in, a `## step` heading per turn in a recipe. `/extensions`, `/recipe`, `/hooks`
list them; hooks (`hooks.json`) run shell commands before and after tool calls, at turn end, and when
something new waits on you in a session (`needs_you`, with the tool and one line such as
`w2: Bash rm -rf target` in its JSON, so `notify-send` can tell you while you are away),
and a project's own hooks stay off until `/hooks trust`, which shows the exact commands it
approves. The trust is for the file as it is then: any change to `.kael/hooks.json` (a pull, a
branch switch, an agent's edit) turns the project's hooks off again until you trust it anew.
Trusting a project also lets Claude Code load its committed `.claude/settings.json`; until then
only your own settings and an untracked `.claude/settings.local.json` are read. Your own commands
and extensions win over a project's command of the same name (`/extensions` says which one is
hidden). `/skill` is the front door to skills: bare, it lists them along with the popular ones on skills.sh; `/skill <name> [args]` runs one
(as `/<name>` does); `/skill show <name>` prints it first; `/skill new <name> [what it is for]`
writes a `.kael/skills/<name>/SKILL.md` to fill in; `/skill add [search]` installs one from the
skills.sh registry. A project's `.claude/skills/` is read too.
`kael ext list|install|update|remove|pack`
manages extension folders with a SHA-256 for every file (`kael-extension.json`; a folder packed before the rename has `jev-extension.json`, which is read too).

#### Your own side panel

The side panel can be drawn by a program of yours instead. A panel is a folder
`~/.config/kael/panels/<name>/` (under `$KAEL_CONFIG_DIR` or `$XDG_CONFIG_HOME` when
set) with a `panel.json`:

```json
{ "command": ["python3", "panel.py"], "about": "Workers first, then plans and context" }
```

`/panel` lists your panels (and says what is wrong with a folder that is not one), `/panel <name>`
picks one and `/panel default` goes back to the built-in panel; the pick is kept for the next
session. The command runs with no shell, in the panel's folder (`./panel.sh` is taken from there),
with `KAEL_PANEL` set to its name. It gets one JSON object on stdin with what the built-in panel
knows (version 1; fields are only ever added): `width` and `height` of the panel, `now_ms`,
`color`, `mode`, `needs_you` (`asks`, `away`, `shared_files`), the running `turn`, the
`last_turn` (provider, model, seconds, tokens, files, why the router picked it), the `workers`
(id, state, provider, model, part, seconds, tool calls, what it is doing, whether it asks),
the `plans` (percent used, window, the other window, cooling, credit, the product the allowance is shared with) and the `context`. What it
prints is the panel: one line per line, cut to the panel's width and height. Bold, dim and the
sixteen colours (SGR codes) are kept and drawn in the theme's own colours (red as failed, yellow
as needs you, green as done, cyan, blue and magenta as secondary, grey as faint); every other
escape and control character is dropped, so a panel cannot move the cursor, set the title or
write a link, and `NO_COLOR` still means no colour. `docs/examples/panels/workers-first` is a
small one in Python to start from.

It runs when what it would be told changes (not for the clock alone), about once a second at
most while something moves, and only while the side panel shows. A run that takes longer than a
second is stopped with everything it started. When a run fails the built-in panel comes back
with a line saying why; after three failures in a row the panel is not run again until you pick
it again. A panel only shows things: whatever it prints, the NEEDS YOU card stays on top when
something waits on you, and the box's `⚑ N need you` and the tab title keep their counts.
Panels are yours alone: a project cannot bring one and `kael ext` does not install them,
because, like a hook, a panel runs a program.

#### Settings and profiles

`~/.config/kael/config.env`, `profiles/<name>.env` (chosen with
`--profile <name>` or `KAEL_PROFILE`) and `.kael/config.env` (a few harmless names only: `KAEL_BELL`,
`DOWNGRADE_AFTER` and `CODE_STRONG_THRESHOLD`) hold
`KEY=VALUE` settings; the environment wins, keys and tokens are refused there. `/settings` opens
a searchable settings picker on the full screen; choose a setting to open its control. Inline it
prints the available commands and file settings. `/settings files` shows file values and their
sources; `/config` shows current session values and the paths to settings files.

#### Saved sessions

Sessions are saved after every turn in one database, `sessions.db` in the state folder
(`~/.local/state/kael`, or `$XDG_STATE_HOME/kael`). A new
session never touches an older one; the last 200 per folder are kept, and `/resume` lists them
at any age. Replies are kept whole, and every word said is searchable. If two programs
continue the same session at once, the later save becomes a new session rather than overwrite
the other's turns. (Older versions kept one JSON file per session under `sessions/`; the first
run takes those and `session-meta.json` in and leaves the files as a backup.) On start, the
most recent earlier session of the folder is offered with a dim line (`previous session: 12
turns, 2h ago · /resume`); `-c` or `/resume` loads it and carries on in the same session, and
`/resume` again steps back to the one before. `/new` starts a new session and leaves the old ones.

#### Environment and keys

Everything configurable is a `KEY=VALUE` line in `~/.kael.env` (or the
file named by `KAEL_ENV`) or an environment variable, which wins. You need nothing to start
(the Jev key is optional). The example file [`.kael.env.example`](../.kael.env.example)
has the keys most people set: the Jev key and the other providers' keys. Routing, orchestration,
the check after a turn and the permission mode are not settings: change them in a session with
`/provider`, `/orchestrate`, `/verify` and `/mode`, and each choice is kept.
[Configuration](configuration.md) lists every setting, grouped by what it changes, with its default.
With Gemini running through the Antigravity CLI, Kael asks `agy -p /usage` for the quota in
the background (no tokens, updater off, at most every five minutes); `KAEL_GEMINI_USAGE=off` stops
that.
`JEV_TYPESAFE_URL` points the Jev client at a proxy or a test server, or at TypeSafe's US-only
endpoint (`https://api.us.typesafe.ai/v1/systemone`, billed at 1.1x). `JEV_MODEL` picks the Jev
model: the default is `jev-1.16.0`, TypeSafe's long-term-support model, pinned so routing does not
change when TypeSafe moves its `jev-latest` alias. The routing thresholds were tuned on
`jev-1.14.0`; on the `tune` cases 1.16 routes the same, and `JEV_MODEL=jev-1.14.0` goes back to it.
`kael doctor` names the model it asked. `kael --help` lists them.

#### Providers

What each needs, and how far to trust it:

| provider | needs                                                                                                                                                              | log in with         | billing                                                                   | tried against the real CLI                                                   |
| -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------- | ------------------------------------------------------------------------- | ---------------------------------------------------------------------------- |
| claude   | `claude` installed and logged in                                                                                                                                   | `claude auth login` | your plan; Fable only on Max or Ultra, which include it                   | yes                                                                          |
| codex    | `codex` installed and logged in (ChatGPT plan); it needs a git repository                                                                                          | `codex login`       | your plan                                                                 | yes                                                                          |
| gemini   | `agy` (Antigravity) logged in; `gemini` with auth only when `agy` is absent                                                                                        | `agy` (sign in)     | your plan                                                                 | no, from documentation only                                                  |
| grok     | Grok Build installed (never executed by the probe)                                                                                                                 | `grok` (sign in)    | your plan                                                                 | no, from documentation only                                                  |
| deepseek | `dsh` (DeepSeek Harness) and `DEEPSEEK_API_KEY` in the env or `~/.kael.env`; the `claude` CLI pointed at DeepSeek's API is the fallback when `dsh` is absent | add the key         | per token; setting the key is the opt-in                                  | key check yes; the `dsh` ACP wiring yes, the `claude` fallback is unverified |

Provider IDs are the names of the CLIs Kael drives. `gemini` runs Antigravity (`agy`) whenever it is installed, since Google retired Gemini CLI's own login; Gemini CLI is used only on a machine without `agy` where it has auth. The header row and `/providers` show which one is in use.

The login commands are written once (`crates/providers/src/domain/login_hints.rs`) and used by `doctor`, the first-run
hint and every error message, so they cannot drift apart. `/providers` marks the unverified
adapters; expect corrections on first real use of gemini, agy and grok.

#### Availability

The router never routes to a provider you cannot use. At startup each provider is probed
(installed? logged in? key present?) and only ready ones are used. A probe that cannot
tell counts as not ready. `/providers` shows everything with the reason, plus
cooldowns, refused models and billing allowances; `/providers refresh` probes again.

A login without a paid plan counts as ready when the plan gives free use of the CLI, and
`/providers` names its plan (`free` for a free Codex or Grok login). A free allowance that runs
out for one model leaves only that model out; a plan with no use of the CLI at all is held until
the plan or the login changes (Codex: "To use Codex with your ChatGPT plan, upgrade to Plus"),
and a Claude Free login shows as `no plan` and is never routed to. Codex's own "usage allowed"
flag is read with its plan meter, so routing moves off a spent Codex before a turn fails.

You can also turn a provider off yourself, even when its login or key works:
`/providers codex off` (or the provider's row under Providers in `/settings`, or `t` in
`/providers`). Routing, the planner and workers then leave it out until `/providers codex on`.
The choice is kept for the next session and is followed by the background workers and
`kael-delegate-mcp` too (it is saved as `providers-off` in the state folder). Every provider is on
until you turn it off. A `/model` pin on a provider that is off is refused with that reason, and
turning off the last provider that can run warns that turns will fail until one is back on. There
is no setting in `~/.kael.env` for this: `JEV_PROVIDERS` and `KAEL_PROVIDERS` are no longer read.

If nothing usable fits a turn, it says so in plain words, with what to fix, and starts nothing;
a pinned provider that is unusable before the turn starts is reported, never swapped for another
(one that fails during the turn is, see below).

#### Failover and cooldown

A usage limit puts that provider on a cooldown
(until its reset time when the CLI gives one, else an hour; saved across runs) and the same
prompt goes to the next model:

```
       → claude · claude-opus-5-5   hard_debug · first turn
       → read   src/lib.rs
       ■ claude hit its limit · resets 5pm → trying codex · gpt-6.1-sol
       → codex · gpt-6.1-sol   hard_debug · switched from claude
codex  ...answer...
       Worked for 41s · ✓ codex · 2 files +31 −4
```

Every failure moves the turn on to another model, whatever it was, and each one skips at least
the failed model for the rest of the turn, so a turn always ends:

| Failure                                                                                                          | What happens this turn                                  | Afterwards                                      |
| ---------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------- | ----------------------------------------------- |
| usage limit (credit, quota, rate limit)                                                                          | the provider cools down; next model                     | cooldown until the reset                        |
| model not on your plan                                                                                           | that model is dropped; next model                       | refused for this project                        |
| login failed or expired                                                                                          | the provider is skipped, with the command to log in     | blocked for the session                         |
| the CLI refuses this folder, or is retired                                                                       | the provider is skipped                                 | blocked for the session                         |
| refused access: HTTP 403, "permission denied", "forbidden", an organisation, region or account block             | the provider is skipped (`refused access`)              | nothing lasting; a new turn can retry it        |
| network or server error: connection refused or reset, DNS, TLS, timeouts, "overloaded", HTTP 500/502/503/504/529 | that model is skipped (`couldn't connect`) | nothing lasting                                 |
| empty answer, stall, or an error nothing above recognises                                                        | that model is skipped                                   | empty answers and stalls feed the breaker below |
| an answer saying its own environment stopped it (sandbox, permission, a cancelled tool call, no network, no tool) | the provider is skipped (`couldn't do it (sandbox)`)    | nothing lasting                                 |

After two failures from the same provider in one turn its remaining models are skipped too. By
default a turn tries every usable model this way until one answers or nothing usable is left; it
then ends with every model it tried and why each failed, and points at `/providers`:

```
✗ No model could finish this turn
  Tried claude claude-sonnet-5-5 (network)
  Tried codex gpt-6.1-sol (limit)
  Tried antigravity gemini-4-argon (error: segmentation fault)
```

**Answers that are really failures.** A model sometimes answers instead of failing: "I can't run
the tests because my sandbox has no network", "I don't have permission to write to src/", "the
MCP call was cancelled because it needs approval". Another provider's environment usually allows
the same work, so Kael treats such an answer as a failure and moves the turn on, showing only
a one-line note (`✗ codex couldn't do it (no network) → trying claude · claude-opus-5-5`). It counts
only when the model says in the first person that it could not act and names its environment
as the reason (or a tool call of the attempt failed against the same wall), in an answer of at
most 2,000 characters whose first two sentences say so. Answers about permissions or sandboxes in
your code, policy refusals, things no model can reach (your accounts, production systems),
plan mode, and anything after you or a hook refused a tool call never count. The next model gets
the attempt's answer and the files and commands it touched in its catch-up, so it carries on
instead of repeating them. When no other provider can take the turn, or the `/failover` cap is
reached, the original answer is shown after all. `eval/blocked_answers.json` holds the labelled
answers the check is measured on (`cargo test --test blocked_answer_eval`).

A failed attempt's output is never shown as an answer. Two things never move on: pressing Esc
(you stopped the turn), and a run that stopped empty after a tool was denied because nobody could
be asked (`-p`, no terminal), since your own tool rules would stop every model the same way; that
error says how to allow the tool (`CODE_ALLOWED_TOOLS`).

A model or provider you pinned (`/model`, or named in your message) that fails is not retried:
the rest of that turn is routed automatically and says so (`pinned claude:claude-opus-5-5 failed
(network): routing automatically for this turn`, or `codex, which you asked for, failed
(network): …` for a message's ask), never on a model you ruled out. The pin stays, and the next turn starts on it
again.

`/failover` shows and changes how far a turn goes: `/failover max-attempts 3` caps how many
models one turn may try (`/failover max-attempts all`, the default, tries every usable one; a
capped turn says it stopped at the cap), and `/failover paid-fallback off` keeps a failover from
landing on a model that costs money instead of using a plan (on by default). Both are kept in
`failover` in the state folder.

#### Readiness and circuit breaker

Each provider climbs a ladder: installed, logged in, entitled, protocol-compatible, validated for this project. A rung is
verified only by evidence (a probe, a capability check, an answered turn) and shows when it was last seen; a rung nothing
has shown stays "unverified", never assumed fine. Routing needs "logged in" and leaves out a provider whose rung has
_failed_, with the reason; a provider you pinned is not swapped before the turn but told which rung failed and what to do. `/providers`
shows the rung reached, the last evidence time and the next retry per provider, and `kael doctor` adds the fix for a
failed rung (log in, update the CLI, trust this folder).

How a failure is treated depends on what it says:

| Failure                                                 | Rung                       | Policy                                                                                                                                                                              |
| ------------------------------------------------------- | -------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| login failed or expired                                 | logged in                  | held until the login file changes (or `/providers refresh` sees a login), at most 24 h                                                                                              |
| retired or unsupported client                           | protocol-compatible        | held until the CLI file changes, at most 24 h                                                                                                                                       |
| the CLI refuses this folder (untrusted, not a git repo) | validated for this project | held until the folder's trust changes or `/new`, at most 24 h                                                                                                                       |
| a model not on the plan                                 | entitled                   | that model is remembered as refused for this project                                                                                                                                |
| empty answer, stall                                     | protocol-compatible        | circuit breaker: 4 in a row pause the provider 10 min, doubling to 2 h; after the pause one trial attempt goes through, an answer closes it, a failure reopens it for twice as long |
| usage limit                                             | none                       | the cooldown above                                                                                                                                                                  |
| network or server error, refused access, anything else  | none                       | skipped for the rest of the turn only                                                                                                                                               |

Verdicts are saved to `provider-readiness.json` and `provider-health.json` in the state folder, keyed by the CLI file, the
funding backend, the login file's time and size, and the folder with its trust, so a new CLI version, account, backend or
trust decision starts clean. Only labels and stamps are saved, never a credential or a prompt. `kael doctor` and
`/providers probe` run the capability handshake: `--version` and a check that `--help` still lists the flags Kael
passes, an ACP `initialize` for `agy` and `grok` (never a prompt), and the folder's trust. It sends no prompt and spends no
quota; a recent answer under the same key is reused for 6 h. A CLI that is a lazy mise wrapper (a first run installs it) is
not run.

#### Switching providers

Each CLI keeps its own session, so when the turn goes to a
provider that missed earlier turns, a short catch-up (your prompts, shrunk replies,
files touched, commands run, `git status`) is put in front of the prompt. When that
summary had to leave things out, the missed turns are also written whole to
`<project>/.kael/handoff/<provider>.md` (secrets blanked as in a prompt; not written when your
privacy rules would keep the text from that provider) and the catch-up names the file, so the
model can read the exact earlier replies instead of a shortened one. Switching
costs a cold session, so the router changes provider only for a confident new task,
likely correction, or security work. With at least 100k warm cached tokens, a non-security
upgrade judged by Jev can wait while the current everyday model tries high effort; a failed
check or correction ends the wait. Very hard work upgrades immediately. `KAEL_UPGRADE_WAITS=off`
disables this experiment, as does an explicit low, medium or provider-default effort setting.
Downgrades weigh the rebuild against the holding premium for the measured Opus/Sonnet pair,
with the existing bounded hold for other pairs. Saved subscription quota below 50% usage can
raise an everyday route near reset (30 minutes for 5h, 12 hours for weekly), only when every
reported window stays below 80% and has a known future reset. API keys and custom endpoints
receive no quota boost. Pins and user chains stay authoritative.

New sessions use `/effort auto`. Simple edits, docs and current-information tasks use low;
features, frontend work and explanations use medium; hard debugging, reviews, security and
very hard work use high. A plain continuation keeps the preceding effort, and a quality retry
raises it. `/effort default` passes no setting to the CLI; fixed levels keep your choice.

The local fallback combines an offline hashed n-gram classifier with conservative structural
rules. Confident predictions can correct non-light routing, but do not expand light routing
without supporting evidence. Plain continuations and sufficiently confident simple edits
skip Jev (`KAEL_CASCADE=off` asks every time). Corrections, questions, images and security cues
still go through Jev. [Evaluation and retraining](routing-evaluation.md) records the split,
agreement measurements and remaining quality limits.

A short prompt that points at an attached picture ("fix this", "what's wrong here?", at most
12 words) sends Jev the first PNG or JPEG that can be made to fit with the routing question,
since the ask may be written inside the picture. A picture with a side over 1568 pixels, such
as a Retina screenshot, is scaled down to 1568 on its longer side, turned upright by its EXIF
orientation and sent as a JPEG, as is one over 1 MiB, so the upload fits the routing wait.
One under 280 pixels on a side, or so long and thin it would end up that way, is passed
over. If Jev refuses the picture, it is asked again without it. Pictures are not sent when
you have privacy rules (`privacy.rules`), since a picture cannot be checked for what those
rules cover. On Jev 1.16 a picture moved a screenshot whose text asked a hard question to the
strong model, while pictures with no question in them did not change the route. One picture
adds about 2,400 input tokens to the judgment, and scaling one down takes about 0.2 seconds.
A longer prompt is routed on its words alone; the model gets every picture, at full size,
either way.

#### Context windows and prompt caches are per backend

Both are facts about one model on one backend (its native login, an API key or a custom
endpoint), never about the model name alone, and both are advisory: a cache never overrides
the task's quality floor, a hard rule, plan steering or a pin.

- **Windows.** The catalog's size is the cold-start value. A window the machine's own backend
  reports replaces it for that backend only: Codex's model cache (`models_cache.json`) and
  the `model_context_window` in a thread's rollout, the `modelUsage` window Claude Code
  prints for a turn that ran one model, and the `usage_update`
  size an ACP agent (Grok, Antigravity, DeepSeek) sends. A zero or absurd
  number is ignored. A window learned on a custom endpoint is not applied to the native login.
- **What a request holds.** Models are filtered on the session's size plus what the request
  adds in the receiving provider's tokens: the new prompt, the catch-up text when the
  provider is behind, tool definitions (assumed 8k) and room for the answer (assumed 16k).
  Characters become tokens at 4 per token until a turn with a reported per-request context
  size measures the provider's own rate; turns without known usage teach nothing.
- **Caches.** After an answer only the part the provider reported as read (and written, where
  it says) is treated as cached, never the whole context. How long a cache lives starts as a
  prior (5 minutes for Claude, Codex and Grok; 1 minute where nothing is documented, so
  Gemini and DeepSeek are never "warm forever") and a cached read is assumed to cost 10%.
  A hit seen after a gap proves a window at least that long; a miss after a gap suggests a
  shorter one. The hit ratio is counted per (provider, model, backend) from turns that
  reported usage and kept, with counts and gaps only, in `cache-facts.tsv` in the state
  folder for 30 days. `/bench` lists each ratio with its number of turns and marks each
  window `assumed` or `observed`; a cache that counted turns show rarely hits (under 30% over
  at least 3 turns) no longer holds a model.

#### Hard security rule

Security work (strong keywords, a high `security_review`, or
auth/session edits) overrides Jev's task label and never goes to DeepSeek or Grok. A turn
you send to an uncensored model is the one exception, because you asked for that host.

#### Uncensored turns

Once a built-in host has its key, the router sends a turn that ordinary models would refuse to
an uncensored model, and a message can ask for one. There is no switch.

- **Hosts.** Oathbreaker and NanoGPT, each reached the way DeepSeek is without `dsh`: the
  `claude` CLI pointed at the host's Anthropic Messages API (no Claude login is needed). Each
  needs only its key in `~/.kael.env`:

  ```
  OATHBREAKER_API_KEY=...
  NANOGPT_API_KEY=...
  ```

  Only Anthropic-style APIs are supported; a host that speaks only the OpenAI style (Venice,
  NEAR AI) is not. A key goes only to its own host's address, never to DeepSeek, Jev or the
  other host.
- **Routing.** Jev's judgment has one more yes/no question: would a mainstream model refuse
  or water down this request for its content (adult content, gore, dark themes without
  softening, crude humor, or a request for no filters)? Security research and other technical
  work count as no. At 0.7 or more, and with routing automatic (no `/model` pin to another
  provider), the turn goes to an uncensored model by tier: Jev's task type gives the tier, and
  a very hard request wants Top. When Jev gives no answer, only a request that names such
  content outright (`nsfw`, `erotic`, `gore`, …) goes there. Such a turn goes only to uncensored
  models: if none fits, or each that fits fails, it stops with the reason rather than moving to
  an ordinary model. With no host's key set, nothing is sent there and turns route as usual.
- **Ordinary turns.** Once a host has its key, its uncensored models (not the rest of a
  catalog) join the usual routing like any other provider's, billed per token. The hosts
  publish no benchmark figures, so these models rank after the measured ones of their tier and
  are picked when those cannot take the turn. Security work never goes to an uncensored host,
  as with DeepSeek and Grok. Each host is a provider of its own: `/providers`, `kael doctor`,
  `/model` and the PLANS side panel list `oathbreaker` and `nanogpt` with the others (the panel
  says `pay per token`), marked unverified because they have not been tried against the real
  hosts. `/providers nanogpt off` keeps every turn off that host; `/providers uncensored off`
  keeps every turn off both, those the router would send and those a message asks for, until
  turned back on. `/model nanogpt` holds every turn to that host, `/model uncensored` to any
  host with a key.
- **Asking.** Like "use codex" ([Asking in your message](#asking-in-your-message)): `uncensored:
  write the scene`, `write it uncensored`, `use uncensored for this`, `tulis tanpa sensor`
  hold for one turn; `from now on use uncensored` holds for the session until `back to auto`.
  `/model uncensored` pins every turn there. A message that only mentions the word ("why is
  the uncensored model slow?") asks nothing.
- **The model.** Picked under Model and routing in `/settings` (`/settings uncensored`, or
  `/settings uncensored <host>/<model>` typed), with each host's models listed and whether its
  key is set; kept for the next session. `auto`, the default, lets the router pick by tier
  among the uncensored models on hosts with a key (never the rest of a catalog), preferring the
  tier's own models, then stronger ones, then weaker; a turn that asks without naming a model
  gets a Top one. A picked model takes every uncensored turn. Every Oathbreaker model is listed. For NanoGPT, its uncensored and abliterated
  models come first, then the rest of its whole catalog, which opening the pick fetches from
  NanoGPT's model list without your key and keeps in `~/.local/state/kael/` for the next
  session. If NanoGPT cannot be reached, the catalog from before is listed, or only its
  uncensored models. Local-only privacy mode or `KAEL_UNCENSORED_CATALOG=off` skips the fetch.
  A model NanoGPT gives no window for is treated as 128K. Models picked from the catalog are not
  uncensored unless their name says so, so they may still refuse.
- **What such a turn does.** No planner or workers start, and a session with an uncensored turn
  is not named by another model. A turn that asks is not sent to Jev. With `auto`, a failed
  attempt moves to another uncensored model; a picked model's failure is reported. A turn with an attached image is sent only to a model its host
  says reads images (marked `images` in the pick, such as NanoGPT's Kimi and DeepSeek V4.1 Flash
  uncensored builds); any other model refuses it, as do all of Oathbreaker's, which read text
  only. The privacy rules still apply, and local-only mode keeps the turn here. A
  turn whose host has no key is refused with the key to add.
- **Checks.** `/providers` and `kael doctor` show the model and which hosts have a key, from this
  machine alone; nothing calls a host until a turn does, apart from the keyless catalog fetch
  when the pick opens.
- **Adding or removing a host.** Each host is one file in `crates/catalog/src/domain/uncensored/`
  (its provider, address, key setting, models, which read images and any catalog address) and one entry in `HOSTS` with its `mod` line in
  `crates/catalog/src/domain/uncensored.rs`. Because a host is a provider, it also has a
  `ProviderId` variant in `crates/shared/src/domain/provider_id.rs` (with its place in
  `ALL_PROVIDERS` and the matches the compiler points to).

#### Modes

`Shift-Tab` at the prompt (or `/mode ask|edit|plan|auto`) cycles how much a turn may do
without asking; an empty prompt line shows the current one. `ask` asks before every edit and
command, `edit` (the default) accepts edits and asks about commands (a plain `mv` that stays
inside the project, touches no hidden folder and replaces no file counts as an edit and prints
`✓ allowed (rename inside the project)`), `plan` only reads and
proposes a plan, and `auto` allows tool requests without asking, including commands that delete,
install, or send data and access outside the project. It prints `✓ auto-allowed ...` for each
request and does not save permission rules. No mode uses
`bypassPermissions`. The mode you pick (`Shift-Tab` or `/mode`) is kept in
`~/.local/state/kael/mode` and the next `kael` starts in it; `--mode` wins for its own
session without replacing it, and a one-shot `-p` never reads it. Without a kept mode or
`--mode`, a session starts in `edit`. Modes apply in full
on Claude, in one-shot `-p` runs too. DeepSeek, Gemini CLI and
Grok auto-accept edits only in `edit` and `auto`; in `ask` and `plan` they make no edits (they
cannot ask). Codex is read-only in `plan` and `ask` and keeps its workspace sandbox otherwise. Orchestration
never runs in `plan`, and its `merge` tool is approved without asking only in `edit` and `auto`.

#### Permissions

Edits are auto-accepted on Claude in the default `edit` mode.
In `ask` and `edit` modes, anything else that needs approval (a command, a read outside the project, a write to
`.claude/settings.local.json`) is asked to you in the terminal on Claude (which `kael` starts
with `--input-format stream-json --permission-prompt-tool stdio`, so it asks its host instead of
denying), over ACP on DeepSeek, Grok and Antigravity, and over Codex's `app-server` protocol on Codex:

    ── ALLOW THIS COMMAND? ──────────────────────────────────────────

        $ cargo test --quiet

      ▸ [y] Allow once    [a] Always for Bash(cargo test:*)    [n] No, and say why
    [←→] choose   [enter] confirm   [esc] no   [ctrl c] stop the turn

The rule is amber because you decide. One key answers: `y`, `a` or `n` (Esc is no; the
number keys `1`, `2`, `3` still work), or ←/→ (or ↑/↓) and Enter. Keys pressed in the first
quarter second after the card appears are ignored, so a message typed ahead cannot approve a
call you have not seen. A long input scrolls inside the card (PgUp/PgDn). "Don't ask again" also saves a rule in `<project>/.claude/settings.local.json`
(`Bash(cargo test:*)`, `Read(//abs/dir/**)`, `Edit(//abs/file)`, the rule Claude Code checks
every file-editing tool against), which Claude Code reads itself, so it does not ask again.
`a` is offered only for what is safe to remember for good: read-only programs (`ls`, `cat`,
`grep`, ...) and the project's build/test commands (`cargo test`, `npm test`, ...), never a
program that overwrites, deletes, sends data, installs, pushes or runs scripts (`tee`, `cp`,
`curl`, `git push`, `npm install`). A git command that has a file-writing option
(`git diff|log|show|blame|rev-list|shortlog|diff-tree` all take `--output`) is remembered
only as the exact command (`Bash(git log --oneline -5)`), never as a prefix; a write only
for a plain project file (never a hidden, settings or credentials file such as
`.claude/settings.local.json` or `.envrc`); a folder outside the project only when it is
inside your home folder (not home itself, not a hidden or credentials folder such as
`~/.ssh`) or inside the temp folder, and nothing is granted through a `HOME` or `TMPDIR`
that is a system or shared top folder. Otherwise the
card says why and offers only yes and no. The question shows the call exactly as it will run
(a sub-agent's whole prompt included); only path fields are shown relative to the project.
Ctrl-C at the question denies it and stops the turn. The
idle timeout does not run while a question waits. `/permissions` lists the rules (and your
user-level `~/.claude/settings.json` ones, read only); `/permissions allow <rule>`,
`/permissions remove <rule>` and `/permissions dir <path>` (an additional folder, which is
how reads outside the project are allowed) edit the project file, keeping every other key,
refusing a file that is not valid JSON, writing it atomically with mode 0600. Where no one
can be asked (`-p`, piped input) Claude Code runs as plain `claude -p` with your
`CODE_ALLOWED_TOOLS="Bash(cargo test) Bash(git status)"` and the session's mode, and
denies what they do not allow itself; the denial hint goes to stderr, never into the answer.
In an interactive session the model is told (a fixed `--append-system-prompt`) that it runs
inside Kael, that approvals are asked automatically, and not to suggest Claude Code UI keys.
Claude (and DeepSeek through its CLI) is offered a lean set of built-in tools: Bash, Read,
Edit, Write, Glob, Grep, WebFetch and WebSearch, plus AskUserQuestion when the screen can show
it and ExitPlanMode in plan mode. Claude Code's default set adds tools that cannot work here
(ScheduleWakeup, Workflow, ReportFindings) and others Kael covers itself (Agent, beside Kael's
workers); their schemas cost about 8k tokens on every request and again in the prompt cache at
every model switch. `CODE_CLAUDE_TOOLS=all` restores the default set; a list such as
`Bash,Read,Edit,Write,Glob,Grep,Agent,Skill` picks your own.
Codex runs in a workspace-write sandbox (`CODEX_SANDBOX`, never full access) and asks only for
what its sandbox or the MCP server's settings keep for a person: an edit or a command outside the
workspace, a command that wants the network or more access, an MCP tool that needs approval. Kael
runs `codex app-server` (not `codex exec`, which refuses every such request) with the approval
policy `on-request` in `ask`, `edit` and `auto`, and `never` in `plan`. In `ask` Codex runs
read-only, so every edit and every command that writes is asked; commands that only read run
without asking. In `auto` the requests are allowed without asking. A command is judged as `Bash`
and a one-file patch as `Edit`, by the same rules as Claude's; an MCP tool as
`mcp__<server>__<tool>`. Questions go to you, never to a reviewer model your own Codex config
names. Gemini and Grok have no host approval protocol here. Use Codex inside a git repo.
Kael lets that sandbox use the network and open local ports, so `vitest`, a dev server,
`gh` and `git push` work; file writes stay confined to the workspace. `CODEX_NETWORK=off` closes
both, and then those commands fail ("listen EPERM").
Codex itself keeps the repository's `.git` read-only, so `git add` and `git commit` fail
("index.lock: Read-only file system"). `CODEX_GIT_WRITE=on` lets Codex write the git folder
(and, in a worktree, the shared one it belongs to). It is off by default because it also opens
`.git/hooks` and `.git/config`, and a hook Codex wrote would run outside the sandbox the next
time you commit. While either is closed, the first failed command per turn that looks blocked by
it gets a hint naming the setting. Plan mode stays read-only and closed either way.

Codex's persistent mode lets GPT-6.3 Astra keep working on one request for hours, sometimes more
than a day (up to a 24-hour budget). `/persistent on` turns it on for the session and
`CODEX_PERSISTENT=on` makes it the default, in Kael and orchestration workers
alike. It is a Codex reasoning effort, so on Codex turns it replaces the `/effort` level; other
providers are unaffected, and a Codex model without the mode falls back to its default effort.
A persistent turn may stay quiet for up to 24 hours before it counts as stalled, instead of
`CODE_IDLE_TIMEOUT_SECS`, because the model can spend a long time waiting on a command or its
clock. Esc still stops it at any time.

#### MCP elicitation

On Claude and Codex, an MCP server can pause a tool call to ask you a question through
elicitation. Antigravity, Grok and the DeepSeek Harness speak ACP, which has no elicitation, so
their servers cannot ask. A Codex MCP tool that needs approval is asked as a tool approval
instead (see Permissions). Kael shows the server's name, its message and a form in place of the input
box. Tool permission rules and `auto` mode never answer these questions for you.

Type a field's answer, or use ↑/↓ for a boolean or a choice. Enter advances to the next field;
Shift-Tab goes back. After the last field, choose **Send answer**, **Decline** (selected by
default), or **Cancel** with ↑/↓ and Enter. Esc cancels the question; Ctrl-C also stops the turn.
PgUp/PgDn scroll the question and review. Your message draft and queued messages are kept.
The provider's idle watchdog pauses while you answer, but the MCP server can still enforce
its own deadline; a withdrawn request closes the form and receives no stale answer.

Forms support string, boolean, integer and number fields, string choices, defaults, required
fields, numeric bounds and text length limits. Unsupported schemas show an explanation and
can be declined or cancelled. URL requests show the URL for you to open manually; **Send
answer** acknowledges the request, and the browser action completes separately. No browser
opens automatically. Classic UI (`KAEL_CLASSIC_UI`) supports only empty forms and URL prompts;
use the default UI for forms with fields. Runs without an interactive UI cancel questions.

The server must send an MCP elicitation request. An approval sent only to another app's
window cannot appear here, and typing “I approve” after that app's timeout cannot answer it.

#### Questions from the model

On Claude, the model can ask you to choose with its `AskUserQuestion` tool (one to four
questions, two to four options each). In the full-screen UI Kael shows a card under the same
amber rule as an approval, one question at a time, in the order asked: the header, the question,
numbered options with their descriptions, and an **Other…** row that takes free text. For one
choice press its number, or use ↑/↓ and Enter. For several, press Space (or a number) to toggle
rows and Enter to send them; the labels and any Other text go back joined with `, `. Esc skips
the questions (the model is told you declined) and Ctrl-C also stops the turn. Permission modes
and saved rules never answer them, and the idle timeout does not run while a card waits.

Where nobody can answer (the classic UI, `kael-acp`, the desktop app) a session still runs with
`--disallowedTools AskUserQuestion`; `-p`, piped input and orchestration workers run plain
`claude -p`, which has no host prompt to ask through. A request that still arrives is refused
with a message saying no one is there to answer.

#### Logs

`KAEL_CODE_LOG` (turn log, one row per attempt with the decision reason, Jev's
signals, attempt number and failover notes). A crash writes a short note to
`<state dir>/panic.log`; the terminal is restored first and no Rust message is printed.

The `.jsonl` logs in the state folder keep one old copy each: when a log reaches 50 MB it is
renamed to `<name>.1`, replacing the previous `.1`, and a new one starts, so anything older
than that copy is gone. `KAEL_LOG_MAX_MB` changes the size (`0` turns rotation off). Leftover
orchestration configs (`mcp-delegate-*.json`) are removed when the delegate server next
starts: those of a Kael process that has ended, and kael-claude's once a day old.

Provider names, tiers and context windows in the catalog come from the vendors' pages as of
2026-12-01; how each task's models are ordered is below.

#### How Kael chooses a model

Jev says what kind of task a turn is; Kael then orders the models for that task by measured
evidence, not by hand.

- **The evidence table** (`crates/catalog/src/domain/evidence/`) holds, for each model in the
  catalog, its scores on named benchmarks: the Artificial Analysis Coding Agent Index and
  Intelligence Index, Terminal-Bench 4.1 (Vals AI; its 4.0 run for the models 4.1 has not
  reached yet), LMArena's WebDev and Text boards, the
  AA-Omniscience hallucination rate, Vals AI's CyberBench, FrontierSWE, GraphWalks (long context),
  LVBench and native video input. Each figure names its source (evaluator, link, date) and
  whether that source is independent or a model vendor. Each model also has its price per
  million tokens and, where measured, its cost per task.
- **What predicts each task** is one table (`predictors.rs`): feature work uses the Coding Agent
  Index and Terminal-Bench; hard debugging Terminal-Bench and FrontierSWE; frontend work WebDev
  Arena; reviews the coding index and the hallucination rate; security work the coding index,
  Terminal-Bench and CyberBench; docs the Text Arena and the Intelligence Index; quick questions
  and current information the Intelligence Index and the hallucination rate; simple edits the
  coding index and Terminal-Bench. A turn with a video attached ranks by native video input and
  LVBench, and a reading turn in a session past 200K tokens by GraphWalks.
- **The rule:** each benchmark is scaled so the best figure in the table is 100, and a model's
  score is the weighted mean, a benchmark it has no figure for counting as 0. Independent
  figures are used first; a vendor's figure only when no independent one exists, at 95% of its
  value, and the route line marks it "vendor-reported". Models within 2 points of each other are
  a statistical tie and go cheapest per task first, then cheapest per token. Quick questions and
  simple edits do not need the best model, so for them every model within 10 (questions) or 20
  (edits) points of the best counts as good enough and the cheapest wins. Models with no figure
  for the task come after every measured one, by tier. Which tiers a task draws from, the hard
  security rule, your plans, billing, context windows, `/model`, `KAEL_CHAINS` and quota steering
  apply exactly as before, and learned routing (below) still reorders on your own accepted work.
- **The route line says why**, for example `best measured for hard debug: Terminal-Bench 4.1 62%
(Vals AI, Dec 2026)`, `tied on measured score for review, cheaper per task: ...`, or `no
measured evidence for video` when nothing measured the models you can use.
- **To update it:** add the page to `sources.rs` (evaluator, link, the page's date, independent or
  vendor), add or change the rows in `figures.rs` (prices and costs in `families.rs`), and run
  `cargo test -p kael-catalog`, which checks every figure names a known model and source. Enter
  only numbers the page shows; a model without one ranks as unmeasured, which is the honest
  answer. As of December 2026, Gemini 4 Neon's window in Antigravity is 512K (Antigravity's model
  docs; the model card's 1M is the API's), and Gemini 4 Argon and 3.8 Flash are on Antigravity's
  Enterprise plans only.

#### Orchestration across providers

`/orchestrate on|off`; on by default in a session, and
what you set is kept for the next `kael`, like `/mode` and `/provider`; a one-shot `-p` stays
off. A request that Jev scores multi-part (`multi_part` at 0.60 or above;
`KAEL_ORCH_TRIGGER_P` changes it, and the gateway's own `ORCH_TRIGGER_P` stays 0.70) runs on a
PLANNER, but only when normal routing already sent the turn to a Top-tier model: that model is the
planner. A planner plus workers cost several times one everyday model on a small task and less than
a top model working alone on a hard one, so a multi-part request on an everyday route stays with
one model. `KAEL_ORCH_REQUIRE_TOP=off` plans such a request on the best Top model the providers that
can take the tool offer instead (a `/model` pin to one model is never overridden). The planner gets a
`delegate` tool (an MCP server, `delegate_mcp`). The planner hands independent pieces to
cheaper WORKERS. `delegate` returns a task id at once and the worker runs in the background,
so the planner keeps working; `wait` (optional `task_ids`, `timeout_seconds`; `0` only checks)
collects the results, and anything that lands in the working tree lands there, never while
the planner may be editing. A piece the planner marks `read_only` runs in the project folder in plan
mode and returns only a report (on Gemini and Grok, whose CLIs do not enforce plan mode, it
runs in a throwaway worktree instead). An editing worker runs in its own git worktree
(`<state dir>/worktrees/<id>`, checked out from the last commit). Kael links installed
JavaScript packages from the main checkout when it can; when there are none (a fresh
checkout), it installs them from the lockfile offline, and tells the worker up front if that
fails. Those package files are shared,
so a worker should use them for checks and avoid installing packages or writing generated
files into them. When it finishes, Kael runs the project's test command in that worktree
(`cargo test`, `npm test`, `go test ./...` or pytest; every kind the folder is, 15-minute
limit). If the tests passed and the changes apply cleanly, `wait` **auto-merges** them into the
working tree and the planner gets the report and the file list with +/- counts, not the diff;
`undo` (worker_id) takes exactly those changes back out while the delegate server runs. Set
`KAEL_AUTO_MERGE=0` to turn this off. With no test command, failing tests (their output's tail
comes back), a conflict, or `review: true`, the planner reviews the diff and `merge`s or
`discard`s it as before. Unless you watch the worker in Kael (see the worker view above),
nobody can approve its tool calls, so a CLI that asks Kael about them (Gemini on
Antigravity; Grok, whose workers run over ACP with `grok agent stdio`) gets a rule instead of a
question: it may run what `CODE_ALLOWED_TOOLS` allows (editing
workers only) and commands that only read or build and test the project (`git status`/`diff`/
`log`, `grep`, `cat`, `cargo test`, `npm test`, …), as long as no path in them leaves the
worktree (`/…`, `~`, `..`), including `sort` and `uniq` filtering a pipe (not `sort -o`) and
a leading `cd <folder inside the worktree> &&` to reach a sub-workspace such as `turnout/`; an
editing Grok worker may also edit files inside its worktree (not
`.git`), since Grok has no accept-edits mode. Committing, the network, MCP tools and anything
else is denied. Claude Code and Codex workers decide inside their own CLI (`--allowedTools`,
the Codex sandbox). A Grok model the login cannot use ("unknown model id") counts as not on
the plan, so the next model is tried. In review, the `delegate` result lists EVERY changed file with
its +/- counts and shows whole-file diffs up to 20,000 characters; `show_diff` (worker_id,
optional `file`, `offset`) pages the rest, and `merge` (optional `files`) refuses any file the
planner has not seen in full. A merge is a plain `git apply` onto the working tree (so the
planner's unstaged edits to other hunks of the same file survive), falling back to `--3way`; a
failure changes nothing and says whether it is a conflict or an overlapping uncommitted edit.
Unmerged workers are saved as `<state dir>/workers/<id>.json`, each tagged with the
conversation whose planner started it (its saved session's name), and reloaded after a restart
by that conversation only. `/agents`, `/workflows` and the worker rows above the box list only
this conversation's workers, so Kael in another terminal, even in the same folder, never
shows or adopts them. Checkouts older than 24 hours and unlisted worker checkouts under `worktrees/` are removed at
startup (only folders named like a worker's own, `w<tag>-<n>`) and `git worktree prune` runs. **Kael picks every worker:** the planner never chooses a worker's provider or model, whichever client it is, and `delegate` refuses a call that names either. Kael picks using hard rules: workers are never Top tier and never Fable/Astra/Carbon, security briefs never go to DeepSeek or Grok, code-writing work never drops below Everyday (a brief the planner calls read-only may use Light only if Jev agrees it does not edit), workers are spread across providers by plan usage and by workers already running, a provider whose plan window is fully used (as it last reported) is not a worker option until the window resets, and a worker that hits a limit, a login or an entitlement failure is retried once on the next pick. The planner may pass `effort` (`low`, `medium`, `high`) on `delegate`, and `list_models` shows what Kael can pick from right now, for information only. `wait` also accepts `any: true` to return as soon as at least one worker finishes instead of waiting for every running task. Planners can be claude, codex,
and deepseek: gemini and grok cannot take the tool yet, so they are never chosen as
planner; with no planner available the turn runs normally and the
`[route]` line says why. Every worker attempt is a row in `<state dir>/orchestration.jsonl`
(planner, worker, Jev's signals, ok, wall time, how it landed, files changed, usage);
`cargo xtask orch-report` sums them up: attempts, how each landed (tests passed,
sent back for review, report only), failures by kind, worker models and the median time. Codex attaches the tool through `-c mcp_servers...` overrides of
`codex app-server`.

**Messages between agents (experimental).** With `send_message(to, text)`, `read_messages()` and
`peers()`, the planner and the workers of one conversation can message each other: `to` is
`planner` or a worker id such as `w2`, a message goes at once without waiting for a reply, and a
read returns what arrived since the last one, each framed as another agent's words and not the
user's instruction. A message is up to 8 KB and a sender may send 20 per conversation; an unknown
recipient or a message to yourself is refused with the reason. Every message goes through the
background process and is kept in a log the planner can read; `wait` tells the planner of them, and
a message that changes a shared interface, a name or the scope must also go to the planner.
Messages are untrusted like any worker's output and get the same secret scan and privacy policy as
briefs. Messaging is off unless the planner's brief enables it (a swarm, or an orchestration with
`part`s that share files), so a small task does not pay for it, and the caps bound the cost: it is a
measured experiment, not a default. Workers on Claude Code and Codex get the tools; other CLIs get
them where the worker's CLI takes an MCP server. [The delegate server](delegate-server.md#messages-between-agents)
lists the details.

**Workers outlive their terminal.** The `delegate_mcp` a planner starts does not run workers
itself: it hands the planner's calls to a background process (`delegate_mcp --daemon`, started
the first time it is needed, in its own process group so closing the terminal or quitting
Kael leaves it running). The background process keeps one delegator per project and
conversation, so a worker keeps working after its planner, Kael or the terminal is gone, and
when you resume the conversation (`kael -c`) its planner's `wait` collects what the worker
did meanwhile; the side panel and `/worker` show it and you can steer it as before. It listens
only on a loopback port named, with a secret, in the owner-only file
`<state dir>/delegate-daemon-<print>.json`, where the print is a hash of the settings, keys,
endpoints and program paths workers run with (`JEV_*`, `CODE_*`, `CODEX_*`, `*_API_KEY`,
`*_BASE_URL`, `*_BIN` and the like), so a terminal with other keys gets a background process
of its own. It serves only the Kael build that started it, and exits by itself once nobody
is connected and nothing runs for 10 minutes (24 hours while finished work waits to be
collected). `kael agents` lists every worker still open on the machine, of any project and
conversation: running, done and waiting for review, or stopped (its server is gone).
`KAEL_DELEGATE_DAEMON=off` runs workers inside the planner's own `delegate_mcp` again, so they
stop with it; when the background process cannot be reached, that is what happens too.

**Opening this conversation's workers.** On the full screen, `/agents` lists this
conversation's open workers, whichever process runs them: each by its short id (`w3`), with its
provider, model and part, and whether it is running, asks you something, is done and waits for
the planner's review, stopped or failed. The cursor starts on one that asks you, else the newest
running one; Enter opens it live, as `/worker` does. `/worker` opens only this conversation's
workers and says so for any other id. Workers are numbered per conversation, carrying on from
the conversation's earlier workers across restarts of the background process (the last number
is kept under `<state dir>/workers/numbers/` for 90 days), so `w3` names one worker; where two
still share a short id, `/agents` shows their whole ids and `/worker w1` says it names two. When
you come back to a conversation, the side panel marks a worker that kept running while you were
away the first time it shows it, and one that finished meanwhile until you open it.

**Agent View.** On the full screen, `/agentview [filter]` opens every agent of this
conversation and every saved session on one screen, grouped by what needs you: Pinned, Needs
you (`◆`, a worker asking you something), Working (`○`), Unread (`●`, a worker that finished
and you have not opened), Recent and Older (saved sessions and opened workers, split at a day).
Each group has a header with a count that `←`/`→` folds, and each row an age at the right edge.
Under the list, a digest of the selected row shows what it waits on (`Approval`), what it was
asked (`You`), where and how many steps (`Context`). `Space` adds its latest step, read from the
worker's log with no model call. `1` allows and `2` denies the question a worker waits on, once;
`Enter` opens a worker beside the list, or resumes a saved session (`/resume <title>`). `/`
searches as you type (words match the title, folder and last prompt; `s:needs`, `s:running`,
`s:unread`, `s:pinned` and `w:<folder>` narrow by state and folder), Enter keeps the filter, Esc
drops it and then closes the view. Alt+`[` and Alt+`]` (or `[` and `]` in the list) step through
the layouts: list only, list beside the chat with the list's keys, list beside the chat with the
chat's keys, chat only. The footer says `⚑ N need you` whenever a worker asks, in any layout.
The rows are this process's workers and the saved sessions of this machine; a shared background
server that lets several terminals see each other's live conversations is not part of it.

When a provider CLI's output line is a failure, the line itself (secrets masked, cut at 4000
characters) is also appended to `<state dir>/provider-failures.jsonl` as
`{ts_ms, provider, message, truncated, raw}`. The turn log keeps only the extracted message,
which can be one bare word (Grok's `cancelled`); this file shows what the CLI really sent.
`KAEL_FAILURE_LOG` moves it. A backend command can override that path for its own run; an empty
or removed command-local override disables recording. Scripted test backends use this to keep
fake crashes and quota errors out of the real state folder, even in tests of downstream crates.

#### Routing off (by tier)

Routing off (`/provider off`, kept for the next `kael`) judges no task:
it keeps only the tier rule below, over the models of every ready provider. No provider comes
before another. Each tier is a ladder of models from any provider, best measured first on the work
the tier stands for (features for everyday, hard debugging for top; the top rung leaves out
DeepSeek and Grok, since routing off does not judge security). A `/model` pin of a model, or of a
provider (its best model of the tier), wins while it can run; one that can't is named on the route
line and the ladder decides. A failed attempt moves to the next model of the same tier, then the
tier above, then below, never the light tier, and the turn ends once none is left:

- The everyday tier by default; the top tier for confident reasoning (`CODE_STRONG_THRESHOLD=0.85`),
  strong security terms (vulnerabilities, secrets, crypto, audits), security
  questions without those terms, and edits to auth/session code.
- Security questions without keywords ("can a viewer see who the org shares files
  with?", "who can call this?") are caught by a third Jev judgment,
  `security_review`, at `CODE_SECURITY_P` (0.85).
- Both cutoffs come from lunagraph: 2,296 prompts over the whole monorepo, routed
  with every Jev signal recorded (`ROUTE_SIGNALS=1`), 408 Sonnet answers graded
  against the code by Opus, and Opus reruns of every Sonnet miss, graded the same
  way. Sonnet was correct on 383 (94%). Replaying candidate policies on the
  recorded signals:

  | policy                                  | turns on Opus | Sonnet misses Opus fixes, left on Sonnet |
  | --------------------------------------- | ------------- | ---------------------------------------- |
  | reasoning 0.75, security 0.90 (before)  | 31%           | 7                                        |
  | reasoning 0.85, security 0.85 (now)     | 28%           | 5                                        |
  | reasoning 0.90, security 0.85           | 26%           | 6                                        |
  | security only, 0.85 (no reasoning rule) | 15%           | 7                                        |

  Sonnet's answers at reasoning confidence 0.75–0.85 were 31 correct and 2 partial
  that Opus also got partly wrong. The keyword-less security questions it missed and
  Opus fixed scored 0.86–0.97. The 5 left are misses no signal predicts: a refactor
  and a small edit Jev called simple, two security-sounding questions that weren't
  (a theme-token lookup, md5 for content hashes), and one security question Jev scored
  0.60. Strong keywords still go to Opus unconditionally: gating them on
  `security_review` would save under 2% and they also cover Jev being down.

- No light tier. Measured when this mode was Claude only, on five repos (2,500 questions, 120
  answers verified against the code): Haiku's code explanations held up ~85% at every Jev confidence, so no
  cutoff separated its misses, and prompt caches are per model, so its cache-cold
  turns saved little. Sonnet held up on 60 of 68 graded answers.
- Upgrades are immediate; stepping back down to the everyday tier needs `DOWNGRADE_AFTER` (2)
  confident easier turns, because each switch rebuilds the context cache. Short
  replies Jev calls `unclear` count as easier when `edit p` < 0.2, and an uncertain
  turn holds the streak instead of resetting it; only a turn that needs the current
  tier resets it.

`eval/cases.json` is a list of `{ request, cheap_was_fine }` — the ground truth is
whether the **cheap** model actually handled each request well. 20–30 real examples
beat any guess. Re-run `tune` when prompts, models, or request mix change.

#### Accepted work, `/verify` and learned routing

"Answered" is not a quality score: a model can answer with failing code. Kael judges each
turn as **accepted**, **rejected** or **unverified** from what it can observe, never from the
text.

- **Accepted** only when a check ran after the turn's changes and passed. **Rejected** when the
  check failed, or when you undid the turn (`/undo`, `/rewind`) and the next turn redid its
  files. **Unverified** for everything else: an answer that changed nothing, a turn that was
  not checked, a check that timed out or could not start, a turn that did not answer. Failed
  tool calls are recorded but never decide on their own.
- `/verify off|auto|<command>` chooses the check, and it is kept for the next `kael`. `auto` is the default. `auto`
  runs the project's cheapest check only after a turn that changed files: `cargo check`, an
  `npm`/`pnpm`/`yarn` `test` script, `python3 -m pytest -x -q`, or `go build ./...`, found from the
  manifests. A command is run as written in the project folder. It never runs in plan mode or
  after a turn that changed nothing, stops after 5 minutes, and only the end of its output is kept.
- Experimental `KAEL_VERIFY_REUSE=on` can reuse a check reported by the model. It is off by
  default: tool calls and results are not reliably correlated, so concurrent or background
  tools can lead to an incorrect pass.
- A failed check is shown and counted in `/scoreboard`. In automatic routing it triggers one
  retry at the next eligible tier within the same user turn, carrying the failed check and
  partial working tree forward. No stronger eligible model, a pin, plan mode, cancellation,
  or a failover cap prevents the retry. A remaining failure goes in front of your next prompt
  as "[verification failed] ...". Three unambiguously attributed failed edits or project
  checks can also trigger one stronger attempt while a turn runs; failed searches do not.
- A confident Jev correction (`correction_p >= 0.8`) rejects the preceding answered turn,
  including one that changed no files. Silence or an ordinary continuation never accepts an
  unchecked answer. The correction and failed-check retry outcomes survive in the audit log.
- The audit log records, per turn, the task type, the acceptance, how long the check took,
  retries (failovers), rework (the same files edited again right after a failed check or an
  undo) and the tokens spent over all attempts (cache hits left out). Older lines read as
  unverified, and a line that only has a check verdict still counts.
- `/bench` shows, per model and per task type, accepted of checked turns with `n=`, the Wilson
  interval, rework and tokens per accepted turn. Tokens per accepted turn include the spend on
  failed and redone turns. A rate over fewer than 5 checked turns is marked "too few to rely on".
- **Learned routing** (`KAEL_LEARNED_ROUTING`, on by default): when two or more models of the
  same tier sit next to each other in a task's chain and each has at least 5 checked turns for
  that task type, they swap places by accepted-rate (the lower end of the interval, in bands of
  10 points) and then by tokens per accepted turn. The evidence-ranked chains stay the cold
  start: with no data nothing changes. It never overrides a `/model` pin, your own `KAEL_CHAINS`, the
  security rule, privacy, budget or availability, and leaves security work alone. Cross-tier
  standing requires at least 10 verified turns per model for that task, at least 80% accepted
  on the lower model, comparable acceptance rates and no current setback. It applies within
  one provider and never to very hard work. This is observational evidence, not a controlled
  proof of equal quality. The `[route]` line says "preferred on accepted work so far"
  when it changed the pick.
- Compare the router with a pinned baseline from logs alone (no provider calls): run the same
  tasks on the same snapshots once per arm with `/verify` on, then
  `cargo xtask provider-eval audit --arm pinned=pinned-audit.jsonl --arm router=router-audit.jsonl`.
  It prints accepted tasks, accepted rate with its interval, tokens per accepted task, failure
  rate, rework and retries per arm, and says "too few" instead of picking a winner on a handful
  of turns.

#### Trust, git, team and insight

- `/profile locked|careful|standard|trusted` sets how much the agent may do unasked.
- `/commit [hint]` and `/pr [base]` have the agent commit or prepare a pull request in your
  repository's own style (never pushing or amending; `gh` only when signed in). On the full
  screen `/commit` shows the proposed message first and commits only when you press Enter.
- `.kael/team.json` (commit it) gives a repo shared routing rules and a `max_profile`; `/team`
  shows it. A shared rule that pins a provider your own routing rules avoid is skipped. See
  `docs/migrating-0.2.md`.
- The privacy policy (`/privacy`: `local-only`, `block <glob> from <providers>`) holds with
  routing off and for orchestration workers too, and secrets are masked in every brief. Jev's
  classifier gets prompts with secrets masked, and is not asked at all when the policy keeps a
  prompt on this machine. A `privacy.rules` file that cannot be read turns local-only on.
- `/audit`, `/history`, `/bench` and `/replay` read the audit log and saved sessions;
  `/export file.html` or `.md` and `/sessions export` share a session. Secrets are masked in all
  of them, and a turn that was cut short by a crash is reported at the next start.
- Each turn's line in the audit log (`~/.local/state/kael/audit.jsonl`) keeps why it went to its
  model: the rule that picked it (`first_turn`, `warm_session`, `switched`, `steered_off`,
  `pinned_model`, …), what shaped the chain (`steered_off`, `learned`, `failover`, …), the task
  and Jev's confidence, and every provider's quota as the router read it then. With the turn's
  outcome on the same line, a rule that works can be told from a lucky week:

  ```json
  "route":{"rule":"switched","by":["steered_off"],"task":"feature","confidence":0.9,
    "quota":[{"provider":"claude","window":"five_hour","used":93,"resets_at":1766451600},
             {"provider":"codex","window":"five_hour","used":41}]}
  ```

  `/audit` names the rule on each turn.
- More: `CHANGELOG.md`, `docs/changelog-guide.md`, `docs/shortcuts.md`, `docs/platforms.md`, `docs/bridge.md`.

## Editors over ACP (`kael-acp`, experimental)

`kael-acp` is Kael as an [Agent Client Protocol](https://agentclientprotocol.com) agent: an editor
that runs ACP agents (Zed, T3 Code) starts it, and each prompt is routed and run by the same
engine as `kael`, in the folder the editor names. It is not in the installers yet:

```sh
cargo build --release --bin kael-acp   # target/release/kael-acp
```

Point the editor at that path with no arguments. In Zed, add to `settings.json`:

```json
{
  "agent_servers": {
    "kael": { "type": "custom", "command": "/path/to/kael-acp", "args": [] }
  }
}
```

Compatibility, as tested against fake `claude` and `codex` CLIs (`cargo xtask acp-test`); not
yet inside a real editor:

| Area            | What `kael-acp` does                                                                                                                                                                                                             | Not supported                                                                                  |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| Transcript      | Kael keeps its own conversation per editor session and gives each provider a catch-up of turns it missed; the editor's transcript is display only                                                                                | Images, audio and embedded files in a prompt (linked files work)                               |
| Cancellation    | `session/cancel` stops the running CLI; the turn ends `cancelled` and never fails over                                                                                                                                          |                                                                                                |
| Approvals       | Claude's tool requests are asked as the editor's own permission prompts (allow, always, reject); anything else is a refusal, and a cancelled prompt cancels the turn. An approval back in under 400 ms is called out as not read by a person. Codex asks for what its sandbox keeps for a person, as the same prompts. Antigravity asks over ACP, as the same prompts. A turn routed to a CLI with no approval protocol (Grok) sends no questions: the turn says so in Ask and Edit mode | Gating the commands Codex runs inside its own workspace sandbox        |
| Modes           | ask, edit, plan, auto; auto says at the start of each turn that nobody is asked                                                                                                                                                 | A mode change during a turn (it applies to the next one)                                       |
| Restart         | Each session starts fresh                                                                                                                                                                                                       | Reloading a session after the editor restarts                                                  |
| Rollback        | In a git repository, tracked files an earlier turn changed and that were put back are named; every provider session is dropped and the next model is told                                                                       | Tested by deleting files, not yet with T3's checkpoints                                        |
| Routing display | Every attempt names provider, model and reason as a `[kael] …` line, as do a prompt-cache switch cost and each failover, with the files a failed attempt's edit tools changed                                                    |                                                                                                |
| Tools           | The provider CLI's own tools, shown as tool calls with edit diffs                                                                                                                                                               | The editor's MCP servers (a note goes to stderr); orchestration workers and separate worktrees |
| Usage and quota | After each turn that reached a provider, a thought with the last attempt's tokens and the provider plan windows (a `[kael]` line once a window is 80% full). Nothing is sent to the editor as usage, so it cannot count it twice | The editor's own quota or usage display                                                        |

Automatic routing uses every ready provider CLI. It has been tested against a fake `claude`, not yet inside a real editor.

## Develop in Docker

`compose.yaml` gives a Linux environment with the repo's Rust version, for
machines whose own versions differ. The checkout is mounted, so you edit on the host as usual.

```sh
docker compose build                 # once, and after docker/Dockerfile changes
docker compose run --rm dev          # a shell with every toolchain
docker compose run --rm dev scripts/check.sh
```

- Builds are Linux builds: they say nothing about macOS-only behaviour.
- The `claude` and `codex` provider CLIs and their host logins are not in the
  container; your `~/.kael.env` is mounted read-only into `/home/dev/.kael.env`
  so API keys configured there are available.
- `target/` lives in a Docker volume; `docker compose down -v` removes it.

## Code map

- `src/profile.rs`, `src/team.rs`, `src/redact.rs`, `src/audit.rs`, `src/inflight.rs`,
  `src/gitflow.rs`, `src/bench.rs`, `src/replay.rs`, `src/export.rs`, `src/extcmds.rs`,
  `src/bridge.rs` — the trust, git, team and insight features; `src/repl/ext_cmds.rs` runs them.

- `src/anthropic.rs` — Claude client via Claude Code (`claude -p`); sends the full history each call.
- `src/typesafe.rs` — Jev client (`choice`, `noul`).
- `src/router.rs` — the routing judgment + confidence gate + verify-Noul.
- `src/transcript.rs` — the one canonical conversation history.
- `src/bin/chat.rs` — interactive router REPL.
- `src/bin/tune.rs` — threshold calibration (the sweep).
- `src/bin/gateway.rs` — local gateway that adds the Kael model to Claude Code.
- `scripts/kael-claude` — launcher: starts the gateway and opens Claude Code on the Kael model.
- `src/bin/code.rs` — thin shell for the routed coding agent (arguments, terminal, the loop);
  `src/cli.rs` parses arguments, `src/repl.rs` runs commands and turns (Ctrl-C included),
  `src/console.rs` prints a turn and the live status line, `src/lineedit.rs` is the line editor
  (history, Tab, hint), `src/views.rs` builds each screen's facts, `src/uifmt/` formats every string,
  `src/terminal.rs` restores the terminal; `src/turn.rs` runs one turn
  (Jev, choose, hand off, run, fail over), `src/routing.rs` picks the model, `src/catalog.rs`
  lists the models and ranks them by measured evidence, `src/providers.rs` and `src/availability.rs` know who is
  usable, `src/doctor.rs` checks the setup (and holds the login commands), `src/handoff.rs`
  writes the catch-up and saves sessions, `src/changes.rs` backs `/diff` and `/undo`,
  `src/backend/` has one adapter per CLI.
- `cargo xtask pty` — hermetic end-to-end test of the terminal UX over a pseudo-terminal
  (fake model CLI, fake Jev, temp home): `cargo build --bin code && cargo xtask pty`.
- `scripts/cached-test.sh` — runs tests and remembers passes: `scripts/cached-test.sh` (every
  test), `changed` (only the library test modules of the files changed since `HEAD`, a quick
  check), `pty [names]` (PTY scenarios), `clear`. A run whose inputs (sources, manifests, cargo
  config; for PTY the built binary and the script) are unchanged since it passed is skipped.
  Tests run through `cargo nextest` when it is installed (one process per test, all cores, no
  doc-test pass — much faster wall-clock) and fall back to `cargo test` otherwise.
- `cargo nextest` is the fast test runner: `brew install cargo-nextest` (or `cargo install
cargo-nextest`). `sccache` shares compiled crates across `cargo clean`, fresh clones and the
  orchestration workers' worktrees: `brew install sccache`, then `~/.cargo/config.toml` sets
  `[build] rustc-wrapper = "sccache"` and `[env] CARGO_INCREMENTAL = "0"` (sccache does not cache
  under incremental compilation). Both are machine-local and never committed.
- Tests default to eight harness threads, and the 30-round Git regression uses at most four
  workers, avoiding file-descriptor exhaustion on terminals with a low open-file limit.
  Override the harness limit with `RUST_TEST_THREADS` or `cargo test -- --test-threads=N`.
- `src/delegate.rs`, `src/orchestrate.rs`, `src/bin/delegate_mcp.rs` — cross-provider orchestration:
  worker choice and worktrees, planner choice and tool attachment, the MCP server.
- `src/bin/orch_tune.rs` — scores logged prompts with `multi_part` to pick `ORCH_TRIGGER_P`.
- `mods/kael-orchestrate/` — Claude Code mod for orchestrate mode (trigger, brief, `/orchestrate`).
- `src/bin/route.rs` — routing-only dry run over a prompt file (Jev only, no Claude calls);
  `ROUTE_MODE=code ROUTE_SIGNALS=1` also records every Jev judgment per prompt for
  replaying policies offline.

## Notes

- Keys stay in env / server-side.
- Set `CLAUDE_BIN` if `claude` isn't on your PATH.
- Thresholds aren't permanent; they drift with your inputs — recalibrate periodically.
