# Kael

**Route every coding-agent turn to the right model across your existing subscriptions—with automatic failover, parallel orchestration, and zero extra API keys.**

![Kael orchestration demo](docs/images/kael-orchestration.gif)

## Install

Requires at least one signed-in provider CLI (Claude Code, Codex, Antigravity/Gemini, Grok, or DeepSeek). No Rust toolchain required.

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
- Use **`/orchestrate on`** to split multi-part tasks across parallel workers in isolated git worktrees.
- Use **`/model`** to pin a model, or **`kael-claude`** to route inside stock Claude Code (Haiku / Sonnet / Opus).

## Why Kael

- **Use existing subscriptions.** Drives your installed, signed-in CLIs—no new API bill.
- **Right model, every turn.** Simple lookups go to fast models; hard bugs and reviews go to your strongest model.
- **Zero rate-limit dead ends.** Automatically fails over to the next available provider when a plan hits its limit.
- **Private by default.** Zero telemetry. All routing runs locally on your machine unless you add an optional `kael key` (with secrets masked first). See [Security](SECURITY.md).

## Docs & License

[Guide](docs/guide.md) · [Configuration](docs/configuration.md) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
