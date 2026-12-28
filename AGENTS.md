# AGENTS.md

Kael (Rust 2021, 1.83+) has two products: `kael`, a terminal coding agent routing turns across provider CLIs (claude, codex, gemini/agy, grok, deepseek) with failover and orchestration;
and `kael-claude` (`scripts/kael-claude`), Claude Code behind a local gateway switching Haiku/Sonnet/Opus per turn.

## Layout

- `crates/<group>/<context>/`: one crate per bounded context, grouped into four codebase-only folders (internal architecture terms only — never shown in UI or user docs):
  - `crates/quas/` (**Quas** — the router): `routing`, `judgment`, `catalog`, `providers`.
  - `crates/wex/` (**Wex** — the workers): `orchestration`, `backend`.
  - `crates/exort/` (**Exort** — the bridges): `acp`, `gateway`, `embed`.
  - `crates/common/` (shared across all three, plus `turn` which spans routing and workers): `shared`, `session`, `approval`, `tui`, `doctor`, `changes`, `checks`, `chat`, `turn`, and `testkit` (`kael-testkit`).
  Each bounded context has `src/{domain,application,infrastructure,interface}/` and `lib.rs`. Cross-crate test helpers use `#[cfg(any(test, feature = "testing"))]`.
- `src/bin/` & `src/lib.rs`: root facade (`kael`) and thin binaries (`code` = kael, `gateway` = kael-claude's gateway, `ask`, `chat`, `route`, `tune`, `orch_tune`, `delegate_mcp`).
- `tests/`: integration tests (`architecture.rs`, `perf_budget.rs`, `fixtures/`, `golden/`); most tests live inside crates.
- `scripts/`: `check.sh`, `cached-test.sh`, `install.sh`, `land.sh`, `prune-target.sh`, and release scripts.
- `xtask/`: standalone Rust tooling workspace (`cargo xtask <cmd>`: `gate-scope`, `pty`, `pty-fuzz`, `arch-ratchet`, `move-check`, `parity`, `budget`, etc.); no Python.
- `mods/kael-orchestrate`, `eval/`, `docs/` (`guide.md`, `architecture/DDD.md`, `release-checklist.md`).

## Architecture

SOLID/DRY and DDD rules (`docs/architecture/DDD.md`) are enforced in code by `tests/architecture.rs` (context map, layer rule, pure domain) and `cargo xtask arch-ratchet`. Keep `tests/architecture_baseline/` empty.
Core logic depends on traits/ports (`Worktrees`, `Checks`, `Records`, `Liveness`, `BackendFactory`) rather than concrete IO, and never imports downstream or circular contexts.

## Commands

```bash
scripts/check.sh                   # gate vs origin/main (JEV_CHECK_ALL=1 for all; uses ~/.cache/kael-heavy.lock)
scripts/cached-test.sh changed     # quick lib tests for files changed since HEAD (omit `changed` for full; `pty [name]` for PTY)
cargo test -p kael-<context> <module>:: # one module of one context crate
./scripts/install.sh               # build `local` profile and install to ~/.local/bin
scripts/land.sh                    # push branch, wait for GitHub CI, fast-forward main, prune target/
```

## Conventions

- Reach `main` only via PR on a fresh branch from `origin/main` (`fix/...`, `feat/...`, `docs/...`, `release/X.Y.Z`); fill in `.github/PULL_REQUEST_TEMPLATE.md` (What, Why, Scope, Tests, Checklist) and set PR metadata (assignee, labels, projects, milestone, and development).
- Review by size: a small PR gets one reviewer. A big PR gets several fresh reviewers at once from the first round, each on a different part; fix their findings together, then one more fresh reviewer accepts or rejects the whole PR.
- Add a human-readable bullet under `## Unreleased` in `CHANGELOG.md` for every user-visible change (`docs/changelog-guide.md`).
- CI lints and tests on Linux with `RUSTFLAGS=-D warnings`: fix every warning. macOS and Windows are built and linted only by the release workflow; for code only they compile, run `ci` by hand on the branch (Actions → ci → Run workflow).
- Untested bins in `Cargo.toml` set `test = false`; every crate sets `doctest = false`.
- Releases bump the version in both `[package]` and `[workspace.package]` in root `Cargo.toml` (plus `CHANGELOG.md` on its own PR; see `docs/release-checklist.md`).
- Keep terminal output free of escape bytes under pipes, `-p`, `--no-color`, and `NO_COLOR`; respect `KAEL_THEME` (`JEV_THEME`).
- Keep the transcript as the single canonical history across routed turns; `README.md` is newcomer-only (details in `docs/guide.md`).
- Use `kael-grep` first for shell code search, not `grep` or `rg` (gitignore-aware, binary-safe, token-capped, and pre-approved). When its output is capped, narrow the search (path, `-g`, `-m`, `-l`) or raise `--max-total` rather than switching tools.

## Gotchas

- `scripts/install.sh` kills any running `kael-gateway` so it restarts on the new binary.
- Git-backed tests need a configured git identity (`git config user.email/name`).
- Adding fields to `TurnRecord`, `TurnReport`, or `audit::Event::Turn` requires updating test struct literals; new audit fields need `#[serde(default)]` for old `audit.jsonl` lines.
- Runtime state (including `audit.jsonl` for `/bench`) lives in `~/.local/state/kael/`; real runs need `JEV_API_KEY` (tests use fakes).
- Grok CLI prefers `~/.grok/auth.json` over `XAI_API_KEY`. When both a key and login exist, Kael sets `GROK_HOME=~/.local/state/kael/grok-key-home` (symlinks to `~/.grok` except `auth.json*`, re-synced per turn in `crates/wex/backend/src/infrastructure/grok/grok_cli/key_home.rs`). A turn without a plugin of Claude's that waits for a yes has such a home too, `grok-plugin-homes/<mark>`, with a `config.toml` of its own (`plugin_home.rs`). Never write real/auth files there or edit `~/.grok`, except its `config.toml`: for an MCP server that the person adds, changes or deletes in `/mcp`, and for the name of a plugin that they delete in `/plugins` or that Kael takes out again after a failed add, which `grok plugin uninstall` leaves among `enabled`. What Grok itself saves in such a home where the person has no such entry, or an older file, goes to `~/.grok` later (`settle`), so that it isn't lost. An MCP server that is new in the copy of `config.toml` goes to the person's own (`saved.rs`), and nothing else of it: that is told.
