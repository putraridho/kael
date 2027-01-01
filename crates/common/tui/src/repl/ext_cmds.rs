//! The session side of [`kael_approval::application::extensions`]: `/plugins`, `/skill`, `/recipe`, `/hooks`, and the custom
//! commands, skills and recipes typed as `/<name> [arguments]`.

use kael_shared::domain::kbd::{text, word};
use std::sync::Arc;

use crate::repl::session::{Flow, Io, Repl};
use kael_approval::application::extension_hooks as hooks;
use kael_approval::application::extension_hooks::Hooks;
use kael_approval::application::extension_library as library;
use kael_approval::application::extension_library::{Entry, Invocation, Library};
use kael_approval::domain::settings_document::LOCAL_SETTINGS;
use kael_approval::infrastructure::claude_settings_file::{local_settings_trusted, new_settings, trust_settings};
use kael_shared::infrastructure::system_host::SystemHost;
use crate::render::extension_view as view;
use crate::repl::skill_host::Skills;
use crate::repl::plugin_host::Plugins;
use crate::repl::plugin_lines::{self, Does, Line, Typed};
use crate::views::plugin_screen::{Answer, PluginHost, PluginScreen, Shelf};
use crate::views::skill_screen::{Door, Leave, SkillScreen};
use crate::render::look::{menu_top, Look};
use kael_backend::infrastructure::mcp_project_servers::{self, CodexRules};
use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::plugin_list::{self, Listed};
use kael_backend::infrastructure::skills_registry;
use kael_approval::application::extensions::{ExtCmd, Places};
use crate::app::layered_settings as layers;
use kael_approval::domain::profile::Profile;
use kael_session::domain::turn_status::TurnStatus;
use kael_turn::domain::team_choice::Grilling;
use crate::render::picker::{Choice, Picker};

/// One provider's row under Providers in `/settings`: its name, whether it is turned off, and
/// whether its login or key was found.
pub(crate) struct ProviderSwitch {
    pub name: String,
    pub off: bool,
    pub set_up: bool,
}

fn settings_picker(mode: &str, model: &str, routing: bool, orchestrate: bool, grilling: Grilling, uncensored: &str, providers: &[ProviderSwitch]) -> Picker {
    let state = |on| if on { "on" } else { "off" };
    let switch_rows = providers.iter().map(|p| {
        let found = if p.set_up { "" } else { " (not set up)" };
        let about = format!("{}{found} · select to turn {}", state(!p.off), state(p.off));
        let run = format!("/providers {} {}", p.name, state(p.off));
        Choice::new(p.name.clone(), about, false).group("Providers").runs(run)
    });
    let entries = [
        ("Model and routing", "Model", model.to_string(), "/model"),
        ("Model and routing", "Effort", "Set reasoning effort".into(), "/effort"),
        ("Model and routing", "Persistent", "Let Codex work for hours".into(), "/persistent"),
        ("Model and routing", "Routing", format!("{} · select to turn {}", state(routing), state(!routing)), if routing { "/provider off" } else { "/provider auto" }),
        ("Model and routing", "Workers", format!("{} · who is working, and the switch", state(orchestrate)), "/agents"),
        ("Model and routing", "Grilling risky work", format!("{} · another worker checks it before it merges", grilling.as_str()), "/settings grilling"),
        ("Model and routing", "Uncensored model", format!("{uncensored} · for uncensored tasks"), "/settings uncensored"),
        ("Model and routing", "Verification", "Checks after a turn".into(), "/verify"),
        ("Permissions and privacy", "Permission mode", mode.to_string(), "/mode"),
        ("Permissions and privacy", "Permission profiles", "Choose a permission profile".into(), "/profile"),
        ("Permissions and privacy", "Permission rules", "Review allowed tools and folders".into(), "/permissions"),
        ("Permissions and privacy", "Privacy", "Privacy rules and local-only mode".into(), "/privacy"),
        ("Project and connections", "Instructions", "Edit project instructions".into(), "/init edit"),
        ("Project and connections", "Hooks", "Review project hooks".into(), "/hooks"),
        ("Project and connections", "MCP servers", "Manage connections".into(), "/mcp"),
        ("Project and connections", "Skills", "Browse and manage skills".into(), "/skill"),
        ("Project and connections", "Plugins", "What each AI has installed".into(), "/plugins"),
        ("Display and files", "Thinking", "Show or hide reasoning".into(), "/thinking"),
        ("Display and files", "Tool calls", "Minimal summary or full detail".into(), "/tools"),
        ("Display and files", "Side panel", "Pick the side panel".into(), "/panel"),
        ("Display and files", "Terminal setup", text!("Configure ", word::SHIFT_ENTER).into(), "/terminal-setup"),
        ("Display and files", "Current configuration", "Session values and file paths".into(), "/config"),
        ("Display and files", "Settings files", "File values and profiles".into(), "/settings files"),
    ];
    let mut choices: Vec<Choice> = Vec::new();
    for (group, name, about, command) in entries {
        choices.push(Choice::new(name, about, false).group(group).runs(command));
        if name == "Routing" {
            choices.push(Choice::new("Provider status", "What was detected for each provider", false).group(group).runs("/providers"));
        }
    }
    let at = choices.iter().position(|c| c.group.as_deref() != Some("Model and routing")).unwrap_or(choices.len());
    choices.splice(at..at, switch_rows);
    Picker {
        title: "settings".into(),
        placeholder: Some("type to filter settings".into()),
        choices,
        empty: "no settings match".into(),
        enter: "open".into(),
        esc: "close".into(),
        ..Picker::default()
    }
}

/// A command that could not do what was asked: the alert mark and its reason.
fn failed(text: &str, lk: &Look) -> String {
    format!("{} {text}", lk.alert("✗"))
}

/// A command that did what was asked: the done mark in ink.
fn done(text: &str, lk: &Look) -> String {
    format!("{} {text}", lk.ink("✓"))
}

/// The sheet `/skill new` prints: `━━ ADD A SKILL ──── /skill new`, the skill started, where
/// it is kept and what to do next.
fn skill_started(name: &str, path: &std::path::Path, width: usize, lk: &Look) -> Vec<String> {
    vec![
        menu_top("add a skill", "/skill new", width, lk),
        done(&format!("started skill {}", lk.strong(&format!("/{name}"))), lk),
        format!("  {} {}", lk.faint("kept in"), lk.secondary(&path.display().to_string())),
        format!("  {} {}", lk.faint("edit it to say what it should do, then run"), lk.ink(&format!("/skill {name}"))),
    ]
    .into_iter()
    .map(|l| crate::render::truncate_to_width(&l, width))
    .collect()
}

/// The line for a skill name that is not one: the closest real name when there is one.
fn no_skill(lib: &Library, name: &str, style: crate::render::Style) -> String {
    let lk = Look::new(style);
    if let Some(why) = lib.problem_of(name) {
        return failed(&visible(why), &lk);
    }
    let near = lib
        .skills()
        .map(|e| (crate::command::typo::edit_distance(name, &e.name), e.name.as_str()))
        .filter(|(d, n)| *d <= 2 || n.starts_with(name))
        .min_by_key(|(d, _)| *d)
        .map(|(_, n)| n);
    let hint = match near {
        Some(n) => format!(" {} {}{}", lk.faint("Did you mean"), lk.ink(&format!("/skill {n}")), lk.faint("?")),
        None => format!(" {}", lk.faint("/skill lists them")),
    };
    failed(&format!("no skill named {name}.{hint}"), &lk)
}

/// The screen that `/plugins <words>` opens.
pub(super) fn plugin_screen(shelf: Shelf, host: impl PluginHost + 'static, words: &str, does: Option<Does>, line: Line) -> PluginScreen {
    let open = |words: &str| PluginScreen::open(shelf, words).with(Box::new(host));
    match does {
        Some(Does::Add) => open("").only(line.only).adding(line.place.as_deref(), &line.words),
        Some(Does::Delete) => open(&line.words).only(line.only).deleting(),
        Some(Does::Update) => open(&line.words).only(line.only).updating(),
        Some(Does::Turn(on)) => open(&line.words).only(line.only).switching(on),
        None => open(words),
    }
}

impl Repl {
    /// Every provider with its switch, for the Providers rows of `/settings`.
    fn provider_switches(&self) -> Vec<ProviderSwitch> {
        let rt = &self.engine.runtime;
        let switches = rt.switches();
        rt.avail
            .iter()
            .map(|a| ProviderSwitch {
                name: a.provider.to_string(),
                off: switches.is_off(a.provider),
                set_up: a.state == kael_providers::domain::availability::State::Ready,
            })
            .collect()
    }

    fn ext_places(&self) -> Places {
        Places::from_env(self.engine.dir())
    }

    /// The person's own commands and skills with those that the plugins bring.
    fn library(&self) -> Library {
        plugin_list::library(self.engine.dir(), self.home.as_deref().map(std::path::Path::new), &crate::render::taken_names())
    }

    pub(super) async fn ext_command(&mut self, cmd: ExtCmd, io: &mut Io<'_>) -> Flow {
        let style = self.out_style();
        let (lk, width) = (Look::new(style), self.console.width());
        let places = self.ext_places();
        match cmd {
            ExtCmd::Plugins(words) => self.plugins(&words, io).await,
            ExtCmd::Recipes => self.page_out(&view::recipes_text(&Library::discover(&places, &crate::render::taken_names()), style, width)),
            ExtCmd::RunRecipe { name, args } => {
                let lib = Library::discover(&places, &crate::render::taken_names());
                match lib.find(&name).filter(|e| e.kind == kael_approval::application::extension_library::Kind::Recipe) {
                    Some(entry) => return self.run_invocation(entry.invoke(&args), io).await,
                    None => self.console.out(&failed(&format!("no recipe named {name}. {}", lk.faint("/recipe lists them")), &lk)),
                }
            }
            ExtCmd::RunSkill { name, args } => {
                let lib = self.library();
                match lib.find(&name).filter(|e| e.is_in_skills()) {
                    Some(entry) => return self.run_invocation(entry.invoke(&args), io).await,
                    None if self.console.full_screen() => return self.skill_screen(Door::Home(name), io).await,
                    None => self.console.out(&no_skill(&lib, &name, style)),
                }
            }
            ExtCmd::Skills if self.console.full_screen() => return self.skill_screen(Door::Home(String::new()), io).await,
            ExtCmd::ShowSkill(name) if self.console.full_screen() => return self.skill_screen(Door::Skill(name), io).await,
            ExtCmd::AddSkill { query } if self.console.full_screen() => return self.skill_screen(Door::Find(query.unwrap_or_default()), io).await,
            ExtCmd::NewSkill { name, description } if self.console.full_screen() => return self.skill_screen(Door::Write { name, text: description }, io).await,
            ExtCmd::Skills => self.page_out(&view::skills_text(&self.library(), style, width)),
            ExtCmd::ShowSkill(name) => {
                let lib = self.library();
                match lib.find(&name).filter(|e| e.is_in_skills()) {
                    Some(entry) => self.page_out(&view::skill_text(entry, style, width)),
                    None => self.console.out(&no_skill(&lib, &name, style)),
                }
            }
            ExtCmd::AddSkill { query } => self.print_registry(query).await,
            ExtCmd::NewSkill { name, .. } if !library::valid_name(&name) || library::SKILL_WORDS.contains(&name.as_str()) => {
                self.console.out(&failed("usage: /skill new <name> [what it is for] (name: lowercase letters, digits, - and _; not list, show, new or add)", &lk));
            }
            ExtCmd::NewSkill { name, description } => {
                let taken = Library::discover(&places, &crate::render::taken_names()).find(&name).map(|e| format!("/{name} is already a {} ({})", e.kind.noun(), e.origin));
                match taken.map_or_else(|| library::create_skill(&places, &name, &description), Err) {
                    Ok(path) => self.page_out(&skill_started(&name, &path, width, &lk).join("\n")),
                    Err(e) => self.console.out(&failed(&e, &lk)),
                }
            }
            ExtCmd::Settings | ExtCmd::SettingsFiles => {
                let profile = kael_shared::infrastructure::env_file::lookup("JEV_PROFILE").filter(|p| !p.is_empty());
                let available = places.user.as_deref().map(layers::profiles).unwrap_or_default();
                let text = layers::settings_text(&layers::Layered::load(&places, profile.as_deref()), profile.as_deref(), &available, style);
                if matches!(cmd, ExtCmd::SettingsFiles) {
                    self.page_out(&text);
                } else {
                    let providers = self.provider_switches();
                    let uncensored = crate::repl::session_cmds::uncensored::setting_name(self.engine.uncensored_model());
                    let off_models = self.engine.runtime.model_switches().off_names().count();
                    let pin = self.engine.pin().to_string();
                    let model_about = if off_models > 0 {
                        format!("{pin} · {off_models} disabled")
                    } else {
                        format!("{pin} · pin or toggle models")
                    };
                    let picker = settings_picker(&self.engine.mode().to_string(), &model_about, self.engine.enabled(), self.engine.orchestrate(), self.engine.grilling(), &uncensored, &providers);
                    self.pick_out(picker, &text);
                }
            }
            ExtCmd::Hooks => self.show_hooks(&places),
            ExtCmd::TrustHooks => self.trust_hooks(&places),
        }
        Flow::Continue
    }

    /// `/plugins [name or words]`, `/plugins add [words, repository or folder]` and
    /// `/plugins delete|update|on|off <name>`. Where there is no full screen to do it on, also
    /// `/plugins approve <name>` and `/plugins forget <name>`. A name in quotes is only a name.
    async fn plugins(&mut self, words: &str, io: &mut Io<'_>) {
        let (host, shelf) = self.shelf_of_plugins();
        let name = crate::command::unquoted(words);
        if name != words && shelf.has(name) {
            return self.page_of_plugin(name);
        }
        let (first, name) = words.split_once(char::is_whitespace).map_or((words, ""), |(first, name)| (first, name.trim()));
        let does = Does::in_line(&shelf, words);
        let answer = match first {
            _ if shelf.has_own(words) => None,
            "approve" => Some(Answer::Yes),
            "forget" => Some(Answer::TakeBack),
            _ => None,
        };
        let line = Line::of(name, host.home.as_deref(), &host.dir);
        let name = crate::command::unquoted(name);
        let words = if answer.is_some() { name } else { words };
        if self.console.full_screen() {
            self.console.view(plugin_screen(shelf, host, words, does, line));
            return self.project_servers_settled();
        }
        match (answer.filter(|_| !name.is_empty()), does.filter(|_| !name.is_empty())) {
            (Some(answer), _) => self.answer_plugin(&host, &shelf, name, answer),
            (None, Some(does)) => self.change_plugin(host, shelf, line, does, io).await,
            (None, None) => {
                let lk = Look::new(self.out_style());
                let page = shelf.text(if does.is_some() { "" } else { words }, self.console.width(), &lk);
                let how = does.and_then(Does::how).filter(|_| !shelf.plugins.is_empty()).map(|how| format!("\n{}", lk.faint(how)));
                self.page_out(&(page + &how.unwrap_or_default()));
            }
        }
    }

    fn shelf_of_plugins(&mut self) -> (Plugins, Shelf) {
        let local_only = self.engine.guards_and_settings().0.privacy.local_only();
        let host = Plugins { dir: self.engine.dir().to_path_buf(), home: self.home.as_deref().map(std::path::PathBuf::from), local_only };
        let shelf = host.shelf();
        (host, shelf)
    }

    /// The page of the plugin of exactly this name, whatever the name says: another program wrote it, and
    /// nobody typed it. One that was deleted since `/mcp` showed it has none, so the list says so.
    pub(super) fn page_of_plugin(&mut self, name: &str) {
        let (host, shelf) = self.shelf_of_plugins();
        let is_there = shelf.has(name) || !shelf.notes.is_empty() || self.mcp_listed().iter().any(|listed| listed.brought.as_ref().is_some_and(|brought| brought.plugin == name));
        let gone = (!is_there).then(|| format!("{name} isn't installed any more"));
        let words = if gone.is_some() { "" } else { name };
        if self.console.full_screen() {
            let screen = PluginScreen::open(shelf, words).with(Box::new(host));
            self.console.view(match gone {
                Some(gone) => screen.saying(gone),
                None => screen,
            });
            return self.project_servers_settled();
        }
        let lk = Look::new(self.out_style());
        let page = shelf.text(words, self.console.width(), &lk);
        let how = || lk.faint(&format!("To change it: /plugins update {0}, /plugins off {0} or /plugins delete {0}", visible(name)));
        self.page_out(&match gone {
            Some(gone) => format!("{}\n{page}", failed(&visible(&gone), &lk)),
            None => format!("{page}\n{}", how()),
        });
    }

    /// Do that with the plugin of `line`. It is shown first, and that is done once the same line is
    /// entered again.
    async fn change_plugin(&mut self, host: Plugins, shelf: Shelf, line: Line, does: Does, io: &mut Io<'_>) {
        let (shown, width, style) = (self.project_servers.shown.clone(), self.console.width(), self.out_style());
        let work = move |stop: &Arc<_>| host.typed(does, &shelf, &line, &shown, stop, (width, &Look::new(style)));
        let came = crate::repl::session::turn_race::run_job(&self.console, does.label(), io.interrupt, work).await;
        let lk = Look::new(style);
        plugin_lines::forget(&mut self.project_servers.shown);
        match came {
            Ok(Typed::Done(line)) => self.console.out(&done(&line, &lk)),
            Ok(Typed::ToRead { page, end, mark, .. }) => {
                self.project_servers.shown.extend(mark);
                self.page_out(&if end.is_empty() { page } else { format!("{page}\n{end}") });
            }
            Err(why) => self.console.out(&failed(&visible(&why), &lk)),
        }
        self.project_servers_settled();
    }

    fn answer_plugin(&mut self, host: &Plugins, shelf: &Shelf, name: &str, answer: Answer) {
        let lk = Look::new(self.out_style());
        let named: Vec<&Listed> = shelf.plugins.iter().filter(|plugin| plugin.name.eq_ignore_ascii_case(name)).collect();
        let can = |plugin: &&&Listed| match answer {
            Answer::Yes => !plugin.takes_a_yes().is_empty(),
            Answer::TakeBack => !plugin.given().is_empty(),
        };
        let wanted: Vec<&Listed> = named.iter().filter(can).copied().collect();
        if wanted.is_empty() {
            let typed = visible(&crate::command::as_typed(name));
            let name = visible(name);
            let why = match answer {
                _ if named.is_empty() => format!("there is no plugin called {name}"),
                Answer::Yes if named.iter().any(|plugin| plugin.needs_you()) => format!("Kael can't give your yes to {name}: /plugins {typed} says why"),
                Answer::Yes => format!("{name} doesn't wait for your yes"),
                Answer::TakeBack => format!("{name} has no yes of yours for this project"),
            };
            return self.console.out(&failed(&why, &lk));
        }
        let versions: Vec<String> = wanted.iter().flat_map(|plugin| plugin.takes_a_yes()).filter_map(|held| Some(held.waits.as_ref()?.yes.as_ref()?.version())).collect();
        if answer == Answer::Yes && !versions.iter().all(|version| self.project_servers.shown.contains(version)) {
            self.project_servers.shown.extend(versions);
            let page = shelf.text(name, self.console.width(), &lk);
            let end = lk.faint(&format!("That is what you would say yes to. If you trust it, enter the same line again: /plugins approve {}", visible(&crate::command::as_typed(name))));
            return self.page_out(&format!("{page}\n{end}"));
        }
        for plugin in wanted {
            let line = host.take(plugin, answer).line;
            self.console.out(&line.map_or_else(|why| failed(&why, &lk), |line| done(&line, &lk)));
        }
        self.project_servers_settled();
    }

    /// `/skill` on the full screen, opened at `door`: everything about skills happens there. It
    /// closes to run a skill, and comes back after the editor.
    async fn skill_screen(&mut self, mut door: Door, io: &mut Io<'_>) -> Flow {
        let mut said = None;
        loop {
            let host = Skills {
                places: self.ext_places(),
                home: self.home.clone(),
                local_only: self.engine.guards_and_settings().0.privacy.local_only(),
                client: skills_registry::client(),
                runtime: tokio::runtime::Handle::current(),
            };
            match self.console.view(SkillScreen::open(Box::new(host), door).saying(said.take())).flatten() {
                Some(Leave::Run { skill, more }) => {
                    let lib = self.library();
                    let same = |e: &&Entry| e.path == skill.file && e.steps.first().is_some_and(|s| s.body == skill.body);
                    let Some(entry) = lib.find(&skill.name).filter(same) else {
                        said = Some(Err("it changed on disk while you read it, so it did not run".into()));
                        door = Door::File { file: skill.file, more };
                        continue;
                    };
                    let run = entry.invoke(&more);
                    if !self.console.is_beside() {
                        let lk = Look::new(self.out_style());
                        self.console.out(&format!("{} {}", lk.faint("→ running"), lk.ink(&crate::render::clean(&run.label))));
                    }
                    return self.run_invocation(run, io).await;
                }
                Some(Leave::Edit { file, more }) => {
                    said = self.console.with_terminal(|| crate::app::host::editor::edit_file(&file)).err().map(Err);
                    door = Door::File { file, more };
                }
                None => return Flow::Continue,
            }
        }
    }

    /// `/skill add [search]` without a full screen: what skills.sh has, as a table.
    async fn print_registry(&mut self, query: Option<String>) {
        let style = self.out_style();
        let lk = Look::new(style);
        if self.engine.guards_and_settings().0.privacy.local_only() {
            return self.console.out(&failed("local-only privacy is on: cannot browse skills.sh", &lk));
        }
        if query.as_ref().map_or(!skills_registry::browsing_enabled(), |q| q.chars().count() < 2) {
            return self.console.out(&format!("{} {}", lk.faint("usage:"), lk.ink("/skill add <search of two or more letters>")));
        }
        let client = skills_registry::client();
        let listed = match &query {
            Some(query) => skills_registry::fetch_search(&client, query).await,
            None => skills_registry::fetch_popular(&client).await,
        };
        let text = match listed {
            Ok(skills) => view::registry_text(&skills, style, self.console.width()),
            Err(e) => failed(&e, &lk),
        };
        self.page_out(&text);
    }

    /// `/hooks`, with the project's rules for Codex that wait, and the settings that do.
    fn show_hooks(&mut self, places: &Places) {
        let (style, width) = (self.out_style(), self.console.width());
        let found = mcp_project_servers::read(self.engine.dir(), &[]);
        let waiting: Vec<&CodexRules> = found.waiting_rules().collect();
        let new = new_settings(&SystemHost, self.engine.dir());
        let parts = [view::hooks_text(&Hooks::load(places), style, width), view::codex_rules_text(&waiting, false, style, width), view::new_settings_text(&new, false, style, width)];
        self.page_out(&parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n"));
        self.project_servers.shown.extend(waiting.iter().map(|r| r.version()).chain(new.iter().flat_map(|new| new.each())));
    }

    /// `/hooks trust`. Rules for Codex and new settings that were not on the screen as they are now
    /// get no yes: they are shown first, and nothing is saved.
    fn trust_hooks(&mut self, places: &Places) {
        let style = self.out_style();
        let (lk, width) = (Look::new(style), self.console.width());
        let Some(user) = &places.user else {
            self.console.out(&failed("no config folder to remember the trust in (HOME is not set)", &lk));
            return;
        };
        let found = mcp_project_servers::read(self.engine.dir(), &[]);
        let mut new = new_settings(&SystemHost, self.engine.dir());
        new.retain(|new| !new.is_broken);
        if found.waiting_rules().map(|r| r.version()).chain(new.iter().flat_map(|new| new.each())).any(|version| !self.project_servers.shown.contains(&version)) {
            self.show_hooks(places);
            self.console.out(&lk.faint("Nothing new is trusted yet: this is what you would say yes to. If you trust it, enter the same line again: /hooks trust"));
            return;
        }
        let new_rules = found.waiting_rules().next().is_some();
        if new_rules {
            if let Err(e) = mcp_project_servers::approve_rules(user, &found.codex_rules) {
                self.console.out(&failed(&format!("nothing new is trusted: {e}"), &lk));
                return;
            }
            self.project_servers_settled();
            let rules: Vec<&CodexRules> = found.codex_rules.iter().collect();
            self.page_out(&view::codex_rules_text(&rules, true, style, width));
        }
        if let Err(e) = trust_settings(&new) {
            self.console.out(&failed(&format!("the new settings are not trusted: {e}"), &lk));
            return;
        }
        if !new.is_empty() {
            self.page_out(&view::new_settings_text(&new, true, style, width));
        }
        match hooks::trust::trust_project_full(user, &places.project) {
            Ok((newly, approved, settings_lines)) => {
                let loaded = Hooks::load(places);
                self.page_out(&view::approved_hooks_text(&approved, style, width));
                let settings = view::approved_settings_text(&settings_lines, style, width);
                if !settings.is_empty() {
                    self.page_out(&settings);
                }
                if loaded.skipped_untrusted > 0 || !loaded.problems.is_empty() {
                    self.page_out(&view::hooks_text(&loaded, style, width));
                }
                self.engine.set_hooks(Arc::new(loaded));
                let said = match (new_rules, newly) {
                    (true, _) => "saved trust for this project's hooks, settings and rules for Codex",
                    (false, _) if !new.is_empty() => "saved trust for this project's hooks and settings",
                    (false, true) => "saved trust for this project's hooks",
                    (false, false) => "this project's current hooks were already trusted",
                };
                self.console.out(&done(said, &lk));
                let folder_waits = || self.engine.folders_waiting().iter().any(|w| w.folder.is_some() && w.file == LOCAL_SETTINGS);
                if local_settings_trusted(&SystemHost, self.engine.dir()) && folder_waits() {
                    self.console.out(&lk.faint(&format!("Claude Code still runs without {LOCAL_SETTINGS} while a folder in it waits: /permissions dir <folder> says yes to it, /permissions remove <folder> takes it out")));
                }
            }
            Err(e) => self.console.out(&failed(&format!("could not save the trust in the hooks and Claude settings: {e}"), &lk)),
        }
    }

    /// `/<name> [arguments]` for a custom command, skill or recipe. `None`: no such entry.
    pub(super) async fn custom(&mut self, typed: &str, args: &str, io: &mut Io<'_>) -> Option<Flow> {
        let name = typed.trim_start_matches('/');
        let lib = if library::is_of_a_plugin(name) { self.library() } else { Library::discover(&self.ext_places(), &crate::render::taken_names()) };
        let Some(entry) = lib.find(name) else {
            let lk = Look::new(self.out_style());
            let why = match lib.problem_of(name) {
                Some(why) => visible(why),
                None => self.library().is_a_plugins(name)?,
            };
            self.console.out(&failed(&why, &lk));
            return Some(Flow::Continue);
        };
        Some(self.run_invocation(entry.invoke(args), io).await)
    }

    /// The text of a plugin's skill or command that `prompt` calls, filled in, and what was typed
    /// after its name, or why it doesn't run. `None` where `prompt` calls none.
    pub(super) fn of_a_plugin(&self, prompt: &str) -> Option<Result<(String, String), String>> {
        let line = prompt.trim().strip_prefix('/')?;
        let (name, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let lib = library::is_of_a_plugin(name).then(|| self.library())?;
        match lib.find(name) {
            Some(entry) => Some(Ok((entry.invoke(args).prompts.into_iter().next()?.1, args.trim().to_string()))),
            None => lib.problem_of(name).map(|why| Err(visible(why))),
        }
    }

    /// Run the prompts of an invocation as turns, one after the other, under its mode (then
    /// put back). Stops at the first turn that did not answer, so a failed step does not
    /// send the next one on top of nothing; for the same reason only the last one may leave its
    /// workers running when it ends, and only in the session's own mode, which collects them.
    async fn run_invocation(&mut self, inv: Invocation, io: &mut Io<'_>) -> Flow {
        if self.hands_over(&inv.label) {
            return Flow::Continue;
        }
        let lk = Look::new(self.out_style());
        let before = self.engine.mode();
        let mut own_mode = false;
        if let Some(asked) = inv.mode {
            let allowed = self.within_team_limit(asked);
            if Profile::of_mode(allowed) > Profile::of_mode(before) {
                self.warn(&format!("{} asks for {allowed} mode; staying in {before} mode (use {shift_tab} or /mode to widen it)", inv.label, shift_tab = word::SHIFT_TAB));
            } else {
                self.engine.lend_mode(allowed);
                own_mode = true;
            }
        }
        let total = inv.prompts.len();
        let mut flow = Flow::Continue;
        for (i, (title, prompt)) in inv.prompts.iter().enumerate() {
            let label = if total > 1 {
                self.console.out(&format!("  {} {}", lk.faint(&format!("step {}/{total}:", i + 1)), lk.secondary(&crate::render::clean(title))));
                format!("{} [{}/{total}]", inv.label, i + 1)
            } else {
                inv.label.clone()
            };
            self.engine.read_command_prompt(inv.typed.as_deref().unwrap_or(prompt));
            let sent = self.with_carry(prompt);
            self.engine.set_waits_for_workers(i + 1 < total || self.engine.mode() != self.engine.persons_mode());
            flow = self.run_recorded(&sent, &label, io).await;
            self.engine.set_waits_for_workers(false);
            if flow != Flow::Continue {
                break;
            }
            if self.log.turns().last().map(|t| t.status) != Some(TurnStatus::Answered) {
                if i + 1 < total {
                    self.console.out(&format!("{} {}", lk.alert("■"), lk.alert(&format!("stopped at step {}/{total}: it did not finish", i + 1))));
                }
                break;
            }
        }
        if own_mode {
            self.engine.take_back_mode();
        }
        flow
    }
}

#[cfg(test)]
mod settings_tests {
    use kael_turn::domain::team_choice::Grilling;
    use super::{settings_picker, ProviderSwitch};
    use crate::render::picker::{PickAction, PickKey};

    fn switch(name: &str, off: bool, set_up: bool) -> ProviderSwitch {
        ProviderSwitch { name: name.into(), off, set_up }
    }

    #[test]
    fn each_provider_has_a_row_that_turns_it_off_or_back_on() {
        let picker = settings_picker("ask", "auto", true, false, Grilling::Ask, "auto (by tier)", &[switch("claude", false, true), switch("codex", true, true), switch("grok", false, false)]);
        let row = |name: &str| picker.choices.iter().find(|c| c.name == name).unwrap();
        assert_eq!(row("claude").action(PickKey::Enter), Some(&PickAction::Run("/providers claude off".into())));
        assert_eq!(row("codex").action(PickKey::Enter), Some(&PickAction::Run("/providers codex on".into())));
        assert_eq!(row("codex").about, "off · select to turn on");
        assert_eq!(row("grok").about, "on (not set up) · select to turn off");
        assert!(["claude", "codex", "grok"].iter().all(|n| row(n).group.as_deref() == Some("Providers")));
        let groups: Vec<&str> = picker.choices.iter().filter_map(|c| c.group.as_deref()).collect();
        let first_provider = groups.iter().position(|g| *g == "Providers").unwrap();
        assert_eq!(groups[first_provider - 1], "Model and routing", "the switches follow Model and routing");
        assert_eq!(row("Provider status").action(PickKey::Enter), Some(&PickAction::Run("/providers".into())));
    }

    #[test]
    fn settings_open_controls_and_routing_toggles_from_its_current_state() {
        for (on, expected) in [(true, "/provider off"), (false, "/provider auto")] {
            let picker = settings_picker("ask", "auto", on, false, Grilling::Always, "glm-5.3-uncensored (NanoGPT)", &[]);
            let routing = picker.choices.iter().find(|choice| choice.name == "Routing").unwrap();
            assert_eq!(routing.action(PickKey::Enter), Some(&PickAction::Run(expected.into())));
            let files = picker.choices.iter().find(|choice| choice.name == "Settings files").unwrap();
            assert_eq!(files.action(PickKey::Enter), Some(&PickAction::Run("/settings files".into())));
            assert!(picker.choices.iter().any(|choice| choice.matches("permission mode")));
            let plugins = picker.choices.iter().find(|choice| choice.name == "Plugins").unwrap();
            assert_eq!(plugins.action(PickKey::Enter), Some(&PickAction::Run("/plugins".into())));
            let tools = picker.choices.iter().find(|choice| choice.name == "Tool calls").unwrap();
            assert_eq!(tools.action(PickKey::Enter), Some(&PickAction::Run("/tools".into())));
        }
        let picker = settings_picker("ask", "auto", true, false, Grilling::Always, "glm-5.3-uncensored (NanoGPT)", &[]);
        let row = picker.choices.iter().find(|choice| choice.name == "Uncensored model").unwrap();
        assert_eq!(row.action(PickKey::Enter), Some(&PickAction::Run("/settings uncensored".into())));
        assert_eq!(row.about, "glm-5.3-uncensored (NanoGPT) · for uncensored tasks");
        let row = picker.choices.iter().find(|choice| choice.name == "Grilling risky work").unwrap();
        assert_eq!(row.action(PickKey::Enter), Some(&PickAction::Run("/settings grilling".into())));
        assert!(row.about.starts_with("always · "), "{}", row.about);
    }
}
