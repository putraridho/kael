# Security

## Reporting a vulnerability

Report vulnerabilities **privately**, not in a public issue.

Use GitHub's private advisory flow: open the repository's **Security** tab and choose
**Report a vulnerability**. This opens a draft security advisory that only you and the
maintainers can see. Include:

- the affected component (`kael`, `kael-claude`, `kael-gateway`, or the routing core),
- what an attacker can do with it,
- a minimal repro if you have one, and
- the version you tested (`kael --version`).

We aim to acknowledge within a few days and to fix confirmed issues promptly. If you would
rather not use the GitHub flow, say so in the report and we will agree on another channel.

<!-- The project has no dedicated security email yet. If one is created, add it here and drop
     the "another channel" line above. -->

## What Kael does not do

Two things matter enough to state plainly, because they change how you can trust the tool:

- **Kael does not copy, store or send your provider logins.** To learn what it can route
  to, it reads `~/.codex/auth.json` (to find the sign-in type and the plan in its ID token),
  checks that the other CLIs' login files exist, and reads the CLIs' MCP config files to list
  your MCP servers. `kael-claude` runs a local gateway that relays Claude Code's own requests,
  including its login headers, to the Anthropic API, as Claude Code itself would. When Kael runs
  another service (DeepSeek, OpenCode Go, NanoGPT, Oathbreaker) through Claude Code, it relays the requests on
  this computer and stops your Claude login there; for that it reads Claude Code's settings files
  (yours and your company's). Keys you give Kael live only in `~/.kael.env` (or your shell).
- **There is no telemetry.** No analytics or crash reporting phones home. Besides the provider CLI
  a turn is routed to, the network calls are: the optional judgment service (`api.typesafe.ai`),
  only when `JEV_API_KEY` or `TYPESAFE_API_KEY` is set; an update check at most once a day
  (`KAEL_UPDATE_CHECK=off`); the balance of DeepSeek, Oathbreaker and NanoGPT, each only if its
  key is set; NanoGPT's model list, when you open the uncensored models; OpenCode (`opencode.ai`),
  only if `OPENCODE_API_KEY` is set, for the models of its Go plan (asked without the key), whether
  the key has the plan, and when a limit ends; and the skill registry (skills.sh, and GitHub for a
  skill's text), only when you look for one in `/skill`. See the README's "Data flow & privacy" section.

## Scope

Report vulnerabilities in Kael itself here. A vulnerability in a provider CLI (Claude Code,
Codex, Antigravity, Grok, DeepSeek), in OpenCode or in the Jev judgment service belongs with that vendor.
