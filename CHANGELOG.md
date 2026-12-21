# Changelog

See [docs/changelog-guide.md](docs/changelog-guide.md) for changelog formatting, versioning rules, and release instructions.

## Unreleased

- **Workers can search with `find ... ! -name x`, `find ... \( ... -o ... \)` and `rg "\$x"`.** A worker on Antigravity (or any CLI that asks Kael about each command) had these read-only searches refused, because a lone `!`, a backslash, or an escaped `\$` in double quotes looked like shell syntax. Antigravity then told the model not to rephrase, so the worker stopped with "stopped without an answer after Bash was denied". These are now read as bash reads them: a `!` standing alone after a command's first word, a backslash before a printable character, and `\$`, `` \` ``, `\"`, `\\` in double quotes are all literal text. `find -exec`, `-delete`, a bare `$` and paths outside the worktree are still refused.
- **Workers are told how long their report may be.** The planner sees only the first 4,000 characters of a worker's report, and workers were never told, so long audit reports lost their endings. Every worker's brief now says so and asks for the most important findings first.

## 1.65.0

A record of why each turn was routed, `kael-grep`, and named Antigravity tool calls.

- **kael-claude records why each turn got its model, too.** Each turn's `decision` in `turns.jsonl`, `usage.jsonl` and `gateway.jsonl` now has a `route` with the rule that picked the tier (`first_turn`, `upgrade`, `warm_session`, `held_for_cache`, `stepped_down`, `asked` or `orchestrated`) and the Claude quota the account's last response reported before the turn: each window's use and reset time on a subscription, or the used share of each limit on an API key. It is the same shape as `kael`'s audit log, so both can be read the same way.
- **Each turn records why it went to its model.** The audit log's line for a turn now keeps the rule that picked the model (`first_turn`, `warm_session`, `switched`, `steered_off`, `pinned_model` and so on), what shaped the chain (a plan steered off, your accepted work, a failover), the task and Jev's confidence, and every provider's plan usage, reset time and cooldown as the router saw them at that moment. With the outcome on the same line, a good routing rule can be told from a lucky week. `/audit` names the rule on each turn. Older lines read as before.
- **`kael-grep` (also linked as `jev-grep`) for fast, token-capped code search.** It respects `.gitignore`, skips binary files, caps matches per file and overall (`-m`, `--max-total`), and truncates long lines (`--max-line`), with a single safe `Bash(kael-grep:*)` allow rule across every provider and worker.
- **Antigravity's calls to connected tools say which tool.** A call to an MCP server through Antigravity used to show only as `call_mcp_tool`, so a turn that read Linear five times showed five identical rows. The row now names the server and the tool, as in `call_mcp_tool linear list_issues`.

## 1.64.0

Swarm mode via `delegate_mcp`, worker mailbox messaging, and per-attempt token reporting.

- **Workers can message each other and the planner.** The delegate server has three new tools: `send_message(to, text)` (to `planner` or a worker such as `w2`; it returns at once and does not wait for a reply), `read_messages()` and `peers()`. Messages go through the background process and are kept in a log the planner can read, and `wait` tells the planner of them; they are up to 8 KB, at most 20 per sender and 60 for the whole team per conversation, are shown as another agent's words and not the user's instruction, and get the same secret scan and privacy policy as briefs. Messaging is off unless the planner's brief enables it (a swarm, or parts that share files), so small tasks do not pay for it; it is an experiment, and works with workers on Claude Code and Codex, and on other CLIs where they take an MCP server.
- **The word `swarm` in a prompt orchestrates that turn wide through `delegate_mcp` with worker messaging.** In both `kael` (across any MCP-capable provider, not just Claude Code) and `kael-claude`, a prompt that says `swarm` ("swarm: rename this field everywhere") skips the multi-part gate and works even while `/orchestrate` is off (Plan mode still stays read-only). The planner attaches `delegate_mcp` and fans out into the smallest independent steps in parallel with `messaging: true` so workers can coordinate through the mailbox (`send_message`, `read_messages`, `peers`), then reviews and merges the diffs as usual; `kael-claude` falls back to the built-in `Agent` tool only when `kael-delegate-mcp` is not attached. Jev still picks each worker's model, and "docker swarm" does not count.
- **`kael -p --output-format json` reports the tokens of every attempt.** Its `usage` field has only the model that ended the turn, so a turn that failed over to another provider looked cheaper than it was. A new `attempts_usage` list gives each attempt's provider, model and tokens, failed ones included.
- **`cargo xtask router-ab` measures cost across providers fairly.** It counts the tokens of every attempt and every turn, prices them at each model's listed API price so arms that mix Claude, Codex and Gemini compare on one scale, splits each arm's spend by provider, and flags runs whose tokens are only partly known. Its default arms are now Sonnet, Opus and the router, and three tasks now come in a two-message version, so a router that switches provider mid-conversation pays for it in the test too. It and `cargo xtask baseline` now run `kael` instead of the old `jev-code` name; `KAEL_BIN` picks another program (`JEV_CODE_BIN` still works).

## 1.63.0

A boot screen, failover that keeps going on a lighter model, and Python tests for workers.

- **A boot screen while Kael checks your AI accounts.** A start that has to ask the provider CLIs (which can take a few seconds) used to show a dim `checking providers...` line. It now shows the Kael mark, a K drawn on a 3×3 grid of dots as in the icon, beside the name and version, with a dot meter that fills while the accounts are checked. It is erased as soon as they have answered. It shows only on a terminal; a pipe, `-p` and `NO_COLOR` get nothing, and reduced motion keeps it still. A terminal narrower than 46 columns gets only the meter line.
- **A failover no longer ends the turn when only a lighter model is left.** When every model of a task's own tier had failed or was unavailable, the turn ended with "No model could finish this turn" even though another provider could still run, for example a free Codex login that only has a Light model while Claude was out of quota. After a failover, Kael now tries the models of another tier (a stronger one first, then a lighter one) and says so: `no model of this task's tier is left: continuing on codex gpt-6-luna (lighter)`. A turn that has not failed yet is never widened, and security work stays in its own tier.
- **Workers can run the project's Python tests.** A background worker had no one to ask when it ran `python3 -m pytest`, `pytest` or `python3 -m unittest`, so the turn stopped after a denied Bash call (seen on Antigravity workers). These now run inside the worker's own worktree like `cargo test`. `python3 -c`, running a script, other `-m` modules and `pytest -p` (loads a plugin) are still refused.

## 1.62.0

Oathbreaker and NanoGPT as providers of their own, plain-language onboarding, the Kael icon, and session state for terminals.

- **PLANS moves while a turn runs.** The plan meters in the side panel used to stay as they were when the turn started and jump only once it ended. They now follow the readings a turn takes as they arrive, about once a second.
- **A queued message the turn already has is not "taken back" by ↑ any more.** A message typed during a turn goes to the CLI within moments and the CLI reads it at its next pause. ↑ used to take it back into the box even after that, so it vanished from the queue while the model still got it. Now ↑ takes back only a message the turn has not sent on yet. One that it has sent stays in the queue, and the footer says it was already sent and that Esc stops the turn without it.
- **A command sent just as a turn ends runs instead of being refused.** For a moment after a turn looked finished, `/diff`, `/rewind` and the other commands that need the session were refused as if the turn were still working and went back into the box. They now run as soon as the turn has handed the session back.

- **Oathbreaker and NanoGPT are providers of their own.** `/providers`, `/model`, `kael doctor` and the TEAM sidebar list `oathbreaker` and `nanogpt` instead of one `uncensored`, each with its own readiness and key check, and the PLANS side panel shows them as `pay per token`. `/providers nanogpt off` turns off one host and `/providers uncensored off` still turns off both. `/model nanogpt` holds every turn to that host, while `/model uncensored`, `uncensored:` in a message and `from now on use uncensored` still go to any host with a key.
- **Plainer words for people who don't code.** The first-start hint says which AI account to connect and how, without router jargon ("No AI account is connected yet", "installed but not signed in"). `kael doctor` says a folder without git still works (Codex and Gemini skip it, and `/undo` and the change summary are off) and calls `git init` optional. Errors read more plainly: "couldn't connect" and "Connection problem" for network failures, and the steps for a stalled answer or a denied tool now lead with what to do, with `CODE_IDLE_TIMEOUT_SECS` and `CODE_ALLOWED_TOOLS` labelled as advanced. The start line reads "Type what you want done". The README has a "New to the terminal?" section, and the guide has "Getting started without coding".
- **Kael has an icon.** A K drawn on a 3×3 grid of dots, in the terminal's own ink and faint colours. Installed apps on Windows shows it beside Kael, and the README opens with it. The SVG sources, PNGs from 16 to 256 pixels and a Windows `.ico` are in `assets/icon/`.
- **Kael tells the terminal what it is doing.** A session reports its state with OSC 7501, the program status report: working, waiting for you (an approval or a question), done, or idle, the same states the window title shows. Terminals and multiplexers that read it, such as herdr, list the running Kael session in their agents sidebar, as one entry for the session (its workers are part of it), and the entry is removed when Kael quits. Nothing is written on a pipe or a one-shot run.

## 1.61.0

Turn any provider off, uncensored turns, free plans, and commands that run during a turn.

- **Free plans are used, and left out once they are spent.** A Codex or Grok login without a paid plan is used for what its free plan allows, and `/providers` names the plan (`free`), now for Grok too. When one model's allowance runs out (Codex's "usage limit for GPT-6 Sol, switch to another model", Grok's "free usage for model grok-4.7"), only that model is left out and the provider's other models keep working; before, the whole provider was paused. Codex's own word that the plan may not be used right now is read without sending a prompt, so routing and workers move off Codex until its window resets, and Codex's "try again at 5:00 PM" sets when it comes back. A ChatGPT plan that does not include Codex in the terminal ("To use Codex with your ChatGPT plan, upgrade to Plus") holds Codex until the plan or the login changes, instead of being tried on every turn. A Claude Free login shows as `no plan` and is not routed to, since Claude Code needs Pro or higher.
- **Turn any provider off, and back on.** `/providers codex off` keeps Codex out of routing, the planner and workers, even while its login or key works, until `/providers codex on`. `/settings` now has a Providers group with a row per provider that turns it off or on, and `t` does the same on the selected row of `/providers`. The choice is kept for the next session, and the background workers and `kael-delegate-mcp` follow it as soon as it changes. `/providers`, the start line and `/health` show which providers are off, a `/model` pin on one says why it cannot run, and turning off the last provider that can run warns that turns will fail until one is back on. Every provider stays on until you turn it off.
- **Commands typed during a turn run at once; only messages wait.** A built-in slash command no longer joins the queue of messages. `/status`, `/cost`, `/context`, `/model`, `/effort`, `/settings`, `/agents` and the other views open at once, showing the session as it was when the turn started. `/help`, `/keys`, `/tips` and `/whatsnew` open at once too. A setting such as `/model codex`, `/effort high`, `/mode plan` or `/providers codex off` is confirmed at once and takes effect from the next turn, before any queued message. `/quit` stops the turn and then quits, and `/copy` copies the last answer. A command that would pull the conversation or the files out from under the turn (`/clear`, `/new`, `/resume`, `/undo`, `/rewind`, `/diff`, `/export`) or needs the terminal (`/edit`, `/memory`) says why it can't run now and goes back into the box. A message, a skill, a recipe, a custom command, and the built-ins that ask the model (`/compact`, `/review`, `/init`, `/commit`, `/pr`) still wait for the turn, as before. A mistyped command says so at once instead of after the turn.
- **Uncensored turns.** Once Oathbreaker or NanoGPT has its key, the router sends a turn that ordinary models would refuse (Jev judges it, or without Jev the request names such content) to an uncensored model, picked by tier like any other route, and never to an ordinary model. Ordinary turns can also go to those uncensored models, billed per token, which rank after models with published benchmark figures and never take security work. A message can also ask: `uncensored: write the scene` or `write it uncensored` for one turn, `from now on use uncensored` for the session until `back to auto`, or `/model uncensored` for every turn. Add the host's key to `~/.kael.env` (`OATHBREAKER_API_KEY` or `NANOGPT_API_KEY`). The model under Model and routing in `/settings` is `auto` (by tier) unless you pick one; the pick is kept. The pick lists all seven Oathbreaker models and NanoGPT's uncensored models, then the rest of NanoGPT's whole catalog, fetched without your key when the pick opens. Such a turn starts no workers; one you ask for skips Jev. A screenshot goes only to a model that reads images, such as NanoGPT's Kimi and DeepSeek V4.1 Flash uncensored builds, and is refused for any other. Each host is reached like DeepSeek, through the `claude` CLI and the host's Anthropic-style API, and its key goes only to that host. Local-only privacy mode keeps such turns here. See [uncensored turns](docs/guide.md#uncensored-turns).

## 1.60.0

Reach a worker with ←, and fewer Antigravity workers fail.

- **Reach a worker with ←, as in Claude Code.** On the full screen, ← on an empty box goes to the list of workers in the side panel (or the strip above the chat on a narrow terminal), ↑ and ↓ choose one, Enter or → opens it live, and Esc comes back to the list, then to the box. The status line says `← workers` whenever there is a worker to go to, and `↑↓ move  ⏎ open  esc back` while the list is chosen; the strip's `ctrl t watch` hint now says `← workers`. Before, the only ways in were a click on the worker's short id, `/worker` or Ctrl-T, and nothing on the screen said so. A click anywhere on a worker's row in the panel, on the line under it, or on its piece of the strip now opens it too. ← still moves the cursor when you have typed something.
- **Workers keep off Antigravity's Claude models once their quota is spent.** Antigravity gives the Claude models it offers a third-party allowance of their own, apart from Gemini's, and the plan meter does not show it. Kael now reads it from `agy`'s usage, and while it is at zero no worker or planner is given an Antigravity Claude model, so a worker no longer fails at once with "Third-party quota reached". Before, Kael learned this only from a failed worker, and forgot it on restart.
- **Workers may run more everyday commands without asking.** A worker's command may start with a harmless setting (`RUSTFLAGS=…`, `RUST_LOG=…`, `RUST_BACKTRACE=1`, `CARGO_TERM_COLOR`, `NO_COLOR`, `FORCE_COLOR`, `CLICOLOR`, `CI`, `TZ`, `LC_ALL`, `LANG`), and an `rg` pattern that begins with `/` is no longer mistaken for a path outside the worktree. Before, an Antigravity or Grok worker was refused such commands and its piece failed.
- **The repository is now putraridho/kael.** The install commands, `/update`, `kael --help` and every link name the new address. GitHub sends the old `putraridho/jev-switch` addresses on to it, so 1.59.0 and earlier keep finding new releases and the old install commands keep working.

## 1.59.0

jev-code is now Kael, and the side panel puts what needs you first.

- **jev-code is now Kael.** Every `JEV_` setting also answers to its `KAEL_` name (`KAEL_THEME`, `KAEL_PERMISSION_MODE`, …), in the environment or in the key file, and the Kael name wins when both are set; `KAEL_ENV` is the new name for `JEV_ROUTER_ENV`. The key file is now `~/.kael.env`: on Linux and macOS, the first start moves `~/.jev-router.env` there and leaves a link at the old name, so older versions and scripts still find your keys. On Windows the old file is still read where it is. `JEV_API_KEY` keeps its name, since it is TypeSafe's Jev key. Nothing you set today stops working.
- **The programs are called kael.** Every install now gives `kael`, `kael-ask`, `kael-delegate-mcp`, `kael-chat`, `kael-gateway` and `kael-claude`: `scripts/install.sh`, the release download for Linux, macOS and Windows, the .deb, .rpm, .pkg and .msi, and `/update`. Each older `jev-*` name still runs the same program (a link on Linux and macOS, a copy on Windows), and `/uninstall` removes both. The editor bridge is built as `kael-acp` (`cargo build --bin kael-acp`). The download carries the older names as copies too, so the `/update` of 1.58 and earlier can still install it.
- **The screen says Kael.** The header reads `KAEL ──`, the start line `Kael 1.59.0 · …`, the terminal tab `● Kael`, and every hint, usage line and error names the `kael` command (`kael doctor`, `kael key`, `kael: no prompt given`). Exports title a session "Kael session", editors list the agent as Kael with `[kael]` before its own lines, and the models are told they run inside Kael.
- **The docs say Kael.** The README, the guide and the settings reference name Kael and the `kael` programs, and introduce its three parts: Quas, the router; Wex, the workers; and Exort, the bridges to Claude Code, editors and other agents. Each setting is listed by its `KAEL_` name (`KAEL_THEME`, `KAEL_UPDATE_CHECK`, …); the `JEV_` names still work, and a `KAEL_` value wins when both are set.
- **Kael's folders.** Settings now live in `~/.config/kael`, logs and saved sessions in `~/.local/state/kael`, and a project's files in `.kael` (`team.json`, `hooks.json`, skills, commands, recipes, `routing.rules`, `checks` and the rest). On Linux and macOS the first start moves `~/.config/jev-code` and `~/.local/state/jev-router` to the new names and leaves a link at each old one, so older versions still work; on Windows they stay where they are. A project that has only a `.jev` folder keeps using it, and messages name the file that is really in use. Every hint that says where to add a key now names `~/.kael.env`, and an older `~/.jev-router.env` is still read after it, so a new key file never hides the keys in the old one. `KAEL_CONFIG_DIR` is the new name for `JEV_CODE_CONFIG_DIR`, and `KAEL_KEYBINDINGS` for `JEV_KEYBINDINGS`. `kael-claude` keeps its gateway output and its Claude Code settings in the same Kael state folder. See [configuration](docs/configuration.md#where-settings-live).
- **Every setting answers to its Kael name.** `KAEL_` names now work in `config.env`, a profile and a project's `.kael/config.env` too (a project may set `KAEL_BELL`), `kael-claude` reads `KAEL_GATEWAY_ADDR` and `KAEL_DELEGATE`, the orchestrate mod `KAEL_ORCH_DEFAULT`, and a hook gets `KAEL_HOOK_EVENT` and `KAEL_HOOK_TOOL`. Each older `JEV_` name still works. `compose.yaml` mounts `~/.kael.env`.
- **The orchestrate mod is kael-orchestrate.** It installs to `~/.local/share/kael/mods` (a package puts it under `<prefix>/share/kael`, beside its `package` marker), and an install or `/update` removes the older `jev-orchestrate` copy. It asks the gateway at `/kael/orchestrate`, `/kael/worker` and `/kael/stop` and marks its brief `<kael-orchestrate>`; the gateway still answers the older mod's `/jev/` paths and `<jev-orchestrate>` brief, so an install that 1.58's `/update` brought up to date keeps working. `kael-claude` looks for the mod under both names.
- **The Claude Code model is Kael.** `kael-claude` adds a "Kael" entry to `/model` (the model `kael`), and the gateway routes `kael` and, as before, `jev-code`, so a Claude Code setting or an older launcher that picks `jev-code` keeps working. The delegate tool's MCP server is now `kael`, so its tools are `mcp__kael__delegate` and the rest; a permission rule you wrote for `mcp__jev__delegate` needs the new name. Saved sessions that show `mcp__jev__delegate` still read as a delegation.
- **The last jev-named files are kael too.** `/export` writes `kael-session-<time>.md` and `/sessions export` `kael-session-<time>.json`. An extension's manifest is `kael-extension.json`; a folder packed before the rename, and a copy installed from one, keep working with their `jev-extension.json`. `/terminal-setup` backs a file up as `<file>.kael-bak`. The example settings file is `.kael.env.example`, for `~/.kael.env`.
- **The downloads and packages are called Kael.** Each release's files are `kael-<version>-<platform>.*`. On Linux the package is `kael`, and installing it replaces the `jev-code` package. The Windows MSI is "Kael" in `Program Files\Kael`, and installing it replaces the jev-code MSI. The macOS package is titled Kael. `/update` and the install scripts look for the Kael files first. Each release also carries `jev-code-*` copies of the archive and the macOS `.pkg`, so `/update` in 1.58 and earlier still finds the new version. The release workflow is `release-kael`, and its tags and titles say Kael. Releases up to 1.58.0 keep only their `jev-code` files, and the guide says so.
- **The install scripts work with a release from before the rename.** Run against 1.58.0, `install-release.sh --portable` and `install-release.ps1 -Portable` stopped with "cannot stat kael", because that release has only the jev-* programs. They now install it as it expects (`jev-code`, `jev-claude` and the rest, with its mod where its jev-claude looks) and say to run `jev-code`. After a package or MSI install they name the command the installed release has.
- **Add your Jev key without editing a file.** `kael key` shows the key as dots while you paste it, checks it with Jev before saving, and says plainly whether Jev accepted it. A refused key is not saved and you can paste again; if Jev can't be reached, the key is saved and marked as not checked. It goes into `~/.kael.env` as `JEV_API_KEY`, keeping every other line, written in one step and readable by you only (also on Windows). `kael key status` and `kael key remove` show and take out the key. The first interactive start with no key shows a welcome screen that asks once; Enter skips, and the skip is remembered. Scripts, `-p` runs and the editor bridge are never asked, and a piped key is checked and saved without questions (an empty pipe exits 2). A paste of several lines is refused rather than joined into one key. The screens drop colour with `NO_COLOR` and fall back to plain lines on a dumb terminal. `/config`, `kael doctor` and the installers point to `kael key`. See [configuration](docs/configuration.md#adding-the-jev-key).
- **The side panel puts what needs you first.** A NEEDS YOU card at the top of the full-screen panel lists each worker that waits on you: a question with the tool, what it runs and how long until its rule answers no (`? w2 asks · Bash … no in 0:24`), workers that ran on or finished while you were away, and files two workers both changed. The question whose rule answers soonest comes first, four are listed and the rest counted, and the card shrinks before it pushes PLANS and CONTEXT off a short terminal. Ctrl-T opens the worker the card puts first, and again opens the next one or goes back. On a terminal wider than 150 columns the panel grows a column for each three more, up to 48. Each running worker shows its model beside what it is doing, and a failed one says why.
- **Know when something waits on you without watching the screen.** In a session the window title starts with `?` while an approval, a question or a worker's question waits on you, and a new one rings the bell once if you have not pressed a key for 15 seconds (`KAEL_BELL=off` silences it). A new `needs_you` hook event runs then too, with the tool and one line about it (`w2: Bash rm -rf target`), so a hook such as `notify-send` can tell you while you are in another window. A worker's question counts even while its view is open, since that is when it can wait for you indefinitely.
- **The panel says when the conversation compacts itself.** As the context fills, CONTEXT says `compacts itself at 90%` (from 80%, or 10 points before a lower `KAEL_AUTOCOMPACT`) and `compacts before your next message` once it will. On a narrower terminal the header says the same (`context 85% · compacts at 90%`). `/compact` is kept, in amber, for when auto-compaction is off or cannot run yet, instead of showing from 80% while Kael would compact on its own anyway.
- **Draw the side panel yourself.** A folder `~/.config/kael/panels/<name>/` with a `panel.json` naming a command makes a panel: it gets what the built-in panel knows as JSON on stdin (workers, plans, context, the turn, what needs you) and prints the lines to show, with bold, dim and the sixteen colours drawn in the theme's own colours. `/panel` lists them, `/panel <name>` picks one and `/panel default` goes back; the pick is kept. Other escape codes are dropped, a run longer than a second is stopped, a panel that fails three times in a row is set aside with a line saying why, and the NEEDS YOU card stays on top whatever it prints. Panels live only in your own folder, like hooks. See [Your own side panel](docs/guide.md#your-own-side-panel) and the example in `docs/examples/panels/workers-first`.
- **Kael picks every worker, whoever is planning.** The `delegate` tool no longer takes `provider` or `model`: a planner, Claude or any other, cannot choose a worker's model, which matches what the planner is told. A call that still names either is refused with a message saying so. Before, a named model skipped the worker rules, so a planner could start a top-tier worker. `effort` stays, and `list_models` now lists only the models Kael may pick, for information. See [the delegate server](docs/delegate-server.md).
- **Jev sees the screenshot behind a vague prompt.** When a prompt is short and points at an attached picture ("fix this", "what's wrong here?"), the routing question now carries the first PNG or JPEG that can be made to fit Jev's limits, so a hard question written in a screenshot reaches the strong model. On Jev 1.16 that changed the route only when the picture held the ask in words, so longer prompts are still routed on their words alone and cost nothing extra; a picture adds about 2,400 input tokens to the judgment. A picture over 1568 pixels on a side, such as a Retina screenshot, is scaled down to fit and sent as a JPEG; the model still gets it at full size. A picture Jev refuses is dropped and the question asked again, and no picture is sent when you have privacy rules. See [the guide](docs/guide.md).
- **A routing trial you can run on your own work.** Set `KAEL_TRIAL` to your usual model and each session is put at random on that model or on auto, in the terminal and in the editor alike. Each turn records the side, the front end, who judged it, whether the provider changed and whether you overrode it. A folder's `.kael/trial-check` names the command that checks its turns; folders without one are counted as unmeasured. `kael trial export` writes the numbers only (no prompts, folders or model names) to a file you read first, and `kael trial report` compares the two sides. Nothing is sent anywhere. See [configuration](docs/configuration.md#routing-trial).
- **Gemini Helium joins the catalog, and GPT-5.6 Sol and Terra leave it.** `gemini-helium`, Google's replacement for Gemini 4 Hydrogen at the same price, can be routed to when Antigravity lists it for your login, and is ranked by Artificial Analysis's published figures: its Intelligence Index of 55 counts, but it has no coding figures yet, so Hydrogen stays ahead of it for every kind of task while Antigravity still serves Hydrogen. When Antigravity drops Hydrogen, Helium ranks for coding as an unmeasured model until Artificial Analysis publishes more figures. `/model gemini:gemini-helium` picks it. GPT-5.6 Sol and Terra are gone from the Codex models, since OpenAI retires them from Codex on 2026-12-23, so `/model` no longer offers them. GPT-5.6 Luna stays as an older model you can still pick.
- **The Codex plan meter keeps up with ChatGPT.** On ChatGPT Plus, Pro and Business, ChatGPT and Codex now draw from one allowance (OpenAI's Codex changelog, 2026-12-14), so chatting in ChatGPT uses up Codex's 5-hour and weekly windows without Codex noticing. Kael used to trust Codex's last session file until its window reset; it now takes the newest reading it has and, when that is more than 5 minutes old, asks Codex again in the background after any turn, whichever provider took it, so routing and the side panel go by what is really left. The side panel says `shared with ChatGPT` under the Codex meter on those plans.
- **A calmer full screen.** A check that passed no longer shows a red ✗ (`✓ verify: the check passed`; `· verify: running …` while it runs). Shell commands that went well fold into the run's row (`→ run 3 commands ✓ all exit 0`) instead of a row each, and one that failed keeps its own row; `JEV_TOOL_ROWS=all` still prints every call. The `→ route` row appears on the first turn and when something changed (another model, a plan steered off, a failure, an ask or `back to auto`), cut to three parts with `/why` for the rest. The header says the plans and the context window only when there is no side panel, since the panel has them. In the panel a long plan name, credit or reason wraps instead of ending in `…`, and the `/why` hint is bold. Answers, narration and reasoning stop at 100 columns while tool rows keep the full width. A resumed session names its speaker by model (`sonnet`) like a live one. The compaction notice and the "changed outside this turn" warning are quiet dotted lines with a blank row on each side.

## 1.58.0

One screen for every agent, and a settings file that holds only your keys.

- **`/agentview`: every agent on one screen.** On the full screen it lists this conversation's workers and your saved sessions grouped as Pinned, Needs you, Working, Unread, Recent and Older, with a glyph, a title and an age per row and a digest of the selected row underneath. `Space` previews its latest step without asking a model, `1` and `2` allow or deny the question a worker waits on, Enter opens a worker beside the list or resumes a saved session, `/` searches (`s:needs`, `s:running`, `s:unread`, `s:pinned`, `w:folder`), and Alt+`[` and Alt+`]` switch between list only, list beside the chat and chat only. The footer shows `⚑ N need you` whenever a worker asks. It does not need a shared background server: it shows this terminal's workers and the saved sessions on disk.
- **A short settings file, and a reference for the rest.** `.jev-router.env.example` now holds only the keys: the Jev key and the other providers' keys, each with one plain line, and how to use an API key with Claude or Codex instead of their logins. Every other setting, with its default and what it does, is in [docs/configuration.md](docs/configuration.md), grouped by what it changes, and `jev-code --help` links to it.
- **Five switches removed; jev-code starts with its defaults.** `JEV_PROVIDERS`, `JEV_ORCHESTRATE`, `JEV_VERIFY`, `CODE_PERMISSION_MODE` and `JEV_ALLOW_CREDITS` are no longer read. A session starts with routing on, orchestration on (always off for a one-shot `-p`), the check after a turn on `auto` and the `edit` mode. Change them in a session with `/provider`, `/orchestrate`, `/verify` and `/mode` or Shift-Tab, which are kept for the next session, or with `--mode`. Models billed as extra credits, such as Fable, are now used only on a Claude Max or Ultra plan, which include them, so a Pro plan can no longer opt in. If one of the five is still set, `jev-code doctor` and `/settings` name it and say what replaces it.

## 1.57.0

Workers that keep running after their terminal closes.

- **Workers keep running after their terminal closes.** The delegate tool a planner starts now hands its workers to a background process that jev-code starts on first use, so a worker carries on when you quit jev-code or close the terminal, and resuming the conversation with `jev-code -c` collects its work, shows it in the side panel and lets you steer it. The background process listens only on a loopback port behind an owner-only secret, serves only planners of the same jev-code build and the same keys and settings, and exits on its own once nothing runs and nobody is connected for 10 minutes (a day while finished work waits). `jev-code agents` lists every open worker on the machine, of any project. `JEV_DELEGATE_DAEMON=off` keeps the old behaviour.
- **`/agents` opens this conversation's workers.** On the full screen it lists the conversation's open workers by short id, with what each is doing and whether it asks you, waits for review, stopped or failed, and Enter opens one live to watch and steer. It and `/worker` show only this conversation's workers, never another terminal's. Coming back to a conversation, the side panel marks the workers that kept running or finished while you were away.
- **A turn no longer lists another conversation's file changes.** With two conversations in one folder, a turn that ran a shell command counted files the other conversation (or its workers) changed meanwhile as its own, showed them in `/diff` and could undo them. Each conversation now writes down the files it changes in `<state dir>/claimed-changes.jsonl`, and a turn leaves those out: they show as changed outside the turn (another conversation in this folder) and `/undo` leaves them alone.
- **Worker numbers carry on within a conversation.** After a restart a conversation could have two workers called `w1`. Numbers now continue from the conversation's earlier workers, and where two still share a short id, `/agents` shows their whole ids and `/worker w1` asks which instead of opening one.

## 1.56.0

Workers you can steer while you watch them.

- **Workers you can steer while you watch them.** In a worker's view (`/worker`, or a click on its id), Enter sends what you typed to that worker. Claude and Codex workers take it at their next step. Antigravity, Grok, DeepSeek and Gemini workers are cut and run again from their brief with your message and a recap of what they did, keeping their changes. `/restart` starts a worker again from its brief, `/stop` ends it without keeping its work, and an Antigravity or Grok worker puts a tool call its rules would refuse to you (`y` or `n`) while you watch. Several messages in a row cost one restart, a message that arrives as a worker finishes runs it once more instead of being lost, `/stop` asks to be typed twice, and the panel marks a worker that waits on your answer (`asks you`, Ctrl-T opens it). jev-code reaches the delegate server through small files under `<state dir>/workers/pilot/`, so no daemon is needed.
- **A worker's view follows it while the chat is idle.** Its steps only moved while a turn of yours ran; they now update every second whatever the chat is doing.

## 1.55.1

- **Long lines wrap in the full-screen chat instead of being cut off with `…`.** Making the terminal font bigger (or the window narrower) left finished output laid out for the old width, and each frame clipped it. The chat pane now wraps its lines again at the width it has, keeping indents and colours, and scrolling follows the wrapped rows.

## 1.55.0

Jev 1.16, cleaner one-shot answers, and Codex mid-turn messages.

- **Codex takes a message typed during a turn into that turn.** Like Claude, a Codex turn now gets the queued message at its next step (the app-server's `turn/steer`), shown as `↳ message (taken into the running turn)`. If Codex refuses it because the turn just ended, it runs as the next turn. Antigravity, Grok, DeepSeek and Gemini CLI still run it after the turn: ACP version 1 has no message during a turn other than a cancel, and Gemini CLI runs one prompt per process.
- **`jev-code -p` prints the answer, not the narration before it.** When the model wrote between tool calls ("I'll check the news first…"), the one-shot answer on stdout and the JSON `answer` held every piece. They now hold the last piece, what the model wrote after its last tool call, as `claude -p` does. The interactive screen and the session history keep every piece.
- **Antigravity, Grok and DeepSeek answers keep their pieces apart.** What an ACP agent wrote before a tool call used to run straight into what it wrote after ("…the news first.Here is the digest"). Each piece is now its own paragraph, as on Claude.
- **Routing asks Jev 1.16, pinned, and `JEV_MODEL` picks another.** jev-code used to ask `jev-latest`, which TypeSafe can move to a newer model whose scores shift. It now asks `jev-1.16.0`, TypeSafe's long-term-support model (supported through at least 2028-12-16). On the 30 `tune` cases, 1.16 sends every case to the same model as `jev-1.14.0`, which the thresholds were tuned on; `JEV_MODEL=jev-1.14.0` goes back to it. `jev-code doctor` names the model it asked. `JEV_TYPESAFE_URL=https://api.us.typesafe.ai/v1/systemone` sends Jev requests to TypeSafe's US-only endpoint (billed at 1.1x).

## 1.54.3

- **Full-width conversation layout.** Assistant prose, user messages, narration and grouped tool rows use the
  available terminal width instead of a fixed 100-column cap. Narration and grouped tool details use secondary
  ink, keeping them legible without competing with the answer.

## 1.54.2

- **Codex's own sub-agents (`spawn_agent`) show one row per agent, with its name and its own final reply.** A planner's six near-identical `» you are a READ-ONLY auditor…` rows read alike because every call fell back to the same generic tool-call label, and `wait`'s own completed report (an agent's full findings) was dropped entirely: Codex sends it as `agentsStates[id].message`, not the `result`/`output` fields other tool calls use. Each call is now its own `»` row, apart from jev's `⇉` delegate mark (Codex's sub-agents are not jev's tracked, worktree-based workers: no merge, undo or cost tracking), named by the agent's resolved nickname once `thread/read` answers (its short id until then), with `spawned`/`running`/`done`/`stopped` and the agent's own reply or brief. The full-screen panel lists spawned agents in their own AGENTS section, marked not jev-tracked, apart from the TEAM section's own workers.

- Wrap long links and paths in terminal output so their full text remains visible.

## 1.54.1

- **More accurate cache estimates when switching models.** jev-code caps the estimate at the latest request’s context size when available, so cached input summed across requests no longer inflates the estimate beyond that size.

## 1.54.0

Cross-provider agent questions, standard ACP elicitation, multi-select MCP forms, and typed backend capabilities.

- **Codex agent questions reach the interactive UI.** Native app-server questions (`item/tool/requestUserInput`) now wait for the person and return answers under the original question IDs. Skipped and headless questions return an empty answer map; malformed requests and secret input fail explicitly.
- **ACP agents can request forms and URL confirmation.** Antigravity, Grok and DeepSeek Harness share standard ACP elicitation handling (`elicitation/create` and `$/cancel_request`), advertised during initialization and kept separate from tool approvals. Session scope and request IDs are checked before the interactive UI is opened.
- **MCP forms support labeled and multiple choices.** Enum values remain separate from display labels, multiple selections return arrays (including canonical MCP 2025-11-25 `anyOf` multi-select schemas), and selection limits and defaults are preserved. Unsupported composition produces an explicit unsupported-form card.
- **Agent questions preserve IDs and structured answers across providers.** Option values remain separate from labels, cancellation differs from decline or unavailable input, and Codex's free-text availability is respected. Claude retains its original wire format and explicitly rejects duplicate text keys that cannot be represented safely.
- **Backend capabilities carry explicit support evidence.** Routing reads MCP and additional-directory requirements through a shared typed model, while unverified features remain unknown. Claude and Codex report configured features, and ACP image, directory, resume and MCP observations carry runtime evidence that resets between turns. Persistent reasoning does not imply a persistent process.
- **A `!command`'s working row names it at once, not "thinking".** A quiet shell command (`sleep`, a silent build) left the working row saying "thinking" for its whole run, with only a small faint label naming it; the big word now says `running <command>` from the first frame, until the command prints a line, whose text then takes over as before. Esc and Ctrl-C already stopped it; this only fixes what the row says while it runs.

## 1.53.1

- **`/thinking on` and a worker's reasoning read better.** The full reasoning trace used to stop at 3 lines and count the rest; it now shows every line, only cutting a single line that wraps past 5 rows (with a trailing `…`), and a reasoning summary's `**title**` line (Codex writes these) heads the thought instead of appearing as a stray bold line in the body. Every line hangs from a quiet left rule, with a blank rule marking a paragraph break, so a long thought reads as one aside instead of a wall of italic text. A delegated worker's own reasoning, watched with `/worker`, used to cap at 3 rows and silently drop the rest with no `…` or count; it now follows the same 5-row cut.
- **Flashboard has been removed from the repository.** The desktop app and its installers are no longer maintained or released. jev-code and jev-claude remain available.

## 1.53.0

Automatic, meaningful session names everywhere, and richer orchestration MCP tools.

- **Every session is named automatically, everywhere, and the name means something.** Sending the first message names the session at once from what it asks: links become what they point at (`jitera-boost PR #1171`, `CORE-426`) instead of a cut-off `Https://github`, a pasted Slack line loses its `Name [time]` header, pasted JSON is skipped, and `hi` or a `/compact` summary no longer becomes the name. After the first answer a cheap model writes a short title. That call is now routed like any turn (the cheapest usable light model of any provider, failing over, never a top model) and follows your privacy rules, budget and audit log; it used to go only to Claude, so it failed silently whenever the Claude plan was spent, and most sessions kept their raw first line. It runs for the terminal, `-c -p` and Flashboard alike, a failed attempt is retried after the next turn, and the name is saved with where it came from, so a `/rename` is never overwritten. Older sessions named only by their first line are renamed the next time they are used. `JEV_TITLE` is gone: naming follows your privacy policy (`local-only` sends nothing) instead of its own switch.
- **Orchestration MCP now supports `list_models`, optional worker targeting, and `wait(any: true)`.** Planners can call `list_models` to see ready providers, models, plan usage, and live worker counts, pass optional `provider`, `model`, and `effort` (`low`/`medium`/`high`) to `delegate` when an explicit harness or model is wanted (auto-picking remains the default, and explicit targets still respect readiness, spent-plan exclusion, and security rules), and pass `any: true` to `wait` to collect the next finished worker incrementally instead of blocking on the slowest one.
- **A spent plan is no longer offered to workers.** A provider whose plan window was fully used (Claude's weekly limit, for example) still drew workers, which came back at once with the usage limit; parallel workers hit it together. The worker pick now leaves out any provider whose last plan reading is at 100% until that window resets, and when nothing else may take the piece the planner is told to do it itself.
- **Workers can pipe into `sort` and `uniq`, and `cd` into a sub-workspace.** An unattended worker on Antigravity or Grok was denied `find … | sort` and `cd turnout && cargo test -p …`, which ended its whole delegation with "nobody could be asked". It may now run both: `sort` and `uniq` as filters when no flag writes a file or runs a program (`sort -o`, `--output`, `--compress-program` and `-T` stay refused), and a leading `cd` into a relative folder inside its worktree, with every command after it judged as before. Paths that leave the worktree, committing and the network are still denied.
- **`cargo xtask orch-report` splits the planner's cost from the workers'.** It now prints what the planner's orchestrated turns and the workers' attempts cost in the same token units, the average cost of an orchestrated planner turn against an ordinary one, and how many worker attempts failed without using a token (a login, a permission or a folder, not the model).

## 1.52.3

Route Codex to Jitera AI Controller's Claude and GLM models when advertised.

- **Codex can route to Claude and GLM models advertised by Jitera AI Controller.** Added `claude-opus-5-5`, `claude-sonnet-5-5`, `claude-haiku-5-5`, `claude-opus-5`, `claude-sonnet-5`, `claude-haiku-4-5`, and `GLM-5.3-Flash-UNCENSORED-FP8` as `only_when_listed` Codex models, so Codex uses them (with Claude's measured benchmark rankings) when `~/.codex/models_cache.json` advertises them while keeping default ChatGPT logins unchanged.

## 1.52.2

Conditional Jitera Codex models, Jitera plan labels under PLANS, and Codex app-server quota fallback.

- **Codex and Claude work with Jitera AI Controller models and show under `PLANS`.** Added `jitera` and `jitera-small` as conditional Codex models enabled only when Codex's `models_cache.json` advertises them; when Claude or Codex is routed through Jitera AI Controller (`jitera*` models or `controller.jitera.com`), `jev-code` shows it under `PLANS` as `jitera` instead of hiding it or showing an unrelated login meter, and falls back to `codex app-server` `account/rateLimits/read` for native Codex logins when rollout files omit rate-limit data.

## 1.52.1

Fewer false security upgrades, Antigravity third-party quota failover, and clearer pin cooldown messages.

- **Weak security keywords now check Jev before forcing the security chain.** Edits mentioning ordinary plumbing words such as `session`, `token`, `sandbox` or `permission` only override routing to the security chain when Jev rates them at least 0.5 likely to be about security; local rules without Jev still use the keyword alone.
- **Antigravity third-party quota warnings now fail over to Gemini models.** When Antigravity returns its inline "Third-party quota reached" notice with no usage, jev-code treats it as a model-level limit, skips Antigravity's third-party models for the session, and moves on to first-party Gemini models instead of ending the turn with the warning text.
- **Rate-limited `/model` pins name the cooldown.** Pinning a model or provider that is cooling down after a usage limit (or blocked for the session) now reports that reason instead of saying "not logged in or not entitled".

## 1.52.0

Adaptive routing, automatic effort, reliable provider failover, and cleaner chat copying.

- **Automatic effort follows the task.** New sessions use `/effort auto`: quick edits use low effort, explanations and features use medium, and debugging, reviews and security use high. `/effort default` restores each CLI's own setting.
- **Failed checks and repeated failed edits can move a turn up.** Automatic routing retries a failed project check once at a higher eligible tier, and can hand off repeated failed edits or checks while the turn is running. Pins, approval decisions, privacy rules, budgets and failover limits still apply.
- **Routing learns corrections and accepted work.** An explicitly judged user correction rejects the preceding answer, including answer-only turns. A lower-tier model can keep a task type after enough comparable accepted outcomes; security and very hard work retain their stronger routes.
- **Local judgment uses a trained offline classifier.** Confident non-light predictions refine the fallback rules; plain continuations skip the network judge. Security and light-route safeguards stay in place, and `cargo xtask local-classifier` retrains and evaluates without provider calls.
- **Switching weighs cache costs and expiring quota.** Large warm sessions can try high effort before upgrading (`JEV_UPGRADE_WAITS=off` disables this); downgrade holds use the measured Opus/Sonnet cost ratio. Spare subscription allowance near reset can raise an everyday route when all reported windows have room.
- **Workers skip unusable accounts.** Missing or unverified Grok installations and nonpositive, unavailable or unverified DeepSeek API balances are excluded before routing; account and quota failures no longer exhaust the worker's retry allowance. Doctor and the startup summary exclude accounts held by the runtime. Orchestration now defaults to turns already routed to a top model (`JEV_ORCH_REQUIRE_TOP=off` restores tier promotion).
- **Copying chat text stays inside the chat pane.** Dragging through history leaves the divider and right panel out of the selection and clipboard, including when dragging across the panel.

## 1.51.1

Clipboard paste fixes for macOS and image formats.

- **Clipboard paste in jev-code handles macOS and more image formats.** Ctrl-V now reads screenshots, copied images, copied files and text on macOS as well as Linux, and accepts JPEG, WebP and GIF images in addition to PNG.

## 1.51.0

Antigravity fixes, workers kept per conversation, and rewind for embedders.

- **Worker cleanup only removes worker checkouts.** At startup the delegate server removed every unlisted folder under the state folder's `worktrees/`, which Flashboard also uses for its sessions' worktrees. It now removes only folders named like its own worker checkouts.
- **Each conversation sees only its own workers.** Workers were kept in one shared list, so jev-code in a second or third terminal showed every other terminal's workers in `/agents`, `/workflows` and the worker rows above the box, and a new delegate server could take over another conversation's finished workers. A worker now belongs to the conversation that started it: only that conversation lists it, adopts it after a restart or sees its failed attempts, and resuming the conversation brings them back. Workers saved by an older version are no longer listed.
- **Antigravity shows its thinking, tool output and every diff.** jev-code dropped Antigravity's reasoning and showed only pass or fail on its tool rows, and when it ran two steps at once only the last one got its diff. Its thinking now shows like Claude's and Codex's, each tool row gets what the tool returned and a command's exit code, and every edit shows its diff on its own row. Grok and the DeepSeek Harness get the same, since they talk to jev-code the same way.
- **Antigravity sees attached images.** Images went to Antigravity as file paths for the model to open itself. When the agent says it takes images, they are now sent in the prompt, as they are to Claude (Grok and the DeepSeek Harness too, when they say the same).
- **Antigravity can lead an orchestrated turn.** An Antigravity planner can now be given the delegate tool, so a hard multi-part turn routed to Gemini can hand pieces to workers instead of moving the planning to another provider. If `agy` refuses the tool, the turn starts again without it, says so, and does the work itself.
- **A turn with images never goes to DeepSeek V4 Pro.** DeepSeek's API swaps every image sent to V4 Pro for the text `[Unsupported Image]`, so the model answered without seeing the screenshot. Routing and failover now skip it when images are attached (DeepSeek Flash still reads them), and a `/model deepseek-v4-pro` pin says it cannot see the attached images instead of running blind.
- **A deleted working folder is named as the cause.** When the folder a session works in no longer exists, the turn now stops at the first try and says "the working folder … no longer exists", instead of trying every provider in turn and asking whether each CLI is installed. No provider is counted as failing for it.
- **Embedders can rewind, restore, redo and fork a conversation.** The engine now keeps each turn's file changes with the turn they belong to, so an app built on it can go back to just before any turn of the session it has open: the files that turn and the later ones changed go back, all or none, and the turns leave the conversation until the next turn, while a restore can still bring both back. An undo keeps what it took away, so it can be redone, and a fork starts a new conversation from before any turn, or from the turns a rewind took, without touching a file. Undo notes no longer show as turns in a resumed session.

## 1.50.0

GPT-6.3 Astra, Codex persistent mode, and rankings on Terminal-Bench 4.1.

- **GPT-6.3 Astra joins the routing.** OpenAI's new flagship (launched Dec 11) can now be picked with `/model gpt-6.3-astra` and is ranked like every other model, from Artificial Analysis's figures: Intelligence Index 64 at max effort, 55 on the Coding Agent Index in Codex, a 64% hallucination rate, $6.13 per index task, $8/$40 per million tokens. It is the first Codex choice when a video is attached. Like GPT-6.2 Astra it is kept for very hard turns.
- **Model rankings use Terminal-Bench 4.1.** Vals AI now regrades Terminal-Bench's 66 tasks as 4.1 and runs new models only there, so feature, debugging, security and simple-edit work rank by it. GPT-6.3 Astra leads it at 72% and now ranks above GPT-6.2 Astra for every kind of work both are measured on. Models 4.1 has not reached yet (GPT-6 Astra, GPT-6 Luna, Gemini 4 Argon, Gemini 3.8 Flash, the Grok models and DeepSeek V4 Pro) keep their 4.0 score, and the route line says which version counted. One first choice changes: security work now starts on Gemini 4 Argon, which ties Claude Opus 5.5 on measured score once Opus's 4.1 run (62%) replaces its 4.0 one, and costs less per task. Hard debugging without Claude or Argon now prefers Gemini 4 Neon (64% on 4.1) over GPT-6.2 Sol (58%), where the two used to tie.
- **Codex persistent mode.** GPT-6.3 Astra can now keep working on one request for hours, sometimes more than a day. Turn it on with `/persistent on` in jev-code, or set `CODEX_PERSISTENT=on` in `~/.jev-router.env` to make it the default in jev-code, Flashboard and orchestration workers. It replaces the `/effort` level on Codex turns and leaves other providers alone. A persistent turn may stay quiet for up to 24 hours without being stopped as stalled, where other turns still stop after `CODE_IDLE_TIMEOUT_SECS` (15 minutes by default).

## 1.49.1

- **Antigravity's quota notice moves the turn to another model.** When Antigravity ran out of quota, its "⚠ Individual quota reached" notice was shown as the model's answer. jev-code now treats it as a usage limit, so the turn goes to another model until the quota resets.

## 1.49.0

- **No provider comes first any more; only models are ranked.** jev-code used to treat Claude as the home provider in a few places. Now:
  - **Routing off (`/provider off`) uses every ready provider.** It was Claude only. It still judges no task and keeps the tier rule (the everyday tier by default, the top tier for confident reasoning or security terms), but each tier is now a list of models from every provider, best measured first, so it works on a machine with only Antigravity, Codex or another CLI signed in. A `/model` pin of any provider or model is followed while it can run, instead of being ignored unless it was Claude. A failed model gives way to the next one of its tier, then the tier above. The footer says `by tier` instead of `claude only`.
  - **Any nearly spent plan steers work away, not only Claude's.** From 90% of a 5-hour or weekly window, automatic routing moves to another provider whether the plan is Claude's, Antigravity's or Codex's, and keeps the last of it for when nothing else can take the turn. The route line says which (`steered off antigravity (plan 92% used)`).
  - **Antigravity gets the turn's effort.** `/effort` now reaches Antigravity: when `agy acp` offers a thinking-level setting for the session, jev-code sets it before the prompt. When it offers none, the CLI keeps its own default, and `/effort` says so.
  - **Antigravity's approvals are recognised.** Antigravity has asked jev-code about its tool requests over ACP for a while, but an editor connected to jev-code was still told its commands run without asking. That note now applies only to Grok.
  - **Setup help for Antigravity names the real commands.** `jev-code doctor` and `/providers` give Antigravity's install command (`curl -fsSL https://antigravity.google/cli/install.sh | bash`), say that signing in over SSH prints a link, and suggest `agy usage` to check the login.
- **`/init` no longer copies Python scripts into your project.** The comment check (no non-doc `//` comments in Rust code) and the feature-map check (docs/features.md matches the feature list docs/features.toml points at) are now built into jev-code: run them with `jev-code check comments [--count|--max N|--dry-run|--fix]` and `jev-code check feature-map`. `/init` turns them on by writing `.jev/checks`, and `/project check` and workers run the built-in commands. A project that still has the `scripts/comment_policy.py` or `scripts/feature_map.py` an older `/init` copied keeps those checks, now run by jev-code, so Python is no longer needed; you can delete the scripts.
- **A session can work across several repositories.** The engine gives every turn the session's other folders: Claude gets `--add-dir`, Antigravity's CLI `--include-directories`, Codex its writable roots, and an ACP agent the folders when it says it can take them. A provider that can't reach them (Grok's headless CLI, or an ACP agent without the capability) is skipped for that session, so a turn never silently loses half the change.
- **Answer a terminal turn's questions from Flashboard.** While jev-code waits on an approval or on the model's questions, it also posts the question in its state folder (`~/.local/state/jev-router/asks/`, private files) so Flashboard's Agents monitor can answer it. You can still answer in the terminal: whichever answer comes first wins, and the terminal says when it came from Flashboard (`✓ allowed · answered in Flashboard`).
- **Codex turns no longer rely on `-c`, which Codex 0.175.0 deprecated.** jev-code used to pass Codex's reasoning effort, sandbox network access, writable folders (`/add-dir`, `CODEX_GIT_WRITE`) and the orchestration delegate tool as `-c` overrides. Codex 0.175.0 marks `-c` as deprecated and stops a run on any key it doesn't know, so jev-code now sends these settings with the conversation itself when it starts or resumes a Codex thread. Nothing changes in how Codex behaves.
- **`/update` installs the new .pkg on a Mac.** A jev-code installed from the macOS .pkg used to stop at "install the new .pkg from the page above". `/update` now downloads the release's .pkg, checks its SHA-256 and installs it with Apple's installer, after macOS asks for your password in its own dialog. Cancelling the dialog changes nothing.

## 1.48.1

- **Every ready provider is routed automatically without `JEV_BETA_PROVIDERS`.** Antigravity (Gemini), Grok and DeepSeek are no longer gated as beta providers: automatic routing, failover and orchestration workers and planners use any installed, ready provider out of the box (security work still never goes to DeepSeek or Grok). `JEV_BETA_PROVIDERS` and the `jev-code doctor` beta-left-out check are removed.

## 1.48.0

- **Codex approval prompts now show up in jev-code and Flashboard.** jev-code used to run Codex through `codex exec`, which can't ask anyone: when a turn needed approval (an MCP tool, a command outside the sandbox, an edit outside the workspace), Codex cancelled or refused it on the spot and nothing was shown. jev-code now talks to `codex app-server`, which sends those requests to jev-code and waits. You get the same approve/deny card as for Claude, and your answer goes back to Codex. Each mode sets Codex's approval policy: `ask` runs Codex read-only, so every edit and any command that writes asks first; `edit` keeps its workspace sandbox and asks for anything outside it; `auto` approves those requests for you; `plan` never asks and refuses anything that needs approval. MCP servers that ask for information are shown as a form, as they are for Claude.
- **"I can't, my sandbox blocks it" now moves the turn to another provider.** When a model answers that its own environment stopped it (its sandbox, a missing permission, a tool call that was cancelled for approval, no network, a tool it doesn't have), jev-code treats that answer as a failure and reroutes the turn, showing a one-line note such as `✗ codex couldn't do it (no network) → trying claude` in place of the refusal. The next model sees what was tried and what already ran. If nothing else can take the turn, you get the original answer. Answers that only talk about permissions in your code, policy refusals, plan mode, and turns where you refused a tool are left alone; on 130 labelled answers the check flagged no false positives.
- **jev-claude reroutes when Sonnet or Opus can't serve a request.** A rate limit, overload or server error on the model the gateway chose is retried once on the other one before Claude Code sees an error, and an overloaded Haiku now falls back to Sonnet too.
- **Codex's reason for a failed MCP call reaches jev-code.** A failed MCP tool call now carries Codex's own message (such as "user cancelled MCP tool call") instead of an empty result.
- **Find and change settings in one place.** `/settings` opens a searchable picker for models, permissions, privacy, connections and display, with current session status where available. Inline it lists the commands and file settings; `/settings files` shows file settings and profiles.
- **jev-code starts at once, however long your history.** It used to read the whole audit log before showing the prompt: about 100 ms with a year of turns, more as the log grew to its 50 MB rotation size. The log is now decoded in one flat pass on every core, on a thread of its own, and only the first routed turn waits for it. Start-up with 30,000 past turns is about 2 ms.
- **Less waiting around each turn.** jev-code spends about half as long on git before and after a turn (18 git runs instead of 32, run side by side where they can), saving a long session no longer re-indexes its whole text every turn (23 ms down to 4 ms at turn 500), and resuming, routing judgments, permission checks and worker merges all do less work.
- **Smoother screen while answers stream.** Width, cut and wrap scan whole ASCII runs, the transcript keeps the rows it already cut between frames, and a big paste redraws once instead of once per character (a 1 MB paste during a turn went from 11 s to 0.16 s).
- **Lighter provider streams.** Streamed text from Claude, Gemini, Grok, DeepSeek and agy is decoded without building a JSON tree, a large edit's diff is computed with a set instead of nested scans (5,000 lines: 30 ms to 1 ms), and the end of a long Codex session file is read from the end (20 MB: 25 ms to 0.02 ms).
- **jev-claude's gateway adds less to each request.** Cache-break fingerprinting of a 2 MB request takes 0.6 ms instead of 4.3 ms, the usage tap skips text deltas without parsing them, and swapping in the routed model no longer copies the body twice.
- **Faster, smaller release binaries.** Releases are built with whole-program optimisation (fat LTO, one codegen unit) and the mimalloc allocator, which parses JSON 1.6 to 2 times faster than the system allocator. `code` shrinks from 22.5 MB to 17.2 MB.

## 1.47.0

- **Codex turns send about 900 fewer tokens.** jev-code now runs Codex with its goals feature off (`--disable goals`). Its three goal tools let a task run on after the turn ends, which jev-code never does, and their schemas went out with every request.
- **CI catches provider drift earlier.** A weekly check verifies the newest Claude Code and Codex CLIs still support jev-code's startup handshake, and each commit on `main` gets its own CI run instead of being canceled by a later push.
- **`/health` shows how your providers are doing.** One place for the last 24 hours: turns and failovers, each provider's attempts, answers, failures by kind and median time, and which ones are cooling down, paused or blocked right now.
- **Leftover orchestration configs are cleaned up.** Each orchestrated session left an `mcp-delegate-*.json` file in the state folder that nothing removed. When the delegate server starts it now deletes those of jev-code processes that have ended, and jev-claude's once they are a day old. The guide's Logs section also says how the `.jsonl` logs rotate.

- **Deleting a session is all or nothing.** A session, its search text and its tags now go in one database transaction, so a crash partway can no longer leave a session search can't find or tags with no session. Cleaning up old sessions deletes them together the same way.
- **Resuming reads less.** Finding the latest session of a folder (`-c`, the startup offer) now stops at the first match instead of reading every saved session of the folder, and keeping the newest 200 reads only their keys.

- **`scripts/orch_report.py` reports on jev-code's workers.** It now reads `orchestration.jsonl` too: how many worker attempts there were, how each landed (tests passed, sent back for review, report only), failures by kind, which models ran them and the median time.

## 1.46.0

- **Claude turns send about 8k fewer tokens.** jev-code now offers Claude only the built-in tools a coding turn uses (Bash, Read, Edit, Write, Glob, Grep, WebFetch, WebSearch, plus AskUserQuestion and ExitPlanMode where they apply). Claude Code's default set carried tools that cannot work inside jev-code, such as ScheduleWakeup and Workflow, and took a session's first request from about 6.4k to 14.8k tokens, rewritten to the prompt cache at every model switch. Set `CODE_CLAUDE_TOOLS=all` to get Agent, Skill and the rest back, or list the tools you want.
- **jev-claude waits less for its routing judgment.** The gateway asked Jev three separate questions per turn and then, for a turn headed to Opus, a fourth after they came back. It now asks them all in one request, as jev-code already did: one round trip per routing decision, and the request text is sent once instead of up to four times.

## 1.45.0

Following Claude Code 2.1.334 to 2.1.341.

- **Renames inside the project no longer stop an Edit-mode turn.** Claude Code now asks before every `mv` in its accept-edits mode. In `edit` mode jev-code accepts a plain `mv` that stays inside the project, touches no hidden folder (`.git`, `.claude`, `.env`) and replaces no file, the same as an edit, and prints `✓ allowed (rename inside the project)`. Any other `mv` is still asked.
- **jev-code says when Claude compacts the conversation.** Claude Code now compacts long `-p` sessions on 1M models near 400K tokens by itself. Each time it does, the turn shows a note with how much the conversation held, so a shorter context is no surprise.
- **Cache writes are priced as Anthropic bills them.** Spend in `/budget` and the cap counted tokens written to the prompt cache as plain input. They now cost 1.25x input for the five-minute cache and 2x for the one-hour cache, which is the one Claude Code uses. `scripts/orch_report.py` does the same, and jev-claude's `turns.jsonl` adds `cache_creation_1h_input_tokens`.
- **jev-claude records who stopped a turn.** When a Stop ends a turn, the jev-orchestrate mod clears the "orchestrating" status at once and the gateway's `turns.jsonl` line says `stopped_by`: `user`, `session` (another Claude session) or `system` (an app or service).
- **`doctor` says when Claude Code overrides your effort.** If your organization locks Claude Code's effort (`lockedEffortLevel`) or a settings file caps it below high (`maxEffortLevel`), the check says so, because the effort jev-code passes then does not apply to Claude turns.

## 1.44.1

- **Dependencies are on their latest versions.** reqwest 0.13 (rustls with the system certificate verifier), toml 1.2, rustyline 19 and the rest of the Rust crates; nothing changes in how jev-code behaves.

## 1.44.0

- **Claude's questions to you show as a card.** When Claude asks you to choose with its `AskUserQuestion` tool, the full-screen UI shows the question with numbered options and an "Other…" row for your own text: press a number, or use the arrows and Enter; for several choices, Space toggles and Enter sends; Esc skips. Permission modes never answer for you. Where nobody can answer (the classic UI, `jev-acp`, workers, `-p`), the tool stays off as before.
- **Claude gets its reasoning effort as `--effort`.** Claude Code's own flag replaces the thinking-token variable for Claude turns; DeepSeek, which borrows that CLI, keeps the variable.
- **Folders added with `/add-dir` are writable in Codex too.** Every Codex turn, new or resumed, gets them as writable roots in `workspace-write` mode (never in read-only or plan mode).

## 1.43.1

- **Naming an MCP server no longer blocks rerouting.** If none of the models configured for that server can take the turn, the router tries other eligible providers, including after an attempt fails.

## 1.43.0

MCP servers are routed to, listed and stored more carefully.

- **A prompt that names an MCP server goes to a model that has it.** Naming "linear" (not inside a link or path) now prefers the providers whose config lists that server; when none has it, every model is still tried and a note says so. A provider you picked yourself is kept. A model that says it cannot reach that server is replaced by another.
- **`/mcp` reads every config.** Codex servers with arguments, inline tables or `enabled = false`, Claude plugin servers declared inside `plugin.json`, project plugins from `.claude/settings.json`, servers turned off in Claude, and Antigravity's workspace file `.agents/mcp_config.json` are all listed, each with where it came from.
- **API keys no longer land in `.mcp.json`.** Adding a server with keys from `/mcp` stores it in Claude's local config for this folder (outside git). A server without keys still goes in `.mcp.json`, and Claude is told you approved it, so it starts without asking again. Adding or removing a server no longer reorders the rest of `.mcp.json`, and a quoted argument stays one argument.
- **A server Claude has not approved says "needs approval"** instead of failing, with how to approve it. A slow check keeps the answers it already had instead of marking every server failed, and a check that hangs is stopped with all its child processes.
- **`/mcp` no longer offers to remove a plugin server or a claude.ai connector**, which can only be removed where they were added.

## 1.42.0

jev-acp turns are logged, and it says when the editor cannot gate a model.

- **`jev-acp` says when the editor cannot gate a model.** In Ask and Edit mode, a turn routed to Codex (which has no approval protocol and runs in its own workspace sandbox) now says so once, instead of letting its edits and commands run with no sign that nobody was asked. The guide's compatibility table says the same.

- **`jev-acp` turns are in the audit log.** Every prompt that reached the engine is now an `audit.jsonl` line marked `"surface":"acp"` (lines from `jev-code` are unchanged and read as the terminal agent), with the same redacted preview, tokens, time and check verdict, never the answer. `/audit` and `/history` (for the same folder), `scripts/bench.py` and the router's learning from accepted work now include editor turns.

## 1.41.0

Naming an app no longer stops a prompt, and Claude's plugins and connectors are listed.

- **`/mcp` lists Claude's plugin servers and claude.ai connectors**, not only the servers in config files. Each name is listed, even when two share an address. Plugin servers and connectors are removed where they were added (Claude Code or claude.ai).
- **Naming an app no longer limits the models.** A prompt containing an MCP server's name (such as "linear", also inside a `linear.app` link) was sent only to providers whose config file listed that name, which could leave nothing to run the turn. Routing now ignores it. A model that reports it cannot reach an MCP server is still replaced by another.

## 1.40.0

The turn log can follow a conversation.

- **The local turn log tells conversations apart.** Each row of `code-turns.jsonl` now has a `conversation` number (when the conversation began, no text from it), the same across providers, failovers and `/resume`. The old `session` field is each provider's own session id, so it cannot be used to follow a conversation.

## 1.39.0

jev-acp shows what it does in the editor (experimental).

- **`jev-acp` says more in the editor.** A failover names the files the failed attempt already changed (the next model is told what ran, not asked to start over); a prompt-cache switch cost is shown in the conversation; auto mode says at each turn that nobody is asked; an approval the editor sent back in under 400 ms is called out as not read by a person; and each turn ends with a thought giving its tokens and the provider's plan windows, said in the conversation once a window is 80% full. The guide's "Editors over ACP" section now has a compatibility table.

## 1.38.0

Use jev from your editor (experimental).

- **`jev-acp` notices an editor rollback.** If files an earlier turn changed are put back, it says so and starts fresh provider sessions, so no model carries on as if its edits were still there.
- **`jev-acp`, experimental: use jev from editors that speak the Agent Client Protocol.** Build it with `cargo build --release --bin jev-acp` and point Zed or T3 Code at it; each prompt is routed and run in the editor's folder, with approvals asked by the editor. It is not in the installers yet. See "Editors over ACP" in the guide for what works.

## 1.37.1

Antigravity is beta again, and Grok checks stay out of your project.

- **Antigravity is beta again.** 1.37.0 marked it verified after a single edit. On a wider set it passed 1 of 6 tasks in non-interactive (`-p`) runs: when a shell command is denied because nobody can be asked, it ends the turn without trying another model. Automatic routing, failover and orchestration workers use it only if you opt in with `JEV_BETA_PROVIDERS=antigravity`; reviews and docs go back to Claude. A `/model antigravity` pin works as before.
- **Checking Grok no longer writes into your project.** With Grok installed, starting `jev-code` or running `jev-code doctor` could leave a `.grok/settings.json` in the folder you were working in, because `grok` was asked about itself from there. Those checks now run from a private folder under jev's state directory. You can delete a `.grok/settings.json` you did not write yourself.

## 1.37.0

Routing without a Jev key, models you ask for, and uninstall from anywhere.

- **jev-code, jev-claude and orchestration start without a Jev key.** Before, `jev-code` refused to start without `JEV_API_KEY`, and `jev-claude` and the delegate tool behind orchestration refused too. Now they start without one: `jev-code` routes on local rules (next entry), `jev-claude` keeps its current Claude tier and moves to Opus on strong security keywords, and orchestration workers are picked without Jev's brief judgment. Without a key there is no per-turn note that Jev is unavailable. Nothing is sent to `api.typesafe.ai` unless `JEV_API_KEY` or `TYPESAFE_API_KEY` is set; with a key, Jev's judgment refines each choice as before. `jev-code doctor` now lists a missing key as information, not a problem.
- **Without a key, jev-code still routes each turn.** Local keyword rules, run on your machine, judge what you asked: a lookup or explanation ("where is the retry policy configured?") goes to the cheapest model that is good enough, Codex's `gpt-6.1-terra` when Codex is ready; a request that opens with a change ("add pagination to ...") goes to the everyday model; a long failure report or a review goes to the top model; a short follow-up ("ok, do it") stays where it is. The route line says `(local)`. Measured against Jev's own labels on 2,026 prompts, the lookups the rules send to the cheap model are ones Jev also calls light work 90% of the time. A warm session can keep a turn where it is, and with provider routing off (`JEV_PROVIDERS=off`) the rules are not used. With a key, Jev's judgment replaces the rules, and when Jev does not answer the rules stand in.
- **Automatic routing picks only verified providers unless you opt in to the beta ones.** Claude Code, Codex and Antigravity (Gemini) are verified end to end; Grok and DeepSeek are beta. Routing, failover and orchestration workers now pick a beta provider only if you name it in the new `JEV_BETA_PROVIDERS` setting (for example `JEV_BETA_PROVIDERS=grok,deepseek`, or `all`). A `/model` pin, something you ask for in a message, or a `JEV_CHAINS` list still reaches every provider; a beta model you pinned is not kept once you go back to `/model auto`. When only beta providers are ready, the error and `jev-code doctor` name the setting to add. **If you used Grok or DeepSeek through automatic routing or as workers, set `JEV_BETA_PROVIDERS` to keep that.**
- **Antigravity is verified.** A full `jev-code` edit turn pinned to Antigravity answered and changed the file on the real `agy` CLI, so automatic routing uses it again: reviews go to `gemini-4-argon` and docs to `gemini-4-hydrogen`, where they tie Claude on measured score and cost less per task, and video and very long context go to the measured-best Gemini model.
- **jev-claude masks secrets before asking Jev.** With a Jev key, the gateway sent your prompt and recent context to `api.typesafe.ai` as typed; now API keys, tokens, `KEY=value` settings, bearer tokens and private keys are replaced with `[REDACTED]` first, as `jev-code` already did.
- **jev-router is now open source under the Apache License 2.0.** See `LICENSE` and `NOTICE` at the repository root; every crate and the Flashboard installers declare it.
- **jev-code does what you say about models, for one turn or the whole session.** It understands far more ways of asking, in English and Indonesian: "let gemini handle this", "switch to antigravity", "go with gpt", "codex please", "try deepseek", "only claude", "anything but claude", "skip codex", "use sonnet, not opus", "pakai codex aja", "jangan pakai claude", "gak usah claude", "selain claude". Saying "from now on use codex", "never use claude", "stop using claude", "mulai sekarang pakai codex" or "jangan pernah pakai grok" holds for the rest of the session (not after a restart) until you say "back to auto", "you choose" or "lupakan"; `/model asks` shows what is in force and `/model asks clear` drops it. What this message asks comes first, then what the session asks, then your `/model` pin. Something you ruled out is never used while the ask holds, not even when a model fails or by orchestration workers; if nothing else is left the turn stops and says so. If the model you asked for cannot run, the turn says why and routes automatically; if it fails partway, the turn moves on at once and the route line says so ("codex failed (network): continuing on claude-sonnet-5-5"). The route line names what it followed ("using codex as you asked", "not using claude, as you asked (this session)"), and a message that only mentions a provider changes nothing.
- **Uninstall from jev-code, and from every installer.** `/uninstall` inside jev-code (or `jev-code uninstall [--yes]` from the shell) removes the six installed programs and the jev-orchestrate mod, and keeps your settings, API key, sessions and audit log; a copy a native package installed is left to its package manager, with the command to run. `scripts/install.sh --uninstall [dest]` and `scripts/install-release.sh --uninstall [--portable] [dest]` do the same for a checkout or a release, and `scripts/install-release.ps1 -Uninstall [-Portable] [-Dest <folder>]` on Windows. Flashboard's Windows installer takes `-Uninstall` too, like the Linux and macOS installer's `--uninstall`.
- **Replies written around tool calls keep their paragraphs.** When the model wrote a few lines, ran a tool and wrote more, the saved reply (and so the session history and Flashboard's chat) ran the pieces together with no space ("…let me check the format:It builds with no warnings."). Each piece is now its own paragraph.

## 1.36.0

Models chosen by measured evidence, and a turn that fails over on any failure.

- **A failed model always hands the turn to another one.** Before, a network error, an overloaded or failing server (HTTP 5xx), a 403 or "permission denied", or any error jev-code did not recognise ended the turn on the spot, and at most 6 models were tried. Now every failure moves the turn on, and by default a turn keeps going through every usable model until one answers or nothing usable is left. The failover line says what happened ("hit a network or server error", "refused access"); a refused provider is skipped for the rest of the turn, and a provider that fails twice in one turn is skipped too. A turn that runs out lists each model it tried and why it failed, and points at `/providers`. A model or provider you pinned with `/model` (or named in your message) that fails no longer ends the turn: the rest of the turn is routed automatically and says so, and the pin stays for the next turn. With routing off, a failed Claude tier moves to the other tier. `/failover max-attempts <n>` still caps a turn if you want one, `/failover max-attempts all` is the new default (an old saved `max-attempts 6` now reads as `all`), and `paid-fallback` is unchanged. Pressing Esc still stops the turn, and a `-p` run whose tool was denied because nobody could be asked still stops with how to allow the tool, since every model would hit the same rule. Orchestration workers now retry any failure once on another model.
- **jev-code chooses models by measured evidence instead of a hand-made order.** This replaces 1.35.0's fixed lead for Antigravity: reviews, quick questions, videos and long reading turns now go wherever the figures point. Each task type is mapped to the benchmarks that predict it (for example Terminal-Bench 4.0 and FrontierSWE for hard debugging, WebDev Arena for frontend work, the coding index and hallucination rate for reviews), and models are ranked by their cited scores from Artificial Analysis, Vals AI, LMArena and the vendors' model cards, independent figures first. Models in a statistical tie go to the one that is cheaper per task; quick questions and simple edits go to the cheapest model that is good enough. A video goes to the best measured video model (native video input, LVBench), and a reading turn past 200K tokens to the best long-context score (GraphWalks). The route line names the evidence, such as "best measured for hard debug: Terminal-Bench 4.0 65% (Vals AI, Dec 2026)", and says when scores tie or nothing was measured. Your `JEV_CHAINS`, `/model` pins and learned routing on your own accepted work still come first. Gemini 4 Neon now counts as a 512K model, its window in Antigravity. The evidence table and how to update it are in the guide.

## 1.35.0

Antigravity leads the work it reads best, and native installers for every platform.

- **Antigravity gets the work it is best at.** Reviews and quick questions (explain work) now start on Antigravity's Gemini models. A turn with a video attached goes to Antigravity, which watches the video itself, even when another model is warm. A reading turn (review, explain, docs, current info or unclear) in a session past 200K tokens of context also puts Antigravity first. The route line says why. Your own `JEV_CHAINS` for a task still wins.
- **Native installers for every platform.** Each jev-code release now attaches a `.deb` (Debian, Ubuntu) and `.rpm` (Fedora, RHEL) for Linux x86_64 and ARM64, a `.pkg` for Intel and Apple Silicon Macs, and an `.msi` for 64-bit and, new, 32-bit Windows, beside the archives, each with its `.sha256`; the release notes list which file to download for each system. `scripts/install-release.sh` and `install-release.ps1` now install the native package for your system (`--portable` / `-Portable` keeps the old per-user archive install). A copy installed from a package is updated by installing the new package: `/update` says so instead of overwriting files the package manager owns. Signing the macOS `.pkg` turns on when the release workflow has Apple signing secrets.

## 1.34.3

Antigravity's edits name their file.

- **Antigravity's edits name their file.** An edit Antigravity announces by its title alone ("Edit") now waits for the file it names in `locations` or in its diff, so its row reads `Edit <path>` with its line counts, and its calls report when they finish (✓ or ✗), as the other providers' do. Flashboard's chat also reads long turns calmly now; see `dashboard/CHANGELOG.md`.

## 1.34.2

DeepSeek recovers from unresumable sessions, and Flashboard moves to its own cross-platform releases.

- **DeepSeek (`dsh`) recovers from unresumable sessions.** When `dsh` rejects a saved session ID on `session/resume` (for example a Claude session ID saved before switching to `dsh`, or a deleted session), jev-code and Flashboard now fall back to `session/new` automatically and save the new session ID instead of failing every DeepSeek turn in that session.
- **Separate cross-platform Flashboard installers.** Flashboard now has its own release workflow (`flashboard-vX.Y.Z`) and installers (`dashboard/scripts/install-flashboard.sh` and `install-flashboard.ps1`), separate from `jev-code` (`vX.Y.Z`), shipping native packages for Linux (`.deb`, `.rpm`, `.AppImage`, portable `.tar.gz`), macOS (`.dmg` for Apple Silicon and Intel), and Windows (NSIS `-setup.exe` and `.msi`).

## 1.34.1

Flashboard ships a Linux release build.

- **Flashboard has a Linux release download.** Every release now attaches `jev-dashboard-vX.Y.Z-linux-x86_64.tar.gz` next to the jev-code archives. Extract it and run the `install.sh` inside with no Rust, pnpm or source tree: it writes the binary to `~/.local/bin`, adds the launcher entry and icons, and takes `--uninstall`. The build is advisory, so a Flashboard failure never blocks a jev-code release.

## 1.34.0

DeepSeek runs on its own harness, and can plan orchestrated turns.

- **DeepSeek runs on its own harness (`dsh`).** When the DeepSeek Harness is installed, DeepSeek turns run `dsh --profile acp` instead of the `claude` CLI pointed at DeepSeek's API; the `claude` wiring is now only the fallback on a machine without `dsh`. DeepSeek no longer needs `claude`, and `/effort` maps to DeepSeek's native levels (`low`/`medium`/`high` become `low`/`high`/`max`). `/providers` shows which CLI is in use (`via: dsh` or `via: claude`).
- **DeepSeek can plan orchestrated turns.** The delegate tool mounts over ACP, so DeepSeek joins Claude and Codex as a planner.

## 1.33.0

Plan meters name their window, and the side panel shows both the 5-hour and weekly limits.

- **Every plan percentage names its window.** The header, side panel, `/status`, `/cost`, `/model` and the turn summary now say which limit each number counts against (`5h` or `week`), so `codex 38%` no longer reads as today's usage. Codex, Antigravity and Claude each report both their 5-hour and weekly windows, and the side panel shows both at once.
- **The doctor and routing agree on extra-credit plans.** The doctor's "extra-credit models are skipped" note now recognises Ultra the same way routing does, so the two no longer contradict each other.

## 1.32.0

Flashboard gets GPU 3D: a night routing panel with planners and workers, and a bokeh backdrop on Usage.

- **Flashboard gets GPU 3D.** Chat's right rail shows a 3D routing view in a small dark panel (glowing providers sized and ringed by plan use, a light filament per recent turn, a comet while a turn runs), and Usage has a soft bokeh backdrop that warms as your busiest plan fills. Both use plain WebGL, draw only when needed, and respect reduced motion. See `dashboard/CHANGELOG.md`.
- **Flashboard shows planners and workers in 3D.** When a turn hands work to workers, the routing view shows the planner with a moon per worker and its state, and "This turn" draws the steps as a 3D path. See `dashboard/CHANGELOG.md`.

## 1.31.0

Experimental opt-in reuse of checks a turn already passed.

- **Experimental check reuse (`JEV_VERIFY_REUSE=on`).** When enabled, `/verify` skips re-running a check that the turn already ran and passed after its last file change. It is off by default because tool calls and results are not correlated across concurrent or background tool calls, which can lead to an incorrect pass.
- **Documentation defaults.** Updated `--help` and `.jev-router.env.example` to show that `JEV_VERIFY` defaults to `auto` (since 1.22.0).

## 1.30.0

Grok follows `/effort`, and the older Claude models can be picked.

- **Grok turns follow `/effort`.** `low`, `medium` and `high` now reach Grok, both in your own turns and in delegated workers, and `auto` follows the model's tier. With `/effort default` nothing is passed and Grok keeps its own default. Before, the setting had no effect on Grok.
- **The older Claude models are in `/model`.** Fable 5.1 and 5, Opus 5, 4.8, 4.7 and 4.6, Sonnet 5 and 4.6, and Haiku 4.5 can be pinned. Routing still prefers the current models; an older one is used only when you pin it or as a last fallback. Fable 5.1 and 5 are billed to credits, like Fable 5.2.

## 1.29.1

Workers get the project's dependencies, and failures explain themselves.

- **Grok authentication errors explain which credential to check.** When jev-code is configured to use `XAI_API_KEY`, the error explains how to check the key or switch to a saved Grok login.
- **Delegated workers can run the project's JavaScript tests, linter and type checker.** A worker's worktree now gets the main tree's installed packages (every `node_modules` folder), linked in rather than copied, so they take no extra space or time. Before, worktrees held only tracked files, and workers reported their work as unverified. When the project's own code imports a workspace package, it gets the worker's edited copy, not the main tree's. A workspace package that is only usable once built (its `dist` folder is git-ignored) has to be built in the worktree first. Folders tools write into, such as `.vite`, `.cache` and `.tmp`, start empty in each worktree. Installing packages or generating code into `node_modules` would still change the main tree's copy. The links never appear in a worker's changes. Python virtual environments are not linked, because an editable install would point at the main tree's code.
- **Workers install missing packages offline, and are told when that fails.** When a worker's worktree has no installed packages to link (a fresh checkout), the lockfile's install command runs offline (`pnpm install --frozen-lockfile --offline`, or the yarn/npm equivalent), so the worker can still run the project's checks without the network. When that install fails, the worker is told up front that it cannot run the checks, instead of reporting its work as verified.
- **A model the provider does not recognise is skipped in later sessions too.** When a provider rejects a model ID (for example Antigravity and `gemini-3.8-flash`), the rejection is saved for the project, not only for the running session, until the CLI or the login changes. Before, each new session tried the model again and lost an attempt.
- **The audit log says why a turn failed.** Failed and no-route turns in `audit.jsonl` carry a `why` field: what you were told, redacted and cut to 300 characters. Before, a no-route turn said nothing about its cause.
- **Flashboard keeps the startup workspace within your home directory when launched from there.** A repository above your home folder no longer takes over the workspace.

## 1.29.0

Tables in terminal replies and dashboard chat.

- **Dashboard chat renders Markdown tables.** Tables support column alignment, inline formatting and horizontal scrolling for wide content.
- **Terminal tables accept optional outer pipes.** Headers and rows can omit their outer pipes, pipes inside inline code stay in their cells, and ordinary text containing pipes keeps its formatting.

## 1.28.1

Antigravity (Gemini) workers can search the project.

- **Delegated Antigravity workers stop failing on searches.** A worker with nobody to ask may now run `rg`, `find` and `fd`, unless a flag in the command runs or deletes something (`-exec`, `-delete`, `--pre`, `fd -x`), and `<program> --version`. Before, these commands were refused, and most delegated Antigravity workers stopped without an answer. Commands still may not reach outside the worker's folder, commit, or use the network.

## 1.28.0

Codex is blocked less often: network on by default, and an opt-in to let it commit.

- **Codex commands can use the network by default.** `vitest`, dev servers, local test servers, `npm`, `gh` and `git push` failed inside Codex's sandbox with `listen EPERM` or "Operation not permitted" unless you had set `CODEX_NETWORK=on`. The network and local ports are now open unless you set `CODEX_NETWORK=off`. File writes stay confined to the workspace, and plan mode stays read-only and closed.
- **`CODEX_GIT_WRITE=on` lets Codex commit.** Codex keeps `.git` read-only, so `git add` and `git commit` failed with `index.lock: Read-only file system`, in worktrees too. The setting adds the repository's git folder (and a worktree's shared one) as writable. It is off by default because it also lets Codex change git hooks, which run outside the sandbox. A commit blocked while it is off now shows a hint naming the setting.

## 1.27.1

Replies are shown in full.

- **Replies are no longer cut off.** A table wider than the window now wraps inside its columns (or lists each row when there are too many columns), and long code lines wrap, where both used to end in `…`.

## 1.27.0

One-turn routing in your message, verified provider model lists, and unknown-model fallback.

- **Name a model in your message.** "use claude", "review this with opus" or "don't use codex" now steers that one turn, and `/model` keeps its value. It works in `jev-code` and the dashboard chat; `jev-claude` follows requests for Claude models. A name that is only mentioned ("fix the codex adapter"), quoted or pasted changes nothing. `JEV_PROMPT_ROUTE=off` turns it off.
- **Unknown-model fallback.** When a provider rejects a model ID as unknown, retry with another available model while keeping `/model` unchanged.
- **Verified provider model lists.** Refresh the model catalog with verified models for Claude, Codex, Grok, DeepSeek and Antigravity, and probe Antigravity (`agy acp`) and Grok (`grok models`) for the models available to the active login or key.

## 1.26.0

Flashboard's redesign: every screen fits any window, from a tray-sized 320 px to a 4K display.

- **Flashboard** (built from source; full list in `dashboard/CHANGELOG.md`):
  - **Usage**: provider cards with small dot meters on narrow windows, all four meters in one row on a laptop, providers keep their place when they are unavailable, and a provider page with its history.
  - **Chat**: a sessions drawer and icon top bar on small windows, a message box that never overflows and queues while a turn runs, turns in the same calm style as jev-code, pin, tag and archive for sessions, and safer approvals.
  - **Settings**: grouped into Usage, App, Workspace and About, with draggable limit markers, theme previews, search, autosave and a reset per page; MCP servers, Skills and Permissions can be added, removed and reloaded from here.
## 1.25.0

Flashboard's new foundation and backend: a working tray, MCP, skills and permissions shared with jev-code, and approvals that never drop a question.

- **Flashboard** (built from source): a real tray menu that keeps the app running when the window closes, a header that fits any window, a Theme setting that works, queued chat messages, and the backend for MCP, skills, permissions and session pins. The redesigned screens follow in the next release. See `dashboard/CHANGELOG.md`.
- Skills turned off in Flashboard (listed in `~/.config/jev-code/skills-disabled`) are not offered or run by jev-code either.
- A CLI that asks for approval and exits at once no longer withdraws a question that was never shown.

## 1.24.0

`/skill` lists the popular skills on skills.sh next to your own, ready to install.

- **`/skill` lists skills.sh.** The most installed skills on skills.sh now follow your own in `/skill` (tab `skills.sh`), and Enter installs one. `/skill add` without a search browses them. `JEV_SKILLS_REGISTRY=off` keeps the list offline.

## 1.23.0

Skills are first-class: read the whole prompt before running it, and install new ones from skills.sh.

- **`/skill` shows the whole prompt and installs skills from skills.sh.** The skill library lists each skill's usage (the arguments it takes) and shows the full prompt beside the list, so a skill can be read before it is run. `/skill add <search>` searches the skills.sh registry on the full screen, then Enter installs the chosen skill into `.jev/skills/<name>/`, ready to run as `/<name>`.

## 1.22.0

Every turn is verified by default, and a correction becomes a permanent check.

- **`/verify` now defaults to `auto`.** A turn that changed files is checked with the project's cheapest command (`cargo check`, `npm test`, `pytest -x`) without asking, so work is verified by default; `/verify off` (or `JEV_VERIFY=off`) turns it back off.
- **`/project check` learns `feature_map` and `comments`.** A project that keeps a `scripts/feature_map.py` or `scripts/comment_policy.py` (scaffolded by `/init`) now has them as first-class checks alongside `test`, `lint` and `build`, with the same fix-and-rerun loop.
- **`/init` scaffolds the workflow.** It now copies the deterministic check scripts (`scripts/comment_policy.py`, `scripts/feature_map.py`) into the project, and has the agent write a starter `docs/features.md` plus a "Workflow" section in `AGENTS.md`: when corrected, add a deterministic check; for a UI change, show the run's output.
- **`/project check … fix` makes the correction permanent.** When a fix makes the check pass, the agent is now asked to add a regression check (a test, a lint rule, or a tightened existing check) that would have caught the failure, so it cannot recur.
- **Switching `/model` back to a rerouted provider works again.** Once Codex's backend (the AI Controller) served a different model than the one asked for, every later pin to codex was refused for the rest of the session. That included one you had just picked with `/model` or in the picker, and the refusal claimed it happened "last turn". Now the turn after a reroute still says so and names the `/model` to run to retry. Choosing that provider again with `/model` runs the next turn on it, while automatic routing keeps away from it as before. A notice that names the requested model with another case or a vendor prefix (`openai/gpt-6.1-sol`) no longer counts as a reroute. With routing off (`/provider off`, which is kept between launches), `/model codex` now says that codex is not used until `/provider auto`, where before it said only `model: codex` and kept running Claude.

## 1.21.0

Remove and reload MCP servers from inside jev-code.

- **`/mcp remove <server>`** takes a server out of the project's `.mcp.json`, or runs `claude mcp remove` / `codex mcp remove` for one in their own config. A server configured in several places needs the place or `all`.
- **`/mcp reload`** reads the MCP configs again and checks every server afresh, instead of showing an answer up to a minute old.

## 1.20.0

Every session setting carries over between launches, and tests and builds run faster.

- **Every session setting carries over between launches.** Switching to `auto` mode (`/mode` or `Shift-Tab`) and setting `/model` (or picking a provider in `/providers`), `/effort` or `/verify` are now saved under `~/.local/state/jev-router/` and restored on the next `jev-code` launch, alongside `/orchestrate`, `/provider`, `/thinking`, `/budget` and `/failover`. `--mode` and `--model` still apply to their own session without replacing what was saved.
- **The side panel folds and the header draws in.** When the terminal narrows below 110 columns the side panel shrinks in four steps over 160 ms and its strips ink in above the chat; widened again, it grows back the same way. On the full screen's first frames the header's rules draw in from the left a group of cells at a time. Both stay still under reduced motion, with colour off, in a pipe and with `-p`.
- **Tests run through `cargo nextest`, and cold builds share a compiler cache.** `scripts/cached-test.sh` and the gate's `Rust tests` step use `cargo nextest run` when it is installed (one process per test, all cores, no doc-test pass) and fall back to `cargo test` otherwise. `sccache` (with `CARGO_INCREMENTAL=0`) reuses compiled crates across `cargo clean`, fresh clones and the orchestration workers' worktrees. Both are machine-local: `brew install cargo-nextest sccache`.

## 1.19.0

A calmer chat that reads at a glance, and motion on the full screen.

- **A long turn reads at a glance.** Your message sits on a faint band across the chat. Step rows have a faint arrow, the verb in bold (`→ route`, `→ read`) and the detail in ink. Shell commands that only look (`sed`, `cat`, `rg`, `ls`, `git diff`, `gh pr view` and the like) are counted in the run's row, as in `→ read   9 files · searched 1 · ran 1 command   ✓ all exit 0`. The row adds `· 1 failed` in rust only when one of them failed.
- **A command that changes or tests something gets one row** on a raised band, `$ cargo test -p watch   ✗ exit 101 · 2.3s`, with its real exit code and how long it took: green when it exited 0, bold rust when it did not. Its output still goes to the model; it is no longer dumped into the chat. What a command prints no longer decides whether it failed: only its exit status does.
- **Thoughts are out of the chat.** The latest one shows faint and italic on the working row (`● thinking · …`). The closing row counts them (`Worked for 3m 04s · ✓ codex · 8 thoughts in /thinking`), and `/thinking on` still prints them in full.
- **Paths and links are italic and underlined**, in ink, wherever they appear: in answers (links and file paths in backticks), step rows, the changed-files list, the side panel, the startup line and a `!command`'s log file. In answers, list numbers are bold.
- **Prose wraps at 100 columns on wide screens.** Answers, your messages and thoughts stay readable, and step rows end their status in the same place; the chat column keeps its width.
- **A `!command`'s head sits on the raised band**, with a faint `$`, `✓ exit 0` in green and a failure in bold rust. The `✓` on a turn's closing row is green.
- **The full screen moves now, briefly and only on a change.** New chat rows (your message, a step, an answer, a notice) ink in through three colour steps, a block's rows one after another; a sheet, picker or view dims the screen in two steps, draws its bright top rule out from the centre and inks its rows in; approval, confirm and question cards and the `/` menu draw their rule across and ink in. Closing is instant. Everything lands within a third of a second.
- **The side panel and the team strip move with the team.** A section draws its rule as it appears, a worker that joins flashes once and inks in, a worker that changes state inks in again, a worker ready to review blinks its `◆` twice, a plan that hits its limit blinks three times, and a plan meter moves a dot at a time when its usage changes.
- **The working meter follows the design.** Its five dots fill one every 90 ms, empty, and start again, and the `●` of a running step pulses; the mode word in the status line is erased and typed again when the mode changes.
- **Motion costs nothing when nothing moves.** The screen redraws at most 30 times a second and only while a motion plays, then stops; it stays off under `JEV_REDUCED_MOTION`/`REDUCE_MOTION`, with colour off (`NO_COLOR`, `--no-color`), in a pipe and with `-p`. Inline, only the live area moves (the meter, cards, the mode word, the team rows); the scrollback never changes.

## 1.18.0

A new terminal look, a full screen with a side panel and sheets, and safer, smoother output.

### Look

- **A new terminal look.** jev-code now follows Flashboard's palette: a `JEV ── folder ── branch` header rule (filling the row) with the router's facts on the right, speakers in a left column (`you`, `opus`, `codex`, `w1`) instead of a shaded band, tool steps as `→ read   src/lib.rs` and hand-offs as `⇉`, a `›` prompt on an underline instead of a box, and a status line with the mode (`EDIT`; `ASK`, `AUTO` and `SHELL` in amber) and keycaps only for keys that work now. Menus and sheets open with a short bright edge and their title set into a faint rule (`━━ MODEL ──────── now opus`); `/providers` and `/status` open the same way. Rust means stopped or failed, amber means you decide, green means added lines and passes.
- **Nothing depends on colour alone.** Every state has a mark (`▶ ◆ ✓ ✗ ■ ↻ ◌ ○`). With `NO_COLOR`, `--no-color`, `JEV_THEME=mono` or in a pipe the empty dots of every meter are `○` (`●●●●○○○○○○`), a plan window in `/cost` says `◆ low` from 80% and `■ near the limit` from 95%, and a worker that moved after a limit reads `codex → agy`.
- **Providers are named, never coloured.** `JEV_CODE_GUTTER=1` puts the speaker in the left column instead of a provider-coloured bar; `JEV_CODE_PALETTE`, `JEV_CODE_THEME_OVERRIDES` and the theme packs are gone.
- **The console and REPL lines use the new look too.** A tool approval outside the interactive screen reads like its card (`── ALLOW THIS COMMAND? ──`), tool calls print as `→ read   src/a.rs` instead of `⏺ Read`, and notices are marked `✓` done, `✗` failed or `◆` needs you instead of a yellow `⚠`. Code blocks are coloured from the theme's palette (keywords bold, strings softer, comments faint), so they read on light terminals too.
- **The light theme applies everywhere.** `JEV_THEME=light` and a light `COLORFGBG` also colour the startup banner, `-p`, `doctor` and the inline screen, and the terminal is asked about its background before the banner prints. Faint text on light passes 4.5:1, and 16-colour light terminals get darker amber and green.
- **Colour depth is detected better.** True colour on Windows Terminal, iTerm2, WezTerm, VS Code and Ghostty even without `COLORTERM` (outside tmux and screen), and greys stay grey on 256-colour terminals instead of turning olive or black.
- **Motion is short and optional.** Motion stops under `JEV_REDUCED_MOTION=1`, in pipes and with colour off, and reduced motion also makes PageUp, PageDown and the wheel jump at once.
- **Text fits the window.** Long lines break between words with their indent kept; piped output is 80 columns wide (or `COLUMNS`) instead of 4,096; `/status`, `/mcp` and empty sheets are cut or wrapped to the width; a multi-line coloured block keeps its colour on every row and no longer bleeds into the next.
- **`--help` lists `JEV_THEME`, `JEV_REDUCED_MOTION` and `JEV_INLINE`**, and the guide describes the new screen, the light theme, colour-off output and the screen-reader-friendly inline layout.
- **The light theme keeps its green on 256-colour terminals** (`TERM=*256color` without `COLORTERM`): added lines and other green marks no longer turn grey.
- **Inline code reads on 16-colour terminals**: where no background tint is available it is underlined instead of looking like prose.
- **Answers are painted in the palette's ink** instead of the terminal's own foreground, so prose reads the same as the rest of the screen on every theme.
- **Where a turn went is a step**: the route row reads `→ route  claude · sonnet-5-5   explain` instead of `⇄ …`; doctor notes are marked `○` instead of `ⓘ`, and an MCP server not checked yet `○` instead of `–`.
- **A limit hit says when the provider is back and what moves with the turn**: `■ claude hit its limit · back at 5pm`, then `continuing on codex gpt-6.1-sol with everything claude read` when the row has room.
- **The tab says what the session is about.** After the first reply, a small model names the session in a few words from the first prompt and what the reply did, replacing the copy of the first line in the terminal tab and the header. It is one isolated call through the user's `claude` CLI (no tools, settings, memory or saved session); a `/rename` wins, `JEV_TITLE=off` turns it off, and if the call fails the first-message name stays.

### Full screen

- **A side panel on wide terminals.** At 110 columns or more the full screen shows THIS TURN, TEAM, PLANS and CONTEXT beside the chat; narrower, they fold into one-line strips above and below it. On a short terminal the team list gives way first (counted in `… and N more`, or `+3` on the strip), so PLANS and CONTEXT stay.
- **Sheets open over the screen.** `/cost`, `/context`, `/why`, `/config`, `/status` and the other sheets are a centred box over the dimmed screen ending with `[esc] close`; Esc or `q` closes it, and ↑/↓, PageUp/PageDown scroll a tall one. Inline, in pipes and with `-p` they are printed with no key hint, and commands in hints are written as text, not drawn as keys.
- **Setting sheets are pickers.** A bare `/model`, `/mode`, `/effort`, `/orchestrate`, `/thinking`, `/permissions`, `/providers` or `/rewind` opens with `▸` on the current choice: ↑↓ (or j/k) move, Enter chooses, Esc closes with nothing changed. `/model` filters as you type, `/mode` and `/effort` take a number, `/permissions` has Allowed and Folders tabs (⌫ removes a rule, `n` starts one), `/providers` uses a ready provider or opens `/doctor` (`r` refreshes), and `/rewind` shows what each turn undoes. Choosing runs the same command as typing it.
- **Ctrl-P, Ctrl-N and Ctrl-T.** Ctrl-P opens the command menu (the status line shows `[ctrl p] commands`), Ctrl-N starts a new session, and Ctrl-T watches the newest worker and goes back. Inside a picker or list Ctrl-P and Ctrl-N move the cursor instead.
- **Approvals choose with ←/→.** The card reads `ALLOW THIS COMMAND?` with `[y] Allow once  [a] Always for …  [n] No, and say why`; ←/→ or Tab and Enter choose, `y`, `a`, `n` and the number keys answer at once, and ↑/↓ never move the choice (so ↓ then Enter cannot save an "always" rule unseen). Approval and confirm cards end with an amber `ASK  waiting for your answer`.
- **Cards and screens fit the terminal.** A card or menu taller than the screen keeps its title, the start of what it asks and its choices; inline (`JEV_INLINE=1`) the input area and cards never outgrow the terminal, narrowing the window no longer erases the conversation, and an empty worker view wraps its note.
- **Sheets show whole below 110 columns.** `/cost`, `/context` and the other sheets are laid out to fit their box, so the right end of a title rule (`1 turn · 250ms`) is no longer cut to `…`.
- **Esc on the command menu takes back its `/`.** Opening the menu with `/` or Ctrl-P and closing it with Esc leaves an empty box, so the next command is not sent to the model as `//model`.
- **One key, one meaning while watching a worker.** During a turn the working row offers `[ctrl c] stop` while a worker view is open, since Esc there goes back to the chat.
- **Problems stay on screen.** A bad keybinding line, a failed clipboard copy or paste, a paste cut at 256 KiB and a link that cannot open are written into the conversation as `✗` lines, not only shown in the status line for three seconds.
- **The welcome's `/resume` row names your last session** of the folder and how long ago it was used (`/resume   fix flaky watch test · 2h ago`).
- **THIS TURN says `◆ waiting for you · 0:06`** in amber while an approval, a question or a yes/no card waits for your answer.
- **PLANS shows a provider cooling down as a full alert meter with `cools in 1h 12m`**, and the turn's own share of its plan window as `+2% of codex 5h` (in THIS TURN and on the closing row) when a reading from before the turn exists.
- **The `/` menu is shorter**: each row is a few words without backticks (the whole sentence stays under the dashed rule), the input line is its filter, and `61 commands` (the live count) sits on the key row; Tab still completes.
- **Approval cards breathe**: the choices sit further apart and the keys read `[←→] choose   [⏎] confirm   [esc] no`. A suggested next prompt shows `→ to accept` right after it, and `✓ copied …` sits flush right on the status line.

### Commands

- **`/diff` opens a viewer** on the full screen: changed files on the left, the selected file's diff on the right; ↑/↓ or `j`/`k` scroll, ←/→ or Tab change file, Esc closes.
- **`/commit` shows the message before committing** on the full screen: a read-only turn proposes it in a card with the files; Enter commits, `e` edits the message, `p` commits and prepares a pull request, Esc commits nothing. Files that look like secrets are left out.
- **`/mcp add`** adds a server to the project's `.mcp.json`: a form on the full screen (paste a URL or a command; the name fills itself in), or `/mcp add <name> <url | command…>` in one line. `/mcp list` lists each server once.
- **`/skill` opens the skill library** on the full screen: a filter, tabs by where each skill comes from, and the selected skill's details beside the list; Enter runs it.
- **`/resume` always asks first and previews.** A bare `/resume` shows the list even with one other session, so Esc keeps the current one; on the full screen it previews each session (turns per provider, the last exchanges), and Ctrl-P pins, Ctrl-T tags and Delete archives the selected one. `/export` and `/copy` include the turns of a resumed session.
- **A `!command` can be stopped, and loses no output.** While it runs the working row shows `running <command>  [esc] stop`; Esc or Ctrl-C ends it and everything it started (`/project check` too). A command that prints a burst and exits at once has every line kept.
- **`jev-code doctor` ends with its verdict** (`✓ All good` or `✗ 1 problem · 2 warnings`), so `jev-code doctor | tail -1` answers.
- **A `!command` reads as one block when it ends**: the head carries how it went (`$ git status ┄┄┄ ✓ exit 0 · 0.1s`, `$ cargo test ─── ✗ exit 101 · 48s`), a long output shows its tail under `⋮ 4,912 lines above`, and no `you !git status` row repeats it. While it runs, its newest line shows on the working row.
- **`/model` names each plan's tier** in its group (`CLAUDE · MAX 5X`) when the probe found it.
- **A `/resume` search shows where the selected session says it**: a line of its conversation under the row, the searched words in amber.
- **`/budget daily 3` works** as `/help` shows it (a bare amount is dollars), and a mistyped `/budget` lists every subcommand.
- **`jev-code doctor` wraps its routing note** to the terminal's width instead of running past it on a narrow window.
- **`/cost` keeps its columns with a long model name**: the name is cut with `…` so turns, tokens, cache and time stay, and the cache share never reads over 100%.

### Orchestration

- **Each worker shows its part and its state.** The side panel, the team strip and the worker view name the part a worker carries (`tests`, `docs`) and whether it is starting, running, done, failed (struck through, with the worker that took over under it) or stopped. The planner names a part with the delegate tool's `part` argument, else it comes from the brief.
- **Moving between workers.** ←/→ on an empty box move between workers in the worker view, and `/worker w2` or a click on a short id opens one.
- **A turn given a team says why.** The route row is followed by the team score against the orchestration line and the planner chosen, and `/why` shows the team score for every turn (`0.42 < 0.60 · solo: …`).
- **Two finished workers on one file are flagged** in the side panel before the planner merges them.
- **`✓ TEAM DONE` after a team's turn**: each part, who did it (a retry marked) and how long it took, then the turn's time and files.
- **Esc while a team works asks first.** A STOP menu offers to stop everything or keep going; Esc again stops everything.
- **The planner row reads `● planner  claude`** (role, then provider; `✓` once its turn ended) instead of a cut model id or `planner planner`.
- **A worker's result names it as the team does**: `w1 codex · done · 2 files`, and a worker that took a failed part over says `w3 claude · took over from w2 agy`; the side panel puts `└ try 2 · took over from w2 agy` under it before its latest step.

### Safety

- **Text from models, commands and files is cleaned before it is drawn.** Escape sequences, control characters and terminal commands in worker output, shell output, diffs, paths, notes, session titles, approval notes and pastes are removed (inline and plain console output included), so nothing can hide code under review, retitle the terminal or write the clipboard. Tabs become spaces, cut text never splits an emoji, and `/copy` copies only what you saw.
- **`/hooks` shows every command whole.** Commands waiting for `/hooks trust` wrap instead of being cut at `…`, and the review says trust covers the commands as written, not the scripts they call.
- **Project files are never written through a symlink.** If a project's `.jev`, `.jev/outputs` or `.jev/handoff` is a symlink, long `!command` outputs and catch-up hand-off files are not written; the files are owner-only, and only week-old outputs jev-code named itself are removed.
- **A shipped `.claude/settings.local.json` is no longer trusted.** Outside a git repository jev-code passes that file to Claude Code only when it wrote it itself; rules you save with "always" or `/permissions` keep working, and an "always" rule is no longer listed with the turn's files or removed by `/undo`.
- **`auto` mode lasts one session.** It no longer carries into later sessions in other folders (an `auto` saved by an older version is ignored); `--mode auto` still starts in it.
- **`/mcp` no longer starts an untrusted project's MCP servers**: in a project not trusted with `/hooks trust`, the health check runs outside it.
- **Secrets are masked in the prompt history file** (`[REDACTED]`, as in the audit log).
- **An internal error now ends jev-code** with exit code 101 after restoring the terminal, instead of drawing on a terminal it had handed back. On Windows each function key sends its own sequence.
- **Ctrl-C at an approval question always stops the turn**, even when the CLI finishes at the same moment; before, the turn could end as an answer.

### Performance

- **Long answers stream smoothly.** The full screen lays out only the newest part of an answer, so a frame costs the same at 200 KB as at 20 KB, also after a resize or inside a code block.
- **The side panel draws faster and writes less**: each chat row is measured once and blank stretches are skipped, about halving a full repaint.
- **Less work while idle.** The first frame after a pause no longer replays missed frames, an open worker no longer redraws 60 times a second, and the worker list is read at most twice a second between turns.

## 1.17.1

TLS-inspecting proxy support and a reproducible Linux development environment.

- **Develop in Docker.** `compose.yaml` and `docker/Dockerfile` provide a Linux development environment matching the repository's toolchains (Rust 1.95, Node 22, pnpm 10), mounting `~/.jev-router.env` read-only for API access.
- **`jev-claude` works behind TLS-inspecting proxies.** The local gateway's HTTPS clients now trust the operating system's native certificate store, so Netskope and similar proxies no longer fail certificate verification.
- **`jev-code` keeps startup fast with native certificates.** Its optional Jev HTTP client waits until the first request to load operating-system certificate roots.
- **Codex funding follows the sign-in mode alone.** A custom `model_provider` or base URL in `~/.codex/config.toml` (such as the Jitera AI Controller) no longer makes Codex a custom, paid backend: a ChatGPT login is a plan login again, so `/providers` and `/budget` stop counting it against the paid cap.
- **jev-code notices when a provider serves a different model than asked.** The AI Controller's `switched to … (requested …)` notice is read from Codex's reply, the turn summary names the model that really answered (`codex · gpt-6-luna (requested gpt-6.1-sol)`), and later turns steer to another provider instead of asking that backend again. A `/model` pin to the rerouted provider is reported rather than silently swapped.

## 1.17.0

Orchestration that actually fires, mouse selection and live workers on the full screen, and long outputs kept whole.

- **jev-code orchestrates more often.** With orchestration on, a request now needs a multi-part score of 0.60 (was 0.70, which almost never fired), and a multi-part request that would normally run on an everyday model is planned by a top model instead of not being orchestrated. `JEV_ORCH_TRIGGER_P` sets the cutoff and `JEV_ORCH_REQUIRE_TOP=on` brings back the old rule.
- **Watch a worker while it runs.** Click a worker's id above the input box, or type `/worker [id]`, to see every tool call it makes, what each returned, its reasoning and its report, updated live. Esc goes back to the chat.
- **Select and copy with the mouse on jev-code's full screen.** Drag to select, and the text is copied when you let go; double-click copies a word; a click opens a link. The wheel still scrolls, and no key has to be held.
- **Long outputs are kept whole instead of cut.** A long `!command` output (or `/project check`) still sends its last 200 lines, and now also saves all of it to `.jev/outputs/` in the project and tells the model where it is, along with every line that looks like an error or warning and the first lines. When a provider is caught up on turns that ran elsewhere and the summary has to shorten them, those turns are written in full to `.jev/handoff/` for it to read. Both folders ignore themselves in git and old outputs are removed after a week. `JEV_DIGEST=off` turns this off.
- **Gemini is now called Antigravity.** Google's models run through Antigravity (`agy`), so jev-code names the provider `antigravity` everywhere it shows it: the router row, `[route]` lines, `/providers`, logs. `gemini` still works wherever a provider is typed or saved (`/provider gemini`, `JEV_PROVIDERS`, chain overrides, older logs and sessions). The models keep their names (`gemini-4-neon`).

## 1.16.0

One chat history for jev-code and Flashboard, kept in a database both share.

- **One chat history for the terminal and Flashboard.** Both read and write the same saved sessions: Flashboard's Chat lists every session from every folder and continues them, and `jev-code`'s `/resume` resumes what Flashboard saved. Each folder now keeps its last 200 sessions (was 10), and the `/resume` list shows them at any age (the startup offer still only looks back 14 days).
- **Saved sessions live in a database.** Sessions and their marks (pins, tags, archive) are kept in one SQLite file, `sessions.db` in the state folder, that the terminal and Flashboard share safely at the same time. Replies are kept whole (they were cut at 4,000 characters), every word said is searchable, and when two programs continue the same session at once the later save becomes a new session instead of overwriting the other's turns. The first run takes in every existing session file and `session-meta.json`; the files are left in place as a backup. Lists read a small summary of each session along an index and page through it, so a history of thousands of sessions lists and searches in about a millisecond. Going back to 1.15 afterwards shows only the sessions saved before the upgrade, since older versions read the files and 1.16 no longer writes them.
- **`jev-code -u` updates.** `-u`, `--update` and `--upgrade` are other spellings of `jev-code update` (with `--yes`/`-y` to skip the question).

## 1.15.1

- **Route MCP requests to configured providers.** Named MCP servers restrict automatic routing to providers with that configuration. Explicit MCP access failures try another provider instead of ending with an error answer.
- **Flashboard's Chat takes attachments.** Drop, paste or pick images, text, code and PDFs (up to 20 MB each, 10 per message). Images go to the model as images; other files are handed over by path.
- **Flashboard's Chat scrolls like an app.** Only the conversation scrolls; the header, side rails and composer stay in place.
- **Flashboard's Chat tab is redesigned.** Providers' plan usage sits beside the conversation, each reply explains its routing in plain words and shows how much of the provider's plan window it used, and tool steps, edits and approvals read as one timeline.
- **Integrated coding-agent chat in Flashboard (`dashboard/`).** Added a **Chat** tab inside the desktop app backed by `jev-turn`'s multi-provider router (Claude, Codex, Gemini/Antigravity, Grok, DeepSeek), with a workspace folder browser, permission modes (`Ask`, `Edit`, `Plan`, `Auto`), model pinning, live tool-approval prompts, edit diffs, and macOS portability alongside Linux.

## 1.15.0

Gemini plan usage in jev-code, and Flashboard, a desktop usage dashboard, joins the repository.

- **jev-code shows how much of the Gemini quota is used.** When Gemini runs through the Antigravity CLI, jev-code asks `agy -p /usage` in the background (at start and after Gemini turns, at most every five minutes; no tokens are spent) and treats the busier of the 5-hour and weekly windows like Claude's and Codex's plan readings, in the router row, `/cost` and worker balancing. The CLI's auto-updater is switched off for that call. On by default; `JEV_GEMINI_USAGE=off` turns it off.

- **Flashboard shows what you have used of your plans and credits.** A separate Linux desktop app (Tauri and Svelte, in `dashboard/`) with cards for Claude, Codex, Antigravity and DeepSeek, a history chart, threshold notifications, a tray icon and keyboard and screen-reader support. It is not part of the downloadable jev-code release: build and install it from a checkout as `dashboard/README.md` describes.
- **Antigravity quota is read through `agy -p /usage`,** with the CLI's auto-updater switched off for that run. `agy` has also been seen answering with every window full while signed in; Flashboard shows that as no data.

## 1.14.3

MCP elicitation questions reach the terminal, and `/update` survives a replaced binary.

- **MCP servers can ask questions in jev-code.** Claude and DeepSeek elicitation requests now show an interactive form, including in auto mode, and return typed answers, declines or cancellations to the server. Cancelled requests close the form without sending a stale answer.

- **`/update` still finds the install folder after the running binary was replaced.** On Linux, replacing `jev-code` on disk while a session stays open makes `/proc/self/exe` end in ` (deleted)`, which caused a subsequent `/update` in that same session to fail with `cannot tell where jev-code is installed: No such file or directory`. The release updater now falls back to stripping ` (deleted)` or resolving the parent folder directly.

## 1.14.2

Smooth working-row shimmer and eased mouse wheel scrolling.

- **Soft highlight shimmer on the active row.** While a turn works, a soft highlight now sweeps smoothly across the working row text (for example `cargo test`) at 60 fps (`FRAME_TICK`), rewriting only changed rows inside synchronized updates. It falls back to the plain accent on light terminals, with `NO_COLOR`, or when reduced motion is requested.
- **Eased mouse wheel scrolling in full-screen mode.** Full-screen mode now enables SGR mouse reporting so every mouse wheel notch smoothly scrolls 4 rows and eases to a stop instead of jumping or relying on arrow-burst heuristics. PageUp and PageDown also glide to their destination. Hold Shift to select text or click a link in the terminal, or set `JEV_INLINE=1` to use the terminal's own scrollback.

## 1.14.1

The mouse wheel scrolls the chat.

- **The mouse wheel scrolls the chat in full-screen mode, and text selection still works.** With the mouse left to the terminal, most terminals send the wheel as Up and Down arrow keys, which recalled history or moved the cursor instead of scrolling. A burst of arrows that arrive together in one direction (one wheel notch) now scrolls the chat one row per arrow, while a single arrow press keeps its meaning. The terminal reports nothing, so this is a heuristic: a wheel that sends one arrow per notch still looks like a key press, and the arrows go to a completion menu or an approval question when one is open. Use PageUp/PageDown, or `JEV_INLINE=1` for the terminal's own scrollback, in those cases.

## 1.14.0

Downloadable releases, `/update` that installs them, and experimental native Windows.

- **Releases are downloadable binaries, and `/update` updates them.** Pushing a `vX.Y.Z` tag now builds jev-code for Linux and macOS (x86_64 and arm64) and publishes `jev-code-vX.Y.Z-<platform>.tar.gz` with its SHA-256 on GitHub. A downloaded jev-code runs `/update` (or `jev-code update [--yes]`) against the newest release: it shows the version change, and after you confirm downloads the tarball, verifies the checksum and replaces `jev-code`, `jev-ask`, `jev-chat`, `jev-gateway`, `jev-delegate-mcp`, `jev-claude` and the orchestrate mod. Every file is staged before any is replaced, so a failed download, a checksum mismatch or an unwritable folder changes nothing. A build from a checkout still updates the checkout; `JEV_SOURCE_DIR` always selects that. `JEV_INSTALL_DIR` names another install folder. The once-a-day startup notice and `JEV_UPDATE_CHECK=off` work the same for both.
- **Native Windows support (experimental).** jev-code now builds and passes clippy on Windows in CI (a hard check; the old Windows job failed on `libc` and was allowed to), and releases include `jev-code-vX.Y.Z-windows-x86_64.zip`. On the Windows console, approval questions read keys (they used to answer "no" without asking), typing ahead during a turn, `/resume` and `/mcp` work, and the terminal width is read from the console. `!command`, hooks and checks run through `cmd /C`, a cancelled turn's process tree is stopped with `taskkill /T`, `HOME` falls back to `USERPROFILE`, and provider CLIs are found as `.exe` or `.cmd`. `/update` replaces running programs by renaming them aside. `scripts/install-release.ps1` installs a release and `jev-claude.cmd` starts the new `jev-claude.ps1`. Nobody has used it on a real Windows machine yet; see `docs/platforms.md` for what is verified and the known gaps.
- **Update checksums no longer need `sha256sum` or `shasum`.** The release updater checks the SHA-256 itself.
- **Install without building.** `scripts/install-release.sh` (`curl … | sh`) downloads the newest release for your platform, verifies it and installs it into `~/.local/bin`.

## 1.13.3

Queued messages stay in sync with the running turn.

- **Keep queued messages in sync with the running turn.** Up checks pending provider updates before taking a queued message back for editing. Ctrl-C also withdraws dropped messages from the provider, so they cannot be sent after disappearing from the queue.

## 1.13.2

A thread now names itself, so the terminal tab shows it.

- **A new thread is named from its first message.** The terminal tab and header showed `jev-code` until you ran `/rename`, because nothing named a thread on its own. An unnamed thread now takes a short title from the message you send (slash commands do not name it), and the tab shows it as soon as the turn starts. `/rename` still overrides it.

## 1.13.1

Terminal selection, readable reasoning lines and thread-named tabs.

- **Mouse stays with the terminal in full-screen mode.** `jev-code` no longer enables terminal mouse tracking, so clicking and dragging selects text (including block selection) and clicks links as usual in your terminal; use PageUp/PageDown and Ctrl-Home/Ctrl-End to scroll the chat pane.
- **Thought lines wrap instead of truncating.** Long `◆ Thought` lines now wrap onto indented continuation rows aligned under the first word rather than cutting off with `…`.
- **Terminal tabs show the thread name and state.** The window and tab title now shows the activity mark (`○`, `●`, `?`, `✓`, `✗`) followed directly by the session name (or `jev-code` when unnamed).

## 1.13.0

True billing, one shared budget, measured quality and provider health.

- **Context windows and prompt caches are now facts about one model on one backend, with their evidence shown.** A context window a backend reports (Codex's model cache and the window in a thread's rollout, the window Claude Code and DeepSeek print for a one-model turn, an ACP agent's usage size) replaces the catalog's fixed size for that backend only, and absurd values are ignored. Models are filtered on the session plus what the request really adds in the receiving provider's tokens: the new prompt, catch-up text, tool definitions and room for the answer, with a characters-per-token rate measured per provider only from turns that reported a request size. After an answer only the cache the provider reported (read plus written) counts as warm, not the whole context; the cache window is a prior flagged "assumed" until observed gaps (a hit after a gap, a miss after a gap) move it, a provider with no documented window is no longer warm for ever, and the cache is identified by provider, model and backend. Counted hit ratios are kept between sessions (counts only, no prompt text, 30 days) and `/bench` shows them with the number of turns and `assumed`/`observed` labels. A warm cache stays advisory: it never overrides the quality floor, a hard rule, plan steering or a pin, and a cache that counted turns show rarely hits no longer holds a model.
- **Providers are proven rung by rung, and a known incompatibility is no longer rediscovered every session.** Each provider now has a readiness ladder (installed, logged in, entitled, protocol-compatible, validated for this project) with evidence and time per rung; rungs nothing has shown stay "unverified". A lasting failure (a login that failed, a retired client, a folder the CLI refuses) holds the provider until the underlying fact changes (the CLI file, the login file, the funding backend, the folder's trust) or 24 hours pass, and is remembered across sessions in `provider-readiness.json`; a model your plan lacks is remembered per project. Empty answers and stalls keep the circuit breaker, which now lets exactly one trial attempt through after its pause (an answer closes it, a failure reopens it for twice as long). `jev-code doctor` and the new `/providers probe` run a capability handshake that sends no prompt and spends no quota (`--version`, the flags jev-code relies on in `--help`, an ACP `initialize` for `agy` and `grok`, folder trust). `/providers` shows the rung reached, the last evidence time and the next retry; `doctor` explains how to fix each failed rung; a pinned provider that is held gets an error naming the rung instead of being swapped.
- **Accepted work is measured, shown and can steer routing.** A turn is now judged accepted, rejected or unverified from what is observable: only a passing check after changes accepts it, a failed check or an undone-then-redone turn rejects it, and an answer alone is never "accepted". `/verify off|auto|<command>` (also `JEV_VERIFY`, default off) runs a check after a turn that changed files: `auto` picks the project's cheapest (`cargo check`, an npm `test` script, `pytest -x`, `go build`), never in plan mode or after a turn that changed nothing, with a 5-minute timeout and truncated output. A failed check is put in front of your next prompt once. `JEV_VERIFY=on` now means `auto` (it used to run the full test command). The audit log records the task type, acceptance, check time, retries, rework and tokens per turn (older lines still read). `/bench` shows accepted-rate with `n=`, rework and tokens per accepted turn per model and task type. With at least 5 checked turns each, models of the same tier reorder by accepted-rate then cost per accepted turn (`JEV_LEARNED_ROUTING=off` disables it); pins, your chains, security, budget and quota steering are never overridden and no data changes nothing. `scripts/provider_eval.py audit --arm LABEL=PATH ...` compares a router run with a pinned baseline from audit logs alone.
- **One usage ledger and budget admission for the planner and its workers.** Before an attempt starts, jev-code now reserves its estimated maximum in a ledger file shared by the main process and the `delegate_mcp` processes (`usage-ledger.json` in the state folder, changed under a lock), and settles the reservation with what the attempt really used. Planner turns, retries and failovers, and every worker attempt are admitted the same way, so concurrent attempts can no longer pass a paid cap together, and the planner's spend is seen by its workers across processes. Failed or cancelled attempts without a report count as unknown consumption, and the reservation of a process that died is reaped as unknown too. New: a daily paid cap over all sessions (`/budget daily usd 20`) and a soft subscription allowance per provider (`/budget allowance 5m`, a warning, never a refusal). `/budget` now shows paid money (hard) and subscription quota (soft) apart, with what is reserved in flight.
- **Billing follows how each CLI is actually funded, not the catalog's label.** jev-code now reads each provider's own configuration (presence and kind only, never a key): Codex's `model_provider` and sign-in mode, a Grok, Gemini or Claude API key against a saved login, a custom endpoint, and DeepSeek's key. A CLI that is not on its native login (an API key, a custom endpoint such as a non-OpenAI Codex provider, or no login that can be seen) is treated as paid use: the budget cap, the paid-fallback switch and the worker checks apply to it, and `/budget` shows "billing unknown" instead of inventing dollars. `/providers` and `jev-code doctor` show the kind per provider ("ChatGPT login", "API key (per token)", "custom endpoint (billing unknown)").

## 1.12.0

Accepted work, steadier providers and a shared budget.

- **Antigravity and Grok token counts are used when the agent reports them.** If the finished prompt carries input and output token counts (and the cached share), the turn's consumption is recorded instead of staying unknown. An agent that reports nothing, or only half of it, still shows as unknown, never as zero.

- **The paid-use cap counts the workers too.** The planner and the delegate tool's workers (a separate process) now write each finished attempt to a shared `spend-ledger.jsonl`, and both sides check the cap against the total of the session: a worker can no longer spend after the planner would refuse the same paid model, and `/budget` shows the combined spend. A worker counts from its project's newest session start; spend with no reported usage still makes a capped session fail closed. This is still an admission check between attempts, not a hold on spending already under way.

- **Codex models use the context window your backend reports.** jev-code reads Codex's own model list (`$CODEX_HOME/models_cache.json`, the usable share of each window) instead of assuming 500k for every Codex model, so a model with a larger window is no longer skipped for a big session, and a smaller one is no longer overfilled. `/context` shows the same window. Models Codex does not list keep the built-in size.

- **A provider that keeps failing is paused instead of rediscovered every session.** After four empty answers, stalls or retired-CLI errors in a row, a provider is skipped for 10 minutes (doubling each time it fails again right after, up to 2 hours), and the pause is remembered across sessions and by workers. Any answer ends it, `/providers refresh` ends it at once, and `/providers` says why a provider is paused. Limits, logins, folder refusals and unknown errors never count.

- **`JEV_VERIFY=on` checks a turn's work with your project's own tests.** After a turn that answered and changed files, jev-code runs the project's test command (the same one workers use), says whether it passed, and `/health` shows how many of each provider's turns passed. The verdict is also kept in the audit log, and `/bench` shows `tests passed N/M` per model, so you can compare models by work that held up, not by answers returned. Off by default; a run with no test command, a timeout or a Ctrl-C counts as not checked, never as a failure.

## 1.11.13

Update notices.

- **jev-code tells you when a newer version is available.** At the start of an interactive session it checks the source checkout's upstream in the background (at most once a day, never delaying the banner) and prints `jev-code X is available (you have Y): run /update` when the version on main is higher. A version found earlier is announced again at each start until you install it. `JEV_UPDATE_CHECK=off` turns the check off.

## 1.11.12

Grok bills your API key, not your login's plan.

- **Grok uses your `XAI_API_KEY` even when you are also signed in with `grok login`.** The Grok CLI prefers a saved login over the key, so turns ran on the login's plan and stopped at its free usage limit. With a key set, jev-code now runs Grok under a Grok home that links everything in `~/.grok` except the login (`~/.local/state/jev-router/grok-key-home`). Sessions, config, skills and memory stay shared, and your login is left untouched for plain `grok`.

## 1.11.11

Routing safeguards, honest usage accounting, bounded handoffs, and budget-aware workers.

- **The example environment file lists the missing credentials and settings.** It includes the Grok API key, the Jev key alias, compaction, worker auto-merge, privacy, log paths, and tuning controls. Shell-only UI, gateway, and evaluation settings are separated from file-backed settings, and the orchestration defaults are corrected.
- **Hard security constraints survive routing-service failures.** A missing judgment no longer lets security-sensitive requests remain on DeepSeek or Grok; explicit pins are still refused rather than silently replaced when barred for the task.
- **Continuing difficult work can upgrade without losing its provider unnecessarily.** Automatic routing meets the task's quality floor before retaining a light model, and a nearly exhausted Claude plan can move continuing work to an eligible alternative. User pins remain unchanged.
- **Context occupancy is no longer guessed from cumulative turn consumption.** Missing per-request measurements show as unknown and do not trigger false context-overflow errors or automatic compaction.
- **Failover carries partial work forward.** Every failed attempt's file and command activity is recorded before retrying and stays in the saved conversation after another provider succeeds; discarded draft answers are not passed on. Tool counts include all attempts.
- **Provider handoffs respect their estimated token budget.** Long histories keep a bounded recent excerpt, identify omitted earlier turns, and leave the canonical history intact.
- **Unknown consumption is not reported as free usage.** Antigravity and ACP workers report unavailable consumed-token counters explicitly; JSON uses null rather than zero. Known consumption from empty or quota-ended results is retained, and failed or cancelled attempts without counters are marked unknown in the meter. Paid caps stop further paid admission when consumption cannot be checked.
- **Delegated workers enforce paid-use policy at model admission.** They honor reached caps and paid-fallback restrictions, and completed attempts feed the same synchronized worker-policy meter. This is still policy-instance accounting, not a shared ledger across the main agent and MCP processes or a reservation for concurrent work.

## 1.11.10

Failover moves past providers that stop answering, background gateway requests back off after rate limits, and fake CLI tests keep your failure logs clean.

- **An empty or stalled provider no longer consumes the whole failover chain.** After two different models from one provider fail to answer, the remaining models from that provider are skipped for the current turn. Other providers can still answer, and the next turn can retry without a persisted cooldown.
- **Fake CLI tests no longer write apparent crashes and usage-limit bursts into your failure log.** Scripted test backends disable failure recording for their own commands, including when another crate runs them. Real provider diagnostics remain enabled, and command-local `JEV_FAILURE_LOG` overrides can direct a run to an isolated log.
- **Background gateway requests stop hammering models that just returned 429.** One-shot auxiliary requests remember each rejected model across turns, use Sonnet when Haiku is cooling down, and return a temporary 429 with `Retry-After` when both are unavailable. Concurrent requests share the same bounded fallback; main turns, tool-using forks, subagents and explicitly requested models are unaffected.

## 1.11.9

Codex commands can use the network and local ports when you allow it, and say so when the sandbox blocks one.

- **`CODEX_NETWORK=on` lets Codex commands use the network and local ports.** Codex runs in a `workspace-write` sandbox with no network, so `vitest`, a dev server, `gh` or `git push` failed inside it with `listen EPERM: operation not permitted 127.0.0.1` or "GitHub access is blocked", and its summary then covered only what it could reach. The setting passes `sandbox_workspace_write.network_access=true`; file writes stay confined to the workspace, and plan mode stays read-only and closed. It is off by default.
- **A Codex command the sandbox blocked now says so.** The first failed command per turn that looks like a blocked port or network call shows a hint naming `CODEX_NETWORK=on` (or another model) as the way out.

## 1.11.8

A Grok run that dies with `cancelled` fails over instead of ending the turn, and failed CLI lines are kept for diagnosis.

- **A Grok run that reports `cancelled` on its own moves to the next model.** Grok sometimes ended a turn with the bare word `cancelled` (13s and 80s in, no key pressed). It was classified as an ordinary failure, so the turn stopped with no answer and had to be sent again. It is now treated like a stalled run: the turn fails over, with a note that the model stopped answering. Your own Ctrl-C is unaffected, and a longer message that merely contains the word is still an ordinary failure.
- **The raw line behind a failed CLI attempt is kept.** The turn log only holds the message a backend extracts, which can be one word. Every failure line a provider CLI prints is now also appended, with secrets masked and cut at 4000 characters, to `provider-failures.jsonl` in the state folder (`JEV_FAILURE_LOG` moves it), so the cause of the next one can be read.

## 1.11.7

- **Paste copied images and files with Ctrl-V on Linux.** The interactive prompt now reads PNG images, file-manager selections and text from the Wayland or X11 clipboard (requires `wl-clipboard` or `xclip`). Images are saved privately and attached to the next message; clipboard failures appear in the prompt.

## 1.11.6

Gemini and Grok workers can run shell commands again.

- **Workers answer tool calls by a rule instead of denying them all.** A delegated worker has nobody to approve its tool calls, so every shell command a Gemini worker asked about was denied and the worker stopped without an answer (9 of 13 Gemini delegations failed). A worker now may run what `CODE_ALLOWED_TOOLS` allows (editing workers only) and commands that only read or build and test the project (`git status`/`diff`/`log`, `grep`, `cat`, `cargo test`, `npm test`, …), as long as no path in them leaves its worktree (`/…`, `~`, `..`). Committing, the network and anything else is still denied. Claude Code and Codex workers are unchanged: they decide inside their own CLI.
- **Grok workers run over ACP.** Headless Grok denied every shell command itself; a worker now runs `grok agent stdio`, so its shell commands reach the same rule, and an editing worker may edit files inside its worktree (not `.git`), since Grok has no accept-edits mode. Grok turns in a session are unchanged. The request shapes were taken from the ACP spec; anything Grok sends in another shape is denied, never allowed.
- **A Grok model the login cannot use is skipped.** "unknown model id" (as `grok-build-0.1` is for a free grok.com login) now counts as not on the plan, so the next model is tried, and a Grok quota error over ACP keeps its detail so the provider cools down.

## 1.11.5

A message that starts with `#` reaches the model instead of landing in AGENTS.md.

- **Only `# note` (a space after the `#`, one line) is a note.** Any message that started with `#` was appended to the project's AGENTS.md and never sent, so `#995 is merged already`, `#2, I allow` or a pasted block beginning with `#` vanished into the team's instructions file. A note now needs a space after the `#` and fits on one line; everything else is sent as a message.

## 1.11.4

Gemini 4 Neon joins the model catalog.

- **Gemini 4 Neon (`gemini-4-neon`) is routable.** Google's new frontier model is listed as a Top-tier Gemini model, available on the Google AI Pro/Ultra subscription. It is now the Gemini pick for security, hard debugging and review turns, ahead of Gemini 4 Argon, which stays as the next Gemini fallback. Like Argon, it is not reserved for very hard turns only. The catalog was re-checked against every provider on 2026-11-21; no other current, generally available model was missing.

## 1.11.3

A prompt with a dash or another multibyte character before a secret-looking name no longer crashes the turn.

- **Redaction no longer panics inside a multibyte character.** Every outgoing prompt is scanned for secrets. The scan took the character before `:` or `=` by byte and stepped one byte past it, so a multibyte character there (an en dash, an arrow, an emoji) put the slice inside that character and the turn panicked. A prompt as ordinary as `Keep PKCE – : mandatory` was enough. The scan now steps past the whole character.

## 1.11.2

Resuming a session brings its conversation back onto the screen.

- **`/resume` and `-c` bring the old conversation back onto the screen.** Resuming a session only printed a line such as `resumed 12 turns`, so the scrollback stayed empty even though the session was loaded. It now draws the saved turns as they looked when they ran: what you sent, the model that answered, its tool calls and the answer. A session of more than 30 turns shows the latest 30 and says how many earlier ones are not shown.

## 1.11.1

A long pasted prompt is routed on what you asked, not on the paste.

- **A long prompt with a big paste no longer routes as `unclear`.** The whole prompt, including a page of pasted HTML, went to Jev's judgment, so the paste drowned the ask and the turn was classified `unclear (unsure)` and sent to a mid-tier model, which also kept subagent orchestration from starting. The judgment now reads the start and the end of a long prompt (1,500 characters each, with a note between), where the ask usually is. The model still receives the whole prompt.

## 1.11.0

Cross-provider subagents and delegation telemetry in jev-code, Gemini Antigravity (`agy`) integration, and queued message withdrawal fix.

- **Subagents and delegation work seamlessly across all providers in `jev-code`.** Subagent and worker invocations across Claude (`Agent`, `Task`), Codex (`spawn_agent`, MCP tool calls), Antigravity/Gemini (`invoke_subagent`, `subagent`), and Jev's cross-provider orchestrator (`delegate`, `jev__delegate`, `mcp__jev__delegate`) now consistently display with the dedicated cyan `⇉ Delegate` marker in the transcript, stand alone instead of getting grouped into collapsed tool runs, and cleanly report active delegation on the working spinner. Codex tool calls, web searches, and subagent items are now streamed and completed live.
- **Gemini runs on Antigravity (`agy`) whenever it is installed.** Google retired Gemini CLI's own login, yet jev-code kept choosing `gemini` when it found that old login, so a Gemini turn failed and fell over to another provider. Now `agy` is used whenever it is on PATH, and `gemini` only on a machine without `agy`. Gemini counts as ready only when `agy` is signed in (or an API key is set), and the install, login and trust hints name `agy`.
- **A queued message you take back to edit is no longer sent twice.** While a turn runs, Enter queues your message and offers it to the running turn. Pressing ↑ to take it back out and edit it used to leave that first copy with the turn, so the turn received both the original and your edited message. Taking a message back now withdraws the copy the turn was offered, and only the edited message is sent.

## 1.10.0

`/mcp` becomes a list you can navigate: one row per server, live status, a card per server, and login from the list.

- **`/mcp` is a list you can move around in.** Each server shows once, however many providers have it, with a status dot that fills in while you look: `●` connected, `◐` needs login, `✗` failed, `○` off, `·` not checked. The dots come from `claude mcp list` (which connects to each server) and `codex mcp list --json` (which says whether a sign-in is missing), run in the background. ↑↓ move, typing narrows the list (by name, URL, transport or provider), Enter or → opens a server's card with its full target, how each provider sees it (and why one failed), and a `Log in with claude` / `Log in with codex` action. ← or Esc goes back; Esc clears a search before it closes the list.
- **`/mcp login` without a name opens the same list**, and Tab completes server names after `/mcp login`. `/mcp list` still prints the plain table, as does `/mcp` when there is no terminal.

## 1.9.3

Bug fix: the context meter no longer reads full after one busy Codex turn.

- **The context meter is right after a Codex turn.** Codex reports one token count per turn, the sum over every request the turn made, and an agent turn re-sends the conversation on each tool call. jev-code took that sum as the context size, so a short session with one busy Codex turn showed 100% (878K "used" when the conversation was 51K), warned that switching away would rebuild 878K tokens, and weighed staying with Codex on that inflated cache. It now reads the last request's size from Codex's session file (`~/.codex/sessions/…/rollout-…-<thread>.jsonl`, or under `CODEX_HOME`), and falls back to the turn total only when that file has none.

## 1.9.2

Bug fix: `/update` works again when a local tag differs from the one on GitHub.

- **`/update` no longer fails on a clashing tag.** It fetched with `--tags`, so one local tag that differed from the remote one (`! [rejected] v1.0.0 -> v1.0.0 (would clobber existing tag)`) failed the whole check with only "failed" to show. It now does a plain fetch, which still picks up new release tags but leaves your existing tags alone.
- **Update failures show Git's diagnostics and exit status.** `/update` keeps messages from Git and its transport helpers, including helpers that write to standard output, so fetch failures are easier to diagnose.
- **`/update`'s help says `main`.** It still named `master`, the branch's old name; the update follows `origin/main`.

## 1.9.1

Bug fixes: a turn now moves on from a Gemini CLI that Google retired, and a failed tool shows a clean message.

- **A retired Gemini CLI no longer ends the turn.** When Gemini answers "This client is no longer supported … migrate to Antigravity", the turn fails over to the next model, as it does for a usage limit, and gemini is skipped for the rest of the session. `/providers`, `/doctor` and the scoreboard say why and what to do (install Antigravity, `agy`, and log in there). `/new` does not clear it, since only a new CLI can.
- **Claude is no longer sent to tools it does not have.** The note jev-code gives claude told it to use `Grep` and `Glob`, which current Claude Code builds do not offer, so it called them, failed, and fell back to `sed`. The note now says to search with them if it has them, else `grep` or `find`.
- **A failed tool shows its message without Claude Code's `<tool_use_error>` tags.**

## 1.9.0

A new look for jev-code, modelled on Grok Build: only the input box is boxed, and the conversation gets the room.

- A header row on top names the branch, the folder and the session, and on the right how turns are routed, each subscription's plan use and how full the context window is. It replaces the side panel and the router row under the box.
- A run of tool calls prints as one row that reads as a sentence, `◇ Edited parser.rs, explored 3 files, ran 2 commands +12 −4`, once the run is over. A call that failed still prints its own rows under it, with the output that says why. While the run goes, the working row says what is running now. `/diff` shows the edits line by line; `JEV_TOOL_ROWS=all` brings back a row, a result and a diff for every call.
- What you sent is a padded shaded band with the time you sent it. The model's thinking leaves `◆ Thought · …`, the answer is plain bright text (no bar down its edge), and a turn ends with a quiet `Worked for 14s · ✓ codex`.
- The input box carries the route and the permission mode in its bottom edge (`auto · edit mode`). Under it, the keys that work right now: `Enter:send │ Shift+Enter:newline │ Shift+Tab:mode │ /:commands │ @:files`, or the menu's and a running turn's keys. A hint that does not fit is left off whole.
- The `/` menu opens above the box. It lists command names only, so descriptions fit on narrow terminals; the selected command's arguments (`/model [target]`) head the menu, and the selected row is raised.
- An approval or a yes/no question is a raised card with a bar down its left edge and `● 1. Yes` / `○ 2. …` choices.
- Messages queued during a turn show as `#1 then run clippy`, and the working row reads `⠹ Running cargo test 12s`, the command in the accent colour.
- Text stays readable on light terminals. Yellow, green, cyan and magenta (warnings, the mode name, code spans, provider names) use darker shades there that measure at least 4.5:1 on white; before, some measured under 2:1. Dark terminals keep their own palette.
- The input box's border is easier to see, so it is clear where to type.
- The header and the banner shorten a long folder path from the front (`…/project/repo`), keeping the folder name instead of cutting it off.
- A failed turn's message is indented like the rest of the turn and names the model as `claude · sonnet-5-5`.

- **Code layout (no change in behaviour).** The source is now organised as bounded contexts (`approval`, `backend`, `catalog`, `changes`, `judgment`, `orchestration`, `providers`, `routing`, `session`, `shared`, `turn`, `tui` and more), each split into `domain`, `application` and `infrastructure`. An architecture test checks which context may import which and that an inner layer never reaches outward; `docs/architecture/DDD.md` has the plan. Every command's output is byte-identical to 1.8.2 apart from the UI work above.

## 1.8.2

The repository's main branch is renamed.

- The repository's main branch is now `main` instead of `master`. A checkout that updates with `/update` keeps working as long as its upstream is set; if yours still tracks `origin/master`, run `git branch -m master main && git fetch origin && git branch -u origin/main main`.

## 1.8.1

Antigravity follows `CODE_ALLOWED_TOOLS`, and a denied command no longer burns through every model.

- `CODE_ALLOWED_TOOLS` now also covers Antigravity, which asks jev-code about each command instead of reading the rules itself. A command your rules allow (for example `Bash(python3 *)`) runs without a question, also in `-p` and scheduled runs, and the screen shows `✓ allowed (CODE_ALLOWED_TOOLS)`. Rules apply in every mode except plan. Each command in a chain must match, and commands with `$`, backticks, subshells or redirects to a file never match.
- When a run has nobody to approve a command and the model then stops with an empty answer, the turn now ends with one message saying which tool was denied and how to allow it. Before, jev-code counted it as a failed model and tried the same prompt on other models, which all hit the same denial.
- jev-code's own git calls no longer run filter programs set in the repo's own `.git/config` (or its `config.worktree`). An agent edit to that file can no longer make jev-code run a command without asking. git-lfs and git-crypt filters still run when they point at the `git-lfs` or `git-crypt` on your `PATH`, and so do filters in your global git config.
- A `.jev/team.json` pin that fails during a turn now hands the turn to automatic routing instead of ending it. The route line says the pin was skipped. A pin that cannot be used before the turn starts is still reported, as before.
- A shell command that prints a very long line no longer shows an extra empty line after it.
- Files the system adds on its own (`.DS_Store`, `._*`, `Thumbs.db`, `desktop.ini`) no longer stop jev from replacing an extension it installed.

## 1.8.0

Delegation that does not waste the planner's time or tokens, and plan usage from the start.

- `delegate` no longer makes the planner sit idle: it returns a task id at once, and the worker runs and is tested in the background while the planner keeps working. A new `wait` tool collects the results, and auto-merges happen there, never while the planner may be editing. `wait` takes optional task ids and a timeout (`0` only checks).
- Delegated work merges itself when it is proven: when an editing worker finishes, jev runs the project's tests in its worktree, and if they pass and the changes apply cleanly they go into your working tree when the planner collects the result. The planner gets the report and the file list instead of reading the whole diff, which saves tokens on every worker. A new `undo` tool takes one worker's changes back out. With no test command, failing tests, a conflict, or `review: true`, the planner reviews the diff as before. `JEV_AUTO_MERGE=0` turns auto-merge off.
- Read-only delegated pieces (research, finding code) now run in your project folder in plan mode with no worktree, so they see your uncommitted edits and leave nothing to merge. On Gemini and Grok, whose CLIs do not enforce plan mode, they still get a throwaway worktree.
- Worker log records carry `started_at`, `finished_at` and `duration_ms`, so you can see how parallel workers overlapped.
- The router row and `/status` show how much plan is left from the start, not only after a Claude turn. The last reading per provider is saved across restarts and dropped once its window resets. Codex usage is read from Codex's own session files, and DeepSeek shows its remaining balance (`deepseek $4.20 left`).
- Grok works with an `XAI_API_KEY` instead of `grok login`. Set the key in your shell or in `~/.jev-router.env`: Grok shows as ready, jev-code passes the key to `grok`, and `doctor` offers it as a fix.
- Vim `dd` on the last line of a multi-line message no longer crashes jev-code.
- A repo's `.jev/team.json` pin now respects your own `avoid` and `only` rules for the turn's task. When they exclude the pinned provider, or it cannot do that kind of work, the turn routes automatically and the route line says why. A pinned provider or model that is logged out, cooling down, failed over or unknown is still reported, not swapped.
- jev-code's own git calls (status bar, doctor, completion, repo map, undo, delegate worktrees) no longer run a repo's `core.fsmonitor` program or its hooks, and their diffs skip `textconv` and external diff programs. Filter, merge and credential programs still run, because git-crypt and git-lfs depend on them.
- Privacy rules catch files mentioned with `path:line:col`, `path:10-20` or `path#L4` suffixes, also inside quotes (`` `config/.env`:12 ``).
- Huge day counts in `/sessions clean <days>` and `since:Nd` no longer overflow; they can never delete recent sessions.
- `since:` with a non-ASCII unit (`since:7日`) is refused instead of crashing jev-code.
- Installing an extension refuses to replace a folder of the same name unless jev installed it: it is in the extension list, or its files match its manifest exactly.
- `!command` keeps only the output tail it sends to the model in memory, even for output without line breaks, so long-running noisy commands no longer grow without bound. Long lines reach the model unbroken.
- Cron schedules treat `*/n` in the day fields as unrestricted, as standard cron does (`0 9 */2 * 1` means odd days that are Mondays).

## 1.7.1

A quieter, more premium look for the terminal UI.

- Box borders and rules use a recessive grey, so the frame steps back behind the text.
- The accent (prompt, markers, spinner) is a soft steel blue instead of plain cyan on dark terminals.
- Usage meters use sage, amber and rose instead of raw green, yellow and red.
- Provider colours are unchanged.

## 1.7.0

A live answer, and reasoning you can choose to see.

- The answer is drawn as it is written on Claude, DeepSeek, Gemini and Antigravity, instead of appearing only when the turn is done. The finished answer replaces the preview. Codex and Grok deliver the answer when complete.
- `/thinking on|off` prints the model's whole reasoning, or its one-line trace. The choice is kept for the next session; `JEV_SHOW_THINKING=1` still seeds it.
- The Router panel and `/providers` now show `agy` next to `gemini` when Antigravity is the CLI running it.

## 1.6.0

A `/skill` command, and a clearer terminal UI.

- `/skill` lists your skills in a table, runs one (`/skill db the users table`), shows one before you run it (`/skill show db`) and starts a new one (`/skill new db query the database`). Typing `/skill ` opens a menu of skills with their descriptions and argument hints. Skills in a project's `.claude/skills/` are read too.
- `/help` is easier to scan: descriptions start in a narrower column, so most fit on one line instead of wrapping.
- A failing command's output no longer repeats the line already quoted on its result row.
- Tool calls read at a glance: the tool name is bold with an accent marker, and each result starts with a green ✓, a yellow ✗ (a command that reported failures) or a red ✗ (it failed).
- Between tool calls only the calls show: what the model says moves to the working row, and its reasoning leaves a one-line `✻` trace. `JEV_SHOW_NARRATION=1` brings the narration back.
- The answer has a thin accent bar down its left edge (with colour on).
- jev-code now fills the terminal: the chat on top, the input box under it and the side panel (router, context, branch) as a full-height column on the right. Scroll with the wheel or PageUp/PageDown. Below 100 columns the panel moves under the box. The terminal's own scrollback no longer holds the chat; `JEV_INLINE=1` brings the inline layout back.
- Edits show as a diff: line numbers, with the removed and added lines on red and green rows.

## 1.5.1

A fix for `/compact` on a full session, bounded test concurrency, and an audit log that shows what a long turn did.

### Fixes

- **`/compact` works when the old session is full.** The summary is now requested in a fresh, read-only CLI session from a size-limited copy of the recorded conversation (tool summaries included), so it no longer depends on the old session having room left. A history over the limit keeps its beginning and its most recent part, with the omitted middle marked. If no summary comes back, the original conversation and its saved session are left intact.
- **Bounded test concurrency.** Tests default to eight harness threads instead of 24, and the 30-round Git regression uses four workers instead of spawning all 30 at once, reducing open-file pressure that could fail Git-backed tests.

### Development

- **Audit log shows what a long turn did.** Each `turn` line in `audit.jsonl` now also records `cached_tokens` (the cached share of `in_tokens`), `context_tokens` (the size of the last request, when the CLI reports it) and `tool_calls`, so a slow turn can be told apart: many tool calls over a growing context, or a cold cache. Older lines still read, with these as 0.

## 1.5.0

A terminal UI revamp (shaded prompts, light/dark themes, a btop-style side panel, live workers, quieter tool output), models that no longer promise updates they cannot give, and faster tests and reinstalls.

### Features

- **Start on a clean screen.** `jev-code` and `jev-claude` clear the terminal (screen and scrollback) when an interactive session opens, so the session owns the display. Pipes, `--no-color` and `-p` runs never get escape bytes.
- **↑ brings a queued message back.** While a turn runs, a message you sent is queued; with an empty box, ↑ takes the newest one out of the queue and puts it back in the box for editing instead of walking history first.
- **Your messages stand out.** A message you send is a full-width shaded band with a `❯` marker, and a blank line separates turns. With `NO_COLOR` or `JEV_THEME=mono` it is a plain `❯ text` under a rule.
- **Light and dark terminals.** The band shade and accent colour follow the terminal background: `JEV_THEME=light|dark`, else `COLORFGBG`, else the terminal is asked (not inside tmux or screen). Dark when none of these answer.
- **btop-style side panel.** On terminals of 100+ columns the side panel is a stack of rounded boxes with titles in the border. Plan use and context fill are colour-graded meters (`▰▰▰▱▱▱▱▱`, green, yellow, then red); a new Context box shows how full the window is.
- **Turns close with a rule.** The end-of-turn summary is set into a dim rule (`── ✓ claude · 14s ─────`), so where one turn ends and the next prompt begins is plain to see.
- **Live workers.** With orchestration on, the planner's open workers are listed in a titled box above the input box (`▶ running 0:42 · 7 tool calls`, `✓ ready to review`), refreshed about once a second. Under each running worker is its latest tool call (`⎿ Bash cargo test`), so you can see what a subagent is doing.

### Development

- **Cached test runs.** `scripts/cached-test.sh` skips a run whose inputs are unchanged since it passed (a repeat takes under a second), `changed` runs only the library test modules of the files changed since `HEAD`, and `pty [names]` caches PTY scenario runs by the built binary. Failures, and PTY filters that match no scenario, are never cached.
- **Faster tests and reinstalls.** The library suite runs in about 9s instead of 22s: its slowest test (21s alone) runs its 30 rounds in parallel, and tests use 24 threads (`.cargo/config.toml`), since most wait on git or child processes. `cargo test` no longer builds empty harnesses for binaries without tests or a doc-test pass. `scripts/install.sh` builds the new incremental `local` profile, so a reinstall after a small change takes seconds instead of a full optimised rebuild.

### Fixes

- **Long prompts no longer break mid-word.** The input box wraps at spaces; only a word wider than the box is cut.
- **What the model says between tool calls is readable.** It was dim italic; it is now full brightness, indented with the tool rows. Answers share that margin.
- **Reasoning no longer fills the scrollback.** The model's thinking is not printed between tool calls; its latest line shows on the working row (`Thinking · …`) and goes with the turn, leaving the tool rows and a short answer. `JEV_SHOW_THINKING=1` prints it as before.
- **Long runs of tool calls fold.** The first five calls of a run print as they happen; any after that are held and printed as one row (`⏺ 7 more tool calls · Bash ×5 · Read ×2`) when the run ends, with the calls that failed shown in full. Edits and delegations always print on their own. `JEV_TOOL_ROWS=all` prints every call.
- **No gap under the input box.** Beside the side panel, the router row and footer sit right under the box instead of at the bottom of the panel.
- **Models no longer promise updates they cannot give.** A model cannot speak again until you send a message, so every provider is now told to wait for its commands and never end a turn saying it will report back (Claude and DeepSeek in their system note, Codex, Gemini, Antigravity and Grok after the prompt). When a turn still left work running (a command ending in `&`, `nohup`, `setsid`, `disown`; a tool reporting `Background PIDs`; an Antigravity command still in progress) or promised a later update, a `⚠ still running` notice says to ask again.
- **No auto-allow row.** Calls allowed without asking no longer print `✓ auto-allowed` under them: the mode in the footer already says it.
- **Antigravity tool rows say what runs.** A call whose first message names only the tool (`run_command`) gets its row when its command arrives (`Bash cargo test -q`); Antigravity's `CommandLine`, `TargetFile` and `AbsolutePath` inputs are read.

## 1.4.0

Inline turn steering, delegate MCP server for Claude Code, trimmed tool hints, and security/reliability hardening.

### Features

- **Messages typed during a turn reach the running turn (Claude).** As in Claude Code, a message you queue while Claude works is taken into that turn at its next step instead of waiting for the turn to finish: `↳ message (taken into the running turn)`. A turn that ends first, and the other providers (Codex, Antigravity), keep the old behaviour: it runs as the next turn. The privacy policy and secret scanning apply to it.
- **`jev-claude` attaches the delegate tool.** Claude Code gets the MCP server `jev` (`delegate`, `show_diff`, `merge`, `discard`), allowing it to hand subtasks to background workers on your Codex and Antigravity subscriptions. Set `JEV_DELEGATE=off` to disable it.
- **Trimmed tool hints.** In auto mode, the yellow hints (`✓ auto-allowed …`, `✓ allowed (remembered) …`, denied calls) are formatted as a single line truncated to the terminal width with `…`, preventing long commands and heredocs from filling the screen.

### Hardening & Bug Fixes

- **Project Claude settings hash validation.** `/hooks trust` now records a cryptographic hash of `.claude/settings.json`. The file (hooks, `env`, helper commands) is only loaded while it matches the trusted hash. If a `git pull` or edit changes it, settings are held until re-approved with `/hooks trust`.
- **Local settings git resilience.** The local settings check no longer switches your `settings.local.json` off for harmless git failures (not under git, a locked index, or missing folders); committed files and "dubious ownership" still refuse untrusted settings automatically.
- **Extension packaging & installation safety.** `ext install` and `ext pack` refuse packages or manifests that are or traverse symbolic links. Updating an extension preserves the existing installed copy if writing the new one fails.
- **Argument preservation.** Custom commands and recipes preserve `$1`..`$9` and `$ARGUMENTS` inside arguments verbatim (e.g., `/note pay $5` no longer loses `$5`).
- **Path quoting and limits.** `/diff` reads file names that git quotes (non-ASCII characters, quotes, backslashes); `--every` enforces a safe maximum interval of 365 days; `/export` writes private (0600) files.
- **Cross-platform compilation.** Windows builds compile cleanly under `-D warnings` with proper platform gates and non-unix signal handling.

## 1.3.1

- The README is now a short introduction: what jev-router is, requirements, installation and first
  use. The full reference moved to `docs/guide.md`.

## 1.3.0

Updating from inside jev-code.

- `/update` (and `jev-code update [--yes]` in a shell) brings jev-code up to the newest commit
  of its checkout's upstream (`origin/master`): it fetches, lists the new commits and the
  version change, and after a yes fast-forwards and runs `scripts/install.sh`, its output
  shown as it runs. When the checkout is already newer than the installed program, it offers
  to reinstall without pulling.
- It never merges, rebases or discards anything: changes to tracked files (when something
  would change), a detached head, no upstream, or a branch that has diverged from it stop it,
  with what to do. Commit subjects are shown with control characters removed. The checkout is
  the one the program was built from; only `JEV_SOURCE_DIR` (environment or your own settings,
  never a project's) names another.
- It says before asking that the build cannot be stopped halfway and that installing stops a
  running jev-gateway. A running session keeps the old program until it is restarted.

## 1.2.0

Prompt suggestions.

- After a turn, the empty input box suggests the next prompt, dim, and Right puts it in the
  box. It is the step the answer ended by offering ("Want me to commit this and tag v1.1.0?"
  suggests `commit this and tag v1.1.0`), worked out locally: nothing is sent, nothing is
  spent. No offer, no suggestion; any line that runs afterwards (typed, queued, or sent with
  Esc) clears it.
- Ghost text while typing: the rest of the newest earlier message that starts with what is
  typed (or of an `@file`) shows dim after the cursor, and Right takes it. It stays out of the
  way of menus, approval cards, history browsing and multi-line text.

## 1.1.0

Security fixes from an audit of 1.0.0. Some defaults change; see "Behaviour changes".

Behaviour changes

- A repo's committed `.claude/settings.json` is loaded by Claude Code only after `/hooks trust`;
  until then only your own settings and an untracked `.claude/settings.local.json` are read
  (`--setting-sources`). jev-code's own "don't ask again" check ignores a committed
  `settings.local.json` too.
- Hook trust is bound to the hooks file's SHA-256: any change to `.jev/hooks.json` turns the
  project's hooks off until it is trusted again. `/hooks` and `/hooks trust` show the commands.
- Your own commands and extensions win over a project's command of the same name.
- A project's `.jev/config.env` may turn `JEV_PROVIDERS` and `JEV_ORCHESTRATE` off, never on.
- `CODE_PERMISSION_MODE` only picks the starting mode; it is never passed to Claude Code as
  given, so `bypassPermissions` is ignored, and `-p` runs follow the session's mode.

Permissions and modes

- Orchestration never runs in plan mode; its `merge` tool is approved without asking only in
  edit and auto (Claude and Codex).
- Gemini CLI and Grok auto-accept edits only in edit and auto; in ask and plan they make none.
- A shared `team.json` pin is skipped when your own routing rules avoid that provider.
- Saved rules never cover `--kubeconfig` or Go's `-toolexec`, `-vettool` and `-exec`.

Privacy

- The privacy policy holds with routing off and for orchestration workers; briefs are masked.
- Jev's classifier gets prompts with secrets masked, and is not asked when the policy keeps a
  prompt on this machine.
- The redactor catches `xai-`, Stripe, GitLab, Hugging Face, npm and Google OAuth keys,
  passwords in URLs, Basic auth, `x-api-key`, `*_KEY=` and escaped JSON; the audit/export
  redactor uses the same detection. `/sessions export` masks secrets.
- Privacy paths: trailing punctuation no longer hides a path, globs ignore case, and an
  unreadable `privacy.rules` turns local-only on.

Terminal and files

- Command output, edit previews and model reasoning have escape sequences and control
  characters removed (no clipboard, link or title injection).
- The state folder is 0700, the probe cache 0600, atomic writes refuse symlinks, and the `/tmp`
  prompt folder is checked for owner and permissions.
- jev-code's own git calls turn off `core.fsmonitor`.

Gateway

- 403 for requests with an `Origin` header or a non-local `Host`; requests without credentials
  are not routed; at most `JEV_GATEWAY_MAX_INFLIGHT` (32) at once; the session map is capped; a
  non-loopback `JEV_GATEWAY_ADDR` needs `JEV_GATEWAY_ALLOW_REMOTE=1`.

## 1.0.0

Everything in 1.0.0-rc.1, plus fixes from five review rounds:

- `-p` runs obey the privacy rules, budget, failover settings and the repo's profile limit;
  their warnings go to stderr, so stdout carries only the answer.
- Privacy rules also cover the catch-up a lagging provider gets (earlier turns and git
  status), checked against the exact text that is sent.
- Custom commands, skills and recipes can narrow the mode but never widen it.
- An unreadable `.jev/team.json` holds the session to plan mode instead of lifting its limit;
  a routing rule this version cannot read no longer costs the limit.
- Hooks: input is fed on its own thread, stderr is kept (bounded) even when a background
  process holds it open, and a timeout kills everything the hook started.
- `NAME=token` secrets are redacted; `/sessions` snippets survive Unicode case folding.

## 1.0.0-rc.1

Trust, git, team and insight features for `jev-code`.

Trust

- Permission profiles: `/profile locked|careful|standard|trusted`, four named levels that map
  to the plan, ask, edit and auto modes. A repo can cap them (see Team).
- Secret redaction: `/export`, `/replay`, the audit log and the crash notice mask API keys,
  token shapes (`sk-`, `ghp_`, `AKIA`, JWTs), `NAME=value` secrets, Bearer tokens and PEM keys.
- Crash recovery: while a turn runs, `inflight-<pid>.json` in the state folder names it; if
  the process died, the next `jev-code` in that folder says which prompt was interrupted.

Git

- `/commit [hint]` and `/pr [base]` hand the agent a careful brief: stage by name, no secrets,
  no push or amend, repository message style; `/pr` branches off a trunk branch first and uses
  `gh` only when it is signed in.

Team

- `.jev/team.json`: shared routing rules (`contains` to `pin`) and `max_profile`. Rules apply
  only while no model is pinned by hand. `/team` shows them.

Insight

- Audit log (`audit.jsonl` in the state folder): one redacted line per turn, export and
  profile change. `/audit [n]`, `/history` (turns and tokens per day), `/bench` (models ranked
  by your own turns), `/replay [n]` (read a saved session back).
- `/export file.html` writes a self-contained HTML page; `.md` (the default) is Markdown.

Editors and platforms

- The editor bridge message contract (`src/bridge.rs`, `docs/bridge.md`).
- GitHub Actions CI on Linux and macOS (build, tests, PTY suite), a Windows build check.
- `docs/platforms.md`, `docs/shortcuts.md` and `docs/migrating-0.2.md`.

## 0.2.0

The interactive UI (pinned input box, `/` menu, approval cards) and the routing-aware
transcript. See the commit history.
