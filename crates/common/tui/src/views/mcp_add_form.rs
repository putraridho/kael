//! `/mcp add` on the full screen: a form for a new MCP server, saved to the project's
//! `.mcp.json`.
//!
//! ```text
//! ━━ ADD AN MCP SERVER ──────────────────────── /mcp add
//! › npx -y @linear/mcp-server
//! ──────────────────────────────────────────────────────
//! Paste a URL, or a command with its arguments.
//! ✓ found linear   runs locally (npx)
//!
//! NAME
//! › linear
//! ──────────────────────────────────────────────────────
//! ENV
//! › KEY=value, space apart (optional)
//! ──────────────────────────────────────────────────────
//! saved to .mcp.json in this project, shared in git (or, with keys, Claude's local config)
//! [⏎] Add   [tab] next field   [esc] cancel
//! ```
//!
//! Tab and Shift-Tab move between the fields (the focused one has an ink underline), Enter
//! adds the server, Esc cancels. The name fills itself in from what was pasted until typed.

use crossterm::event::{KeyCode, KeyEvent};
use kael_backend::infrastructure::mcp_project_file::{parse_env, valid_name, McpSpec};

use crate::input::editor::Editor;
use crate::render::display_width;
use crate::render::look::{self, Look};
use crate::render::truncate_to_width;
use crate::views::interactive::{field_key, is_cancel, Drawn, Interactive, Step};

/// The server to add, as the form gives it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAdd {
    pub name: String,
    pub spec: McpSpec,
}

/// The fields, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Target,
    Name,
    Env,
}

/// The widest the form is drawn.
const FORM_MAX: usize = 72;

pub struct McpAddForm {
    target: Editor,
    name: Editor,
    env: Editor,
    /// The name was typed: it no longer follows what was pasted.
    name_typed: bool,
    field: Field,
    /// Servers already configured: a new one may not take their names.
    taken: Vec<String>,
    problem: Option<String>,
}

impl McpAddForm {
    pub fn new(taken: Vec<String>) -> Self {
        Self { target: Editor::default(), name: Editor::default(), env: Editor::default(), name_typed: false, field: Field::Target, taken, problem: None }
    }

    fn spec(&self) -> Option<McpSpec> {
        McpSpec::parse(self.target.text(), parse_env(self.env.text()).unwrap_or_default())
    }

    /// The name: typed, or made from what was pasted.
    fn name(&self) -> String {
        if self.name_typed {
            self.name.text().trim().to_string()
        } else {
            self.spec().map(|s| s.suggested_name()).unwrap_or_default()
        }
    }

    /// The fields shown: an HTTP server has no environment.
    fn fields(&self) -> Vec<Field> {
        match self.spec() {
            Some(McpSpec::Http { .. }) => vec![Field::Target, Field::Name],
            _ => vec![Field::Target, Field::Name, Field::Env],
        }
    }

    fn step_field(&mut self, forward: bool) {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == self.field).unwrap_or(0);
        let n = fields.len();
        self.field = fields[if forward { (at + 1) % n } else { (at + n - 1) % n }];
        if self.field == Field::Name && !self.name_typed {
            self.name.set(&self.name());
        }
    }

    fn editor(&mut self) -> &mut Editor {
        match self.field {
            Field::Target => &mut self.target,
            Field::Name => &mut self.name,
            Field::Env => &mut self.env,
        }
    }

    /// Enter: the server, or why it cannot be added yet.
    fn save(&mut self) -> Result<McpAdd, String> {
        let env = parse_env(self.env.text()).map_err(|e| format!("env: {e}"))?;
        let spec = McpSpec::parse(self.target.text(), env).ok_or("paste a URL or a command first")?;
        let name = self.name();
        if !valid_name(&name) {
            return Err(format!("name: `{name}` is not usable (letters, digits, - and _)"));
        }
        if self.taken.contains(&name) {
            return Err(format!("name: {name} is already configured"));
        }
        Ok(McpAdd { name, spec })
    }

    /// A field: its label (faint capitals, none for the first), the `›` line and its underline.
    fn field_rows(&self, field: Field, width: usize, lk: &Look, rows: &mut Vec<String>, cursor: &mut Option<(usize, usize)>) {
        let (label, editor, placeholder) = match field {
            Field::Target => ("", &self.target, "paste a URL or a command"),
            Field::Name => ("name", &self.name, "made from what you pasted"),
            Field::Env => ("env", &self.env, "KEY=value, space apart (optional)"),
        };
        if !label.is_empty() {
            rows.push(lk.faint(&look::caps(label)));
        }
        let focused = self.field == field;
        let shown = if field == Field::Name && !self.name_typed && !focused { self.name() } else { editor.text().to_string() };
        let text = crate::render::clean(&shown).to_string();
        if focused {
            let before = display_width(&crate::render::clean(&editor.text()[..editor.cursor()]));
            *cursor = Some((rows.len(), (2 + before).min(width.saturating_sub(1))));
        }
        rows.extend(look::input_line("›", &text, placeholder, width, focused, lk));
    }
}

impl Interactive for McpAddForm {
    type Out = Option<McpAdd>;

    fn key(&mut self, k: &KeyEvent) -> Step<Self::Out> {
        match k.code {
            _ if is_cancel(k) => return Step::Done(None),
            KeyCode::Enter => match self.save() {
                Ok(add) => return Step::Done(Some(add)),
                Err(e) => self.problem = Some(e),
            },
            KeyCode::Tab | KeyCode::Down => self.step_field(true),
            KeyCode::BackTab | KeyCode::Up => self.step_field(false),
            _ => {
                if field_key(self.editor(), k) {
                    self.problem = None;
                    if self.field == Field::Name {
                        self.name_typed = true;
                    }
                }
            }
        }
        Step::Stay
    }

    fn paste(&mut self, text: &str) {
        let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.editor().insert_str(&one_line);
        if self.field == Field::Name {
            self.name_typed = true;
        }
    }

    fn draw(&self, width: usize, _height: usize, lk: &Look) -> Drawn {
        let width = width.min(FORM_MAX);
        let fit = |s: String| truncate_to_width(&s, width);
        let mut rows = vec![look::menu_top("add an mcp server", "/mcp add", width, lk)];
        let mut cursor = None;
        self.field_rows(Field::Target, width, lk, &mut rows, &mut cursor);
        rows.push(fit(lk.secondary("Paste a URL, or a command with its arguments.")));
        if let Some(spec) = self.spec() {
            rows.push(fit(format!("{} {}   {}", lk.added("✓ found"), lk.ink(&self.name()), lk.secondary(&spec.about()))));
        }
        for field in self.fields().into_iter().skip(1) {
            rows.push(String::new());
            self.field_rows(field, width, lk, &mut rows, &mut cursor);
        }
        if let Some(p) = &self.problem {
            rows.push(fit(lk.alert(&format!("✗ {p}"))));
        }
        let keyed = matches!(self.spec(), Some(McpSpec::Stdio { env, .. }) if !env.is_empty());
        rows.push(fit(lk.faint(if keyed {
            "has keys: saved to Claude's local config for this folder, not in git"
        } else {
            "saved to .mcp.json in this project, shared in git"
        })));
        rows.push(String::new());
        rows.push(look::keys(&[("⏎", "Add"), ("tab", "next field"), ("esc", "cancel")], width, lk));
        Drawn { rows, cursor }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Style;
    use crate::views::interactive::{plain, press_all};
    use crossterm::event::KeyModifiers;

    fn lk() -> Look {
        Look::with(Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK)
    }

    fn type_in(f: &mut McpAddForm, text: &str) {
        for c in text.chars() {
            f.key(&plain(KeyCode::Char(c)));
        }
    }

    #[test]
    fn the_form_recognises_a_command_and_names_it() {
        let mut f = McpAddForm::new(vec![]);
        type_in(&mut f, "npx -y @linear/mcp-server");
        let d = f.draw(60, 30, &lk());
        assert_eq!(
            d.rows,
            [
                "━━ ADD AN MCP SERVER ────────────────────────────── /mcp add",
                "› npx -y @linear/mcp-server",
                "────────────────────────────────────────────────────────────",
                "Paste a URL, or a command with its arguments.",
                "✓ found linear   runs locally (npx)",
                "",
                "NAME",
                "› linear",
                "────────────────────────────────────────────────────────────",
                "",
                "ENV",
                "› KEY=value, space apart (optional)",
                "────────────────────────────────────────────────────────────",
                "saved to .mcp.json in this project, shared in git",
                "",
                "[⏎] Add   [tab] next field   [esc] cancel",
            ]
        );
        assert_eq!(d.cursor, Some((1, 27)), "after what was typed");
    }

    #[test]
    fn tab_moves_between_fields_and_enter_adds() {
        let mut f = McpAddForm::new(vec![]);
        type_in(&mut f, "npx srv");
        f.key(&plain(KeyCode::Tab));
        f.key(&plain(KeyCode::Tab));
        type_in(&mut f, "TOKEN=abc");
        f.key(&KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
        for _ in 0..3 {
            f.key(&plain(KeyCode::Backspace));
        }
        type_in(&mut f, "mine");
        let got = press_all(&mut f, &[plain(KeyCode::Enter)]);
        assert_eq!(got, Some(Some(McpAdd { name: "mine".into(), spec: McpSpec::Stdio { command: "npx".into(), args: vec!["srv".into()], env: vec![("TOKEN".into(), "abc".into())] } })));
    }

    #[test]
    fn a_url_has_no_env_and_problems_keep_the_form_open() {
        let mut f = McpAddForm::new(vec!["lunagraph".into()]);
        assert_eq!(f.key(&plain(KeyCode::Enter)), Step::Stay);
        assert!(f.draw(60, 30, &lk()).rows.iter().any(|r| r.contains("paste a URL or a command first")));
        f.paste("https://mcp.lunagraph.app/sse\n");
        let rows = f.draw(60, 30, &lk()).rows;
        assert!(!rows.iter().any(|r| r == "ENV") && rows.iter().any(|r| r.contains("over http")), "{rows:#?}");
        assert_eq!(f.key(&plain(KeyCode::Enter)), Step::Stay, "the name is taken");
        assert!(f.draw(60, 30, &lk()).rows.iter().any(|r| r.contains("already configured")));
        assert_eq!(f.key(&plain(KeyCode::Esc)), Step::Done(None));
    }
}
