# Provider interaction verification

Verified on 2026-12-16. Native Rust adapters remain the integration boundary; no SDK,
runtime sidecar or new billing requirement is introduced. Permission requests, agent
questions and information elicitation remain separate interactions.

| Adapter | Agent questions | MCP / ACP elicitation | Verification |
| --- | --- | --- | --- |
| Claude Code | AskUserQuestion | MCP form and URL control requests | Existing protocol fixtures and regression tests; no live model turn in this review |
| Codex app-server | item/tool/requestUserInput | mcpServer/elicitation/request | Installed 0.178.0 generated schemas, upstream v2 schema and adapter tests |
| Antigravity ACP | No separate verified question extension | Standard elicitation/create | ACP v1 specification and simulated wire tests; installed agy 1.5.31 initializes successfully |
| Grok ACP | Proposed x.ai/ask_user_question remains unverified | Standard elicitation/create; proposed x.ai/mcp/elicit remains unverified | ACP v1 specification and simulated wire tests; installed Grok wrapper reports 1.0.1 and fails ACP initialization |
| DeepSeek Harness ACP | Native question service exists but its ACP bridge does not expose it in the inspected version | Standard elicitation/create supported by the Jev transport; installed CLI emission unverified | dsh 0.2.2-rc.5 installed source and initialization |

Standard transport support does not prove that a particular agent version emits an
elicitation. Do not advertise vendor extensions based on a method name alone. ACP
request-scoped elicitations outside an active turn remain explicitly unsupported.
Codex secret questions remain unsupported because the current agent-question UI does
not mask input. Classic terminal mode cancels nonempty MCP forms with an explanatory
message; the default interactive UI supports editing and review.

## Protocol sources and fixtures

- [ACP v1 elicitation](https://agentclientprotocol.com/protocol/v1/elicitation),
  [cancellation](https://agentclientprotocol.com/protocol/v1/cancellation) and
  [schema](https://agentclientprotocol.com/protocol/v1/schema) define capability
  advertisement, explicit modes, session/request scopes and cancellation responses.
- [MCP elicitation](https://modelcontextprotocol.io/specification/2025-11-25/client/elicitation)
  defines the restricted form schema. General JSON Schema composition is not implied.
- [Codex app-server](https://developers.openai.com/codex/app-server/) and its generated
  ToolRequestUserInput v2 types define question IDs and array answers. The snapshots in
  `tests/fixtures/codex/0.178.0/` were generated locally with
  `codex app-server generate-json-schema --out <temporary-directory>`; they contain no
  conversation, authentication or account data. Adapter tests exercise correlation,
  malformed input, withdrawal and unanswered requests. Existing CLI compatibility CI
  remains the mechanism for checking current upstream versions.
- DeepSeek's installed `@deepseek-ai/dsh-acp` package identifies its upstream as
  [deepseek-harness/packages/acp/acp](https://github.com/deepseek-ai/deepseek-harness/tree/main/packages/acp/acp).
  Its `src/index.ts` handles `approval/request` through `session/request_permission`
  but has no `user-questions/request` answerer or `elicitation/create` call. The separate
  `dsh-user-questions/src/types.ts` defines structured IDs, selected labels and custom
  text for native clients. A native client service is not evidence of an ACP method.
  Inspected package version: 0.2.2-rc.5; index.ts SHA-256:
  `42cbfcdf68633b508b95397be395e8d6fb40c61d37ea2a298a5c176f3ce25789`.

## Process lifecycle measurements

The ignored `provider_initialization` benchmark in the backend's existing process
performance test module launches a real CLI, sends only `initialize`, waits for its
response and terminates it. No session or model prompt is sent. Run it explicitly:

```sh
JEV_INIT_BENCH_PROGRAM=/absolute/path/to/native-cli JEV_INIT_BENCH_AGENT=codex \
  cargo test -p kael-backend provider_initialization --lib -- --ignored --nocapture
```

Agent names are `codex`, `agy`, `grok` and `dsh`. Use the actual installed executable:
an auto-updating package-manager wrapper measures package resolution as well. Normal
CLI state access is required; read-only home directories can make initialization fail.

Ten sequential launches per CLI, warm filesystem cache, Linux x86-64, debug benchmark:

| CLI | Minimum | Median | Maximum |
| --- | ---: | ---: | ---: |
| Codex 0.178.0 native executable | 96.7 ms | 97.8 ms | 131.3 ms |
| Antigravity 1.5.31 | 144.9 ms | 158.8 ms | 167.7 ms |
| DeepSeek Harness 0.2.2-rc.5 | 1067.2 ms | 1167.4 ms | 1200.9 ms |
| Installed Grok wrapper 1.0.1 | Failed ACP initialization | — | — |

These measurements establish startup overhead, especially for dsh. They do not compare
cold turns with retained-process turns, measure model time to first token, quantify
resident memory or prove safe reuse across projects and concurrent sessions. Process
persistence is deferred until that comparison demonstrates a net benefit and validates
authentication expiry, crashes, cancellation, idle cleanup, CLI upgrades and transcript
synchronization. Codex's existing persistent reasoning mode is unrelated to retaining a
process. No process pool is introduced based on these limited measurements.
