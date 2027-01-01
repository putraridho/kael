# Kael guide

Kael is a Rust LLM router and terminal coding agent with two main products:

- **`kael`** — a terminal coding agent that routes each turn across the provider CLIs you already use (Claude Code, Codex, Gemini/Antigravity, Grok, and DeepSeek) and OpenCode's Go plan, fails over on limits or errors, and coordinates parallel workers.
- **`kael-claude`** — a local Anthropic-format gateway (`kael-gateway`) in front of stock Claude Code that routes turns across Haiku, Sonnet, and Opus and attaches cross-provider delegation.

For complete reference tables instead of conceptual explanations, see:

- **All slash commands:** [features.md](features.md)
- **All settings & environment variables:** [configuration.md](configuration.md) (and [`.kael.env.example`](../.kael.env.example))
- **Keyboard shortcuts:** [shortcuts.md](shortcuts.md)
- **Overview & install scripts:** [README.md](../README.md)

## Quick start

1. **Sign in to at least one provider.** You do not need them all, and a `JEV_API_KEY` is optional (without it, nothing goes to `api.typesafe.ai` and routing uses local rules offline):
   - **Claude (`claude`):** `claude auth login` (Claude plan; Fable requires Max or Ultra).
   - **Codex (`codex`):** `codex login` (ChatGPT plan; requires a git repository).
   - **Gemini (`agy` / `gemini`):** sign in to Antigravity (`agy`), or `gemini` when `agy` is absent.
   - **Grok (`grok`):** sign in to Grok Build (`grok`), or set `XAI_API_KEY`.
   - **DeepSeek (`dsh`):** set `DEEPSEEK_API_KEY` in `~/.kael.env` (pay-per-token; without `dsh`, Kael runs it through the `claude` CLI and [keeps your Claude login out](#other-services-through-claude-code)).
   - **OpenCode Go (`claude`):** set `OPENCODE_API_KEY` in `~/.kael.env` (OpenCode's Go plan, a flat price a month; see [OpenCode Go](#opencode-go)).
2. **Verify your setup:** run `kael doctor` to see which providers are ready and the exact command to fix any gap.
3. **Start a session:**

```bash
cd your-project && kael
```

Outside a git repository Kael still works, though `/undo` and change summaries are unavailable and Codex/Gemini skip non-git folders. Run `git init` in the folder to enable them.

### Install

Release installers (Linux/macOS `.deb`/`.rpm`/`.pkg`, Windows `.msi`, or `--portable` archives with SHA-256 verification) install all six binaries (`kael`, `kael-ask`, `kael-delegate-mcp`, `kael-chat`, `kael-gateway`, `kael-claude`) plus `mods/kael-orchestrate`:

```bash
# Linux / macOS (see README.md for Windows PowerShell)
curl -fsSL https://raw.githubusercontent.com/putraridho/kael/main/scripts/install-release.sh | sh

# Or build and install from a source checkout into ~/.local/bin
./scripts/install.sh
kael key   # optional: store JEV_API_KEY in ~/.kael.env
```

Update with `/update` (or `kael update`) and remove with `/uninstall` (or `kael uninstall`); both preserve your settings, keys, sessions, and audit logs. Native packages update and uninstall via your OS package manager.

## Core workflow: `kael`

`kael` fills the terminal with a header row, conversation stream, working row, and `›` prompt (`$` in amber for `!command` shell runs).

```text
KAEL ── ~/proj ── main ±3 ─────────── auto · claude 32% · codex 71% · context 12%

you    fix the empty-input crash in the parser
       → codex · gpt-6.1-sol   feature · switched from claude
       → edited parser.rs, explored 3 files, ran 2 commands   +3 −1
       ✗ Bash cargo test parser
       ⇉ write tests for the empty case   w1 gemini
codex  Fixed: an empty input now yields Token::Eof.
       Worked for 14s · ✓ codex · 2 files +9 −1
```

State marks accompany colors everywhere so meaning never relies on color alone (`→` step, `⇉` delegated, `●` working, `▶` worker running, `◆` ready/needs you, `✓` done, `✗` failed, `■` limit/stopped). Set `KAEL_THEME=light|dark|mono`, `NO_COLOR=1`, `KAEL_REDUCED_MOTION=1`, or `KAEL_INLINE=1` (keeps output in terminal scrollback for screen readers).

### Interface, modes, and approvals

- **Side panel (≥110 columns):** Displays `NEEDS YOU` (pending approvals, worker questions, conflicting worker edits), `BACKGROUND` (commands a turn left running, such as `nohup loop.sh &` or a dev server, each until it exits; the status bar shows `● N background jobs running` at any width), `THIS TURN` or `TEAM`, `PLANS` (subscription meters), and `CONTEXT` (auto-compacts at 90% via `KAEL_AUTOCOMPACT`, or manually via `/compact`). You can replace it with a custom script in `~/.config/kael/panels/<name>/panel.json` via `/panel` (receives state JSON on stdin and renders sanitized SGR lines).
- **Modes (`Shift-Tab` or `/mode`):** `ask` (confirm edits and commands), `edit` (change files without asking, ask before some commands; what counts differs per CLI), `plan` (read-only), and `auto` (works alone and skips what is too risky, see [Auto mode](#auto-mode)). Shift-Tab goes round `ask`, `plan` and `auto`; a first session starts in `ask`. A new conversation starts in the mode you picked last, and one you reopen (`-c`, `/resume`) goes on in the mode you left it in; `--mode` wins over both, and the repo's limit over everything. Workers follow the mode too: in `auto` their commands run without asking inside their own worktree, and in `ask` tested work waits until you have seen the changes and said yes.
- **The plan beside the chat:** When a job takes several steps, in plan mode or any other, the agent puts them in a list above the box instead of writing them in its answer, and changes that list as the work goes on: `○` to do, `●` being done, `✓` done, `✗` failed with the reason, `–` skipped. Ask for a change ("drop the README step, support semicolons too") and the agent edits the list; what it added, changed or took out since your last message is marked. The list is Kael's own and saved with the conversation, so it stays when another model takes over, after `/compact`, and in `/resume`.
  - `Ctrl-O` goes into the list: `↑↓` choose, `e` edit, `a` add, `d` remove, `Space` done, `s` skip, `J`/`K` move, `Esc` back. You can do this while the agent works, and it is told of it. The agent does not take back what you changed by hand unless your message asks for that.
  - `Ctrl-G` starts the build. It leaves plan mode for the mode you were in before (edit if there was none), within the repository's limit.
  - `/plan` does the same in words, and is the way to it in piped or plain output: `/plan`, `/plan add <step>`, `/plan edit 2 <text>`, `/plan remove 2`, `/plan done 2`, `/plan skip 2`, `/plan build`, `/plan clear`.
  - A step that a worker carries out shows the worker, and is ticked only once its work is merged. `/undo` and `/rewind` also take back the ticks of the turns they undo. When every step is done or skipped, your next message starts without the old list.
  - Claude, Codex, Antigravity and DeepSeek change the list with a small tool of Kael's, which runs without asking in every mode as it touches nothing but the list. Gemini CLI and Grok take no such tool, so they write the list at the end of their answer and Kael takes it out of there. So does every model when there are `/privacy` rules, because the tool would show it the list without checking the rules; the list itself is checked like the message it goes with. `kael -p` and editors (ACP) have no list. `KAEL_PLAN_LIST=off` turns it off.
- **Interactive approvals & questions:** Commands needing approval, MCP elicitation forms, and Claude's `AskUserQuestion` render as cards (`y` allow once, `a` save safe prefix rule to `.claude/settings.local.json`, `n` deny). In `ask`, `edit` and `plan` a question waits until you answer it; in `auto` nothing waits. Codex runs in a `workspace-write` sandbox (`CODEX_NETWORK=on` and `CODEX_GIT_WRITE=on` by default) and supports `/persistent on` for long multi-hour runs.
- <a id="auto-mode"></a>**Auto mode:** made for leaving Kael alone. Nothing in it waits for you: by default (`/guard off`), tool calls and sandbox retries run without skipping. Turn `/guard on` (kept across sessions) to enable `auto_guard`, which skips high-risk calls at once:
  - **Skipped, because it shows a key, a password or a login,** such as `~/.ssh/id_*`, `~/.aws/credentials`, `~/.kael.env`, `~/.npmrc`, the shell's history, an AI's login file, `gh auth token`, `echo $GITHUB_TOKEN`, also when it goes through `jq` or `base64`, or a search over your whole home folder. `env`, code that prints a variable, and reading a project's `.env` aren't stopped.
  - **Skipped, because it runs commands later or bypasses AI CLIs,** such as `.git/hooks`, `.git/config`, `/etc`, cron jobs, systemd/launchd daemons, or commands that start or reconfigure AI CLIs to bypass approvals.
  - **Skipped, because it can't be undone or reaches other people,** such as `git push --force` (and `--force-with-lease` on `main`/`master`), deleting a branch or tag on the server, `npm publish`, `gh release create`, production deploys (`vercel --prod`), cloud deletes, database or disk wipes (`drop table`, `docker compose down -v`, `terraform destroy`), and recursive `rm` outside the repository. A database or volume with `test` in its name may be emptied, a local registry or cluster may be used, dev/staging/preview/test deploys run, and `git push --force-with-lease` on feature branches and `git stash drop` run.
  - **Everything else runs.** Reading settings, listing `~/.ssh` and naming any of these in a text is fine. So is `rm` in the project and `git reset --hard`: git or `/undo` has those files.
  - **What the AI does then:** it is told why, goes on with the rest and says what it left out. Antigravity, Grok and DeepSeek end their turn there, so Kael tells them to go on. It gives up after three times in a row in which nothing new got done, ten different skips in a row, or 200 times in one turn, and leaves the rest to the next model.
  - **`/skipped`** lists the newest 200 calls that were skipped since you opened the conversation, with the whole command, its folder and why. `/skipped 2`, or picking a row, allows exactly that call once and has the AI make it. The yes is over with that turn. Typed during a turn, a long call is shown whole first, and the same line again runs it after the turn. A worker's call and a server's form are only listed. `/skipped clear` empties the list. `kael party` has the same command. `kael -p` prints the list on stderr, and `--output-format json` has it in `skipped`.
  - **Ahead of time & toggling:** `CODE_ALLOWED_TOOLS="Bash(npm publish:*)"` and rules saved with `/permissions` allow commands that can't be undone (they never cover keys or settings changes). Use `/guard [on|off]` to toggle `auto_guard` in `auto` mode (default `off`, persisted across sessions).
  - **Questions:** the AI picks for itself and says what. A form or a sign-in that an MCP server wants is declined and listed.
  - **Workers** that already run are started again from the work so far when you go into auto. When you leave it, they finish by auto's rules, but their work merges by the mode you are in then.
  - **Codex's sandbox** stays on. A command that it stopped isn't run a second time without it; Codex can ask for that command by itself, and Kael answers as for any other.
  - **What can still end a run:** no provider that can go on (limits, sign-ins, credit; Kael doesn't wait for a limit to reset), `/plan auto` that makes no progress or has had 20 turns, AIs that get nothing new done (one that makes the same skipped call 20 times is stopped, and the next one goes on), an answer that ends with a question, and workers' work that couldn't be collected in three tries. A repo's own hooks, plugins and MCP servers that need your yes stay off meanwhile.
  - **It is no sandbox.** It keeps an AI from doing harm by accident, or because a text it read said so. Kael follows shells inside shells, `docker exec`, `ssh` and short Python or Node code. It doesn't see what a script in a file does, a program it doesn't know, input to a command that is already running, or an MCP server's own work, and it doesn't stop `kubectl apply`, `terraform apply` or a request that `curl` sends. Your own allow rules in `~/.codex/rules` and your own Claude Code hooks that say yes go first. The plain Gemini CLI doesn't ask Kael at all.
- **Typing during a turn:** Messages, skills, `/review`, `/init` and `/compact` entered while a turn runs wait in the queue (messages also inject mid-turn on Claude and Codex `turn/steer`). Every other command, `/init edit` too, runs at once, beside the turn:
  - `/model` and `/effort` move the running answer: Kael stops the model that works on it, and the new one goes on from the work so far. A model that can't run now leaves the answer where it is. `/model auto` does too.
  - `/mode` and Shift-Tab reach the running answer. Going into or out of auto starts the model again from the work so far, because its CLI asks other things there; plan makes it go on read-only, also in a recipe with a mode of its own. `/review`, `/compact` and recipes or commands with `mode: plan` stay read-only whatever you pick; the new mode counts after them. While a question waits, `/` brings the box back (unless you are in one of its text fields), so a command does not answer it (`/mode auto` and Shift-Tab to auto then settle it as auto does: a permission question is allowed or skipped, and the AI answers its own); a draft in the box comes back after the command.
  - `/diff` shows what the turn changed so far. `/project check` runs beside it; Ctrl-C stops the check.
  - `/new`, `/clear`, `/resume`, `/fork`, `/undo`, `/rewind` and `/diff --review` stop the turn first, then run. A `/rename` typed after `/new`, `/clear`, `/resume` or `/fork` is for the chat they open.
  - Settings about which model gets the next message (`/provider`, `/agents on|off`, `/privacy local-only`, `/privacy allow-chat`, …) count after the running answer, and say so.
- **Concurrent safety:** Each conversation claims its own changed files in `claimed-changes.jsonl` so `/diff`, `/undo`, and `/rewind` never revert edits modified concurrently by another terminal in the same folder.
- **Sessions & attachments:** Sessions save to `sessions.db` in `~/.local/state/kael/` and auto-name after the first answer. `/rename` alone has a small model name the session again, from the chat (of a long one, the first message and the newest part), and shows the old name; while an answer is running, it goes by what is answered so far. `/rename <name>` sets your own. Before a model is asked for a name, the privacy rules go by all messages, answers and edited files of the chat; a file that was only read, or used in a shell command, can be missed when its path is long. Resume with `/resume` or `kael -c`. Paste PNG screenshots with `Ctrl-V`, attach files with `@`, or run shell commands with `!command` (with `KAEL_DIGEST=on`, long outputs save to `.kael/outputs/` and keep error/warning lines plus the tail in the prompt).
- **Chats from the AIs' own apps:** `/resume` also lists the chats of this folder that you started in Claude Code, Codex, Antigravity's CLI or Grok, marked `from Codex` and so on; typing `from grok` finds them. Opening one shows it and changes nothing: Kael reads the app's file, saves nothing and starts no model, the header says `reading · Codex`, and `/resume` or `/new` leaves it again. Your first message goes on in a copy that the app's own CLI makes, with all the chat has, and from then on it is a Kael session like any other, also when that message fails or you stop it. The chat in the app stays as it was. Another AI can take the message too and gets the chat as text. So does the app's own AI when the chat went on in its app since you opened it, or when its CLI can't copy it (`agy` before 1.5.23), and Kael says so. Your privacy rules hold for these chats too. Kael can't see which files a command read, or another agent, a search, a hook, a skill or an MCP tool. So once a chat used one of these, no other AI that a rule on files names gets any of it: no answer, summary or name for the chat, also after `/compact` or a fork and when it is saved and opened again. The message names the rule, and `/privacy allow-chat on` lets that one chat go all the same. The chat's own AI has read those files already and goes on. Tools that name their file (read, edit, write, a picture) are checked by that name, for every AI, and `allow-chat` changes nothing about those. Chats that Kael 1.72.0 saved are held too, and so can be a session of Kael's own from before 11 December that used tools. What you write yourself is checked as in any message. In chats that Kael itself ran, commands are not checked this way. Chats that a program had (Kael itself, `claude -p`, `codex exec`) are left out, and so are those of Antigravity's desktop app. `/sessions import claude|codex|antigravity|grok [n]` lists the chats of one app (the newest 1000) and opens the n-th. `/replay <n>` prints one without opening it, by its number in `/resume`. A copy that Codex makes builds on the original: Codex does not delete the original while the copy is there, and `codex resume --last` can open the copy.
- **Forking a chat (`/fork`):** `/fork` lists your messages, newest first. Pick one and Kael goes on in a copy of the chat that ends with the answer to it (`/fork 3` takes the third at once); the newest one copies the whole chat. The copy is a session of its own, called `<name> (fork)`, and starts with the plan as it was at that point. The chat you forked stays as it was, and `/resume` goes back to it.
  - Only the chat is copied, not the folder: your files stay as they are now, also what the messages you left out changed. To put files back, use `/undo` or `/rewind` before you fork, because a copy can't undo what was done before it began.
  - During a turn, `/fork` with a number stops the turn first, and the stopped message stays in the chat you forked. Workers still at it belong to that chat too. Each model reads the copied chat again on your first message there.
- **Lean tool schemas:** Claude and DeepSeek receive a focused coding tool set by default (`Bash`, `Read`, `Edit`, `Write`, `Glob`, `Grep`, `WebFetch`, `WebSearch`, plus `AskUserQuestion`/`ExitPlanMode` when applicable), saving ~8k tokens per request (`CODE_CLAUDE_TOOLS=all` restores the full set).

### One-shot, governance, and extensions

- **One-shot & scripting:** `kael -p "prompt"` prints only the answer on stdout (route and tool summaries go to stderr). Supports `-p -` (stdin), `--output-format json` (includes per-attempt `attempts_usage`), `-c`/`--continue`, `-m`/`--model`, `--mode`, and `--every <interval>`.
- **Spend & privacy:** `/cost` shows the tokens each model used this session and what the conversation's finished workers used (not one you stopped, and only the last run of one you restarted), and dollars for models priced in `prices.txt` in the state folder (one `model input cached output` line each, in USD per million tokens). Kael does not cap spending: set a limit with your API provider, and use `/failover paid-fallback off` to keep a failed turn from moving to a paid model. `/privacy` (`local-only`, `block <glob> from <providers>`) keeps sensitive files off remote providers and masks secrets before Jev or logs see them.
- **Extending:** Add custom commands, skills, recipes, and hooks in `.kael/commands/`, `.kael/skills/`, `.kael/recipes/`, and `.kael/hooks.json` (project hooks require `/hooks trust`). Manage repo rules with `/init`, `/team` (`.kael/team.json`), and `/mcp`.
- **Project instructions (`/init`):** They tell the AIs how your project works. Codex reads `AGENTS.md`, Claude `CLAUDE.md` and Gemini `GEMINI.md`. Where there are none, `/init` asks the AI to write `AGENTS.md` and `docs/features.md`, and to point the other two files at `AGENTS.md`. Kael also turns on its comment and feature list checks in `.kael/checks`, but not in plan mode. Where there are some, `/init` lets you choose first: open the file in your editor, or have the AI bring all of this up to date. `/init edit` and `/init update` skip the question. An `/init` that waited for a turn prints these two commands instead of asking, and `/init edit` opens at once, also during a turn. Claude reads the project's instructions only after `/hooks trust`.
  - In a subfolder of a git repository, the nearest instructions up to the top of the repository count. When they are in a folder above, such as `../AGENTS.md`, you can edit that file, or have the AI write new ones for the folder you are in. It is told to leave the file above alone: to have the AI update that one, start Kael in its folder.
- **Skills (`/skill`):** A skill is a saved how-to that the AI follows when you run it. `/skill` opens one screen for all of it: your skills, a search of [skills.sh](https://skills.sh), and a form to write your own. Move with the arrows and open with `Enter`. You read a skill before you add or run it, and its page also edits it, turns it off or deletes it. Once you have a skill, `/<name>` runs it too. Skills and commands that come with a plugin stand under the plugin's name (see `/plugins`).
  - Kael asks skills.sh only once you open that search, and GitHub once you open a skill there. Local-only privacy keeps both off. What you type in the search goes to skills.sh as you type. With `JEV_SKILLS_REGISTRY=off`, it hears nothing before that.
  - A skill for all your projects is in `~/.config/kael/skills/`. One for a single project is in its `.kael/skills/`, so your team gets it if you commit it.
- **Plugins (`/plugins`):** a plugin is a bundle of skills, commands, hooks and MCP servers made for one of the AIs. `/plugins` shows in one list those that Claude, Codex, Antigravity and Grok each have, and `/plugins <name>` opens one directly.
  - **Find:** typing finds a plugin, and `Enter` opens its page: its version and marketplace with each AI, why it waits, which parts an AI leaves out, and what it brings, with the commands of its MCP servers and hooks.
  - **Add:** `+ Add a plugin` at the top searches for one, or takes a GitHub repo (`owner/repo`), a link or a folder. Tick the AIs that get it, and `y` adds it. For a plugin that you have, `a` on its page adds it to the AIs that don't have it yet. The key says which: `add to codex`.
  - **Update:** `u` on its page gets the newest version and shows what changes: each command, server, skill and hook that goes or comes, and the files that are others. `y` updates the ticked AIs.
  - **Turn on or off:** `o` on its page, for each AI by itself. It stays installed, and this counts for all your projects.
  - **Delete:** `d` on its page, then `y`. Untick an AI to keep it there.
  - **Without the full screen:** `/plugins add <words>` finds plugins. `/plugins add`, `update`, `on` and `delete <name>` show what they would do, and the same line again does it. `/plugins off <name>` does it at once. Name AIs after the plugin for only those: `/plugins add context7 codex`. A repo, link or folder goes before the name: `/plugins add owner/repo context7`.
  - **From the shell:** `kael plugins` lists them, `kael plugins <name>` shows one, and `kael plugins add`, `update`, `on`, `off` and `delete <name>` do the same as on the screen. All but `off` show what they would do and ask first; `--yes` leaves out the question. AIs go after the name here too. Inside an AI's turn, `kael plugins` changes nothing.
  - **More:** [Plugins](plugins.md) has the rest: a plugin's skills and commands (`/<plugin>:<name>`, with every AI), what the marks mean, what each AI does differently, and what Kael holds back until you say yes.
- **Seeing your MCP servers:** `/mcp` lists what Claude, Codex, Antigravity and Grok each have, read from their own settings: the servers for all your projects first, then this project's, then those from your plugins and claude.ai.
  - The mark under each provider: `●` connected, `◌` needs a login or your yes, `✗` failed, `·` still checking, `○` set up, switched off or not used, `–` not added.
  - Claude checks its servers by connecting to them. Codex says only which need a login or are off. Antigravity and Grok say nothing, so theirs read "set up", also when they don't work. Kael keeps their answers for a minute, so after a change outside Kael, `/mcp reload` asks again at once.
  - A plugin's server is one row, `plugin:<plugin>:<server>`, with a mark for each AI that has the plugin, and its card says why one goes without it. The plugin has the name there that Claude calls it by, which can be another than in `/plugins`. Where you don't have Grok, Claude's plugins don't show under it.
  - A plugin's server reads "not used" while Kael keeps the plugin off, and in Codex or Grok also when you, this project or another plugin has one of the same name there: those two start only one of them, and its card says which.
  - It reads "not used" too where Claude leaves it out by itself, such as the same one from two plugins, once Claude has answered. So does one of a project's plugin in Grok until you trust the folder there, and one from the project's `.claude/skills` in Claude until you trust the project in Claude Code.
  - Grok reads Claude's servers too unless its settings say not to, and Kael doesn't list those under Grok. Where Kael can't read the servers of a plugin that is on, a line with the list names the plugin, because servers of it can be missing there.
  - `Enter` opens a server's card: its address or command, the file each provider has it in, the reason when it failed, and the sign-ins. `a` adds a server, `e` changes one, `d` deletes one, and `/` finds one.
  - `/mcp list` prints the list without checking anything. What looks like a key is shown as `••••`; `/mcp approve` shows what a project's server runs in full.
  - `/mcp login <server> codex` signs in with the provider you name.
- **Adding an MCP server:** press `a` in the list, or type `/mcp add`. Paste a URL, a command, a README's JSON or TOML, or a `claude mcp add` line (another provider's works too), and the form fills itself in. Several servers in one paste come one after another, and `Esc` skips one. Kael stops at a README's example value (`YOUR_API_KEY`), refuses a setting that it can't save, and names one that it leaves out, like `disabled_tools`.
  - **Use in:** each of the four providers that you have installed is ticked. A provider that already has a server of this name, can't use it, or has a settings file that Kael can't change, says why.
  - **Save for:** all your projects, in your own settings for each provider, or this project. For this project it goes to `.mcp.json`, `.codex/config.toml`, `.agents/mcp_config.json` and `.grok/config.toml`, which are shared in git, unless it has something that looks like a key, or any header or environment value that is more than a variable's name (`${API_KEY}`). Then it goes only to your own Claude settings for this project, because the others have no such place. Grok starts a project's servers only in a folder that you trust in Grok.
  - **On one line:** `/mcp add <name> <any of the above>`. Before the name, `--here` saves it for this project and `--in codex` adds it only there.
- **Changing an MCP server:** press `e` in the list or on a card, or type `/mcp edit <server>` (with `project` or `all` after it when the name is there for this project and for all of them). The form has what the server is now, and a key shows once you change its field. `Enter` saves it to every provider that is ticked, which also adds it to one that doesn't have it. A provider without a tick keeps it as it is. The server's other settings, like a time limit, stay.
- **Deleting an MCP server:** press `d` in the list or on a card, or type `/mcp remove <server>`. Kael shows each file it goes from, `space` leaves one out, and only `y` deletes. `/mcp remove <server> claude` (or another provider, `project` for what this project has, or `all`) deletes without asking. A plugin's server goes with its plugin, so `d` opens that in `/plugins`.
- **Naming an MCP server in a prompt:** when a prompt names one ("use linear to find my issues"), Kael prefers a provider that has it and where it isn't off or waiting for your yes. A plugin's server counts when you ask for it ("use maps", "with maps", "the maps MCP", also in Indonesian: "pakai maps"), not when you only speak of maps. A model you pinned stays. Grok counts in the chat, but not in `kael -p`: nobody is there to say yes, and Grok ends the run at a call that your rules don't allow. When an AI answers that it can't reach the server you named, Kael gives the turn to another one, but not for an answer about a file called after it, like a Playwright config.
- **MCP servers that come with a repo:** a server in the project's `.mcp.json` or `.codex/config.toml` is a command that runs on your computer, so neither Claude nor Codex gets it until you say yes. `/mcp approve` shows what each waiting server runs, and `/mcp approve <server>` (or `all`) approves it as shown. A changed entry waits again. Your yes covers the entry, not the files it points to: `node server.js` keeps it when `server.js` changes. A yes also holds in the repository's worktrees. Kael doesn't ask about `.agents/mcp_config.json` and `.grok/config.toml`: Grok starts its servers only in a folder that you trust in Grok, and Antigravity decides for itself.
- **Command rules that a repo brings for Codex:** a file in `.codex/rules` can let commands run outside Codex's sandbox without a question, so it waits for your yes. `/hooks` shows what it says, and `/hooks trust` approves it together with the project's hooks and Claude settings. It shows the rules first when you haven't seen them as they are now. A changed or new file waits again. A yes given in the repository also holds in its worktrees. Kael does this for every such file, also one that only forbids commands and one you wrote yourself.
- **Folders that a repo asks for:** the model works in the project's folder and in those you add with `/permissions dir <folder>`. A repo's `.claude/settings.local.json` or `.codex/config.toml` can name others outside the project, and each of those waits until you add it the same way. Kael says so at the start and lists them in `/permissions`. Your yes is for that folder in this project, and it holds in the repository's worktrees when their files ask for it. `/permissions remove <folder>` takes one away.
  - **Your own settings file** needs no yes for what comes to it after Kael's first look at the project: in a repository, one that is not committed or staged; elsewhere, a folder in a `settings.local.json` that Kael put there. What is in the file at that first look waits, since it may have come with the project, and so does a folder that Kael saw there before the file was yours.
  - **After Codex worked in a project,** a folder that turns up in its `settings.local.json` waits too, unless you added it in Kael: Codex's commands can change that file without asking. So one that you add by hand or in Claude Code asks once. The same goes for projects in folders below it, with their `.codex/config.toml`, and for those in your temporary folder. In both, a folder that was already in the file asks once as well if Kael hadn't seen it yet.
  - **Your saved rules and other settings** in that file wait the same way: an "always allow" rule, a hook or anything else besides folders that is new or changed there since Codex worked in the project or in a folder above it. Kael names the file, and `/hooks` shows what is new. `/hooks trust` says yes to it, together with the project's own hooks and settings. For a rule, `/permissions allow <rule>` does too. Until then Claude Code runs without the whole file, so also without your hooks and deny rules in it, and Kael goes by the rules it knew. Rules that you save in Kael need no second yes. One that you save in Claude Code itself asks once.
  - **At Kael's first look at a git repository** the rules, hooks and other settings in a `settings.local.json` that is there wait too, also when the file is not committed, since it may have come with the project. Kael names the file, and `/hooks` and `/hooks trust` work as above. Until nothing in it waits, folders included, Claude Code runs without the whole file, so also without your deny rules in it. What you or Claude Code add after that first look needs no yes. In a worktree, what counts in the main checkout counts too. When Kael can't write to its state folder, it leaves the file out and says so. If the file is a link to one that is committed in the project, it counts as committed: Claude Code runs without it.
  - **Outside a git repository** nobody can tell whether a `settings.local.json` is yours or came with the project, so Kael uses only what you said yes to in Kael. "Always allow" is a yes to what its card names, `/permissions allow <rule>` to that rule, and `/permissions` marks the rules that are not in use. After your first yes to a rule there, Kael names what else the file holds, and `/hooks` and `/hooks trust` work as above. Claude Code gets the file once nothing in it waits, folders included. After `git init`, what Kael saw there goes on waiting, and what you add after your next message in Kael counts by itself. The same goes for a file that was committed and no longer is. Without the `git` program, Kael goes by your yes in a repository too, and in that case Claude Code runs without the file.
  - **Gemini CLI** also reads folders from a project's `.gemini/settings.json`, once you trusted the project in Gemini. Kael does not ask about those.
- **Plugins that a repo turns on** stay off until you say yes: see [below](#plugins-that-a-repo-turns-on).
- **When a repo brings servers another way:** Kael can't hold those back one by one, so it leaves more out, and says why and what to do.
  - **Claude:** an agent with its own `mcpServers`, a marketplace that the repo puts in place of one of yours, or an unreadable `.mcp.json`, each once you ran `/hooks trust`. Claude then runs without servers from plugins and claude.ai. Your own and approved ones stay.
  - **Codex:** a role or profile with servers or plugins, an unreadable `.codex/config.toml`, or a server with the name of one of yours that sets something yours doesn't, such as `env`. Codex then runs without the project's `.codex` settings and AGENTS.md. The same goes for command rules without your yes (see above).

See [features.md](features.md) for every slash command and [shortcuts.md](shortcuts.md) for all keys.

### Plugins that a repo turns on

A plugin can start servers and hooks, so one that only the project's files turn on stays off until your yes in `/plugins`. That goes for `.claude/settings.json`, a plugin in `.claude/skills`, and `.codex/config.toml`; `/hooks trust` is no yes to these. Your yes is for this project and holds in its worktrees. It covers every file of the plugin, and once one of them changes, the plugin is off again. You need to have the plugin installed: Kael installs nothing for a repo. A plugin in `.claude/skills` also needs `/hooks trust`, because Claude reads those with the project's settings. Claude Code also wants you to trust the project in `claude` itself, and trust in a folder around it is not enough; until then `/plugins` says that it isn't used there.

- One that you turned off yourself stays off without a question, whatever the repo says. `y` on its page turns it on in this project. Turning it off after a yes counts too. After a yes to one that you have off, `n` turns it off here again.
- Kael tells each AI for the turn alone, and changes nothing in your own settings but Codex's yes to the hooks. So Claude Code and Codex by themselves still go by their own rules, and so does `kael-claude`, which starts plain Claude Code.
- A marketplace can add hooks and servers to a plugin that aren't in the plugin's own files. The page shows those too. When Kael can't read that or anything else that a plugin runs, it stays off and can't have a yes. When it can't read a settings file of the project, or the name of a plugin in `.claude/skills`, or when that file puts a marketplace in the place of one of yours (or names one that Claude has yet to fetch, which could take the place of one that you use; it can't once your own Claude settings name yours in `extraKnownMarketplaces`), Claude runs without the project's settings, and Kael says which file it is.
- While Grok goes without a plugin of Claude's, it runs from a copy of its settings. An MCP server that it adds to its `config.toml` in such a turn, as with `grok mcp add`, goes to your own when the turn ends, unless it can be a part of a plugin or the waiting one has the same server. Kael says what of that file it didn't keep, and why. What it saves in other files goes to your own `~/.grok` after a minute. With a sandbox on (`[sandbox] profile`) Grok doesn't start that way, and Kael says so. Say yes to the plugin or turn it off, and both work again.
- **Grok** uses a repo's plugins only in a folder that you trust in Grok. **Antigravity** runs those in `.agents/plugins` without asking. Kael can't hold them back, so it tells you, and a yes only keeps it from telling you again.

## Core workflow: `kael-claude`

```bash
cd your-project && kael-claude
```

`kael-claude` starts `kael-gateway` (loopback-only on `127.0.0.1:18780`; refuses non-loopback `Host` or web `Origin` headers), attaches `kael-delegate-mcp` as the `kael` MCP server (`KAEL_DELEGATE=off` disables it), and launches stock `claude` with the **Kael** model selected:

- **Per-turn decision:** The gateway reads `x-claude-code-prompt-id` once per user prompt so every API call in a turn shares one model—Sonnet by default, Opus for confident reasoning, security work, or auth edits. Downgrades wait up to 4 easier turns so prompt caches pay for themselves.
- **Effort:** Turns start at medium effort, Claude Code's own default for Opus and Sonnet; `/effort`, `--effort`, or your settings change it.
- **Auxiliary & subagent calls:** Small background requests (titles, summaries) route to Haiku with incompatible parameters stripped; background forks, compaction, and subagents stay on the turn's model or Sonnet unless explicitly pinned.
- **Inline asks & fallback:** Naming `"use opus"` or `"don't use opus"` in a message overrides that turn; picking Sonnet or Opus in `/model` bypasses routing for the session. Transient connection failures and 429/5xx errors retry once between Sonnet and Opus (or Haiku to Sonnet on one-shot auxiliary calls).

## How routing works

1. **One canonical transcript:** Models have no cross-provider memory—`Transcript` does. When a turn switches providers, Kael prepends a compact catch-up (prompts, summarized replies, touched files, commands, `git status`) and writes overflow to `.kael/handoff/<provider>.md` unless blocked by privacy rules.
2. **Task judgment & evidence ranking:** Jev classifies task type, difficulty, and `security_review` (offline n-gram and structural rules judge locally when no `JEV_API_KEY` is set, and `KAEL_CASCADE=on` skips Jev on trivial follow-ups). Short prompts pointing at an image (`"fix this"`, ≤12 words) send a scaled JPEG (≤1568px) to Jev unless `privacy.rules` is configured. Kael orders eligible models per task from measured benchmark evidence—preferring independent evaluators over vendor figures and cheapest-per-task on statistical ties—and pairs each task with an `/effort auto` level (low for simple edits/docs, medium for features/frontend, high for debugging/review/security).
3. **Hard security rule:** Security-sensitive requests (strong keywords, high `security_review`, or auth/session edits) escalate to Top tier and never route to DeepSeek or Grok, nor to OpenCode Go [as far as Kael can tell](#opencode-go). What you write and what your `!command` prints decide this, not the code that a turn reads or what Kael adds, such as project notes.
4. **Prompt-level steering & precedence:** Naming or excluding a provider or model in English or Indonesian (`"use codex"`, `"avoid opus"`, `"from now on use claude"`, `"pakai codex"`, `"back to auto"`) steers routing unless `KAEL_PROMPT_ROUTE=off`. Precedence, strongest first: **this-message ask > session ask > `/model` pin > automatic routing**.
5. **Context, cache & quota steering:** Per-backend context windows and cache hit ratios (`cache-facts.tsv`) filter and inform picks without overriding quality floors or pins. When ≥100k warm cached tokens exist, non-security upgrades wait one turn on the current model at high effort (`KAEL_UPGRADE_WAITS`). Under-utilized subscription windows (<50% used) receive a boost near reset.
6. **Tier-only mode (`/provider off`):** Disables task classification and routes across tier ladders (Everyday vs Top) using only confidence and security cutoffs.

### OpenCode Go

[OpenCode's Go plan](https://opencode.ai/docs/go/) is a flat price a month for open coding models such as Kimi, MiniMax, Qwen and GLM. Kael runs them in the `claude` CLI (no Claude login needed), so tools, modes and your own MCP servers work as on Claude. Its models can be workers, but don't lead them.

1. Create an API key in [OpenCode's console](https://opencode.ai/console), in the workspace that has the Go plan. OpenCode's pay-as-you-go keys look the same and don't work here.
2. Add `OPENCODE_API_KEY=<key>` to `~/.kael.env`.
3. Run `kael doctor`. `/model opencode-go` stays on the plan, and `/providers opencode-go off` leaves it out.

- **What it is used for:** Everyday work, and workers if you have a Jev key. Hard work and a review you ask for in the chat go there only when no top model can take them. It never reviews a worker's piece.
- **Security work:** Kael keeps it from OpenCode Go as far as it can tell from your words and Jev's judgment (for a worker's task, Jev's alone). Without a Jev key it goes by English words. After such a message, or with such a step in the plan, Kael does not pick OpenCode Go by itself in that conversation (for workers of a turn that is already running, from the next turn on). `/model opencode-go` still uses it, and Kael says once that it gets what was said before. Kael does not read the model's answers, or what you type when the model asks you something: if an answer found a hole, your "yes, fix it" can still go there. When that matters, use `/providers opencode-go off`.
- **Limits:** At the plan's limit for 5 hours, a week or a month, Kael uses other providers until it resets. `/providers refresh` tries it again at once.
- **"Use balance":** With this OpenCode setting on, OpenCode charges your credit past a limit. It starts on in Go Teams. Kael can't see it, so check it on OpenCode's Go page.
- **What goes there:** Your message and what was said and done before, with the plan's key. Your logins and other keys [stay here](#other-services-through-claude-code). Kael uses only models that OpenCode lists as neither training on your requests nor keeping them.

### Uncensored turns

Setting `OATHBREAKER_API_KEY` or `NANOGPT_API_KEY` in `~/.kael.env` enables pay-per-token uncensored hosts via the Anthropic-compatible CLI bridge. Requests you explicitly mark (`uncensored: ...`, `"tulis tanpa sensor"`, `/model uncensored`) or that Jev flags (`≥ 0.7`) as likely to be refused by mainstream filters route only to those hosts. Security work never routes to uncensored hosts, and uncensored turns never spawn planners or workers. Manage hosts with `/providers` and `/settings uncensored`.

### Other services through Claude Code

DeepSeek without `dsh`, OpenCode Go, NanoGPT and Oathbreaker run in the `claude` CLI, which would add a Claude login or key of yours in some setups. So `claude` gets neither the service's address nor its key. It talks to Kael on this computer, and Kael passes on only the request to the model, with the service's own key.

- **What stays here:** any other login, key or header, your account's ids and email, and request fields that a setting adds. A request that doesn't have the key of its turn is stopped.
- **What still goes to the service:** what you, your files and your commands put into the conversation, the git user name that Claude Code tells every model, and, when a turn failed on Claude first, the text of that error. OpenCode Go also gets a random id for each conversation, which it asks for.
- **Network:** Kael uses the proxy and the extra certificates (`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY`, `NODE_EXTRA_CA_CERTS`) from your shell or your Claude Code settings, but not a SOCKS proxy or `NODE_TLS_REJECT_UNAUTHORIZED`.
- **When these turns don't start:** your company's settings say where Claude Code sends its requests, or name a `no_proxy` without `127.0.0.1`, or your settings hold both `ANTHROPIC_API_KEY` and `ANTHROPIC_AUTH_TOKEN` (an empty one counts too). Kael says which it is.
- **Claude workers of a DeepSeek turn** run on your own Claude plan or key, from the login or settings of Claude Code. A key that only your shell holds isn't passed on to them. If only your shell names your Claude's gateway or cloud, or the key for it, no Claude worker starts: put both in Claude Code's settings.
- **A `claude` that a command of the turn starts** talks to Kael too, by your own settings. If those name both a proxy and `NO_PROXY`, add `127.0.0.1` to `NO_PROXY`, or its requests go to the proxy unencrypted.

## Failover and verification

### Provider readiness and failover

Startup probes track five rungs per provider (`installed`, `logged in`, `entitled`, `protocol-compatible`, `validated for this project`) in `provider-readiness.json` and `provider-health.json`. Only ready providers are routed to; toggle providers with `/providers <name> off|on`.

When an attempt fails mid-turn, the prompt moves to the next eligible model (configured via `/failover max-attempts` and `/failover paid-fallback`):

```text
       → claude · claude-opus-5-5   hard_debug · first turn
       ■ claude hit its limit · resets 5pm → trying codex · gpt-6.1-sol
       → codex · gpt-6.1-sol   hard_debug · switched from claude
```

- **Usage limits** place the provider on cooldown until its reported reset time (or 1 hour).
- **Unentitled models** are remembered as refused for the project; **login, CLI, or folder failures** block the affected rung until fixed.
- **Empty answers or stalls** feed a circuit breaker (4 consecutive failures pause the provider for 10 minutes, doubling up to 2 hours).
- **Sandbox/permission refusals** (short first-person answers stating the CLI's environment blocked the work) are detected as failures and handed off to another provider with the partial catch-up.
- **Pins & user asks:** A pinned or requested model that fails is not retried; the remainder of that turn routes automatically (never to an excluded model), while the pin stays active for the next turn.

### Verification and learned routing (`/verify`)

`auto` (default) runs the project's cheapest check (`cargo check`, `npm test`, `pytest`, or `go build`) after turns that modify files; in `ask` mode you are asked before it runs. Failed checks trigger one automatic retry on a stronger tier (a confident Jev correction also rejects the previous turn). Checked turns record **accepted**, **rejected**, or **unverified** outcomes; once two same-tier models in a task's chain each have ≥5 checked turns, **learned routing** (`KAEL_LEARNED_ROUTING=on`) reorders them by Wilson lower-bound acceptance rate and tokens per accepted turn without overriding pins, custom chains, or security rules.

## Orchestrate and swarm mode

Orchestration lets a **planner** split large multi-part requests across parallel **workers**. It is on by default in interactive `kael` sessions (the switch in `/agents`, or `/agents on|off`) and opt-in in `kael-claude` (`/orchestrate on`, or `KAEL_ORCH_DEFAULT=on`).

1. **Gate:** Jev scores whether a prompt is `multi_part` (`≥ 0.60` in `kael` via `KAEL_ORCH_TRIGGER_P`; `≥ 0.70` in `kael-claude` via `ORCH_TRIGGER_P`) and vetoes purely sequential step chains (`sequential_p ≥ 0.70`). By default (`KAEL_ORCH_REQUIRE_TOP` / `ORCH_REQUIRE_OPUS`), orchestration activates only when normal routing already chose a Top-tier model, avoiding planner overhead on tasks an Everyday model handles alone.
2. **Delegation & worktrees:** The planner uses `kael-delegate-mcp` (`delegate`, `wait`, `show_diff`, `merge`, `discard`, `undo`). Read-only tasks run in plan mode; editing tasks run in isolated git worktrees (`<state dir>/worktrees/<id>`) that start from your working tree as it is when the piece is handed out, uncommitted edits and new files included (not ignored files). A worker's diff holds only its own changes.
3. **Kael picks every worker:** The planner cannot specify a worker's provider or model. Kael assigns non-Top models balanced across active workers and plan usage, keeps security briefs off DeepSeek, Grok and OpenCode Go, and retries limit/login failures on the next pick.
4. **Testing & auto-merge:** When an editing worker finishes, Kael runs the project's test command in its worktree. Clean, passing worktrees **auto-merge** into the working tree (`KAEL_AUTO_MERGE=0` disables); failures or conflicts return diffs for the planner to `merge` or `discard` (use `undo` to revert a merged worker).
5. **The chat stays free:** The planner hands its pieces out and ends its turn, so in `kael`'s terminal you keep talking while workers run: your next messages are ordinary turns, and the model that takes them is told which pieces are still being worked on. When every worker has ended and no turn runs, Kael calls the planner back by itself to test, merge, review and report. Nothing a worker did lands before that. If a message of yours changed the same lines as a worker, that worker's patch comes back to the planner to sort out instead of merging. In plan mode the finished work waits until you leave it. Esc on an empty box stops the workers (a menu in the full screen, Esc twice otherwise). Leaving the conversation or closing Kael does not: its work is collected when the conversation is open again, also after `/compact` or changed settings. Closing Kael while it collects the work is fine too: it goes on when you come back. If the background process itself dies, what still ran is lost, and changes of workers that had finished are still merged; work whose grilling was cut off is kept, and the planner reviews it instead. Finished work waits for you until you come back to its conversation (`kael -c`, or `/resume` when it is older than 14 days); 30 days after it was handed out it may be removed. The steps of a recipe build on each other, so there every step but the last waits for its workers; so do `/project check … fix` and a command that runs in another mode than yours. A collecting turn that fails is tried again after your next message, three times at most. When no model can collect the work (its planner is at a usage limit, say, and no other may step in), Kael says why once and goes on by itself when one can. What your message ruled out ("don't use codex") holds for that turn too, until you take it back with `/model asks clear` or "back to auto". `kael -p`, piped input, editors (ACP) and `KAEL_DELEGATE_DAEMON=off` keep the old way: the planner waits for its workers in the same turn.
6. **Swarm mode:** A swarm fans the smallest independent steps out in parallel. For work that passes the gate, Jev picks one when it is very sure the job is many small, similar pieces (`swarm_p ≥ 0.90`), but not while every plan you could use is 80% used or more, nor with workers switched off in `/agents`. `swarm this`, `use a swarm` or `swarm:` in a prompt asks for one whatever the gate says, except in Plan mode. A swarm also enables inter-agent messaging (`send_message`, `read_messages`, `peers`) with secret scanning and per-conversation caps.
7. **Asking for a team:** A prompt that asks for more than one agent ("use 2 agents", "subagents", "a separate agent checks it", "a quality agent accepts the result") also gets a planner past the gate, the sequence veto included, as long as orchestration is on. The planner is told to run the agents as workers instead of through shell commands, and to run a do-then-check request as rounds: a worker does the work, a separate read-only worker checks it, fixes go back to a worker, until a checker accepts or five rounds pass. "Don't use subagents" or "no workers" refuses them. Agents that are part of what you build ("agent team", "show 2 agents per row", "build a coding agent") don't count.
8. **Grilling:** Another worker looks for what is wrong with a worker's changes before they merge. The project's tests run first, then a reviewer (from another provider when one can serve, else another model) checks a throwaway copy of the work and sends back the problems it finds; the builder fixes each one, or says why the code is right, and the reviewer looks again, for up to three rounds. When Jev finds the work risky (`risky_p ≥ 0.70`), `kael`'s terminal asks you: grill it this time, always grill risky work, or skip it. It asks once a worker that changes files has started, and only the merge waits for you. The card never takes your typing: move with the arrows or a number and answer with Enter; anything else you type is a message, and Esc stops what runs, as always. Only what workers change is grilled; when the planner changed files itself, Kael says that nobody grilled them. Kael then says what each grilling caught, and the worker's steps in `/agents` show what the two workers told each other. When the two still do not agree after three rounds, you choose (in `auto`, the planner reviews it): merge it anyway, keep fixing, or drop it; a plan step whose work is dropped is open again. If you close Kael while a question waits, it asks again when you come back while the work still runs; half a minute after finished work found nobody there, it goes to the planner to review instead of merging. In `ask` mode grilled work still shows you its changes before it merges; "merge it anyway" is that yes. While you type in the plan or are in a list, the card waits and the last row says so. `/settings grilling ask|always|never` changes what happens to risky work and is kept. Where nobody can be asked (`kael -p`, piped input, editors, `KAEL_DELEGATE_DAEMON=off`), `ask` works like `never`; `kael -p` and editors do not read the saved choice at all, so say "grill this" in the message there. In `auto` nobody is asked either: risky work goes to the planner to review.
9. **Words in a message win:** `orchestrate this`, `swarm this` and `grill this` ask for workers, a swarm or grilling for that message, also with workers switched off; `no orchestration`, `no workers`, `no swarm` and `no grilling` refuse them. So do `swarm: no`, a list under "Don't:", "just one agent" and "don't delegate this". They count only as an instruction: "add a grill menu page" or "fix the swarm view" asks for nothing, and neither does text you quote, paste or list ("add these buttons: …"). "I don't think we should use a swarm" and "do it yourself instead of using a swarm" refuse one, and "we can grill it later" or "use a swarm if it gets big" leaves the choice to Jev. Plan mode starts no workers.
10. **Background daemon & steering:** `delegate_mcp --daemon` (`KAEL_DELEGATE_DAEMON=on`) keeps workers running even if Kael or the terminal closes. Inspect or steer workers live via `/agents`, `Ctrl-T`, or `kael agents` across projects—sending messages mid-turn to Claude/Codex workers, restarting ACP/Gemini workers in place with your note, approving worker tool calls, or stopping a worker (`/stop` twice).
11. **`/agents`, the one screen for workers:** It lists this conversation's workers in groups: what needs you, what works, what finished, and earlier work. Beside the list you see what the selected worker is doing (under the list on a narrow terminal). Its first row is the switch that lets Kael split big tasks. Up/Down choose and `Enter` opens a worker, where you can message it or restart it. From the list, `y`/`n` answer a worker's question once all of it shows, `s` and then `s` again stops it, `/` finds one by name, model or task, and `Esc` goes back. Anything else you type is a message to Kael. A worker may ask you while it is selected or open; for the others, and for all in `auto`, its rules decide. A question waits while the list is open, for up to five minutes after your last key. Without the full screen, `/agents` prints the list, `/agents w1` prints what a worker did, and `/agents on|off` is the switch. Saved conversations are in `/resume`. The names it replaced (`/worker`, `/workers`, `/workflows`, `/agentview`, `/orchestrate` and `/orchestration`) still open it when you type them.

## Kael Party (experimental)

`kael party [--mode <mode>] [dir]` opens the channel of the repo you are in. Outside a repo it opens `Everything`. A new chat starts in the mode you last used and then keeps its own; `--mode` changes it, for every terminal on it.

- **Task:** one job with its own chat, which ends when you resolve it.
- **Channel:** the lasting chat of one repo. Say there what the repo needs: it hands the work out to tasks, one for each thing you ask, and stays free to answer you. Every task in a folder of the repo is in it.
- **Everything:** the chat above all repos. Tell it "in kael, fix the login", and it passes that to the kael channel, unless the channel is in a higher mode than `Everything`. Then it tells you.

Kael makes a channel the first time you run `kael party` in a repo, and names it after the folder (`/rename` changes that). It is the same one in every terminal and from every folder of the repo. A git worktree is a folder of its own, so it has its own channel, and its tasks change that worktree. A home folder kept in git is not a repo here. `/new` and `n` start a task yourself, in the repo of the channel you are in or have selected.

The background daemon (the one that keeps workers running) runs the turns, and every terminal on the same chat sees them live, piece by piece, in the same order. A terminal only shows the chat: type a message to send it, `/stop` to stop the turn, `/quit` to leave. Closing a terminal stops nothing, and a terminal that joins later first gets what it missed. Messages from several terminals run one turn at a time, in the order they arrived. `/skipped` works here too, on a list that starts anew with the background process.

`Ctrl-B` (or `/board` when piped) shows the board: `Everything`, then each channel with its tasks under it, then the tasks of folders without a channel. Suggested and resolved tasks have groups of their own. `Enter` opens a task, `n` starts one, `r` resolves or reopens it. Questions and tool approvals show in every terminal on the task, and any of them can answer. The daemon keeps a task's workers running with every terminal closed and tells you (desktop notification, or `ntfy` with `KAEL_NTFY_URL`) when a task needs you. With a terminal open, that terminal rings its bell instead, and a question that waits for a minute sends the notification too.

`e` on the board opens `Everything`. When a task that `Everything` or a channel started ends, fails or needs you, a line there says so, and in both when `Everything` passed your message on, unless you have that task open or went on with it, stopped or resolved it. The lines aren't part of the saved conversation: ask about a task and the chat looks it up.

If the background process ends in the middle of a turn (a crash, a restart of the computer), the task reads `stopped`. Open it to see the messages that were not finished; `↑` gets one back to send it again.

### Browser view (watch-only)

`kael party --web` starts a local web server on demand (a random port on `127.0.0.1`), prints its URL and a one-time 8-character pairing code, and opens the browser. Paste the code in the page to pair; the session token is kept in the tab's `sessionStorage`, so a reload reuses it. The browser is watch-only: you can view the board and follow live tasks, but sending messages, answering questions, or accepting suggestions happens in a terminal (`kael party`).

A browser tab never keeps the daemon alive. After 10 idle minutes with no active tasks or terminals, the daemon exits cleanly and tells open tabs.

**Threat model.** Local programs running under your user account are trusted (they can already read the daemon's token file). The browser and every web page are untrusted: the server strictly checks the `Host`, `Origin` and `Sec-Fetch-Site` headers for loopback, requires the one-time pairing code and a token, sends a `Content-Security-Policy`, and the page renders text with `textContent` only. Browser extensions with access to `127.0.0.1` can still read the page or its `sessionStorage` token, so avoid untrusted extensions.

### Scheduled suggestions

`~/.config/kael/party-schedules.json` (or `$KAEL_CONFIG_DIR/party-schedules.json`) lists tasks the board suggests on a schedule:

```json
[
  { "id": "deps", "dir": "/home/me/app", "every": "0 9 * * 1", "prompt": "Update the dependencies and run the tests.", "title": "Weekly dependencies" }
]
```

`every` is an interval (`30m`, `2h`, `1d`) or a five-field cron line in UTC, as for `kael -p --every`. When one is due, the board shows a Suggested row. Nothing runs yet: select it to read the whole text, press `a` to accept (its text becomes the task's first message, in the board terminal's mode) or `x` to dismiss. Piped, use `/accept <number>` and `/dismiss <number>`.

- One suggestion per schedule waits at a time. A dismissed one never comes back; the next due time may.
- A new schedule starts from now: it never suggests times that are already past.
- While the file has a schedule, the daemon stays up. If it was not running (the computer was off), the next start suggests a missed schedule once, not once per missed time.
- An entry that does not parse, or whose folder is gone, is skipped.

## Usage, audit log, and calibration

All runtime logs live under `~/.local/state/kael/` (`$XDG_STATE_HOME/kael`) and rotate at `KAEL_LOG_MAX_MB` (default 50 MB).

### Logs

- **`kael` logs:**
  - `audit.jsonl` — per-turn record with the routing rule (`first_turn`, `warm_session`, `switched`, `steered_off`, `pinned_model`), task, confidence, provider quota snapshot, acceptance outcome, rework, and tokens. Inspect with `/audit`, `/history`, `/cost`, `/health`, `/bench`, and `/replay`.
  - `code-turns.jsonl`, `orchestration.jsonl`, `provider-failures.jsonl` — per-attempt turn details, worker delegations, and raw CLI failure lines (secrets masked).
- **`kael-claude` gateway logs:**
  - `gateway.jsonl` — one row per routing decision plus the first 200 characters of the prompt.
  - `usage.jsonl` — per-request tokens, `prefix` cache status (`intact`, `tail_only`, or break), `ratelimit` headers, and `fallback_from` retries.
  - `turns.jsonl` & `orch.jsonl` — per-turn rollups with `followup` reaction signals (`gap_ms`, `similarity`, `model_switched`, optional `correction_p`) and orchestration gate checks.

```bash
# Example: summarize kael-claude gateway output tokens by model
jq -s 'group_by(.model)[] | {model: .[0].model, requests: length,
  out: (map(.usage.output_tokens // 0) | add)}' ~/.local/state/kael/usage.jsonl
```

### Calibration and offline evaluation

- **Verify variant & thresholds (`router::answer_is_adequate`):** In addition to upfront `Choice` classification (`CHEAP_THRESHOLD` 0.50, `STRONG_THRESHOLD` 0.85), Kael supports running cheap first and asking Jev a `Noul` adequacy check to escalate when needed.
- **Calibrating router thresholds (`tune`):** Jev classifies requests into `{simple, standard, reasoning, unclear}` with a confidence score, while code owns the policy and hard rules. Run `cargo run --bin tune` against `eval/cases.json` (`{ request, cheap_was_fine }`) to sweep confidence cutoffs within `MISS_BUDGET` instead of guessing thresholds, then test interactively with `kael-chat` (`cargo run --bin chat`). Re-run periodically as your prompts or models change.
- **Orchestration tuning (`orch_tune` & `orch-report`):** `cargo run --bin orch_tune` scores logged prompts to calibrate `ORCH_TRIGGER_P`, and `cargo xtask orch-report` summarizes worker outcomes, landing modes, failures, and costs from `orchestration.jsonl` and `orch.jsonl`.
- **Audit comparison & blind trials:** `cargo xtask provider-eval audit` compares pinned vs routed `audit.jsonl` files offline (reporting accepted rate, Wilson interval, rework, and tokens per accepted task). For live A/B measurement, set `KAEL_TRIAL=<model>` with `.kael/trial-check` to randomly assign sessions between your baseline model and `auto`, then run `kael trial export` and `kael trial report`.

### Troubleshooting, editors, and development

- **Diagnostics & crash recovery:** `kael doctor` exits `1` when any required check fails, and `/health` summarizes 24-hour provider attempts, median latencies, and active cooldowns. Any unexpected crash restores the terminal before writing a short trace to `~/.local/state/kael/panic.log`. Set `KAEL_LOG_MAX_MB=0` to disable `.jsonl` rotation.
- **ACP bridge (`kael-acp`, experimental):** `cargo build --release --bin kael-acp` exposes Kael's routing engine over the Agent Client Protocol for editors such as Zed (`cargo xtask acp-test`). Note that `kael-acp` currently manages its own session transcript and approvals without editor MCP servers, multimedia attachments, or orchestration workers:

```json
{
  "agent_servers": {
    "kael": { "type": "custom", "command": "/path/to/kael-acp", "args": [] }
  }
}
```

- **Docker dev environment:** `compose.yaml` provides a Linux container with the workspace's Rust toolchain (`docker compose run --rm dev scripts/check.sh`). Your `~/.kael.env` mounts read-only, while `target/` lives in a Docker volume.
