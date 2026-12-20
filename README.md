# Kael

**Route every coding-agent turn to the right model across your existing subscriptions—with automatic failover, multi-agent orchestration, and zero extra API keys.**

Developers pay for multiple AI coding CLIs (Claude Code, Codex, Antigravity/Gemini, Grok, DeepSeek), burn frontier quota on simple lookups, and get blocked when a provider hits its rate limit. Kael sits in front of the CLIs you already pay for, picks the best model for each turn, and fails over automatically when a plan runs out.

![Kael orchestration demo](docs/images/kael-orchestration.gif)

## Why Kael

- **Use the subscriptions you already pay for.** No new API bill—Kael drives your installed, signed-in provider CLIs.
- **Right model, every turn.** Simple lookups route to fast, cheap models; hard bugs and reviews go to your strongest model.
- **Zero rate-limit dead ends.** When a provider hits its limit, Kael fails over seamlessly to the next available one.
- **Parallel orchestration.** Split multi-part tasks across background workers in isolated git worktrees, with live progress and steering.
- **Private by default.** Zero telemetry; without an optional key, all routing decisions happen locally on your machine.

## Products

- **`kael`** — Terminal coding agent routing across **Claude Code, Codex, Antigravity (Gemini), Grok, and DeepSeek**, with failover and orchestration.
- **`kael-claude`** — Local gateway for stock **Claude Code** that routes each turn between Haiku, Sonnet, and Opus.
- **Bridges** — **`kael-acp`** for editors and **`kael-delegate-mcp`** for any MCP-compatible agent.

## How a turn is routed

1. You enter a prompt.
2. Kael classifies it (task type, difficulty, security sensitivity).
3. It selects the best provider that is installed, signed in, and under its quota—and shows which one and why.
4. That provider's CLI executes the turn. If it hits a limit, Kael automatically fails over to the next provider.

Pin a model at any time with `/model`. Full details in the [guide](docs/guide.md).

### Parallel orchestration

Turn on orchestrate mode with `/orchestrate on`, then ask for work with clearly independent parts:

```text
Add a `--json` flag to the CLI: update the argument parser, make the report printer emit JSON,
write tests for both outputs, and document the flag in the README.
```

Kael displays the routing score on the route line—e.g. `→ route orchestration ●●●●●●●│●●● 0.78 ≥ 0.60`. Above the threshold, a planner splits the work and runs workers in parallel; when done, a `✓ TEAM DONE` table summarizes each part, owner, and duration. Use `/why` to inspect any turn's score, and `Esc` while workers run to open the stop menu.

Focused requests ("fix this failing test", "explain this function") and strictly sequential steps are never split—they route to a single model as usual.

## Install

Requires at least one provider CLI installed and signed in: Claude Code, Codex, Antigravity (Gemini), Grok, or DeepSeek. No Rust toolchain required.

**Linux / macOS:**

```bash
curl -fsSL https://raw.githubusercontent.com/putraridho/kael/main/scripts/install-release.sh | sh
```

**Windows (PowerShell):**

```powershell
irm https://raw.githubusercontent.com/putraridho/kael/main/scripts/install-release.ps1 | iex
```

Each script downloads the latest release, verifies its SHA-256 checksum, and installs the native package (including `kael-claude`). Pass `--portable` (`curl … | sh -s -- --portable`) for a per-user install in `~/.local/bin` without root, or `--uninstall` to remove it. To build from source, run `./scripts/install.sh`. More in the [install guide](docs/guide.md#install).

> **Upgrading from `jev-code`?** The old commands (`jev-code`, `jev-claude`, etc.) still work, and your settings, key, and sessions migrate automatically on first start.

## Quick start

```bash
cd your-project
kael
```

- Type a request and press **Enter**.
- Press **`/`** for commands and **`Shift-Tab`** to switch permission modes.
- Run **`kael doctor`** to check your provider CLIs and setup.
- Run **`/update`** inside Kael to install new releases.
- Run **`kael-claude`** to route inside stock Claude Code instead.

No key is needed. An optional Jev key (`kael key`) adds model-based per-turn classification of task type and difficulty (see [Data flow & privacy](#data-flow--privacy)).

## Data flow & privacy

Each turn's prompt and context go directly to the provider CLI that executes it, using your existing subscription. Security-sensitive work never routes to DeepSeek or Grok.

- **Local routing by default (no key):** With neither `JEV_API_KEY` nor `TYPESAFE_API_KEY` set, nothing goes to a routing service. Local keyword rules classify each turn on your machine while still respecting security rules, plan usage, failover, cooldowns, and `/model` pins.
- **Optional classifier (`kael key`):** When set, Kael sends the prompt and short recent context—with detected secrets (API keys, tokens, `KEY=value` pairs, private keys) masked first—to `api.typesafe.ai` for finer-grained classification.
- **Zero telemetry:** Kael collects no analytics and never copies, stores, or transmits your provider logins. It only checks local CLI auth and MCP config files (e.g. `~/.codex/auth.json`) to detect available providers and MCP servers.

| Network call | When it runs | How to disable |
|---|---|---|
| Key check (`api.typesafe.ai`) | Only when adding a key with `kael key` (fixed test question, no prompt/files) | Skip `kael key` |
| Update check (GitHub / `git fetch`) | At most once per day at startup | `KAEL_UPDATE_CHECK=off` |
| DeepSeek balance (`api.deepseek.com`) | Only if `DEEPSEEK_API_KEY` is set | Unset `DEEPSEEK_API_KEY` |
| Skill registry (`skills.sh`, GitHub) | Only when browsing `/skill` | `KAEL_SKILLS_REGISTRY=off` |
| Anthropic API (local gateway) | `kael-claude` only (relays Claude Code's own requests) | — |

See the [guide](docs/guide.md) and [security policy](SECURITY.md) for details.

## Architecture

Kael has three parts, named after the orbs:

- **Quas** (Router) — Classifies each turn and selects the best available provider and tier.
- **Wex** (Workers) — The provider CLIs executing the work, one turn at a time or in parallel in orchestrate mode.
- **Exort** (Bridges) — Integrations for other apps: `kael-claude` for Claude Code, `kael-acp` for editors, and `kael-delegate-mcp` for MCP clients.

## Documentation

- [Guide](docs/guide.md) — commands, configuration, providers, and how routing works
- [Configuration](docs/configuration.md) — every setting, grouped by what it changes
- [Changelog](CHANGELOG.md)
- [Contributing](CONTRIBUTING.md)
- [Security](SECURITY.md)

## License

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
