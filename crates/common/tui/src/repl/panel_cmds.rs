//! `/panel`: list the person's side panels, or pick one (see [`crate::app::panel_mod`]).

use std::path::Path;

use crate::app::panel_mod::found::{self, Found, BUILT_IN, MANIFEST, PANELS_DIR};

use super::session::Repl;

/// What `/panel` says: which panel shows, the panels there are, and where a new one goes.
pub fn list_text(found: &Found, current: Option<&str>, config: Option<&Path>) -> String {
    let mut out = vec![format!("  panel: {}", current.unwrap_or("default (built in)"))];
    out.push(String::new());
    let mark = |name: Option<&str>| if name == current { "●" } else { "○" };
    out.push(format!("  {} default  the built-in panel", mark(None)));
    for p in &found.panels {
        let about = if p.about.is_empty() { String::new() } else { format!("  {}", p.about) };
        out.push(format!("  {} {}{about}", mark(Some(&p.name)), p.name));
    }
    for problem in &found.problems {
        out.push(format!("  ✗ {problem}"));
    }
    out.push(String::new());
    match config {
        Some(config) => out.push(format!("  A panel is a folder {} with a {MANIFEST}; the guide's \"Your own side panel\" shows how.", config.join(PANELS_DIR).join("<name>").display())),
        None => out.push("  There is no config folder (no HOME), so there are no panels.".into()),
    }
    out.push("  /panel <name> picks one; /panel default goes back to the built-in panel.".into());
    out.join("\n")
}

impl Repl {
    /// `/panel [name]`.
    pub(in crate::repl) fn panel(&mut self, name: Option<String>) {
        let config = kael_approval::application::extensions::config_dir(|n| std::env::var(n).ok());
        let Some(name) = name else {
            let found = config.as_deref().map(found::find).unwrap_or_default();
            self.console.out(&list_text(&found, self.panel.name.as_deref(), config.as_deref()));
            return;
        };
        let pick = if BUILT_IN.contains(&name.as_str()) {
            None
        } else {
            let Some(config) = config else {
                self.console.err("  there is no config folder (no HOME), so there are no panels");
                return;
            };
            if let Err(why) = found::find_one(&config, &name) {
                self.console.err(&format!("  {why}"));
                return;
            }
            Some(name)
        };
        self.panel = crate::app::panel_mod::PanelPick { name: pick, times: self.panel.times.wrapping_add(1) };
        let kept = self.panel.name.clone();
        self.remember_pref("the panel", |dir| crate::app::preferences::save_panel(dir, kept.as_deref()));
        let shown = self.panel.name.as_deref().unwrap_or("default (built in)");
        self.console.out(&format!("  panel: {shown}"));
        if self.panel.name.is_some() && !crate::console::front::FULL_SCREEN.load(std::sync::atomic::Ordering::SeqCst) {
            self.console.out("  the side panel shows in the full-screen layout");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::panel_mod::found::PanelDef;

    #[test]
    fn the_list_marks_the_panel_that_shows_and_says_where_a_new_one_goes() {
        let found = Found {
            panels: vec![PanelDef { name: "team".into(), dir: "/c/panels/team".into(), command: vec!["python3".into()], about: "Workers first".into() }],
            problems: vec!["typo: panel.json: unknown field `comand`".into()],
        };
        let text = list_text(&found, Some("team"), Some(Path::new("/c")));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "  panel: team");
        assert_eq!(lines[2], "  ○ default  the built-in panel");
        assert_eq!(lines[3], "  ● team  Workers first");
        assert_eq!(lines[4], "  ✗ typo: panel.json: unknown field `comand`");
        let folder = Path::new("/c").join("panels").join("<name>");
        assert!(text.contains(&format!("{} with a panel.json", folder.display())), "{text}");
        let none = list_text(&Found::default(), None, None);
        assert!(none.starts_with("  panel: default (built in)") && none.contains("  ● default") && none.contains("no config folder"), "{none}");
    }
}
