# AGENTS.md

Kael: a Rust workspace (edition 2021, Rust 1.83+) with two products. `kael` is a terminal coding agent that routes each turn across provider CLIs (claude, codex, gemini/agy, grok, deepseek) with failover and orchestration. `kael-claude` (`scripts/kael-claude`) is Claude Code behind a local gateway that switches Haiku/Sonnet/Opus per turn.

## Layout

- `crates/<context>/`: one library crate per bounded context (`kael-shared`, `kael-catalog`, `kael-approval`, `kael-changes`, `kael-checks`, `kael-judgment`, `kael-backend`, `kael-routing`, `kael-providers`, `kael-session`, `kael-orchestration`, `kael-doctor`, `kael-chat`, `kael-turn`, `kael-gateway`, `kael-tui`, `kael-calibration`), each with `src/{domain,application,infrastructure,interface}/` and its `lib.rs` as the front door. A crate depends only on the contexts upstream of it in the context map. `crates/testkit` (`kael-testkit`) holds shared test helpers (`fixture!`, `golden!`, scratch dirs, git repos) as a dev-dependency.
- Test helpers another crate's tests need are compiled under `#[cfg(any(test, feature = "testing"))]`; a crate's dev-dependencies turn on its upstream crates' `testing` feature.
- The root package `kael` (`src/lib.rs`) is a facade (`pub use kael_<context> as <context>;`) plus the binaries in `src/bin/`: thin entry points. `code` = kael, `gateway` = kael-claude's gateway, `ask`, `chat`, `route`, `tune`, `orch_tune`, `delegate_mcp`.
- `tests/`: integration tests (`architecture.rs`: the context map, the layer rule and domain purity; `perf_budget.rs`; `fixtures/`, `golden/`). Most tests are unit tests inside the crates.
- `scripts/`: `install.sh`, `cached-test.sh`, `check.sh`, `land.sh`, `prune-target.sh` and the release shell scripts.
- `xtask/`: the repository's own tooling in Rust, its own small Cargo workspace (not a root-workspace member), run as `cargo xtask <command>` (`cargo xtask help` lists them): `gate-scope`, `pty` (terminal UX suite), `pty-fuzz` (property-based TUI fuzzer), `drive`, `acp-test`, `budget`, `move-check`, `parity`, `comment-policy`, `feature-map`, `arch-ratchet`, `bench`, `baseline`, `orch-report`, `provider-eval`, `task-type-accuracy`. Each command's tests are unit tests in its module. The repository needs no Python.
- `mods/kael-orchestrate`: mod loaded by kael-claude. `eval/`: routing eval cases. `docs/`: guide, shortcuts, `architecture/DDD.md` (the architecture plan; the layout above follows it).

## Commands

```bash
scripts/check.sh                   # gate: outside CI, only what this branch changed since origin/main
                                   # (touched crates + dependents); JEV_CHECK_ALL=1 for every step
scripts/land.sh                    # push the branch, wait for GitHub CI, then fast-forward main (then prune target/)
scripts/prune-target.sh [--dry-run] # drop stale incremental data and old flag variants from target/ (it only grows); safe, cargo rebuilds
cargo xtask move-check [rev]       # verify a pure move commit
cargo xtask parity [rev]           # compare binaries against a revision
cargo xtask pty [name]             # the terminal UX suite (build `--bin code` first)
cargo build --all-targets
scripts/cached-test.sh changed     # quick check: lib tests for files changed since HEAD
scripts/cached-test.sh             # full cargo test (skipped if inputs unchanged since last pass)
scripts/cached-test.sh pty [name]  # PTY UX scenarios against the real binary, fake model CLI (4 in parallel, ~1 min;
                                   # `JEV_PTY_JOBS=n` sets the width; scenarios that passed on this binary are skipped, `JEV_PTY_FRESH=1` reruns)
cargo test -p kael-<context> <module>::  # one module of one context crate
./scripts/install.sh               # builds the `local` profile and installs to ~/.local/bin
cargo run --bin code               # run kael from source
```

- Use `changed` while iterating; run the full suite and `pty` only at the end.
- Land through a pull request merged on GitHub (see Conventions); the `main` ruleset requires a pull request and passing CI. A pull request's run skips whole areas the branch did not touch since its own base (`cargo xtask gate-scope --ci` with `JEV_SCOPE_BASE`: an engine change runs everything; docs run no build). A push to main, or to a base branch listed under `on.push` in `ci.yml`, runs every step, and only those pushes save caches. CI spreads `check.sh` over parallel jobs with `JEV_CHECK_STEPS` (engine-clippy, engine-tests, pty, scripts).
- One heavy build at a time: `check.sh` takes a machine-wide lock (`~/.cache/kael-heavy.lock`) and waits for another gate to finish. It uses `sccache` when installed; link with mold via `~/.cargo/config.toml` (CI uses `rui314/setup-mold`).
- CI (`.github/workflows/ci.yml`) builds and tests with `RUSTFLAGS=-D warnings` on Linux and macOS: fix every warning. There is no rustfmt/clippy config.
- Tests default to 8 threads (`.cargo/config.toml`); many tests create temp git repos, so keep concurrency bounded.
- `JEV_API_KEY` is needed for real runs (run `kael key`, or copy `.kael.env.example` to `~/.kael.env`); tests use fakes and need no accounts.

## Release

Before releasing, go through `docs/release-checklist.md`; both release workflows refuse a commit ci has not passed in full.

```bash
# 1. Cargo.toml version in [package] and [workspace.package] (Cargo.lock updates on build); 2. move CHANGELOG `## Unreleased` under `## X.Y.Z`
cargo build --all-targets && scripts/cached-test.sh
git commit -am "Release X.Y.Z"      # tags are optional; the last one is v1.4.0
```

## Code design: SOLID and DRY

All code must follow SOLID and DRY.

- **S, Single Responsibility:** a module, type or function has one reason to change. Example: `workercheck` runs tests; `delegate` decides what to do with the result.
- **O, Open/Closed:** add behaviour by adding code (a new trait impl, a new enum variant handled in one `match`) rather than by editing working code in many places.
- **L, Liskov Substitution:** every implementation of a trait keeps that trait's contract, including what the doc comment promises (for example, "on failure nothing changes"). A test fake must behave like the real implementation.
- **I, Interface Segregation:** keep traits small and focused. A caller should not depend on methods it does not use. Split a growing trait rather than adding unrelated methods to it.
- **D, Dependency Inversion:** core logic depends on traits, not on concrete IO. Git, processes, clocks, the network and disk come in through injected traits (`Worktrees`, `Checks`, `Records`, `Liveness`, `BackendFactory`), so tests can use fakes.
- **DRY, Don't Repeat Yourself:** each piece of knowledge lives in one place. Before writing a helper, look for an existing one and reuse or extend it. When the same logic, constant or string appears twice, extract it. Two things that only look alike but would change for different reasons may stay separate.

## Code design: DDD

All code must follow Domain-Driven Design. The architecture is in `docs/architecture/DDD.md`: a workspace with one crate per context. `tests/architecture.rs` enforces it with an empty baseline (`tests/architecture_baseline/`): T1 the context map, T2 the layer rule (domain and application never import infrastructure), T3 a pure domain (no `serde`, files, environment, processes, network or `Path` methods that ask the disk), and each crate's `Cargo.toml` dependencies follow the context map. Keep the baseline empty.

- **Ubiquitous language:** name types, functions and messages with the domain's words (worker, planner, brief, landing, cooldown, plan usage, turn), the same words the docs and the user use. Do not invent synonyms. Section 1.1 of the plan lists the terms.
- **Bounded contexts:** each area of the domain owns its model, for example catalog, judgment, routing, backend, providers, session, changes, approval, orchestration, turn, doctor and gateway (section 1.2). Code belongs to exactly one context, and a context imports only the contexts upstream of it in the context map (section 1.3), never downstream. No cycles.
- **Layers inside a context:**
  - **Domain:** entities, value objects and rules; pure computation, with time passed in as an argument.
  - **Application:** use cases, plus the ports (traits) they need from outside.
  - **Infrastructure:** adapters that implement the ports, such as CLIs, HTTP, git, files and the clock.
  - **Interface:** delivery, such as the TUI, the MCP server and command output.
  - Dependencies point inward only: domain imports none of the others.
- **Entities and value objects:** an entity has an identity that lasts (a `Worker` with its id). A value object is defined only by its value and is immutable (`ProviderId`, `Tier`, `Landing`). Model states and choices as enums and newtypes, not strings or loose `Value`s.
- **Aggregates:** one root guards its invariants, and others change the aggregate only through the root (for example, the worker registry decides what may be merged).
- **Anti-corruption layers:** external systems (each provider CLI, Jev's API, git, Claude Code's settings) are wrapped by an adapter that turns their formats into domain types. Their wire formats never leak into the domain.
- **Domain services:** a rule that belongs to no single entity is a plain function or service in its context (`pick_worker`, `plan_mode_enforced`), not a method forced onto a type.

## Conventions

- Every change reaches `main` through a pull request, one topic per pull request, on its own branch cut from `origin/main` (never from an unrelated feature branch such as `feat/turnout`, and never a direct push). Fill in `.github/PULL_REQUEST_TEMPLATE.md` (What, Why, Scope, Tests, Checklist) with what the change does and why, how it was verified, and what it leaves out; an empty body is not a pull request. Name the branch for its topic (`fix/...`, `feat/...`, `docs/...`, `release/X.Y.Z`). A release is its own pull request: the version bump and the `CHANGELOG.md` section only, plus nothing that belongs to another topic.
- Add a bullet under `## Unreleased` in `CHANGELOG.md` for every user-visible change, written for humans (no review-round labels). Format and release steps: `docs/changelog-guide.md`.
- Bins in `Cargo.toml` with no tests set `test = false`; keep it that way to avoid empty harnesses. No doc-tests (every crate sets `doctest = false`).
- The version lives in two places in the root `Cargo.toml`, `[package]` and `[workspace.package]`; a release bumps both (a test checks they agree).
- README is newcomer-only; put details in `docs/guide.md`.
- Terminal output must stay clean under pipes, `-p`, `--no-color` and `NO_COLOR` (no escape bytes), and respect `KAEL_THEME` (or the older `JEV_THEME`).
- Treat the transcript as the single canonical history sent to whichever provider a turn routes to.

## Gotchas

- `scripts/install.sh` kills a running `kael-gateway` (or an older `kael-gateway`) so it restarts on the new binary.
- Git-backed tests need a git identity (`git config user.email/name`).
- Turn records (`TurnRecord`, `TurnReport`, `audit::Event::Turn`) are built as struct literals in many tests; adding a field means fixing each. New audit fields need `#[serde(default)]` so old `audit.jsonl` lines still read.
- Runtime state, including the audit log, is in `~/.local/state/kael/` (`audit.jsonl`: per-turn model, time and tokens; `/bench` reads it).
- The Grok CLI prefers a saved `grok login` (`~/.grok/auth.json`) over `XAI_API_KEY`, and a harness cannot change that (`GROK_CONFIG` refuses auth settings). With a key set and a login present, Kael runs Grok with `GROK_HOME=~/.local/state/kael/grok-key-home`: a folder of symlinks to every `~/.grok` entry except `auth.json*`, re-synced before each turn (`crates/backend/src/infrastructure/grok/grok_cli/key_home.rs`). Never write a login or real files into that folder, and never edit the user's `~/.grok` to force the key.
- `NEXT.md` is a stale handoff note, not a spec; `.claude/` is gitignored.
