//! The Connections page: the servers and skills the AIs can use in the open chat's folder. Nothing
//! here starts a server to see how it is.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{div, prelude::*, Context, Div};
use turnout_core::application::ConnectionsPort;
use turnout_core::domain::connections::{Connections, Server, ServerState, Skill, Source};
use turnout_core::domain::settings::Setting;
use turnout_core::infrastructure::quoted::code;

use super::parts::{failure, group, padded, says, small};
use super::read::Read;
use crate::sessions::folder_name;
use crate::theme::{face, Palette, Type};
use crate::ui::rich;
use crate::window::Workspace;

pub(crate) struct ConnectionsView {
    pub(crate) files: Arc<dyn ConnectionsPort + Send + Sync>,
    pub(super) all: Read<Connections>,
    /// The skills that were switched just now, until the files say so too.
    switching: HashMap<String, bool>,
    /// The skill that couldn't be switched, and why.
    failed: Option<(String, String)>,
}

impl Default for ConnectionsView {
    fn default() -> Self {
        use turnout_core::infrastructure::connections::Connected;
        // A test's window reads none of the files of who runs it, but those the test gives it.
        let files = if cfg!(test) { Connected { home: None, config: None } } else { Connected::of_this_person() };
        Self { files: Arc::new(files), all: Read::default(), switching: HashMap::new(), failed: None }
    }
}

/// Where it comes from, when that isn't the person themselves.
fn source(source: &Source) -> Option<String> {
    match source {
        Source::You => None,
        Source::Project => Some("Comes with this project".into()),
        Source::Plugin(name) => Some(format!("From the plugin {name}")),
        Source::Claude => Some("From claude.ai".into()),
    }
}

/// The AIs that have a server, as a sentence says it.
fn used_by(server: &Server) -> String {
    match server.used_by.as_slice() {
        [] => "For every AI".into(),
        [one] => format!("For {one} only"),
        [first @ .., last] => format!("For {} and {last}", first.join(", ")),
    }
}

impl Workspace {
    pub(super) fn read_connections(&mut self, cx: &mut Context<Self>) {
        let (files, folder) = (self.prefs.connections.files.clone(), self.session.folder.clone());
        Read::ask(|w| &mut w.prefs.connections.all, move || files.connections(&folder), self, cx);
    }

    pub(super) fn forget_connections(&mut self) {
        let view = &mut self.prefs.connections;
        view.all.forget();
        view.failed = None;
    }

    fn switch_skill(&mut self, name: String, on: bool, cx: &mut Context<Self>) {
        let view = &mut self.prefs.connections;
        view.failed = None;
        // One write at a time, so that the last press has the last word.
        if view.switching.insert(name.clone(), on).is_none() {
            self.write_skill(self.session.folder.clone(), name, on, cx);
        }
        cx.notify();
    }

    fn write_skill(&mut self, folder: String, name: String, on: bool, cx: &mut Context<Self>) {
        let (files, of, skill) = (self.prefs.connections.files.clone(), folder.clone(), name.clone());
        let done = cx.background_executor().spawn(async move {
            files.switch_skill(&of, &skill, on)?;
            Ok::<_, String>(files.connections(&of))
        });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                let view = &mut this.prefs.connections;
                let wants = view.switching.get(&name).copied();
                if let Some(wants) = wants.filter(|wants| *wants != on && done.is_ok()) {
                    return this.write_skill(folder, name, wants, cx);
                }
                view.switching.remove(&name);
                match done {
                    Ok(now) if this.session.folder == folder => view.all.put(now),
                    Ok(_) => this.read_connections(cx),
                    Err(why) => {
                        view.failed = Some((name, why));
                        // An earlier press may have been written.
                        this.read_connections(cx);
                    }
                }
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn connections_page(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let page = div().flex().flex_col().gap(t.len(20.0));
        let Some(all) = self.prefs.connections.all.get() else {
            return page.child(small("Reading what is connected\u{2026}", t));
        };
        let here = format!("In the folder {}. A server gives the AIs more tools, such as a browser or a database (its other name is MCP).", folder_name(&self.session.folder));
        let mut servers: Vec<Div> = all.servers.iter().map(|server| server_row(server, t)).collect();
        if servers.is_empty() {
            servers.push(padded(small("No server is set up here. For now you add one in Claude Code or in the terminal, and it shows here.", t), t));
        }
        let mut skills: Vec<Div> = all.skills.iter().map(|skill| self.skill_row(skill, t, cx)).collect();
        if skills.is_empty() {
            skills.push(padded(small("No skill is installed here.", t), t));
        }
        let problems = all.problems.iter().map(|why| failure("", t).child(rich(why)));
        page.child(self.spot_card(Setting::Servers, group(Setting::Servers.title(), None, servers, t).child(small(here, t)), t))
            .children(problems)
            .child(self.spot_card(Setting::Skills,
                group(Setting::Skills.title(), None, skills, t)
                    .child(small("Ready-made instructions for one kind of work. An AI takes one when it fits, or you call it in the terminal with / and its name. On or off counts in every folder.", t)),
                t,
            ))
    }

    fn skill_row(&self, skill: &Skill, t: Type, cx: &mut Context<Self>) -> Div {
        let view = &self.prefs.connections;
        let on = view.switching.get(&skill.name).copied().unwrap_or(skill.on);
        let name = skill.name.clone();
        let control = self.flip(format!("skill-{name}"), on, t, cx, move |this, on, cx| {
            this.switch_skill(name.clone(), on, cx);
        });
        let failed = view.failed.as_ref().filter(|(name, _)| *name == skill.name);
        let under = (!skill.about.is_empty())
            .then(|| small(skill.about.clone(), t).line_clamp(2))
            .into_iter()
            .chain(source(&skill.source).map(|from| small(from, t).text_color(Palette::muted())))
            .chain(failed.map(|(_, why)| failure(format!("It is as it was: {}.", why.trim_end_matches('.')), t)));
        padded(div().flex().items_center().gap(t.len(16.0)).child(says(skill.name.clone(), under, t)).child(control), t)
    }
}

fn server_row(server: &Server, t: Type) -> Div {
    let (state, color) = match server.state {
        ServerState::On => ("On", Palette::text2()),
        ServerState::Off => ("Off", Palette::muted()),
        ServerState::Waits => ("Waits for your yes", Palette::needs_text()),
    };
    let command = div()
        .font_family(face::MONO)
        .text_size(t.mono())
        .text_color(Palette::muted())
        .truncate()
        .child(server.runs.clone());
    let from = source(&server.source).map_or_else(|| used_by(server), |from| format!("{}. {from}.", used_by(server)));
    let how = (server.state == ServerState::Waits)
        .then(|| {
            // Without a name it shows all that wait, and how to say yes to each.
            let simple = server.name != "all" && server.name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
            let types = if simple { format!("/mcp approve {}", server.name) } else { "/mcp approve".into() };
            small(format!("It doesn't start until you say yes: type {types} in the terminal, in this folder. That shows first all that it runs."), t)
        });
    // What Grok has of the project's is in its own hands.
    let groks = server.source == Source::Project && server.state == ServerState::On && server.used_by.iter().any(|ai| ai == "Grok");
    let groks = groks.then(|| small("Grok starts it only in a folder that you trust in Grok.", t));
    // The project picks the name, which can read like a sentence of Turnout's.
    let name = match server.source {
        Source::Project => rich(&code(&server.name)).into_any_element(),
        _ => server.name.clone().into_any_element(),
    };
    let under = [command, small(from, t)].into_iter().chain(how).chain(groks);
    padded(
        div()
            .flex()
            .items_center()
            .gap(t.len(16.0))
            .child(says(name, under, t))
            .child(div().flex_none().text_size(t.small()).text_color(color).child(state)),
        t,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_says_who_has_it() {
        let server = |used_by: &[&str]| Server {
            name: "files".into(),
            runs: "npx files".into(),
            used_by: used_by.iter().map(|name| (*name).into()).collect(),
            state: ServerState::On,
            source: Source::You,
        };
        assert_eq!(used_by(&server(&[])), "For every AI");
        assert_eq!(used_by(&server(&["Claude"])), "For Claude only");
        assert_eq!(used_by(&server(&["Claude", "Codex", "Grok"])), "For Claude, Codex and Grok");
    }
}
