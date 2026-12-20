# Kael

**A terminal coding agent that picks the right AI for every turn.**

Kael sits in front of the coding CLIs you already pay for (Claude Code, Codex, Antigravity/Gemini,
Grok, DeepSeek). For each request it chooses the best one that is ready, and when a provider hits
its limit it carries on with the next. No API key of its own is needed.

![Kael orchestration demo](docs/images/kael-orchestration.gif)

## Why Kael

- **Use the subscriptions you have.** No new bill: Kael drives your installed, signed-in CLIs.
- **The right model for the job.** A lookup goes to a cheap, fast model; a hard bug or a review
  goes to the strongest one.
- **No stopping at a limit.** When a plan runs out, the turn fails over to the next provider.
- **Private by default.** No telemetry, and without a key all routing is decided on your machine.
- **Run several at once.** In orchestrate mode, a planner hands work to background workers you can
  watch and steer.

## How a turn is routed

1. You type a request.
2. Kael judges it: task type, difficulty and whether it is security work.
3. It picks the best provider that is installed, signed in and under its limit, and shows which
   one and why.
4. That provider's CLI does the turn. If it hits a limit, Kael moves to the next.

You can pin a model any time with `/model`. Details are in the [guide](docs/guide.md).

### Try orchestration

Orchestrate mode splits a big task into separate pieces and gives each to a background worker.
Turn it on for the session with `/orchestrate on`, then ask for work that has clearly separate
parts. For example:

```text
Add a `--json` flag to the CLI: update the argument parser, make the report printer emit JSON,
write tests for both outputs, and document the flag in the README.
```

Kael shows the decision on the route line, for example
`→ route orchestration ●●●●●●●│●●● 0.78 ≥ 0.60`: the score is above the line, so a planner splits the
task and workers run in parallel. When the turn ends, a `✓ TEAM DONE` table lists each part, who
did it and how long it took. `/why` shows the score for any turn, and `Esc` while workers run
opens the stop menu.

A single focused request ("fix this failing test", "explain this function") is never split; it
routes to one model as usual. Prompts that read like a sequence of steps, each depending on the
last, are not split either.

Also included: **`kael-claude`**, a gateway that routes inside stock Claude Code, switching
between Haiku, Sonnet and Opus per turn.

## Install

**Kael** (also installs `kael-claude`), on Linux or macOS:

```bash
curl -fsSL https://raw.githubusercontent.com/putraridho/jev-switch/main/scripts/install-release.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/putraridho/jev-switch/main/scripts/install-release.ps1 | iex
```

No Rust needed. Each script downloads the newest release, checks its SHA-256 and installs the
native package or app for your system, asking for `sudo` when the package needs it. Add
`--portable` (`curl … | sh -s -- --portable`) for a per-user copy in `~/.local/bin` without
root, or `--uninstall` to remove it. To build from a clone, run `./scripts/install.sh`. More in the [guide](docs/guide.md#install).

Kael used to be called jev-code. The old commands (`jev-code`, `jev-claude` and the rest) still
work, and your settings, key and sessions carry over on the first start. Installing the Kael
package replaces the jev-code one.

You also need at least one provider CLI installed and signed in: Claude Code, Codex, Antigravity (Gemini), Grok, or DeepSeek.

## Quick start

```bash
cd your-project
kael
```

Type a request and press Enter. Press `/` for the command list and `Shift-Tab` to switch
permission modes. `kael doctor` checks your setup and says what to run for each gap; `/update`
installs a newer version when one is out. To route inside Claude Code instead, run `kael-claude`.

No key is needed. A Jev key is optional: the first start asks for one once, and `kael key`
adds, checks or changes it any time (`kael key status` and `kael key remove` too). It adds
per-turn judgment of task type and difficulty, at the cost of one extra call per turn (see below).

## Data flow & privacy

Each turn's prompt and context go to whichever provider CLI the turn is routed to — that is the
model actually doing the work, on a subscription you already have. `kael` routes across every
provider CLI that is installed and ready (Claude Code, Codex, Antigravity, Grok and DeepSeek;
security work never goes to DeepSeek or Grok).

**No key, no classifier calls.** With neither `JEV_API_KEY` nor `TYPESAFE_API_KEY` set, nothing
goes to a routing service. Instead, local keyword rules judge each request on your machine: a
lookup or explanation goes to the cheapest model that is good enough (usually Codex), a clear
change to the everyday model, a long failure report or a review to the top model, and a short
follow-up stays where it is; a warm session can keep a turn where it is. Strong security keywords, a nearly used-up plan (any provider's), failover,
cooldowns and your `/model` pin apply as always. With a key, Jev judges each turn instead, more
precisely.

**With a key, one extra call per turn.** Kael asks the Jev judgment service at
`api.typesafe.ai` to classify the turn (task type, difficulty, security). `kael` and
`kael-claude` send the prompt and a short recent context with detected secrets (API keys, tokens,
`KEY=value` settings, private keys) masked first.

Other network calls Kael makes on its own:

| Call | When | Turn it off |
|---|---|---|
| Key check (`api.typesafe.ai`) | only when you add a key with `kael key`: one test request with a fixed question, no prompt or file | skip `kael key` and put the key in the file yourself |
| Update check (GitHub release lookup, or `git fetch` for a source checkout) | at most once a day, at startup | `KAEL_UPDATE_CHECK=off` |
| DeepSeek balance (`api.deepseek.com`) | only if `DEEPSEEK_API_KEY` is set | remove the key |
| Skill registry (`skills.sh`, GitHub) | only when you browse `/skill` | `KAEL_SKILLS_REGISTRY=off` |
| Anthropic API, via the local gateway | `kael-claude` only: it relays Claude Code's own requests and login | — |

There is no telemetry or analytics. Kael does not copy, store or send your provider logins.
To know what it can route to, it reads `~/.codex/auth.json` (sign-in type and plan), checks that
the other CLIs' login files exist, and reads the CLIs' MCP config files to list your MCP servers.
Details are in the [guide](docs/guide.md) and the [security policy](SECURITY.md).

## Architecture

Kael has three parts, named after the orbs:

- **Quas**, the router, decides which model takes each turn.
- **Wex** is the workers: the provider CLIs that do the work, one turn each, or several at once
  in orchestrate mode.
- **Exort** is the bridges to other apps: `kael-claude` for Claude Code, `kael-acp` for editors
  and `kael-delegate-mcp` for any agent that speaks MCP.

## Documentation

- [Guide](docs/guide.md) — commands, configuration, providers and how routing works
- [Configuration](docs/configuration.md) — every setting, grouped by what it changes
- [Changelog](CHANGELOG.md)
- [Contributing](CONTRIBUTING.md)
- [Security](SECURITY.md)

## License

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
