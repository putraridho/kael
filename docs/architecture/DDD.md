# kael: architecture (DDD)

Kael is split into one crate per bounded context, each crate layered the same way, with the
context map, the layer rule and domain purity enforced by tests and lints. This is a
reference, not a plan; `git log` and the per-crate `README.md` files hold the history.

## 1. Ubiquitous language

One word, one meaning, everywhere: in type names, file names, log fields and screens.

| Term             | Meaning                                                                                    |
| ---------------- | ------------------------------------------------------------------------------------------ |
| **Turn**         | One user prompt handled end to end: judge, route, catch up, run, fail over, record.        |
| **Attempt**      | One try of a turn on one model. A turn has up to `MAX_ATTEMPTS` (6).                       |
| **Provider**     | A vendor account the user can use: Claude, DeepSeek, Codex, Gemini, Grok. Closed set.      |
| **Backend**      | The adapter that runs one attempt on one provider's CLI and turns its output into Events.  |
| **Model**        | One model of one provider, identified by a `ModelId`.                                      |
| **ModelSpec**    | Catalog entry for a model: provider, id, tier, billing, context size, task limits.         |
| **Tier**         | Capability class of a model: Light, Standard, Strong, Top.                                 |
| **LegacyTier**   | The older Haiku/Sonnet/Opus (plus Fable) ladder used by the gateway and routing-off mode.  |
| **TaskType**     | What kind of work a turn is (security, hard_debug, review, feature, ...). Jev decides it.  |
| **Judgment**     | Jev's typed answer about one turn: task type, confidence, probabilities.                   |
| **Signals**      | The numbers of a Judgment, as routing reads them and as the log records them.              |
| **Question**     | One typed thing asked of Jev: a Choice (pick one option) or a Noul (a probability).        |
| **Chain**        | The ordered list of models that may answer a TaskType, before availability is applied.     |
| **Overrides**    | The user's replacement chains (`JEV_CHAINS`).                                              |
| **Availability** | What a startup probe learned about a provider: Ready, NotInstalled, NotLoggedIn, Unknown.  |
| **Cooldown**     | A provider is skipped until its usage limit resets. Persisted, shared between processes.   |
| **Block**        | A provider is skipped for this session for a reason that is not a limit.                   |
| **Usable**       | The set of models that can be used right now: available, not cooling, not blocked.         |
| **Pin**          | The user's override of routing: auto, a provider, or one model.                            |
| **RouteDecision**| The one model chosen for an attempt, with the reason in plain words.                       |
| **NoRoute**      | No usable model may answer this turn, and why.                                             |
| **Hold / Switch gate** | Keep the current model unless Jev is confident a switch is needed.                   |
| **Failover**     | An attempt failed in a way another model can cover, so the turn moves on.                  |
| **Event**        | One thing a Backend saw in the CLI's stream: tool call, text, finished, failed, usage.     |
| **ToolCall**     | A tool the model ran: name and argument.                                                   |
| **Session**      | The dialogue of one `kael` run: its turn records and each provider's own session id.       |
| **TurnRecord**   | What one finished turn left behind: prompt, reply, who answered, tool calls.               |
| **Handoff**      | Sending a turn to a provider that missed earlier turns.                                    |
| **CatchUp**      | The plain-text block that brings that provider up to date. Built without any model call.   |
| **Approval**     | Asking the person whether a tool call may run, and the rule that answers for them.         |
| **Snapshot**     | The working tree at one instant (a git tree object plus an untracked-file manifest).       |
| **ChangeSet**    | What one turn changed: files, counts, and the two Snapshots.                               |
| **Undo**         | Putting the working tree back to the Snapshot before the turn.                             |
| **Orchestration**| A Planner model splits a task and hands pieces to cheaper Workers.                         |
| **Delegation**   | One piece of work handed to a Worker: brief, files, read-only flag.                        |
| **Worktree**     | A git worktree created for one Worker.                                                     |
| **UsageRecord**  | One gateway request: tokens, latency, status, tools.                                       |

## 2. Bounded contexts and dependency direction

Every context is a crate under `crates/<group>/<context>/`, package `kael-<context>`, library
`kael_<context>`. The four crate groups are codebase-only architecture terms (never exposed in
user-facing UI or end-user docs) enforced by `tests/architecture.rs`:

- **`crates/quas/` (Quas — router):** `catalog`, `judgment`, `providers`, `routing`
- **`crates/wex/` (Wex — workers):** `backend`, `orchestration`
- **`crates/exort/` (Exort — bridges):** `acp`, `embed`, `gateway`
- **`crates/common/` (shared across the three, plus `turn`):** `approval`, `changes`, `chat`, `checks`, `doctor`, `session`, `shared`, `testkit`, `tui`, `turn`

The exception is the `cli` context: the root package `kael`, a facade
(`pub use kael_<context> as <context>;`) plus the binaries, which are the composition roots.
Lower levels are upstream; a crate depends only on crates below it, and
only on the ones in its row of the table. The table is each crate's `[dependencies]` list, so
Cargo refuses a cycle; `tests/architecture.rs` checks the manifests against it.

```text
level 0   shared   checks
level 1   catalog  approval  changes
level 2   judgment  backend
level 3   routing  providers  session
level 4   orchestration  doctor  chat
level 5   turn  gateway
level 6   tui
level 7   embed (facade)  acp
level 8   cli (the root package `kael`: facade + binaries)

testkit sits beside shared and is a dev-dependency only.
```

| Crate          | Upstream (allowed imports)                                                           | Role                                                                     |
| -------------- | ------------------------------------------------------------------------------------- | ------------------------------------------------------------------------ |
| `checks`       | none                                                                                  | Leaf: project checks shipped with kael-code; also built by `xtask`       |
| `catalog`      | `shared`                                                                              | Which models exist and which may answer a kind of task                   |
| `judgment`     | `catalog`, `shared`                                                                   | Asking Jev typed questions; Jev is behind the `JudgmentService` port     |
| `backend`      | `approval`, `shared`                                                                  | Running one attempt on one provider's CLI; one ACL per CLI               |
| `routing`      | `judgment`, `catalog`, `shared`                                                       | Choosing the one model for an attempt                                    |
| `providers`    | `backend`, `catalog`, `shared`                                                        | Knowing which providers are usable right now                             |
| `approval`     | `shared`                                                                              | Deciding whether a tool call may run; ACL to Claude Code's settings file |
| `changes`      | `shared`                                                                              | What a turn changed in the working tree; ACL to git                      |
| `session`      | `backend`, `shared`                                                                   | Remembering the dialogue across providers                                |
| `orchestration`| `backend`, `providers`, `catalog`, `checks`, `judgment`, `shared`                     | Planner/worker split; ACL to git worktrees                               |
| `doctor`       | `providers`, `judgment`, `shared`                                                     | Telling the user what is not set up                                      |
| `chat`         | `judgment`, `catalog`, `shared`                                                       | The plain question-and-answer router (`kael-chat`)                       |
| `turn`         | every crate of levels 0-4 except `doctor` and `chat`                                  | The core use case: one turn from prompt to report                        |
| `gateway`      | `orchestration`, `routing`, `judgment`, `catalog`, `shared`                           | ACL to the Anthropic HTTP API (the Claude Code proxy)                    |
| `tui`          | most crates of levels 0-5                                                             | The terminal front end; interface only, no `domain/`                     |
| `embed`        | `turn`, `providers`, `backend`, `approval`, `routing`, `changes`, `session`, `shared` | Facade for Flashboard: re-exports only                                   |
| `acp`          | `embed`                                                                               | ACP adapter over the facade                                              |
| `cli`          | `tui`, `gateway`, `orchestration`, `backend`, `chat`, `acp`, `shared`                 | The root package `kael`: facade and the binaries                         |

A test that needs a downstream context lives in that downstream crate.

## 3. Layers inside a context

Every context has the same four folders; a folder is absent when it would be empty. Nothing
is nested deeper than `crates/<group>/<context>/src/<layer>/<group>/<file>.rs`. Four crates are not
layered: `tui` is one delivery layer, `testkit` is test code, `embed` holds re-exports only,
`cli` holds the facade and the binaries.

| Layer          | Folder            | Holds                                                                       | May do                                                     |
| -------------- | ----------------- | ----------------------------------------------------------------------------- | ------------------------------------------------------------ |
| Domain         | `domain/`         | Entities, value objects, rules, domain services.                              | Pure computation. Time and randomness arrive as arguments.   |
| Application    | `application/`    | Use cases, and `ports.rs` with the traits those use cases need from outside.  | Call the domain, call ports, be `async`.                     |
| Infrastructure | `infrastructure/` | Adapters implementing ports: CLIs, HTTP, files, git, the clock. Wire formats. | Any IO.                                                      |
| Interface      | `interface/`      | Delivery: HTTP handlers, the MCP server, one-shot command output.             | Parse input, call a use case, format output.                 |

### Purity rules

Inside a crate, dependencies point inward only: `interface` and `infrastructure` may use
`application` and `domain`; `application` uses `domain` and its ports; `domain` imports
nothing from the other three.

| Layer            | Allowed                                                                       | Forbidden                                                                                          |
| ---------------- | ------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| `domain`         | `std` minus the exclusions on the right                                         | Enforced by `tests/architecture.rs`: `std::fs`, `std::process`, `std::env`, `std::net`, disk-querying `Path` methods (`.canonicalize()`, `.is_dir()`, `.is_file()`, `.exists()`, `.symlink_metadata()`, `.read_dir()`, `.metadata()`), `serde`, `serde_json`, `tokio`. By convention: `std::io` (except `io::Error` as a field type), `SystemTime::now`, `Instant::now`, `reqwest`, `axum`, `rustyline`, `libc`, `anyhow` |
| `application`    | same `std` exclusions (`Instant::now` allowed for timeouts), `tokio::sync/time/task/spawn/select!` | By convention: `tokio::process/fs/net`, `reqwest`, `axum`, `rustyline`, `libc`, `serde`, `serde_json`, `anyhow` |
| `infrastructure` | everything the crate's `Cargo.toml` lists                                       | By convention: `anyhow`                                                                            |
| `interface`      | `axum` (gateway), `rustyline` (tui), `serde`/`serde_json` for DTOs              | By convention: `reqwest`, `libc`, `anyhow`                                                         |
| `cli` binaries   | `anyhow` allowed here only                                                      | By convention: business logic                                                                      |

Cross-context rules:

- **Front door.** Another context is imported only as `kael_<context>::Name`.
- **Layer-preserving.** A `domain` file imports only names that originate in the other
  crate's `domain`; `application` never names another context's adapter; infrastructure and
  interface may use any exported name.
- **Serde is banned in `domain` on purpose:** a file or log format must not change because a
  domain field was renamed. Formats are DTO structs in `infrastructure` with `From`
  conversions; golden tests pin their bytes.
- **Secrets and `std::env`.** Secrets are redacted via `kael_shared::domain::secrets` before
  logging or leaving the process; `std::env` is forbidden in `domain/` and centralised for
  runtime config lookups in `kael_shared::infrastructure::env_file`.
- A crate's `lib.rs` re-exports its public surface (`pub use ...`) while internal items stay
  `pub(crate)` or private.

## 4. Automated enforcement

One gate, `scripts/check.sh`, runs on every commit locally and in CI: clippy with `-D
warnings`, the full test suite (including the architecture test), the PTY suite, and the
xtask checks. The architecture-specific pieces:

- **`tests/architecture.rs`** (`cargo test --test architecture`): a scanner over the source
  that checks context dependency edges (`EDGES`) in Rust source and `crates/*/*/Cargo.toml`,
  inward layer direction inside each crate (resolving front-door `lib.rs` re-exports),
  `domain/` purity (`serde`, `serde_json`, `tokio`, `std::{fs, env, process, net}`, and
  zero-argument disk `Path` methods), and agreement of `[package]` and `[workspace.package]`
  versions. It fails naming file, line and rule.
- **`cargo xtask arch-ratchet`**: the architecture baseline (`tests/architecture_baseline/`)
  may only shrink. A violation in the baseline passes; a new one fails; a fixed violation
  must be removed from the baseline in the same commit, so per-check totals can never go up.
- **`cargo xtask budget`**: size budgets — 400 production lines per file (excluding
  `#[cfg(test)]` items, skipping `*_tests.rs` and `tests/` directories) and 60 lines per
  non-test function. `scripts/check.sh` runs it in report mode across `src` and `crates/*/*/src`;
  `--fail` or `--max-offenders N` turns it into a hard gate.
