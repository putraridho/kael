use super::*;
use kael_backend::infrastructure::mcp_list::Provider::{Antigravity, Claude, Codex, Grok};

mod change;
mod input;
mod keys;
mod render;

fn held(provider: Provider, target: &str, health: McpHealth) -> Held {
    let file = match provider {
        Claude => "/home/me/.claude.json",
        Codex => "/home/me/.codex/config.toml",
        Antigravity => "/home/me/.gemini/config/mcp_config.json",
        Grok => "/home/me/.grok/config.toml",
    };
    Held { provider, file: Some(file.into()), values: Vec::new(), target: target.into(), remote: target.starts_with("https://"), health, hidden: None }
}

fn server(name: &str, place: Place, held: Vec<Held>) -> Listed {
    Listed { name: name.into(), place, held, brought: name.strip_prefix("plugin:").and_then(|of| of.split_once(':')).filter(|_| place == Place::Plugin).map(|(plugin, server)| kael_backend::infrastructure::mcp_list::Brought { plugin: plugin.into(), server: server.into() }) }
}

/// luna: an address, in claude and codex; pw: a command, in claude; posthog: an address, in
/// claude; repotool: the project's, waiting for a yes.
fn servers() -> Vec<Listed> {
    let address = |name: &str| format!("https://{name}.example/mcp");
    vec![
        server("luna", Place::Everywhere, vec![held(Claude, &address("luna"), McpHealth::Checking), held(Codex, &address("luna"), McpHealth::Checking)]),
        server("pw", Place::Everywhere, vec![held(Claude, "npx pw", McpHealth::Checking)]),
        server("posthog", Place::Everywhere, vec![held(Claude, &address("posthog"), McpHealth::Checking)]),
        server("repotool", Place::Project, vec![Held { file: Some("/p/.mcp.json".into()), ..held(Claude, "node server.js", McpHealth::NeedsApproval) }]),
    ]
}

fn around(rows: Option<usize>) -> Around {
    Around { providers: vec![Claude, Codex, Grok], installed: vec![Claude, Codex], notes: Vec::new(), dir: "/p".into(), home: Some("/home/me".into()), rows }
}

fn picker() -> McpPicker {
    McpPicker::new(servers(), around(None))
}

fn answer(p: &mut McpPicker, provider: Provider, name: &str, health: McpHealth) {
    let place = p.list.iter().find(|s| s.name == name).unwrap().place;
    p.take_in(&Answer::Of { provider, name: name.into(), place, health });
}

fn text(p: &McpPicker) -> String {
    p.render(77, Style::off()).join("\n")
}

fn event(code: crossterm::event::KeyCode) -> Event {
    Event::Key(crate::views::interactive::plain(code))
}

fn type_in(p: &mut McpPicker, letters: &str) {
    for c in letters.chars() {
        p.press(Key::Char(c));
    }
}
