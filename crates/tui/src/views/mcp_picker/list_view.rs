use super::{cell, clean, mark, tone, word, McpPicker};
use crate::render::look::{dashed, input_line, keys, marker, menu_top, Look, Role};
use crate::render::{display_width, truncate_to_width, Style};
use kael_backend::infrastructure::mcp_server::{McpHealth, McpServer};

/// The widths of the list's columns: name, providers, transport.
struct Columns {
    name: usize,
    providers: usize,
    transport: usize,
}

/// `claude · codex`: the providers a server is configured under.
fn providers(s: &McpServer) -> String {
    s.presences.iter().map(|p| p.scope.to_string()).collect::<Vec<_>>().join(" · ")
}

impl McpPicker {
    pub(super) fn render_list(&self, width: usize, style: Style) -> Vec<String> {
        let lk = Look::new(style);
        let shown = self.visible();
        let mut out = vec![menu_top("mcp servers", &self.summary(), width, &lk)];
        out.push(String::new());
        out.extend(input_line("›", &truncate_to_width(&clean(&self.list.filter), width.saturating_sub(2)), "filter servers", width, false, &lk));
        if shown.is_empty() {
            out.push(lk.faint(&truncate_to_width("  No server matches.", width)));
        }
        let cols = self.columns(&shown, width);
        let page = self.list.cursor.window(shown.len(), self.page);
        for (pos, &i) in shown.iter().enumerate().skip(page.start).take(page.len()) {
            out.push(Self::list_row(&self.servers[i], pos == self.list.selected(), &cols, width, &lk));
        }
        if shown.len() > self.page {
            out.push(lk.faint(&format!("  {}-{} of {}", page.start + 1, page.end, shown.len())));
        }
        if let Some(&i) = shown.get(self.list.selected()) {
            out.push(dashed(width, &lk));
            out.extend(Self::glance(&self.servers[i], width, &lk));
        }
        if let Some(waiting) = &self.waiting {
            out.push(String::new());
            out.extend(crate::render::wrap_to_width(waiting, width).iter().map(|line| lk.paint(Role::Decide, line)));
        }
        out.push(String::new());
        out.push(keys(&[("↑↓", "move"), ("⏎", "open"), ("esc", "close"), ("/mcp add", "adds a server")], width, &lk));
        out
    }

    /// The menu's right side: `2 connected · 1 needs login`, and `checking servers…` while
    /// answers are awaited.
    fn summary(&self) -> String {
        let count = |want: fn(&McpHealth) -> bool| self.servers.iter().filter(|s| want(s.health())).count();
        let mut parts = Vec::new();
        for (n, what) in [
            (count(|h| *h == McpHealth::Connected), "connected"),
            (count(|h| *h == McpHealth::NeedsLogin), "needs login"),
            (count(|h| *h == McpHealth::NeedsApproval), "need approval"),
            (count(|h| matches!(h, McpHealth::Failed(_))), "failed"),
        ] {
            if n > 0 {
                parts.push(format!("{n} {what}"));
            }
        }
        if self.checking() {
            parts.push("checking servers…".into());
        }
        if parts.is_empty() {
            let n = self.servers.len();
            parts.push(format!("{n} server{}", if n == 1 { "" } else { "s" }));
        }
        parts.join(" · ")
    }

    /// Columns sized to the rows shown; the name gets at most a third of the row.
    fn columns(&self, shown: &[usize], width: usize) -> Columns {
        let widest = |f: &dyn Fn(&McpServer) -> String| shown.iter().map(|&i| display_width(&f(&self.servers[i]))).max().unwrap_or(0);
        Columns {
            name: widest(&|s| clean(&s.name)).clamp(4, (width.saturating_sub(4) / 3).clamp(4, 28)),
            providers: widest(&providers).min(28),
            transport: widest(&|s| s.transport.to_string()),
        }
    }

    /// `▸ ● luna     claude · codex   http   connected`, cut to the width. The selected row
    /// is ink, the rest secondary; a server that needs a login is amber, a failed one rust,
    /// one that is off or unchecked faint.
    fn list_row(s: &McpServer, selected: bool, cols: &Columns, width: usize, lk: &Look) -> String {
        let health = s.health();
        let role = match tone(health, selected) {
            Role::Secondary if selected => Role::Ink,
            r => r,
        };
        let name = cell(&clean(&s.name), cols.name);
        let row = format!(
            "{}{} {}   {}   {}   {}",
            lk.paint(role, marker(selected)),
            lk.paint(role, mark(health)),
            if selected && role == Role::Ink { lk.strong(&name) } else { lk.paint(role, &name) },
            lk.paint(role, &cell(&providers(s), cols.providers)),
            lk.faint(&cell(&s.transport.to_string(), cols.transport)),
            lk.paint(role, word(health)),
        );
        truncate_to_width(&row, width)
    }

    /// The selected server at a glance, under the dashed rule: where it points and how each
    /// provider sees it.
    fn glance(s: &McpServer, width: usize, lk: &Look) -> Vec<String> {
        let name = clean(&s.name);
        let first = format!("{}  {}", lk.ink(&name), lk.secondary(&format!("{} · {}", clean(&s.target), s.transport)));
        let seen: Vec<String> = s.presences.iter().map(|p| format!("{} {}", p.scope, word(&p.health))).collect();
        let second = lk.secondary(&format!("via {}", seen.join(" · ")));
        vec![truncate_to_width(&first, width), truncate_to_width(&second, width)]
    }
}
