use super::{cell, clean, mark, tone, word, Action, McpPicker};
use crate::render::look::{dashed, keys, list_row, menu_top, section, Look};
use crate::render::{truncate_to_width, Style};
use kael_backend::infrastructure::mcp_server::McpHealth;

impl McpPicker {
    /// A server's card: `━━ LUNA ─── http`, where it points, each provider's view of it, and
    /// the logins it offers as `▸` rows.
    pub(super) fn render_detail(&self, server: usize, action: usize, width: usize, style: Style) -> Vec<String> {
        let lk = Look::new(style);
        let s = &self.servers[server];
        let fit = |text: &str| truncate_to_width(text, width);
        let mut out = vec![menu_top(&clean(&s.name), &s.transport.to_string(), width, &lk), String::new()];
        out.push(fit(&lk.secondary(&clean(&s.target))));
        out.push(String::new());
        out.push(section("providers", "", width, &lk));
        let scope_col = s.presences.iter().map(|p| p.scope.to_string().len()).max().unwrap_or(0);
        for p in &s.presences {
            let role = tone(&p.health, true);
            let mut line = format!(
                "  {} {}  {}",
                lk.paint(role, mark(&p.health)),
                lk.secondary(&cell(&p.scope.to_string(), scope_col)),
                lk.paint(role, word(&p.health))
            );
            match &p.health {
                McpHealth::Failed(why) => line.push_str(&lk.faint(&format!(" — {}", clean(why)))),
                McpHealth::NeedsApproval => line.push_str(&lk.faint(" — run `claude` in this folder and approve it")),
                _ => {}
            }
            out.push(fit(&line));
        }
        out.push(String::new());
        out.push(section("actions", "", width, &lk));
        let actions = Self::actions(s);
        if actions.len() == 1 {
            out.push(fit(&lk.faint("  No login needed (stdio, or no claude/codex config).")));
        }
        for (i, a) in actions.iter().enumerate() {
            let text = match a {
                Action::Login(scope) => format!("Log in with {scope}"),
                Action::Back => "Back".to_string(),
            };
            out.push(list_row(i == action, &text, width, &lk));
        }
        out.push(dashed(width, &lk));
        out.push(keys(&[("↑↓", "choose"), ("⏎", "run"), ("esc", "back")], width, &lk));
        out
    }
}
