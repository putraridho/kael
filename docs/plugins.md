# Plugins

A plugin is a bundle of skills, commands, hooks and MCP servers made for one of the AIs. `/plugins` shows in one list those that Claude, Codex, Antigravity and Grok each have, and finds, adds, updates and deletes them.

`/plugins <name>` opens one directly, also as `<name>@<marketplace>`. `/extensions` and `/plugin` open the same screen.

More below: [skills and commands](#a-plugins-skills-and-commands) · [the list](#what-the-list-shows) · [where new ones come from](#where-new-ones-come-from) · [each AI](#what-each-ai-does-differently) · [your yes](#what-kael-holds-back-and-when-you-say-yes)

## Everyday use

### Find

Type to find a plugin, and press `Enter` to open its page: its version and marketplace with each AI, why it waits, which parts an AI leaves out, and what it brings, with the commands of its MCP servers and hooks.

### Add

`+ Add a plugin` at the top searches for one, or takes a GitHub repo (`owner/repo`), a link or a folder. Tick the AIs that get it, and `y` adds it.

For a plugin that you have, `a` on its page adds it to the AIs that don't have it yet. The key says which: `add to codex`. For this, the plugin has to come from a marketplace, and one that a project brings can't go this way.

If a plugin needs others, its page names them, and you add those first, or turn them on. The page also says which settings it asks for.

### Update

`u` on its page gets the newest version and shows what changes: each command, server, skill and hook that goes or comes, and the files that are others. It also shows all that the new version brings, and from which repository its files come when that isn't the marketplace's own. `y` updates the ticked AIs.

- To update a plugin that is off in Codex or Grok, turn it on there first.
- A plugin that you added from a folder of yours goes to Claude Code and Codex together, because both have it from one copy that Kael keeps.
- For a plugin that you installed for this project only, Kael names the command that updates it.

### Turn on or off

`o` on its page, for each AI by itself: `space` switches the one that is marked, and `y` does it. The plugin stays installed, and this counts for all your projects. Where a project's own settings turn one on that you turned off, that AI itself still uses it there, and Kael says so.

### Delete

`d` on its page, then `y`. Untick an AI to keep it there.

- Antigravity and Grok name no marketplace. Their copy is ticked too when it is the same as one that has a marketplace; otherwise the page says that it can be another plugin of the same name.
- When you added the plugin from a folder of yours, that folder stays.
- Where two AIs have different plugins of one name, the page says from which marketplace each is, and `/plugins delete <name>@<marketplace>` ticks only that one. Where Antigravity's or Grok's copy isn't the same any more, as after an update in one AI alone, `/plugins delete <name>` gives the line that deletes each. Claude Code's and Codex's from one marketplace go together, whatever their versions.
- Kael can't delete a plugin that a project brings, one that is a folder of yours, or one that Grok got together with others. Its page then says how to get rid of it.
- A marketplace that Claude Code or Codex got to know through Kael stays known to it, also once you delete the plugin. `claude plugin marketplace remove <name>` takes it out, and so does the same with `codex`.

### Without the full screen

| Line | What it does |
| --- | --- |
| `/plugins add <words>` | Finds plugins |
| `/plugins add <name>` | Adds one |
| `/plugins update <name>` | Updates one |
| `/plugins on <name>` | Turns one on |
| `/plugins off <name>` | Turns one off, at once |
| `/plugins delete <name>` | Deletes one |
| `/plugins approve <name>` | Says [yes](#what-kael-holds-back-and-when-you-say-yes) to one |
| `/plugins forget <name>` | Takes your yes back, at once |

`add`, `update`, `on`, `delete` and `approve` show first what they would do or what the plugin runs, and the same line again does it. For `add`, `update`, `on`, `off` and `delete`, name AIs after the plugin for only those: `/plugins add context7 codex`. A repo, link or folder goes before the name: `/plugins add owner/repo context7`. A name with a space can stand in quotes: `/plugins update "my kit"`.

`/plugins add <name>` finds only what a marketplace has. For a plugin that Claude has from a folder of yours, press `a` on its page, or name the folder: `/plugins add ~/plugins/kit codex`.

### From the shell

`kael plugins` lists them, and `kael plugins <name>` shows one. `kael plugins add`, `update`, `on`, `off` and `delete <name>` do the same as on the screen, and AIs go after the name here too. All but `off` show what they would do and ask first; `--yes` leaves out the question.

`Ctrl+C` stops the AI's own command, as on the screen, and Kael then says what became of the plugin. Inside an AI's turn, `kael plugins` changes nothing.

Where an AI's settings can't be read, Kael says so when you add, update, delete or turn a plugin on or off, here and in `/plugins`: that AI can have the plugin too, and it stays as it is there. When you name an AI that isn't installed, the others still get the plugin. In both cases `kael plugins` ends with exit code 1.

## A plugin's skills and commands

They run with every AI: type `/<plugin>:<name>`, and then what it should use. The plugin has to be on in at least one of your AIs; when it's off or waits for your yes, Kael says so.

- Kael reads the text from the plugin's folder, fills in your words and the folders that it names as Claude does, and sends it to the AI that has the turn, also with `kael -p`. It gives the AI no tool or model that the text asks for, and only your own words after the name can ask for workers.
- Where the text has Claude run a shell line first (`` !`git status` ``), the AI is asked to run it, under your rules for commands.
- `/skill` lists them under the plugin's name, also to turn one off, and the `/` menu shows them after Kael's own commands.
- Some things are only Claude's. `${CLAUDE_SESSION_ID}`, `${CLAUDE_EFFORT}` and a plugin's options (`${user_config.…}`) stay in the text as they're written. Only Claude adds the content of a file that the text names as `@file`, and a plugin's workflows run only in `claude`.

## What the list shows

What the AIs' own files say. Kael starts nothing of a plugin to show it. An AI that you haven't installed isn't in it, unless you have a plugin there.

| Mark under an AI | Meaning |
| --- | --- |
| `●` | On or installed |
| `◐` | On, but the AI leaves a part of it out |
| `◌` | Needs your yes |
| `○` | Off, or not used because another one goes first |
| `✗` | Doesn't work |
| `–` | Not there |

- Two AIs can have different copies, and the page then shows what each brings. What Kael can't read or look through within a second, it says.
- A hook or MCP server that Claude Code never runs, such as a server that names neither a command nor its kind, is marked so on the page where Kael knows that for sure. Where you are asked for a yes nothing is marked, because that covers it all the same. Where your settings or your organization's turn hooks off in Claude Code, the list says so.
- Packs that you installed with `kael ext install` are in the list too. Your own commands run by their names and are in the `/` menu, after Kael's, with those that the project brings apart. Your skills and recipes are in `/skill` and `/recipe`.

## Where new ones come from

The search covers Claude's official marketplace, those you added to Claude Code or Codex, and your own list for Codex in `~/.agents/plugins/marketplace.json`. It also finds OpenAI's own plugins once Codex has got their list, for which you start `codex` once. A `●` stands before those that you have.

- A link has to be an https one to a repository, or on GitHub to a folder in one, also on a branch with a `/` in its name.
- Kael needs `git` for this, and asks GitHub only once you open the page. Local-only privacy keeps it off.
- The AIs do the adding, with their own commands, so the plugin is theirs and works outside Kael too. When an AI can't take a plugin, or has it under another name, the page says so.
- Claude Code and Codex add plugins only from a marketplace, so one that is in none gets into one that Kael keeps for you, called `kael`. The plugin's page says which repo or folder it came from.

## What each AI does differently

Your organization's settings count: `managed-settings.json` and the files in `managed-settings.d` for Claude, `/etc/codex` with `config.toml`, `managed_config.toml` and `requirements.toml` for Codex, `managed_config.toml` and `requirements.toml` for Grok. When they limit which marketplaces Claude may use, Kael says so but doesn't check each plugin.

### Claude

- **Your folders:** a plugin of a marketplace that is a folder on your computer loads from that folder, so the page shows what is there now, not the copy from when you installed it. What another marketplace says of a plugin counts as it was when you installed it.
- **When Claude loads nothing** of a plugin, its page says why: its marketplace can't be read, or it needs another plugin that isn't on. When it needs some version of another one, Kael says only that it is installed.
- **Not in the list:** plugins that come from your claude.ai account, and Kael says so. Those built into Claude Code aren't in it either.
- **A copy for one project:** where this project has a copy of its own, that one goes on here, also when you delete the plugin (with your yes, where that covers it), and what you add or update counts in your other projects.
- **A plugin that only one project has** is off in your others: `/plugins add` says so, and `/plugins on <name>` turns it on there.
- **Turning on** would also turn on what the plugin needs, so Kael names those that are off, and you turn them on first.
- **Updating:** Claude gets only a version that calls itself by another number. Where the author changed something without that, the page says so.
- **Deleting:** when another plugin needs it, the page says so. Claude Code stops using its copy at once and clears the files away later. It also deletes what the plugin saved, as Grok does. A folder of yours that it uses the plugin from stays, and the page names it. Where its settings still have a plugin on whose files are gone, it may refuse to delete it: turn it off instead, or get its files again as its page says.

### Codex

- **Claude's plugins** work in Codex too once you install them there. It leaves out agents, commands that take words after their name, and MCP servers that point to the plugin's own folder with `${CLAUDE_PLUGIN_ROOT}`. It copies no links, so its page leaves out a part of a plugin that is only a link.
- **Others from the same marketplace:** when you add or update a plugin, Codex also brings the others that it has from the same marketplace on the web to their newest version. The page names them. Kael keeps off those that changed until you say yes to each, but Codex itself already uses them.
- **New versions by themselves:** once you have said yes to a plugin of Codex's, Codex uses the installed versions in Kael's own turns, and gets new ones by itself only when you start Codex.
- **In a project:** its `.codex/config.toml` turns plugins on and off too, unless you told Codex not to trust the folder.
- **OpenAI's plugins with a ChatGPT login** belong to your account, and you add them in Codex. Kael doesn't hold them: in its turns they work as they do in Codex. Where Codex signs in with the `CODEX_ACCESS_TOKEN` of your environment, it runs without them in Kael.
- **A turn without your plugins:** once you have said yes to a plugin of Codex's, Kael has to read the settings files that Codex reads in the project. When it can't read one of them, Codex runs there without any of your plugins, whether you signed in with ChatGPT or an API key. When they name very many marketplaces, it runs without those of your ChatGPT account. Kael says so, and why. Fix that, and they come back.
- **An older Codex:** one older than 0.151 can't leave out a single plugin, so while Kael keeps one of them off, it has none of Codex's plugins, in its turns and in `/mcp`. Kael says so once in a conversation and names the plugin that it keeps off, and `/plugins` shows the others as not used. Update Codex to keep them, and `/mcp reload` makes Kael look at its version again.

### Grok

- **Claude's plugins** in `~/.claude` are Grok's too, so those show under both. They go on and off, are updated and are deleted with Claude's, and Kael says so. What Claude has off is off in Grok, unless Grok's own list has it on. Where Grok can't take one, for its name or its `plugin.json`, its page says why.
- **Its own copy:** Grok gets one only when Claude doesn't have the plugin. When you add it to Claude too, or have it there but turned off, Grok mostly takes Claude's before its own, and Kael shows that one and goes by it.
- **One plugin of a name:** a project's goes before yours. Grok goes by the name in a plugin's own `plugin.json`, so one of Claude's can take the place of another that you said yes to. Kael keeps that name off in Grok until you say yes to what is there.
- **What can't be added:** a plugin with a command that leads out of its folder with `..`, because your yes couldn't cover that, and one that Grok would get nothing of. The page says so. A marketplace made for Grok only, Kael can't read.
- **What only a plugin's marketplace says of it,** Grok and Antigravity don't get.
- **Its settings:** Grok writes its `config.toml` anew when it adds a plugin, and also when one of its own is turned on or off. The comments in the file go. The page where you turn one on or off says so first, and so does `on` without the full screen and in the shell. `off` does it at once, and says so afterwards.
- **Updating:** where Grok's own update changes nothing, Kael deletes the plugin there and adds the new one. One that Grok got by its commit you delete there and add again. Grok updates plugins that came together only together, so that is left to you.
- **New versions by themselves:** Grok can update its own copy by itself. When it does, Kael keeps the plugin off there until you've seen it.

### Antigravity

- **Claude's plugins:** Antigravity makes one of its own of a plugin that was made for Claude. It takes only names of small letters, digits and `-`. The page also shows a plugin's sidecars, programs that the Antigravity App starts and keeps running.
- **On or off:** Kael sees what is installed but not whether it is on, so there you use `agy plugin disable <name>`. Kael can't keep a plugin off there, also not when it changes.
- **What can't be added:** a plugin that has something of its own for Antigravity that the page can't show, such as an agent with servers of its own.
- **Updating:** Antigravity can't do that itself, so Kael deletes the plugin there and adds the new one. Whether it has the newest version, Kael tells there only by the version, the names of its skills and what it starts. A plugin that only Antigravity has can't be updated, because Antigravity doesn't say where it came from.
- **Deleting:** Kael can't tell a plugin that you made there yourself from one that you added, and deletes its folder too. The page says so. Where the folder has another name than the plugin, or two have one name, Kael leaves the deleting to you.

## What Kael holds back, and when you say yes

Adding or updating a plugin is a yes, for all the ticked AIs and in each of your projects. For a plugin that only a project's files turn on, see [Plugins that a repo turns on](guide.md#plugins-that-a-repo-turns-on) in the guide.

### Before your yes

- **Before you add,** Kael first gets the plugin to a folder of its own. The page shows its origin, every command that it runs by itself, also one that only Grok would start of Claude's plugin, and what Codex leaves out. When its files change before your `y`, nothing is added: open it again to read it anew.
- **Read first:** `y` counts once you have scrolled through the whole page. Where you jumped over a part of it, the row under the text names what is unread. One that comes too soon after the page opens doesn't count, and Kael says so. In a low window, what the plugin is for and where it is from stand in the text that you scroll.
- **Keys on a page:** what could be a key is shown as `••••`, and so is every value of a server's environment and headers. Nothing is hidden before you add a plugin, or where somebody else's waits for your yes. One from a marketplace in a folder of your computer counts as yours.
- **Your variables:** the page names those that a server gets, such as `GITHUB_TOKEN`, but not their values. Once added, what doesn't look like a variable's name there is hidden.

### When a plugin waits

Press `y` on its page. That counts for every AI in which it waits, and Codex gets the yes that it wants for the plugin's hooks. If you say yes while hooks are off in Codex, `/plugins` asks for that yes again once you turn them on.

### After adding or updating

- **Added:** Kael compares what the AIs installed with what you read. Where something differs or is new, it deletes the plugin there again and says so, with the others that came along to Claude or Grok, or the one that Grok got instead.
- **Updated:** it compares too. Where something differs, it turns the plugin off there, and its page shows what it is now.
- **In Antigravity,** whose files are its own, Kael compares only what the MCP servers and hooks start or connect to, with what else the servers are given, such as their environment. It names what else is new there, and says when Antigravity left out servers or hooks.
- **Your other plugins** stay as they were, also when you turn one on: one that was off and that Claude Code turned on too is turned off again. What else came to Claude in the same moment Kael only names, unless the plugin itself never got there: then Kael can't tell the two apart and deletes both.
- **When Kael ends too early** to have compared, what came stays off in Kael until your yes.

### Taking a yes back

`n` on the page, also for a plugin that you have off. A plugin of your own is then on as before, and Kael no longer holds it back when it changes. One that waited before your yes waits again. To have Kael watch it again, delete it and add it again. Where a plugin is deleted but Kael couldn't take back your yes to it, Kael says that.

## What the yes covers

Every file in the plugin's folder as it is then. When one of them changes, or can be run and couldn't before, the plugin is off again. What it fetches or starts from elsewhere, Kael can't tell.

- **What it brings along later:** when Claude Code updates the plugin by itself, or turns it on, it also gets or turns on others that the plugin needs. Each of those that is new waits for a yes of its own, also when the plugin is gone by then or needs it no more.
- **Only that plugin:** one of Claude Code's that its marketplace gave another name waits for a yes of its own, and the old one's page says what the marketplace calls it now. What takes the place of a plugin that you update, turn off or delete waits for your yes too.
- **Not covered:** what git keeps in a `.git` at the top, two kinds of short notes that Claude Code writes into the copies that it installed, and one that Codex writes into its own.
- **Python:** what it keeps of a script in `__pycache__` is no change. Kael deletes what is new there from the copies that the AIs made, and Python makes it again. In a folder of your own it deletes nothing, and the plugin waits for your yes: set `PYTHONDONTWRITEBYTECODE=1` for its hook to keep that from happening.

## What can't have a yes

- A plugin with a link out of its folder, or with more than 20,000 files or 128 MB.
- Not added at all: a plugin that Claude would get from two repositories at once, or whose files Kael can't all read. Neither is one from a marketplace that goes by the name of Anthropic's, OpenAI's or Kael's own, whatever letters of it are capitals.

## Where the yeses are

In `~/.config/kael/plugins-approved`. When Kael can't read all of it, it says so, and your plugins wait until you put that file right.
