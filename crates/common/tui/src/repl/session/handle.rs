//! `Repl::handle`: the dispatch from a parsed command to what does it.

use crate::render::Notice;
use crate::render::look::Look;
use crate::console::terminal_ui::shown::Shown;
use crate::command::Command;
use crate::render as uifmt;
use crate::repl::session::{Flow, Io, Repl};
use crate::repl::session_cmds;
use crate::views::status_facts as views;
use kael_routing::domain::decide::Pin as ModelPin;

/// Told instead of a yes that an AI gave itself.
pub(crate) const IN_A_TURN: &str = "an AI's turn runs this Kael (KAEL_TURN is set), and only you can say yes to that. Type it in a terminal of your own";

impl Repl {
    /// Run one line's worth of input.
    pub async fn handle(&mut self, cmd: Command, io: &mut Io<'_>) -> Flow {
        let style = self.out_style();
        if self.in_a_turn && cmd.gives_a_yes(self.console.full_screen()) {
            self.console.out(&format!("{} {IN_A_TURN}", Notice::Failed.paint(style)));
            return Flow::Continue;
        }
        match cmd {
            Command::Empty => {}
            Command::Quit => return Flow::Quit,
            Command::Prompt(text) => return self.prompt(&text, io).await,
            Command::Help | Command::Learn(_) | Command::Invalid(_) => {
                for shown in sessionless(&cmd, style, self.console.width()).unwrap_or_default() {
                    self.console.show(shown);
                }
            }
            Command::Status => {
                let facts = views::providers::status_facts(&self.engine, self.last_summary.as_ref(), self.home.as_deref(), self.now());
                self.page_out(&uifmt::status_text(&facts, style, self.console.width()));
            }
            Command::Providers { refresh } => self.providers(refresh).await,
            Command::ProbeProviders => self.probe_providers().await,
            Command::SwitchProvider { provider, on } => self.switch_provider(provider, on),
            Command::SwitchModel { provider, model, on } => self.switch_model(provider, &model, on),
            Command::Mcp(cmd) => {
                if let Some(plugin) = self.mcp(cmd) {
                    self.page_of_plugin(&plugin);
                }
            }
            Command::Doctor => {
                self.console.out(&style.dim("  checking the setup..."));
                let text = self.doctor_text().await;
                self.page_out(&text);
            }
            Command::ShowModel => self.show_model(),
            Command::SetPin(pin) => self.set_pin(pin),
            Command::ModelAsks { clear } => self.model_asks(clear),
            Command::SetRouting(on) => {
                self.engine.set_enabled(on);
                self.remember_flag(crate::app::preferences::Flag::Routing, on, "routing");
                let text = if on { "on".to_string() } else { format!("off {}", style.dim("(by tier)")) };
                self.console.out(&format!("  routing: {text}"));
            }
            Command::SetOrchestrate(on) => {
                self.engine.set_orchestrate(on);
                self.remember_flag(crate::app::preferences::Flag::Orchestrate, on, "the workers switch");
                let then = if on { "big tasks are split across them; /agents off turns that off" } else { "every message goes to one model, unless it asks for workers; /agents on turns them on" };
                self.console.out(&format!("  workers: {}   {}", on_off(on), style.dim(&format!("({then})"))));
            }
            Command::UncensoredModel(model) => self.uncensored_model(model).await,
            Command::Grilling(None) => self.show_grilling(),
            Command::Grilling(Some(grilling)) => {
                self.engine.set_grilling(grilling);
                self.remember_pref("grilling", |dir| crate::app::preferences::save_grilling(dir, grilling));
                self.console.out(&format!("  grilling: {}. {}", grilling.as_str(), crate::repl::session_cmds::pickers::grilling_about(grilling)));
            }
            Command::Verify(None) => self.console.out(&format!("  verify: {}", self.engine.verify_mode().label())),
            Command::Verify(Some(mode)) => {
                self.engine.set_verify_mode(mode);
                self.remember_pref("verify", |dir| crate::app::preferences::save_verify(dir, self.engine.verify_mode()));
                self.console.out(&format!("  verify: {}", self.engine.verify_mode().label()));
            }
            Command::SetThinking(on) => {
                self.console.set_show_thinking(on);
                self.engine.set_show_thinking(on);
                self.remember_flag(crate::app::preferences::Flag::Thinking, on, "thinking");
                let then = if on && self.engine.is_beside() { format!("   {}", style.dim("(Claude and Codex send theirs from your next message on)")) } else { String::new() };
                self.console.out(&format!("  thinking: {}{then}", on_off(on)));
            }
            Command::ShowThinking => self.show_thinking(),
            Command::SetTools(detail) => {
                self.console.set_show_tools(detail);
                self.remember_flag(crate::app::preferences::Flag::Tools, detail, "tools");
                self.console.out(&format!("  tools: {}", if detail { "detail" } else { "minimal" }));
            }
            Command::ShowTools => self.show_tools(),
            Command::ShowToolsLog => {
                let log = self.console.turn_tool_log();
                if log.is_empty() {
                    self.console.out("  tools: no tool calls recorded in the last turn");
                } else {
                    self.page_out(&log.join("\n"));
                }
            }
            Command::Panel(name) => self.panel(name),
            Command::Trust(cmd) => self.trust(cmd),
            Command::SetMode(mode) => {
                let mode = self.adopt_mode(mode);
                self.console.out(&format!("  mode: {}", views::prompt::mode_line(mode)));
            }
            Command::ShowMode => self.show_mode(),
            Command::Plan(cmd) => return self.plan(&cmd, io).await,
            Command::New => {
                self.fresh_session();
                self.sync_skipped_count();
                self.console.out(&format!("{} new session", Notice::Done.paint(style)));
            }
            Command::Clear => {
                self.console.clear_screen();
                self.fresh_session();
                self.sync_skipped_count();
                self.console.out(&format!("{} new session", Notice::Done.paint(style)));
            }
            Command::Compact(focus) => return self.compact(focus.as_deref(), io).await,
            Command::Context => self.page_out(&self.context_text()),
            Command::Cost => self.page_out(&self.cost_text()),
            Command::Cache => self.page_out(&self.cache_text()),
            Command::Effort(setting) => self.effort(setting),
            Command::Persistent(on) => {
                if let Some(on) = on {
                    self.engine.set_persistent(on);
                }
                self.console.out(&kael_turn::domain::effort::persistent_text(self.engine.persistent()));
            }
            Command::AutoGuard(on) => match on {
                Some(on) => {
                    self.engine.set_auto_guard(on);
                    self.remember_flag(crate::app::preferences::Flag::AutoGuard, on, "auto guard");
                    let detail = if on { "" } else { " — auto mode runs tool calls and sandbox retries without skipping" };
                    self.console.out(&format!("  auto guard: {}{detail}", on_off(on)));
                }
                None => {
                    let now = self.engine.auto_guard();
                    self.console.out(&format!("  auto guard: {}   {}", on_off(now), style.dim("(/guard on|off)")));
                }
            },
            Command::Guard(cmd) => {
                let (guards, chat, settings) = self.engine.guards_and_settings();
                let text = crate::repl::guard_commands::run(cmd, guards, chat, settings, &crate::render::look::Look::new(style), crate::render::sheet::sheet_width(self.console.width()));
                self.page_out(&text);
            }
            Command::Why => {
                let pin = self.engine.pin().to_string();
                self.page_out(&uifmt::why_text(self.console.last_route().as_ref(), &pin, self.engine.enabled(), self.console.width(), style));
            }
            Command::Export(path) => self.export(path.as_deref()),
            Command::Copy => self.copy(),
            Command::Edit => return self.edit(io).await,
            Command::Init(cmd) => return self.init(cmd, io).await,
            Command::Review(focus) => {
                let prompt = session_cmds::review_prompt(focus.as_deref());
                return self.canned(&prompt, &session_cmds::review_words(focus.as_deref()), "/review", Some(kael_approval::domain::mode::Mode::Plan), io).await;
            }
            Command::Config => self.page_out(&self.config_text()),
            Command::Agents(worker) => {
                let text = match worker {
                    Some(name) => self.worker_text(&name, style),
                    None => self.agents_text(style),
                };
                self.page_out(&text);
            }
            Command::TerminalSetup { install } => self.terminal_setup(install, io),
            Command::Update => self.update(io),
            Command::Uninstall => self.uninstall(io),
            Command::Shell(command) => self.shell(&command, io).await,
            Command::Note(note) => self.note(&note),
            Command::Resume(query) => self.resume(query.as_deref()),
            Command::Rename(Some(name)) => self.rename(&name),
            Command::Rename(None) => self.rename_from_chat(io).await,
            Command::Sessions(cmd) => self.sessions(cmd),
            Command::Project(cmd) => return self.project(cmd, io).await,
            Command::Permissions(cmd) => self.permissions(cmd),
            Command::Diff(args) => {
                let running = self.engine.is_beside() && self.engine.look_at_running_turn().await;
                self.diff(args.as_deref(), running, io);
            }
            Command::Rewind(turn) => self.rewind(turn, io),
            Command::Skipped(cmd) => return self.skipped(cmd, io).await,
            Command::Fork(message) => self.fork(message),
            Command::Undo => self.undo(io).await,
            Command::Ext(cmd) => return self.ext_command(cmd, io).await,
            Command::Unknown { ref typed, ref args, .. } => {
                if let Some(flow) = self.custom(typed, args, io).await {
                    return flow;
                }
                for shown in sessionless(&cmd, style, self.console.width()).unwrap_or_default() {
                    self.console.show(shown);
                }
            }
        }
        Flow::Continue
    }

    fn set_pin(&mut self, pin: ModelPin) {
        self.console.out(&format!("  model: {pin}"));
        self.engine.set_pin(pin);
        self.remember_pref("the model", |dir| crate::app::preferences::save_pin(dir, self.engine.pin()));
        self.say_if_session_asks_first();
    }

    /// What a message asked for the rest of the session comes before `/model`; saying only
    /// `model: codex` would leave the person wondering why the next turn runs elsewhere.
    fn say_if_session_asks_first(&self) {
        let Some(asks) = self.engine.session_asks().describe() else { return };
        let text = format!("this session still asks: {asks}, which comes before /model (say \"back to auto\" or /model asks clear to drop it)");
        self.console.out(&format!("  {}", crate::render::notice(Notice::NeedsYou, &text, self.out_style())));
    }

    /// `/model asks [clear]`.
    fn model_asks(&mut self, clear: bool) {
        let style = self.out_style();
        let work = self.work_asks();
        if !clear {
            if let Some(asked) = kael_routing::domain::route_intent::RouteIntent::default().avoiding_too(&work).avoid_summary() {
                self.console.out(&format!("  workers' work: {asked}   {}", style.dim("(for what an earlier message handed out; /model asks clear drops it)")));
            }
        }
        if clear && self.clear_work_asks() {
            self.engine.clear_session_asks();
            return self.console.out(&format!("{} asks dropped: Kael may use any model again, also for what its workers finished", Notice::Done.paint(style)));
        }
        let text = match (clear, self.engine.session_asks().describe()) {
            (true, _) if self.engine.clear_session_asks() => format!("{} session asks dropped: routing follows /model and the router again", Notice::Done.paint(style)),
            (true, _) => "  session: no asks to drop".to_string(),
            (false, Some(asks)) => format!("  session: {asks}   {}", style.dim("(say \"back to auto\" or /model asks clear to drop it)")),
            (false, None) => format!("  session: no asks   {}", style.dim("(\"from now on use codex\" or \"never use claude\" in a message sets one)")),
        };
        self.console.out(&text);
    }
}

/// What a command that needs no session shows: help, the learning sheets, a usage line, a
/// slash word that is no command. `None` for any other command. The
/// screen shows these at once while a turn holds the session.
pub fn sessionless(cmd: &Command, style: crate::render::Style, width: usize) -> Option<Vec<Shown>> {
    Some(match cmd {
        Command::Help => Shown::page(&uifmt::help_text(style, width)),
        Command::Learn(learn) => Shown::page(&learn.render(style, width)),
        Command::Invalid(message) => vec![Shown::Print(format!("{} {message}", Notice::Failed.paint(style)))],
        Command::Unknown { typed, suggestion, .. } => {
            if let Some(instead) = crate::command::retired::instead_of(typed) {
                return Some(vec![Shown::Print(format!("{} {typed} was removed: {instead}", Notice::Failed.paint(style)))]);
            }
            let mut text = format!("{} unknown command {typed}", Notice::Failed.paint(style));
            if let Some(s) = suggestion {
                text.push_str(&format!(". Did you mean {}?", Look::new(style).ink(s)));
            }
            text.push_str(&format!(" Type {} for the commands.", Look::new(style).ink("/help")));
            vec![Shown::Print(text)]
        }
        _ => return None,
    })
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}
