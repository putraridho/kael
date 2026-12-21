# Next actions

> **Current plan: section 0 (2026-12-08), brought up to date on 2026-12-18 at jev-code
> 1.58.1.** Flashboard was removed in 1.53.1; Turnout, a new desktop app, takes its place. Start with 0.0, which records what shipped since the plan and what is still open.
> Section 0 supersedes the 2026-11-17 handoff in sections 1–3, which are kept for history
> (their Flashboard plans no longer apply).

## Orchestration items deferred (2026-12-15, requires a persistent local daemon)

`jev-code` is currently a turn-at-a-time runner where `delegate_mcp` is a stdio child process
spawned for a single planner turn and torn down when that turn ends. The items below are
deferred until `jev-code` and `turnout` share a long-lived local session daemon (`jev-daemon`):

- **Non-blocking cross-turn background workers with auto-wake:** keep chatting with the parent
  thread across turns while workers continue running, and automatically wake the parent thread
  when a worker finishes. (Within a single turn, `wait(any: true)` provides incremental
  collection today.)
- **Live cross-repo thread orchestration:** let an agent in repo A spawn, link, search, and
  message live threads running in repo B (with copyable Thread IDs and peer-to-peer thread
  messaging).
- **External MCP control plane:** expose the thread orchestrator over an always-on MCP server
  so external tools or bots (e.g. iMessage, Slack, CLI scripts) can create and steer threads
  headlessly.
- **Persistent Turnout Lineage streams:** wire Turnout's `WorkersPanelSpec` and `details`
  sidebar to live multi-thread daemon streams across turns and repos rather than single-turn
  worker records on disk.

## 0. Current plan (2026-12-08): prove routing value, then choose the surface

### 0.0 Where things stand (2026-12-18, jev-code 1.58.1)

**Decision recorded:** on 2026-12-18 the user chose to build steerable background workers in
`jev-code` ahead of the 30-day gate, because background workers should be fully usable: seen,
steered and kept running. That work shipped:

- **1.55.0:** Jev 1.16 as the default classifier, cleaner one-shot answers, Codex mid-turn
  messages.
- **1.56.0:** workers you can watch and steer while they run.
- **1.57.0:** a background process (`JEV_DELEGATE_DAEMON`, on by default) keeps a planner's
  workers running after jev-code or its terminal closes; `/agents` and `jev-code agents`;
  each conversation sees only its own workers and its own file changes.
- **1.58.0:** `/agentview` lists every agent and saved session on one screen; the settings
  example holds only keys, every other setting is in `docs/configuration.md`, and five
  switches (`JEV_PROVIDERS`, `JEV_ORCHESTRATE`, `JEV_VERIFY`, `CODE_PERMISSION_MODE`,
  `JEV_ALLOW_CREDITS`) were removed in favour of the defaults and the in-session commands.
- **1.58.1:** a calmer full screen: passed checks and shell runs fold, quieter route lines
  and notices, plan usage in one place.

**Desktop app: Flashboard is gone, Turnout replaces it.** Flashboard (`jev-dashboard`) was
removed from the repository in 1.53.1 and is no longer released. Turnout is the new desktop
app, built on the `turnout` branch (last commit 2026-12-17) and not merged or released yet.
Its v1 acceptance criteria, agreed 2026-12-13, are in short:

- It shares jev-code's session store, settings, mode and "always allow" rules, and runs every
  turn on jev-code's own engine (`jev-embed`), with no routing or chat code of its own. A
  session open in both follows new turns live, and only one can send at a time.
- Folder picker, session list, send, queue, Stop; each turn shows the route and why, tool
  steps with lines added and removed, the streamed answer and how it ended.
- Approvals as in jev-code, the mode picker, a model picker, a Changes view with Undo, Commit
  and Open PR, a side panel for plan use and context, and question cards when the AI asks.
- Mac, Windows and Linux installers, window ready under 1 s, almost no idle CPU, and under
  15,000 lines of its own code (Flashboard was about 134,000).
- Done when a full day of real work needs no terminal. Out of v1: panes, phone page,
  scheduled runs, worktrees, agents board, 3D backdrop.

> **To confirm (Ridho):** where Turnout sits against the 30-day gate below. This draft treats
> it as the desktop surface that replaces Flashboard's role, built now by user decision, and
> leaves the gate's A–D branches otherwise as they were.

The background process is local to one machine: it hosts `jev-code`'s own workers on a
loopback port behind an owner-only secret. It is **not** the gated native control plane in
0.8 (headless server, shared live thread, web or remote client), which stays gated.

**Still open, in order:** P0.7 recruit 5 outside users; P1.2 run `jev-acp` in two real
editors (T3 plus Zed, Neovim or JetBrains), including a real T3 rollback; P2.0 trial
instrumentation. Those three open the Phase 2 gate (target about 2027-01-05). Phases 2 and 3
have not started. The "days" in 0.4 to 0.7 and 0.12 count from 2026-12-08 and have passed;
read them as order, not dates.

> Three independent reviews — DeepSeek, two OpenAI models (GPT-6.1 Sol, GPT-6 Astra), and
> Gemini 4 Neon — agree on the big calls: **do not fork T3**, **do not build the Rust
> daemon/shared-thread/web control plane in parallel with ACP**, and **prove routing before
> adding surfaces**. Gemini adds the sharpest correction: our “moat” cannot be a required
> third-party classifier key, and a `jev-acp` wrapper that only falls back to Claude-only is
> worthless inside T3, which already runs Claude/Codex/Antigravity/Grok natively.

### 0.1 Review outcome

| Question                                                     | Original DeepSeek plan          | OpenAI (both)       | Gemini 4 Neon                           | Current decision                        |
| ------------------------------------------------------------ | ------------------------------- | ------------------- | --------------------------------------- | --------------------------------------- |
| Fork T3?                                                     | No                              | No                  | No                                      | **No**                                  |
| Bounded `jev-acp` spike?                                     | Yes, 2 weeks                    | Yes, 10 days, stdio | Yes, 10 days, 2+ ACP hosts              | **Yes, 10 days**                        |
| Build Rust daemon + shared threads + web client in parallel? | Yes                             | **No — pause**      | **No — pause**                          | **Paused**                              |
| No-key strategy                                              | Claude-only fallback            | Claude-only         | **Zero-key routing value first**        | **Quota-spillover + local rules first** |
| TypeSafe Jev                                                 | The moat                        | Optional            | **Optional pluggable classifier**       | **Optional precision upgrade**          |
| Flashboard path                                              | Headless server + shared thread | Narrow              | Diff/PR on the existing embedded engine | **Flashboard removed; see Turnout (0.0)** |

Consensus: **T3 is a compatibility target, not our codebase.** `jev-claude` is the template —
it routes inside stock Claude Code without rebuilding Claude Code. `jev-acp` is the
multi-provider equivalent: route inside T3/Zed/other ACP hosts without rebuilding their UI.

Review memos: `target/t3-research/review-gpt61.md`, `target/t3-research/review-gpt6astra.md`;
Gemini’s is in `.jev/handoff/deepseek.md`.

### 0.2 The corrected bet

- Our defensible IP is the **local decision and continuity layer**, not the classifier API:
  quota-aware failover, warm-cache protection, switch gating, stickiness, learned outcomes,
  privacy-redacted handoffs, transparent routing, and cross-provider orchestration.
- **TypeSafe Jev is an optional precision upgrade, not the moat.** It must be opt-in, named
  plainly (`api.typesafe.ai`), and replaceable by a local heuristic or a cheap/local model.
- T3 already ships pooled subscription limits and portable provider handoffs. Do not claim
  those as unique; compete on **zero-key local routing value and continuity**.
- Copy T3’s loop only after routing value and ACP viability are proven. Building the loop
  first hides a weak routing proposition behind months of UI work.

### 0.2b Surface roles (explicit)

**One sentence:** `jev-code` proves routing, Turnout puts it in a desktop window, `jev-acp` exports it,
`jev-claude` embeds it, T3 borrows it, and the daemon/web client wait.

No surface is abandoned. Each has a job, and the 30-day gate decides which one grows.

**Branch legend:** **A** = ACP + TUI wins; **B** = routing wins but ACP hits hard ceilings;
**C** = auto-routing loses; **D** = native control plane justified later; **F** = fork
(last resort).

| Surface                          | Role                                                                                                                               | During the 30-day gate                                                                                             | After the gate                                                                                                                                                                                                                 |
| -------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **`jev-code`** (TUI)             | Primary terminal agent, reference client, product identity. Keeps `/diff`, `/commit`, `/pr`, `/undo`, approvals and orchestration. | Gets P0.4 zero-key routing and P0.5 provider truth. Runs the Phase 2 baseline/trials. Keep stable; no new surface. Steerable background workers were added by user decision (0.0). | **A:** flagship. **B:** flagship. **C:** keep stable and fix routing before any UI. **D:** client of the shared engine. **F:** remains the main product, not the fork.                   |
| **Turnout** (desktop, replaces Flashboard) | Desktop app on jev-code's own engine and session store; no routing code of its own (0.0). | Built on the `turnout` branch by user decision; v1 scope per its acceptance criteria. | To confirm. |
| **`jev-acp`** (new)              | Protocol-standard ACP meta-agent; exports Jev routing to T3, Zed, Neovim, JetBrains.                                               | 10-day stdio spike only. Two hosts. Five acceptance tests. No HTTP/WS, no daemon.                                  | **A:** harden as the universal adapter. **B:** freeze as best-effort and document ceilings. **C:** stop. **D:** one transport for the shared engine.                                                                           |
| **`jev-claude`** (gateway)       | Routes inside stock Claude Code without rebuilding its UI; the template for `jev-acp`.                                             | Maintain only; no scope expansion. Reuse zero-key routing/continuity improvements.                                 | All branches: supported gateway. **D:** client of the shared engine.                                                                                                                                                           |
| **Engine / `jev-router` crates** | Routing, judgment, continuity, failover, orchestration core. Not a user surface.                                                   | P0.4 zero-key routing, P0.5 provider truth, ACP wrapper. No headless daemon (the local worker process in 0.0 is not one).                                       | **A/B/C:** shared core for every client. **D:** add the headless server/daemon.                                                                                                                                                |
| **T3 Code**                      | Guest/compatibility client, not our codebase.                                                                                      | Test host only. No fork, no T3 code import, no T3 branding.                                                        | **A:** supported compatibility target. **B:** document the ceilings; do not fork yet. **C:** no claim. **D:** one client among several.                                                                                        |
| **Native web/remote client**     | Future control-plane surface.                                                                                                      | **Not built.**                                                                                                     | **D only**, after evidence.                                                                                                                                                                                                    |
| **T3 fork**                      | Separate product, not an adaptation of `jev-code`.                                                                                 | **No.**                                                                                                            | **F only**, with proven demand, a concrete blocker, and dedicated TS/Electron/Expo maintenance.                                                                                                                                |

**Explicit non-roles:**

- `jev-code` is **not** being replaced by T3 or Turnout.
- Turnout is **not** a second engine: every turn runs on jev-code's engine.
- `jev-acp` is **not** a T3-only plugin; it must work in at least two ACP hosts.
- T3 is **not** the product, the codebase, or the brand; it is one compatibility target.
- The native daemon/web client is **not** current work; it is gated backlog.
- `jev-chat`, `ask`, `route`, `tune`, and `delegate_mcp` are support/debug/calibration tools,
  not new surfaces: keep them working, do not expand them during the gate.

### 0.3 The zero-key value cliff

Inside T3, a user already has Claude, Codex, Antigravity and Grok. If adding `jev-acp` only
produces “Claude-only because no Jev key,” Jev adds latency and a wrapper for zero benefit.
If it requires a separate TypeSafe key and prompt egress just to route between subscriptions
the user already pays for, conversion collapses.

**Zero-key routing must ship before the ACP spike:**

- **Quota spillover:** when Claude’s window is exhausted, route/fail over to Codex or
  Antigravity automatically.
- **Local rule routing:** security-sensitive work, effort level, task size, explicit pin,
  provider availability, and cooldowns.

**Zero-key does not mean “all routing is free.”** It means the product has value before the
classifier key, with no prompt egress to a routing service by default. Jev judgment is the
upgrade.

### 0.4 Phase 0 — days 1–6: front door + zero-key routing (no new surfaces)

- [x] **P0.1 Add a license.** Done: Apache-2.0 (`LICENSE` + `NOTICE` at the repo root,
      `license = "Apache-2.0"` on every workspace crate and the Flashboard bundle, since removed).
- [x] **P0.2 Add contributor files.** Done (2026-12-08, 718b2699): `CONTRIBUTING.md`
      (bug fixes welcome, features gated, no T3 fork), `SECURITY.md` (private advisory flow),
      bug/feature issue templates, PR template.
- [x] **P0.3 Fix the README front door.** Done; the hero GIF was skipped by the user
      (2026-12-08). Data-flow section fact-checked against the code: lists every outbound call.
      README leads with the `curl … install-release.sh | sh` one-liner (2026-12-08).
      One product story and one install command; a hero
      screenshot or 20-second GIF of a real turn; a plain-English data-flow section that names
      `api.typesafe.ai`, says what leaves the machine, and shows how to run with zero external
      classifier calls.
- [x] **P0.4 Make zero-key routing real.** Done (2026-12-08): no key → `jev-code`, `jev-claude`
      and the delegate start; each turn is judged by local keyword rules
      (`crates/judgment/src/domain/local_judge.rs`), route line `(local)`. Against Jev's labels
      on 2,026 lunagraph prompts: route group agrees 58.5% (vs 26.6% for "always Sonnet");
      lookups sent to the cheap model are Jev-light 90%, Jev-top 5%. On the user's 2,482 real
      gateway prompts: ~10% go light, 47% are short follow-ups (stay put). Rerun:
      `JEV_LOCAL_JUDGE_DATA=<dir> cargo test -p jev-judgment local_judge_agreement -- --ignored --nocapture`.
- [x] **P0.5 Route only to verified CLIs by default.** Done: `ProviderId::verification`,
      default chains use verified providers only, `JEV_BETA_PROVIDERS=<list>|all` opts beta
      providers in for routing, failover and workers; pins and `JEV_CHAINS` reach all.
      Verified = Claude, Codex. Antigravity was promoted on one edit turn (2026-12-08, 1.37.0)
      and put back to beta in 1.37.1: it passed 1 of 6 baseline tasks, ending the turn when a
      shell command is denied in a `-p` run. Before promoting it again: fail over in that case,
      then pass `scripts/baseline.py` on it. Original rule: Run one full Antigravity turn and record it before enabling
      auto-route there; mark Gemini and Grok beta/opt-in until they have a real-CLI row. Never
      auto-select an unverified adapter.
- [x] **P0.6 Keep trust on by default.** Done 2026-12-08: no telemetry; the gateway's Jev
      calls are masked (`TypeSafe::masking`). **Exception (user decision 2026-12-08):**
      `~/.codex/auth.json` is read locally for the sign-in kind and plan only (dropping it
      loses Codex plan detection); tokens are never stored, logged or sent. Grok's
      `auth.json` is only checked for existence. MCP config files are read for server names.
      Rule otherwise: No default telemetry or third-party analytics; no
      reading other tools’ sign-in files or credentials; approvals on by default. T3’s
      Nov 2026 unsalted-hash incident is the cautionary tale.
- [~] **P0.7 Record the baseline and recruit 5 users.** Harness done (2026-12-08):
  `scripts/baseline.py` runs 6 fixed tasks (bugfix, rename, feature, debug, explain, tests)
  as `jev-code -p` turns per arm (claude, codex, gemini, auto) in scratch repos and reports
  completion, interventions, median/p90 latency, quota interruptions and tokens.
  `plan` is free; `run --out DIR --yes` spends quota (24 turns at 1 rep); `report --out DIR`.
  Baseline recorded 2026-12-08: claude 6/6, codex 6/6, auto 6/6, gemini 1/6
  (`~/.local/state/jev-router/baseline-2026-12-08`). Open: recruiting 5 users. Fixed-provider tasks: completion,
  interventions, latency, quota interruptions. Recruit developers already paying for at
  least two subscriptions. One star is not a feedback loop.

**Exit:** a stranger can install, start without a key, get quota-spillover or rule-based
routing, understand exactly what leaves the machine, and reproduce one useful routed turn.

### 0.5 Phase 1 — days 7–16: strict 10-day ACP stdio spike (pause everything else)

Do **not** build a daemon, shared live thread, web client, remote access, per-thread
worktrees, or PR clone during this phase. The host owns the workspace and worktree.

- [x] **P1.1 Add `src/bin/acp.rs`.** Done 2026-12-08: `jev-acp` (`crates/acp`, on `jev-embed`),
      tested end to end against the fake CLIs (`scripts/test_acp.py`); not in installers, not yet run
      in a real host. Original task: A thin stdio ACP server around the existing
      `Engine::run` + `Ui` port. No HTTP/WS, no new daemon. Claude and Codex only initially.
      Use the host’s supplied directory; do not spawn nested worktrees.
- [ ] **P1.2 Test two ACP hosts.** T3 Code plus Zed, Neovim, or JetBrains. This keeps the
      boundary protocol-standard instead of T3-only.
- [~] **P1.3 Pass five hard acceptance tests before showing anyone:** all five pass against
  fake `claude` + `codex` in `scripts/test_acp.py` (`acceptance`, 2026-12-08). Real CLIs over
  stdio, scripted as the editor (2026-12-09, six turns, not a real host): handoff Claude → Codex →
  Claude, a simulated rollback (`git checkout`), visible routing and auto-mode honesty passed;
  it found that Codex runs unasked in Ask mode, so `jev-acp` now says so. Not covered: T3 (its
  window was out of reach; T3 0.1.15 takes `jev-acp` as an ACP Registry provider with source
  "Local command"), a failure after a partial edit on real CLIs, a second host. Open: rerun in
  a real host (P1.2), including a real T3 checkpoint rollback, and T3's own quota source
  (not examined; jev reports nothing to the host as usage, so nothing is counted twice).
  Done: rollback = files put back are detected from git, every provider session dropped, a
  note in the next catch-up; honesty = auto mode says nobody is asked, editor approvals under
  400 ms are called out; failover names the files already changed and hands off a FAILED
  catch-up instead of replaying; route, cache-switch cost and failover are `[jev]` lines;
  each turn's tokens and plan windows are a thought (a `[jev]` line at 80%). 1. **Handoff & rollback:** Claude → Codex → Claude; then T3 checkpoint rollback. Stale
  internal provider session IDs must be invalidated so a returning CLI cannot
  hallucinate reverted edits. 2. **Permission honesty:** if the host is in Auto/Full access and Jev’s policy requires
  human approval, warn or refuse. No silent permission laundering. 3. **Side-effect failover:** a failure after partial file edits must not blindly replay
  destructive tool calls on the fallback provider. 4. **Visible routing identity:** every turn names the provider/model, reason, cache-switch
  cost, and failover status in the host UI. 5. **Quota visibility:** prototype T3’s HTTP quota source instead of assuming a fork.
  Verify attribution and double counting; ACP usage is not subscription quota.
- [x] **P1.4 Publish a compatibility table.** Done 2026-12-08: guide, "Editors over ACP". Transcript ownership, cancellation, approvals,
      modes, restart, rollback, routing display, usage/quota. Unsupported behavior is explicit,
      not “best effort.”

**Exit:** a real task runs in T3 and one other ACP host; the five tests pass; the routing
decision is visible; permissions are honest; no hidden history transfer.

### 0.6 Phase 2 — real-repo trials (redesigned 2026-12-09; starts when its gate opens, not on day 17)

> Why the original P2.1–P2.3 were replaced (checked against the code and the 2026-11-18…12-09
> logs, 1,019 attempts): (1) TUI vs ACP vs manual mixed surface with routing; (2) `-m claude` is
> `Pin::Provider`, which still picks Haiku/Sonnet/Opus per task, so it is not a fixed baseline;
> (3) five users over nine days is about 90 tasks per arm, which detects only a difference of
> about 16 points (80% power, 10% baseline failure) — "within 5 points" would need about 450 per
> arm; (4) the engine's acceptance judge ran on 467 logged turns: 9 accepted, 458 unverified, 0
> rejected, and it is also the router's learning signal, so it cannot be the outcome metric;
> (5) `audit.jsonl` is written only by the TUI, so ACP turns carry no verdict or acceptance;
> (6) the history is mostly Jev-judged turns on beta providers, not the zero-key verified-only
> policy under trial (33 turns since P0.5); (7) days 17–25 from Dec 8 are Dec 24 – Jan 1.

**Gate (all three, then Phase 2 starts):** P0.7 users recruited, P1.2 two real ACP hosts run,
and the instrumentation below (P2.0) merged. Target start about 2027-01-05.

- [ ] **P2.0 Instrument first.**
  - Every turn-log and audit row carries `surface` (tui/acp), `arm`, `judge` (jev/local),
    `switched_provider` and an explicit override event (`/model`, asked-for-in-message). New
    fields `#[serde(default)]`.
  - `jev-acp` appends to `audit.jsonl` like the TUI, and takes a pin from the trial setting
    (today it is hardcoded `Pin::Auto`).
  - `JEV_TRIAL`: at the first turn of each session a recorded coin flip picks the arm; the
    user never chooses. Control = `Pin::Model` of the user's declared default model (a setting
    kept in the trial config, not guessed); treatment = `Pin::Auto`.
  - `scripts/trial.py export|report`: allow-listed numeric fields only (no prompts, no paths),
    a file the user reads before sending. No telemetry; this stays a user-run export (P0.6).
  - Each trial repo has a configured `/verify <cmd>`; repos without one are marked unmeasured.
- [ ] **P2.1 Trial design.** Randomise at the session or task, never the turn. Surface (TUI vs
      ACP) is a second factor, not an arm. Tasks are multi-turn so switches, warm-cache loss and
      catch-up handoffs actually happen (the baseline's single-turn tasks all pass 6/6 and cannot
      tell arms apart). Record learned routing as on or off for the whole trial
      (`JEV_LEARNED_ROUTING`), so the treatment does not drift.
- [ ] **P2.2 Who runs it.** The maintainer is the quantitative core (about 80 turns a day, so
      about 90 tasks per arm in nine working days). Three to five outside users are
      qualitative: adoption, overrides, mechanism failures. They are not pooled for a p-value.
- [ ] **P2.3 Outcome measures independent of the router:** commit survival (share of
      agent-added lines still in `HEAD` after N days, from `git blame`), a one-line
      yes/partly/no task rating, and the `/verify` verdict when configured. Plus tokens per
      task and plan utilisation consumed, and latency (turn time minus attempt time).
- [ ] **P2.4 Watch what the host actually renders**, not what Jev emits. If users cannot see or
      understand the route, the identity is lost regardless of the engine.

**Evidence order (replaces "completion within 5 points"):**

1. **Primary, revealed preference:** do people keep auto on after day 3, and how often do they
   override it?
2. **Guardrail, harm only:** auto is kill-worthy if it is at least 16 points worse than control on
   the independent outcome measures. Report confidence intervals; make no claim of parity.
3. **Mechanism audit, zero tolerance:** no history corruption after a switch, no permission
   laundering, no replayed side effect after failover, no invisible route.

**Decision (thresholds are the maintainer's, set before seeing data):** **A** if auto is not
harmed, at least 3 of 5 outside users keep it on after day 3, the audits pass, and ACP completes
at about the TUI rate. **B** if auto passes but ACP-specific failures appear. **C** if auto is at
least 16 points worse or at least 3 of 5 users turn it off.

**Exit:** a pre-registered decision on A, B or C from real tasks, with the limits of the sample
stated — not a demo.

### 0.7 Phase 3 — days 26–30: kill the losing track

- [ ] **P3.1 If ACP + TUI wins:** make `jev` the universal routing/failover/orchestration
      meta-agent (`jev-acp` + `jev-code` + `jev-claude`), with Turnout as its desktop window.
      Cut the daemon/web/PR-clone roadmap permanently.
- [ ] **P3.2 If routing wins but ACP hits hard ceilings:** freeze ACP as best-effort and add
      lean on Turnout's Changes view (Undo, Commit, Open PR) on jev-code's engine. Defer the
      HTTP/WS daemon and remote mobile until retention proves it. (Rewritten from
      Flashboard's embedded engine; to confirm.)
- [ ] **P3.3 If users turn auto-routing off:** stop UI expansion altogether and fix the
      routing/failover proposition first.
- [ ] **P3.4 Fork only as a last resort.** Required together: proven pull for a Jev-branded
      desktop+mobile control plane, a concrete ACP/upstream blocker, and dedicated
      TypeScript/Electron/Expo release maintenance. “ACP was awkward” is not enough.

**Exit:** one investment, chosen by evidence; the other tracks explicitly killed or frozen.

### 0.8 Gated later (do not start before the 30-day gate)

These are real, valuable directions. They are **not** the current plan; they are the backlog
if the gate says the native surface is the bottleneck.

- **Native control plane:** headless Rust server, shared live TUI/desktop thread,
  per-thread worktrees, web client, remote approvals, PR watch/merge. This is several product
  programs, not “copy the loop.” (`jev-code`'s local background worker process from 1.57.0
  is not this; see 0.0.)
- **Turnout after v1:** panes, phone page, scheduled runs, worktrees, agents board (out of
  its v1 on purpose).
- **T3 surface (deferred):** browser tabs/devices, voice, read-aloud, SnapShots, guest links,
  scheduled tasks/workflows, issue-tracker integrations, PR review guides/stacks, multi-repo,
  linked environments, themes/i18n/managed policy.
- **Fork:** a separate T3-like product, not an adaptation of `jev-code`. Freeze a T3 tag,
  rebrand, add one `provider-jev` adapter, strip telemetry/T3 Connect, change defaults, and
  own the maintenance. Budget months, not weeks.

### 0.9 What we will not do

- **Not** fork T3 now.
- **Not** run ACP and the broad Rust control-plane build in parallel.
- **Not** treat `api.typesafe.ai` or a Jev API key as the moat.
- **Not** ship a zero-value `jev-acp` that only says “Claude-only.”
- **Not** default to telemetry, Full access, or credential-file reads.
- **Not** chase ten providers, Electron/Expo, cloud hosting, team/SSO, or a T3 feature clone.
- **Not** call a fork an “adaptation”; it is a separate product with a separate budget.

### 0.10 Open decisions

1. ~~**License:** MIT or Apache-2.0?~~ Decided 2026-12-08: **Apache-2.0**.
2. **Zero-key routing policy:** quota-spillover + local rules (recommended); how much
   heuristic work before the ACP spike?
3. **Second ACP host:** Zed, Neovim, or JetBrains for the protocol-standard test?
4. ~~**Flashboard fallback.**~~ Moot: Flashboard was removed; Turnout has a Changes view.
5. **TypeSafe Jev:** optional precision upgrade (recommended) vs required.
6. **Fork gate:** what evidence and maintenance capacity would justify it?
7. **T3 relationship:** compatibility target (recommended), not codebase.

### 0.11 Success metrics and stop rules

- **Routing vs fixed provider:** completed work, human interventions, elapsed time,
  subscription availability, override rate, day-3 retention.
- **ACP:** five acceptance tests pass; route visible; permissions honest; no stale-session
  corruption; usage attribution understood.
- **Stop/pivot:** fixed provider wins, ACP corrupts history, permission semantics cannot be
  made honest, or routing costs erase its quality/availability benefit.
- **Native evidence:** repeat users keep auto-routing on, choose Jev over stock agents, and
  abandon ACP specifically because of unfixable protocol limits.
- **TypeSafe-required evidence:** controlled A/B shows the classifier beats local
  quota/heuristic routing enough that users willingly configure and pay for a separate key.

### 0.12 Sequencing

Status on 2026-12-18: days 1–6 done except P0.7's users; days 7–16 done except P1.2 and a
real-host P1.3; gate and P2 not started.

| Days  | Work                                                                               | Exit                                                                   |
| ----- | ---------------------------------------------------------------------------------- | ---------------------------------------------------------------------- |
| 1–6   | License, README/data flow, zero-key routing, verified providers, 5 users, baseline | A stranger can install and get value without a Jev key.                |
| 7–16  | ACP stdio spike, two hosts, five acceptance tests, compatibility table             | Real task in T3 + one other host; honest permissions; visible routing. |
| gate  | P2.0 instrumentation, P0.7 users, P1.2 real hosts (see 0.6; not day-bound)         | All three done; start about 2027-01-05, not Dec 24.                    |
| P2    | Real-repo trials: auto vs pinned control, TUI and ACP as a second factor           | Revealed preference, harm guardrail, mechanism audits.                 |
| 26–30 | Kill losing track; choose one investment                                           | One path, explicit kill/freeze for the others.                         |

**First five tasks:** ~~P0.1 license~~ (done) → P0.3 README/data flow → P0.4 zero-key routing →
P0.5 verified providers → P0.7 baseline + 5 users. **Do not start P1.1 before P0.4 works.**

---

## 1. State at the 2026-11-17 handoff (historical)

| Stream                                                                                                                            | Branch / place                                                                                   | State                                                                                                                                              |
| --------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| jev-code fixes (approvals, `/permissions`, mise-safe probes, orchestration veto, status line, racy-git snapshots, `uifmt/` split) | **merged to `master` (98df79a) and installed** in `~/.local/bin`                                 | 798 Rust tests, 38/38 PTY scenarios, Python tests green. Code review rounds 1–3 each found ~9–10 issues, all fixed. **No clean review round yet.** |
| DDD refactor plan                                                                                                                 | `docs/architecture/DDD.md` (on `master`)                                                         | Plan only, no code moved. Review rounds: 24, then 27 issues (all fixed). **Not converged.** Refactor NOT started.                                  |
| Flashboard (usage dashboard, Tauri 2 + Svelte 5)                                                                                  | branch `dashboard` (has master merged in); `docs/dashboard/DESIGN.md`, `docs/dashboard/TASKS.md` | Design **final** (6 review rounds, capped by the user). **Build NOT started**: wait for the user's go.                                             |

Branches: `master` = installed code. `fix-orch-trigger` = same as master (can be deleted).
`dashboard` = master + Flashboard design docs and fixtures.

Providers on this machine: claude ● (Max), codex ● (paid plan now), gemini/Antigravity ●
(`agy` 1.5.10, Google AI Pro; `gemini-4-carbon` is not on AI Pro, Argon is), deepseek ○ (no
key), grok ✕ (not installed). Antigravity print mode was verified live once (`agy
--output-format stream-json --mode plan --model gemini-4-argon -p ...` returns
`{"event":"result","result":{"status":"SUCCESS","response":...}}`), matching the adapter.
A full `jev-code` turn routed to Antigravity has NOT been run yet.

## 2. Decisions from the 2026-11-17 handoff (historical; superseded by 0.10)

1. **jev-code**: run code review round 4 on the latest fixes (`/code-review high` on
   `86cd09e..master`), or stop here?
2. **DDD plan**: how many more review rounds (it is not converging yet), then start the
   refactor? Decided already: one crate per context (Cargo workspace, 19 crates under
   `crates/`), untyped JSON only in 3 listed wire files, GitHub Actions CI. Defaults taken:
   U2 typing phase now, U5 no reformat during moves, U6 renames, U7 400-line file / 60-line
   function budgets, U8 merge open branches and freeze first, U9 keep package name
   `jev-router`, U10 pin Rust 1.97.0. See DDD.md section 11.
3. **Flashboard**: start the build (task T00 first)?
4. May we run `agy -p /usage --output-format json` once, to see if Antigravity reports plan
   usage (probably no model quota, unconfirmed)? If yes, Flashboard can show real numbers.
5. Phone access (idea, not planned): agents stay on this PC; a phone app reaches `jev`
   over Tailscale (T3 Code style). Needs: which phone (Android builds here; iPhone needs a
   Mac), and whether to add a VPS fallback later.
6. Optional small feature: attach the `jev` delegate MCP server in `jev-claude` so Claude
   Code can hand sub-tasks to Codex/Antigravity workers on the user's subscriptions.

## 3. Next actions from the 2026-11-17 handoff (historical; superseded by 0.4–0.7)

### A. jev-code (if round 4 is wanted)

1. `/code-review high 86cd09e..master` (the round-3 fix commits).
2. Verify each finding against the code; fix real ones in a worktree with a test that fails
   before the fix.
3. Verify yourself (section 5), merge to `master`, `bash scripts/install.sh`.
4. Repeat until a round finds nothing.
5. Then: one live `jev-code` turn routed to Antigravity (pin or a task Jev sends there),
   fix what breaks.

### B. DDD refactor

1. More plan review rounds as the user decides (fresh reviewer each round, Fable 5.2,
   fixes go into `docs/architecture/DDD.md` only).
2. Before moving any code: merge open branches (`dashboard` docs are fine to keep apart),
   tag `ddd-start`, freeze feature work (U8).
3. Follow DDD.md section 8 step by step (P0 safety net, P1a untangle in place, P1b
   leaf-first crate extraction, P2–P5). Every step: build warning-free, all tests, PTY
   suite, Python tests green; `git mv` to keep history; binary names, env vars, on-disk and
   log formats byte-identical.

### C. Flashboard

1. Path A or B depends on whether the DDD refactor has started (DESIGN.md D5): Path A if
   not (T00 adds `src/embed.rs`), Path B if it has (depend on `crates/embed` /
   `jev-embed`).
2. T00 (scaffold, one worker, strongest model) per TASKS.md, then Fable 5.2 reviews it,
   then waves 1–4 in parallel worktrees, each task reviewed. WebKitWebDriver e2e is
   required; the Orca screen-reader pass is done together with the user.

## 4. Standing rules (the user's, keep them)

- Validate, review and test yourself, and loop until a round finds nothing. Never trust a
  worker's report without rerunning the tests. (Exception: the Flashboard design loop was
  capped at 6 rounds by the user.)
- Strictest typing: TS has no `any`/`unknown`/`never`/`object`/`as`/`!`/ts-ignore; Rust
  has no `serde_json::Value` inside the program (except the 3 wire files), no stringly
  states, no `unwrap`/`expect` outside tests.
- Readability first, DDD, SOLID, DRY.
- Never leak secrets: keys only in `~/.jev-router.env` (mode 600). Never print, log, store
  or send the account e-mail. Gateway logs (`~/.local/state/jev-router/*.jsonl`) contain
  user prompts: read only allow-listed numeric fields, never print prompts.
- Never run `mise`, a mise wrapper/shim, or `/usr/share/omarchy/bin/*`: on Omarchy the
  agent CLIs are lazy mise launchers that install or self-update (a run took 8 minutes).
  Status probes in jev-code run with `MISE_OFFLINE=1`. Real binaries:
  `~/.local/share/mise/installs/<tool>/<ver>/...`, `~/.local/bin/agy`.
- Don't spend LLM quota in reviews or tests; use the fakes (fake claude, fake Jev via
  `JEV_TYPESAFE_URL`).
- Commit/merge/install only when the user asks (they asked for each merge so far).
- Default-on with a toggle beats opt-in commands.

## 5. How to verify

```sh
scripts/check.sh                     # every gate CI runs; --fast for a quick pass
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --bin code && JEV_PTY_FRESH=1 cargo xtask pty     # terminal UX scenarios
cargo build --bin jev-acp && cargo xtask acp-test             # jev-acp against fake CLIs
cargo xtask feature-map
cargo xtask comment-policy --max "$(cat scripts/comment_baseline.txt)"
jev-code doctor
```

`status_bar_does_not_run_repo_fsmonitor` fails in some containers only; it passes in CI.

## 6. Pointers

- Multi-provider design (spec): https://claude.ai/artifact/9LQexcbacp6nbXx9NhYMUH
- Claude Code memory for this project (loaded automatically by Claude sessions here):
  `~/.claude/projects/-home-putraridho-Playground-jev-router/memory/`
- Codex app-server fixtures (redacted): `dashboard/fixtures/codex-app-server/` on `dashboard`.
- Orchestration savings report: `python3 -I scripts/orch_report.py`.
