<img src="assets/icon/kael-icon.svg" width="72" height="72" alt="Kael icon: a K drawn on a 3×3 grid of dots">

# Kael

[![releaseszn](https://releaseszn.com/badge/kael.svg)](https://releaseszn.com/p/kael?ref=badge)

**Your AI coding plan hit its limit mid-task? Kael moves the turn to another one and keeps going.**

One terminal in front of the coding CLIs you already pay for (Claude Code, Codex, Gemini, Grok, DeepSeek) and OpenCode's Go plan. It sends each turn to the model that suits it, switches provider when a plan runs out, and splits big jobs across parallel workers. No new accounts, no extra API bill.

![Claude hits its usage limit and the turn continues on Codex](docs/images/kael-failover.gif)

<sub>The limit is simulated for this recording; the hand-over is real: Kael carries on with everything the first model had read.</sub>

![One request split across four workers by a planner](docs/images/kael-orchestration.gif)

## Install

Requires at least one signed-in provider CLI (Claude Code, Codex, Antigravity/Gemini, Grok, or DeepSeek) or OpenCode's Go plan. No Rust toolchain required:

- **Claude Code**: [install guide](https://code.claude.com/docs/en/quickstart) (requires a paid Claude plan or API key)
- **Codex**: `npm i -g @openai/codex` ([install guide](https://developers.openai.com/codex/cli))
- **Antigravity (Gemini)**: `curl -fsSL https://antigravity.google/cli/install.sh | bash` ([Antigravity](https://antigravity.google))
- **Grok**: `grok` CLI ([xAI docs](https://docs.x.ai/docs/overview)) or `XAI_API_KEY` (requires SuperGrok, X Premium+, or pay-per-token API key)
- **DeepSeek**: `npm i -g @deepseek-ai/dsh` ([DeepSeek](https://platform.deepseek.com), pay-per-token `DEEPSEEK_API_KEY`)
- **OpenCode Go**: the `claude` CLI (no Claude login needed) and `OPENCODE_API_KEY` ([OpenCode's Go plan](https://opencode.ai/docs/go/), a flat price a month)

**Linux / macOS:**

```bash
curl -fsSL https://raw.githubusercontent.com/putraridho/kael/main/scripts/install-release.sh | sh
```

**Windows (PowerShell):**

```powershell
irm https://raw.githubusercontent.com/putraridho/kael/main/scripts/install-release.ps1 | iex
```

Pass `--portable` for a per-user install in `~/.local/bin`, or `--uninstall` to remove it. See the [install guide](docs/guide.md#install) for building from source.

## Quick start

```bash
cd your-project
kael
```

- Run **`kael doctor`** to verify your provider CLIs.
- Use **`/agents`** to see the workers that big tasks are split across, answer them, and switch them on or off.
- Use **`/plugins`** to see, add, update and turn off the plugins of Claude Code, Codex, Antigravity and Grok in one place, and run their skills with any of them ([how](docs/plugins.md)).
- Use **`/model`** to pin a model, or **`kael-claude`** to route inside stock Claude Code (Haiku / Sonnet / Opus).

## New to the terminal?

You don't need to be a developer. Kael works in any folder, including one of notes, documents or data.

1. **Get one AI account signed in.** Install one of the provider apps above and sign in. Claude Code needs a paid Claude plan; Codex works with a ChatGPT account (including free); Grok needs SuperGrok, X Premium+, or an xAI API key; DeepSeek uses a pay-per-token API key; OpenCode's Go plan uses an API key too. `kael doctor` shows what is missing and the exact step to fix it.
2. **Open a terminal in your folder** and type `kael`.
3. **Ask in plain words**, for example "summarize the files in this folder" or "rename these files by date".

Kael can still use a second account if the first hits its limit. Type `/help` inside Kael to see what you can do. In a folder without git, `/undo` is unavailable, and Codex and Gemini are skipped.

## Why Kael

- **Never stuck on a limit.** When a plan runs out, the same turn continues on the next provider, with what the first one already read. You keep one conversation.
- **The right model for each turn.** A quick lookup goes to a fast model; a hard bug or a review goes to your strongest. Kael reads your plan meters, so it spends what you have left.
- **Big jobs in parallel.** A planner hands independent pieces to workers, each in its own git worktree, then reviews and merges their work. Risky work can be grilled by another worker before it merges.
- **Your subscriptions, not a new bill.** It drives the CLIs you have signed in. Nothing to resell, nothing to top up.
- **Private by default.** Zero telemetry. Routing runs on your machine unless you add an optional `kael key` (secrets are masked first). See [Security](SECURITY.md).

## Docs & License

[Guide](docs/guide.md) · [Plugins](docs/plugins.md) · [Configuration](docs/configuration.md) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
