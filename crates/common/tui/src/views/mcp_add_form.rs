//! `/mcp add` on the full screen: a form for a new MCP server, saved to the project's
//! `.mcp.json`.
//!
//! ```text
//! ━━ ADD AN MCP SERVER ──────────────────────── /mcp add
//! › npx -y @linear/mcp-server
//! ──────────────────────────────────────────────────────
//! Paste a URL, a command, or the JSON from a README.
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
//! adds the server, Esc cancels. The name fills itself in from what was pasted until typed. A
//! README's JSON or `mcp add` line is read into the fields, to look over before it is added.

use crossterm::event::{KeyCode, KeyEvent};
use kael_backend::infrastructure::mcp_new_server::{self, Named, NewServer};
use kael_backend::infrastructure::mcp_project_file::{parse_env, valid_name, write_env, McpSpec};

use crate::input::editor::Editor;
use crate::render::display_width;
use crate::render::look::{self, Look};
use crate::render::truncate_to_width;
use crate::views::interactive::{field_key, is_cancel, Drawn, Interactive, Step};

/// The server to add, as the form gives it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAdd {
    pub name: String,
    pub server: NewServer,
}

/// The fields, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Target,
    Name,
    /// Environment values, or a URL's headers.
    Values,
}

/// The widest the form is drawn.
const FORM_MAX: usize = 72;

pub struct McpAddForm {
    target: Editor,
    name: Editor,
    values: Editor,
    /// The first field as a paste filled it in, and the whole server it held: what the fields do
    /// not show of it stays with it until that field is emptied.
    pasted: Option<(String, NewServer)>,
    /// The name was typed: it no longer follows what was pasted.
    name_typed: bool,
    field: Field,
    /// Servers already configured: a new one may not take their names.
    taken: Vec<String>,
    problem: Option<String>,
}

impl McpAddForm {
    pub fn new(taken: Vec<String>) -> Self {
        Self {
            target: Editor::default(),
            name: Editor::default(),
            values: Editor::default(),
            pasted: None,
            name_typed: false,
            field: Field::Target,
            taken,
            problem: None,
        }
    }

    fn is_url(&self) -> bool {
        let text = self.target.text().trim_start();
        text.starts_with("http://") || text.starts_with("https://")
    }

    /// The server the fields describe, or what is wrong with them.
    fn server(&self) -> Result<NewServer, String> {
        let text = self.target.text();
        let values = if self.is_url() { headers(self.values.text())? } else { parse_env(self.values.text()).map_err(|e| format!("env: {e}"))? };
        let server = mcp_new_server::typed(text, values)?;
        Ok(match &self.pasted {
            Some((_, pasted)) => NewServer { sse: self.is_url() && pasted.sse, all_projects: pasted.all_projects, ..server },
            None => server,
        })
    }

    /// The server a paste held, while its address or command stands as it was filled in.
    fn pasted_now(&self) -> Option<&NewServer> {
        self.pasted.as_ref().filter(|(target, _)| target == self.target.text()).map(|(_, server)| server)
    }

    /// What the target alone describes, while the other fields are still being typed.
    fn found(&self) -> Option<NewServer> {
        mcp_new_server::typed(self.target.text(), Vec::new()).ok()
    }

    /// Fill the fields in from a README's JSON or `mcp add` line. Whether `text` was one.
    fn read_in(&mut self, text: &str) -> bool {
        let one = match mcp_new_server::read(text) {
            None => return false,
            Some(Err(why)) => Err(why),
            Some(Ok(mut found)) if found.len() == 1 => Ok(found.remove(0)),
            Some(Ok(found)) => {
                let names: Vec<String> = found.iter().filter_map(|n| n.name.clone()).collect();
                Err(format!("this has {} servers ({}): paste one, or close this and paste them after /mcp add", found.len(), names.join(", ")))
            }
        };
        match one {
            Ok(Named { name, server }) => self.fill(name, &server),
            Err(why) => {
                self.clear();
                self.problem = Some(why);
            }
        }
        true
    }

    /// Nothing of what stood here belongs to what was pasted now.
    fn clear(&mut self) {
        *self = Self::new(std::mem::take(&mut self.taken));
    }

    fn fill(&mut self, name: Option<String>, server: &NewServer) {
        let target = server.target();
        let values = match &server.spec {
            McpSpec::Http { .. } => server.headers.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("  "),
            McpSpec::Stdio { env, .. } => write_env(env),
        };
        self.target.set(&target);
        self.values.set(&values);
        self.name_typed = name.is_some();
        self.name.set(&name.unwrap_or_default());
        self.pasted = Some((target, server.clone()));
        self.field = Field::Target;
        self.problem = None;
    }

    /// The name: typed, or made from what was pasted.
    fn name(&self) -> String {
        if self.name_typed {
            self.name.text().trim().to_string()
        } else {
            self.found().map(|s| s.spec.suggested_name()).unwrap_or_default()
        }
    }

    fn fields() -> [Field; 3] {
        [Field::Target, Field::Name, Field::Values]
    }

    fn step_field(&mut self, forward: bool) {
        let fields = Self::fields();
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
            Field::Values => &mut self.values,
        }
    }

    /// Enter: the server, or why it cannot be added yet.
    fn save(&self) -> Result<McpAdd, String> {
        let server = self.server()?;
        let name = self.name();
        if !valid_name(&name) {
            return Err(format!("name: `{name}` is not usable (letters, digits, - and _)"));
        }
        if self.taken.contains(&name) {
            return Err(format!("name: {name} is already configured"));
        }
        if let Some(example) = server.example() {
            return Err(format!("{example} is only an example, or needs a shell: put the value itself in"));
        }
        Ok(McpAdd { name, server })
    }

    /// A field: its label (faint capitals, none for the first), the `›` line and its underline.
    fn field_rows(&self, field: Field, width: usize, lk: &Look, rows: &mut Vec<String>, cursor: &mut Option<(usize, usize)>) {
        let (label, editor, placeholder) = match field {
            Field::Target => ("", &self.target, "paste a URL, a command, or JSON from a README"),
            Field::Name => ("name", &self.name, "made from what you pasted"),
            Field::Values if self.is_url() => ("headers", &self.values, "Authorization: Bearer … (optional)"),
            Field::Values => ("env", &self.values, "KEY=value, space apart (optional)"),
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
            KeyCode::Enter => {
                let typed = self.target.text().to_string();
                if typed.is_empty() && self.problem.is_some() {
                    return Step::Stay;
                }
                if !self.read_in(&typed) {
                    match self.save() {
                        Ok(add) => return Step::Done(Some(add)),
                        Err(e) => self.problem = Some(e),
                    }
                }
            }
            KeyCode::Tab | KeyCode::Down => self.step_field(true),
            KeyCode::BackTab | KeyCode::Up => self.step_field(false),
            _ => {
                if field_key(self.editor(), k) {
                    self.problem = None;
                    if self.field == Field::Name {
                        self.name_typed = true;
                    }
                    if self.target.text().trim().is_empty() {
                        self.pasted = None;
                    }
                }
            }
        }
        Step::Stay
    }

    fn paste(&mut self, text: &str) {
        let a_server = self.field == Field::Target || matches!(mcp_new_server::read(text), Some(Ok(_)));
        if a_server && self.read_in(text) {
            return;
        }
        if self.field == Field::Target && self.pasted_now().is_some() {
            self.clear();
        }
        let text = &if self.field == Field::Values && text.trim().contains('\n') { settings_of(text) } else { text.to_string() };
        let one_line = text.replace("\\\n", " ").split_whitespace().collect::<Vec<_>>().join(" ");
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
        rows.push(fit(lk.secondary("Paste a URL, a command, or the JSON from a README.")));
        if let Some(found) = self.found() {
            let how = if self.pasted_now().is_some() { "✓ read what you pasted:" } else { "✓ found" };
            rows.push(fit(format!("{} {}   {}", lk.added(how), lk.ink(&self.name()), lk.secondary(&found.spec.about()))));
        }
        for field in Self::fields().into_iter().skip(1) {
            rows.push(String::new());
            self.field_rows(field, width, lk, &mut rows, &mut cursor);
        }
        if let Some(p) = &self.problem {
            rows.extend(crate::render::wrap_to_width(&format!("✗ {}", crate::render::clean(p)), width).iter().map(|line| lk.alert(line)));
        }
        let everywhere = self.pasted.as_ref().is_some_and(|(_, server)| server.all_projects);
        let keyed = self.server().map_or(!self.values.text().trim().is_empty(), |server| server.private());
        rows.push(fit(lk.faint(if everywhere {
            "saved to Claude's own config for all your projects, not in git"
        } else if keyed {
            "has keys: saved to Claude's local config for this project, not in git"
        } else {
            "saved to .mcp.json in this project, shared in git"
        })));
        rows.push(String::new());
        rows.push(look::keys(&[("⏎", "Add"), ("tab", "next field"), ("esc", "cancel")], width, lk));
        Drawn { rows, cursor }
    }
}

/// The settings of a pasted `.env` file, without its comments.
fn settings_of(text: &str) -> String {
    text.lines().filter(|line| !line.trim_start().starts_with('#')).map(|line| line.trim_start().strip_prefix("export ").unwrap_or(line)).collect::<Vec<_>>().join("\n")
}

/// The headers in `Name: value` text, several after each other: a word that ends in `:` starts
/// the next one.
fn headers(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut found: Vec<(String, String)> = Vec::new();
    for word in text.split_whitespace() {
        match (word.strip_suffix(':'), found.last_mut()) {
            (Some(name), _) if !name.is_empty() => found.push((name.to_string(), String::new())),
            (_, Some((_, value))) => *value = format!("{value} {word}").trim_start().to_string(),
            _ => match word.split_once(':') {
                Some((name, value)) if !name.is_empty() => found.push((name.to_string(), value.to_string())),
                _ => return Err(format!("headers: `{word}` is not Name: value")),
            },
        }
    }
    Ok(found)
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
                "Paste a URL, a command, or the JSON from a README.",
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
        assert_eq!(got, Some(Some(McpAdd { name: "mine".into(), server: McpSpec::Stdio { command: "npx".into(), args: vec!["srv".into()], env: vec![("TOKEN".into(), "abc".into())] }.into() })));
    }

    #[test]
    fn a_url_has_headers_and_problems_keep_the_form_open() {
        let mut f = McpAddForm::new(vec!["lunagraph".into()]);
        assert_eq!(f.key(&plain(KeyCode::Enter)), Step::Stay);
        assert!(f.draw(60, 30, &lk()).rows.iter().any(|r| r.contains("paste a URL or a command first")));
        f.paste("https://mcp.lunagraph.app/sse\n");
        let rows = f.draw(60, 30, &lk()).rows;
        assert!(rows.iter().any(|r| r == "HEADERS") && !rows.iter().any(|r| r == "ENV") && rows.iter().any(|r| r.contains("over http")), "{rows:#?}");
        assert_eq!(f.key(&plain(KeyCode::Enter)), Step::Stay, "the name is taken");
        assert!(f.draw(60, 30, &lk()).rows.iter().any(|r| r.contains("already configured")));
        assert_eq!(f.key(&plain(KeyCode::Esc)), Step::Done(None));
    }

    const README: &str = "{\n  \"mcpServers\": {\n    \"linear\": {\n      \"command\": \"npx\",\n      \"args\": [\"-y\", \"@linear/mcp-server\"],\n      \"env\": {\"LINEAR_API_KEY\": \"lin_abc\"}\n    }\n  }\n}\n";

    #[test]
    fn a_readme_s_json_fills_the_fields_in() {
        let mut f = McpAddForm::new(vec![]);
        f.paste(README);
        let rows = f.draw(72, 30, &lk()).rows;
        for row in ["› npx -y @linear/mcp-server", "✓ read what you pasted: linear   runs locally (npx)", "› LINEAR_API_KEY=lin_abc", "has keys: saved to Claude's local config for this project, not in git"] {
            assert!(rows.iter().any(|r| r == row), "{row}: {rows:#?}");
        }
        let env = vec![("LINEAR_API_KEY".to_string(), "lin_abc".to_string())];
        let server = McpSpec::Stdio { command: "npx".into(), args: vec!["-y".into(), "@linear/mcp-server".into()], env }.into();
        assert_eq!(press_all(&mut f, &[plain(KeyCode::Enter)]), Some(Some(McpAdd { name: "linear".into(), server })));
    }

    #[test]
    fn typed_json_is_read_first_and_added_after_a_look() {
        let mut f = McpAddForm::new(vec![]);
        type_in(&mut f, r#"{"api": {"url": "https://x.example/mcp", "headers": {"Authorization": "Bearer YOUR_KEY", "X-Team": "a"}}}"#);
        assert!(!f.draw(72, 30, &lk()).rows.iter().any(|r| r.contains("✓")), "a brace is no command");
        assert_eq!(f.key(&plain(KeyCode::Enter)), Step::Stay);
        assert!(f.draw(72, 30, &lk()).rows.iter().any(|r| r == "› Authorization: Bearer YOUR_KEY  X-Team: a"), "{:#?}", f.draw(72, 30, &lk()).rows);
        assert_eq!(f.key(&plain(KeyCode::Enter)), Step::Stay, "the example value is not a key");
        assert!(f.draw(72, 30, &lk()).rows.iter().any(|r| r.contains("Authorization=Bearer YOUR_KEY is only an example")));
        f.values.set("Authorization: Bearer abc X-Team: a");
        let Some(Some(add)) = press_all(&mut f, &[plain(KeyCode::Enter)]) else { panic!("not added") };
        assert_eq!(add.server.headers, [("Authorization".to_string(), "Bearer abc".to_string()), ("X-Team".to_string(), "a".to_string())]);
    }

    #[test]
    fn what_cannot_be_read_stays_out_of_the_form() {
        let mut f = McpAddForm::new(vec![]);
        f.paste(README);
        for (text, why) in [("{\"mcpServers\": {", "paste all of it"), ("{\"a\": {\"command\": \"x\"}, \"b\": {\"command\": \"y\"}}", "2 servers (a, b)"), ("claude mcp list", "adds no server"), ("claude mcp add a -- x\nclaude mcp add b -- y", "2 servers (a, b)")] {
            f.paste(text);
            let rows = f.draw(100, 30, &lk()).rows;
            assert!(rows.join(" ").contains(why) && !rows.iter().any(|r| r.contains("✓")), "{rows:#?}");
        }
        f.paste("claude mcp add --scope user every -- npx srv");
        assert!(f.draw(72, 30, &lk()).rows.iter().any(|r| r.contains("for all your projects")));
        f.paste("claude mcp add --scope user every -- npx srv --api-key YOUR_KEY");
        for _ in 0.."YOUR_KEY".len() {
            f.key(&plain(KeyCode::Backspace));
        }
        type_in(&mut f, "abc");
        let Ok(McpAdd { server, .. }) = f.save() else { panic!("the example is filled in") };
        assert!(server.all_projects && server.target() == "npx srv --api-key abc", "{server:?}");
        f.field = Field::Values;
        f.paste("# mine\nexport A_KEY=1\nB=2");
        assert_eq!((f.target.text(), f.values.text()), ("npx srv --api-key abc", "A_KEY=1 B=2"), "lines of a .env file");
        f.paste("#x");
        assert_eq!(f.values.text(), "A_KEY=1 B=2#x", "a value may start with #");
        f.paste(r#"{"gh": {"url": "https://x.example/mcp", "headers": {"Authorization": "Bearer ${GITHUB_PAT}"}}}"#);
        assert!(f.draw(72, 30, &lk()).rows.iter().any(|r| r.starts_with("saved to .mcp.json")), "a variable's name is no key");
        f.field = Field::Target;
        f.target.set("");
        f.key(&plain(KeyCode::Backspace));
        f.paste("npx srv --api-key abc");
        assert_eq!(f.target.text(), "npx srv --api-key abc", "a new paste replaces the last one");
        assert!(f.draw(72, 30, &lk()).rows.iter().any(|r| r.starts_with("has keys:")));
    }
}
