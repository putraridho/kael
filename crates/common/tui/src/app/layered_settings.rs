//! `/settings`: what the layered settings and profiles
//! ([`kael_approval::infrastructure::layered_settings`]) say, for the terminal.

use crate::render::Notice;
use crate::render::look::Look;

pub use kael_approval::infrastructure::layered_settings::{profiles, Layered, Source};

/// `/settings`: a directory of controls, followed by file settings and profiles.
pub fn settings_text(layered: &Layered, active: Option<&str>, available: &[String], style: crate::render::Style) -> String {
    let mut lines = vec![style.bold("settings"), style.dim("  Choose a command to view or change a setting.")];
    for (heading, rows) in [
        ("models and routing", &[("Model and effort", "/model · /effort"), ("Providers and failover", "/provider · /providers · /failover"), ("Workers and checks", "/orchestrate · /verify")][..]),
        ("permissions and privacy", &[("Permission mode and rules", "/mode · /profile · /permissions"), ("Privacy", "/privacy"), ("Project instructions and hooks", "/memory · /hooks")][..]),
        ("connections and display", &[("MCP servers and skills", "/mcp · /skill · /extensions"), ("Reasoning and terminal keys", "/thinking · /terminal-setup · /keys"), ("Current values and files", "/config")][..]),
    ] {
        lines.push(String::new());
        lines.push(style.bold(heading));
        for (label, commands) in rows {
            lines.push(format!("  {}  {}", label, Look::new(style).ink(commands)));
        }
    }
    lines.push(String::new());
    lines.push(style.bold("settings from files"));
    lines.push(style.dim("  Environment variables win; keys stay in ~/.kael.env."));
    if layered.settings.is_empty() {
        lines.push(style.dim("  none (config.env, profiles/<name>.env, .kael/config.env)"));
    }
    let width = layered.settings.iter().map(|s| s.key.len()).max().unwrap_or(0);
    for s in &layered.settings {
        lines.push(format!("  {:<width$}  {}  {}", Look::new(style).ink(&crate::render::clean(&s.key)), crate::render::clean(&s.value), style.dim(&format!("({})", s.source))));
    }
    let profile_row = match (active, available.is_empty()) {
        (Some(name), _) => format!("  active profile {}", Look::new(style).ink(&crate::render::clean(name))),
        (None, true) => style.dim("  no profiles (profiles/<name>.env in the config folder, then --profile <name>)"),
        (None, false) => style.dim("  no profile active (--profile <name> or JEV_PROFILE)"),
    };
    lines.push(style.bold("profiles"));
    lines.push(profile_row);
    if !available.is_empty() {
        lines.push(format!("  available: {}", crate::render::clean(&available.join(", "))));
    }
    for problem in &layered.problems {
        lines.push(format!("{} {}", Notice::NeedsYou.paint(style), crate::render::clean(problem)));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Style;

    #[test]
    fn the_settings_screen_lists_values_sources_and_profiles() {
        let l = Layered::merge(&[(Source::Profile("ci".into()), "JEV_BELL=off\nPASSWORD=x")]);
        let text = settings_text(&l, Some("ci"), &["ci".into(), "work".into()], Style::off());
        assert!(text.contains("JEV_BELL  off  (profile ci)") && text.contains("active profile ci") && text.contains("available: ci, work"), "{text}");
        assert!(text.contains("◆ profile ci: PASSWORD is a secret"), "{text}");
        for command in ["/model", "/permissions", "/privacy", "/mcp", "/config"] {
            assert!(text.contains(command), "missing {command}: {text}");
        }
        assert!(settings_text(&Layered::default(), None, &[], Style::off()).contains("no profiles"));
    }

    #[test]
    fn values_and_problems_from_project_files_print_no_escapes() {
        let l = Layered::merge(&[(Source::Project, "JEV_BELL=on\x1b]52;c;cm0=\x07\x1b[?1049l\nbad line \x1b]0;owned\x07")]);
        let text = settings_text(&l, None, &[], Style::on());
        assert!(!text.contains("]52") && !text.contains("]0;") && !text.contains("?1049"), "{text:?}");
    }
}
