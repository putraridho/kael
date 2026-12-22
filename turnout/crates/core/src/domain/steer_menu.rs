//! The menu behind the message box's one button, without its looks: what it lists, the one
//! highlight the pointer and the keyboard share, which submenu shows, and the words on the
//! button. How the next turn is steered (mode, model, effort, helpers) all sits in here.

use super::session::{Effort, Mode, Pick};

/// Something in the menu that can be pointed at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    /// One of the modes, side by side at the top.
    Mode(Mode),
    /// The automatic model.
    AutoModel,
    /// A provider, by its id: opens its models.
    Provider(String),
    /// Opens the efforts.
    Effort,
    Helpers,
    Attach,
}

impl Spot {
    /// The submenu this row opens.
    pub fn opens(&self) -> Option<Sub> {
        match self {
            Spot::Provider(id) => Some(Sub::Models(id.clone())),
            Spot::Effort => Some(Sub::Efforts),
            _ => None,
        }
    }
}

/// A submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sub {
    /// A provider's models, "Any model" first.
    Models(String),
    Efforts,
}

impl Sub {
    /// The row it belongs to.
    pub fn row(&self) -> Spot {
        match self {
            Sub::Models(id) => Spot::Provider(id.clone()),
            Sub::Efforts => Spot::Effort,
        }
    }
}

/// Where the highlight is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum At {
    /// In the menu itself.
    Main(Spot),
    /// On this row of the open submenu.
    Sub(usize),
}

/// A key the open menu takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Enter,
    Esc,
}

/// What a key asks of the window, besides moving the highlight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pressed {
    /// Nothing more: the highlight moved, a submenu opened or shut, or there was nothing to do.
    Done,
    /// Pick what is here.
    Pick(At),
    /// Shut the whole menu.
    Shut,
}

/// What the menu lists while a key is handled.
pub struct Listed<'a> {
    /// The mode that is on.
    pub mode: Mode,
    /// The rows under the modes, top to bottom.
    pub rows: &'a [Spot],
    /// How many rows a submenu has, and which of them is on.
    pub sub: &'a dyn Fn(&Sub) -> (usize, Option<usize>),
}

/// How many rows Page Up and Page Down move in a submenu.
const PAGE: usize = 8;

/// A submenu that opened under a resting pointer stays for this long whatever is clicked: that
/// click was on its way before the submenu showed, and meant to open it.
const OPENED_JUST_NOW_MS: u64 = 400;

/// The open menu.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SteerMenu {
    /// The one lit row, or none.
    pub at: Option<At>,
    /// The submenu that shows. The highlight is then on its row, inside it, or (until the
    /// pointer has rested) on its way to another row.
    pub sub: Option<Sub>,
    /// When the pointer resting on its row opened the submenu; `None` once it was clicked or
    /// opened with a key.
    rested_ms: Option<u64>,
}

impl SteerMenu {
    /// The menu with `spot` highlighted.
    pub fn on(spot: Spot) -> Self {
        Self {
            at: Some(At::Main(spot)),
            ..Self::default()
        }
    }

    /// The menu with `sub` open and its row `at` highlighted.
    pub fn inside(sub: Sub, at: usize) -> Self {
        Self {
            at: Some(At::Sub(at)),
            sub: Some(sub),
            rested_ms: None,
        }
    }

    /// Whether `spot` is highlighted.
    pub fn lit(&self, spot: &Spot) -> bool {
        matches!(&self.at, Some(At::Main(s)) if s == spot)
    }

    /// Whether `spot`'s submenu shows with the highlight inside it: the row stays marked, more
    /// quietly than the highlight.
    pub fn leads_to(&self, spot: &Spot) -> bool {
        matches!(self.at, Some(At::Sub(_))) && self.sub.is_some() && self.sub == spot.opens()
    }

    /// The pointer has rested on `spot`: its submenu takes the place of the one that showed, in
    /// one step, or that one shuts when the row has none.
    pub fn rest(&mut self, spot: Spot, now_ms: u64) {
        let sub = spot.opens();
        if sub != self.sub {
            self.rested_ms = sub.is_some().then_some(now_ms);
            self.sub = sub;
        }
        self.at = Some(At::Main(spot));
    }

    /// The pointer left the menu: nothing is highlighted, but a submenu that shows keeps its
    /// row lit.
    pub fn leave(&mut self) {
        self.at = self.sub.as_ref().map(|s| At::Main(s.row()));
    }

    /// A click on a row that has a submenu: opens it, or shuts it when it already showed.
    pub fn click(&mut self, spot: Spot, now_ms: u64) {
        let sub = spot.opens();
        let shuts = sub == self.sub
            && !self
                .rested_ms
                .is_some_and(|at| now_ms.saturating_sub(at) < OPENED_JUST_NOW_MS);
        self.sub = if shuts { None } else { sub };
        self.rested_ms = None;
        self.at = Some(At::Main(spot));
    }

    /// Shuts the submenu, the highlight back on its row. False when none shows.
    fn back(&mut self) -> bool {
        let Some(sub) = self.sub.take() else {
            return false;
        };
        self.rested_ms = None;
        self.at = Some(At::Main(sub.row()));
        true
    }

    /// Goes into `sub`, to what is on in it, else to its first row.
    fn enter(&mut self, sub: Sub, listed: &Listed) {
        *self = Self::inside(sub.clone(), (listed.sub)(&sub).1.unwrap_or(0));
    }

    /// A key pressed while the menu is open.
    pub fn press(&mut self, key: Key, listed: &Listed) -> Pressed {
        match (&self.at, &self.sub) {
            (Some(At::Sub(at)), Some(sub)) => {
                let last = (listed.sub)(sub).0.saturating_sub(1);
                let to = match key {
                    Key::Up => at.saturating_sub(1),
                    Key::Down => at.saturating_add(1),
                    Key::PageUp => at.saturating_sub(PAGE),
                    Key::PageDown => at.saturating_add(PAGE),
                    Key::Home => 0,
                    Key::End => last,
                    Key::Right => return Pressed::Done,
                    Key::Enter => return Pressed::Pick(At::Sub(*at)),
                    Key::Left | Key::Esc => {
                        self.back();
                        return Pressed::Done;
                    }
                };
                self.at = Some(At::Sub(to.min(last)));
                Pressed::Done
            }
            _ => self.press_main(key, listed),
        }
    }

    /// A key pressed with the highlight in the menu itself, or nowhere.
    fn press_main(&mut self, key: Key, listed: &Listed) -> Pressed {
        let spot = match &self.at {
            Some(At::Main(s)) => Some(s.clone()),
            _ => None,
        };
        // Line 0 is the modes, then each row; a row that went away meanwhile is nowhere.
        let line = match &spot {
            Some(Spot::Mode(_)) => Some(0),
            Some(s) => listed.rows.iter().position(|r| r == s).map(|i| i + 1),
            None => None,
        };
        let last = listed.rows.len();
        let to = match (key, line) {
            (Key::Esc, _) => {
                return if self.back() {
                    Pressed::Done
                } else {
                    Pressed::Shut
                }
            }
            (Key::Home | Key::PageUp, _) | (Key::Down, None) => 0,
            (Key::End | Key::PageDown, _) | (Key::Up, None) => last,
            (Key::Up, Some(l)) => l.saturating_sub(1),
            (Key::Down, Some(l)) => (l + 1).min(last),
            (Key::Left | Key::Right, None) => 0,
            (Key::Left | Key::Right, Some(_)) => {
                let right = key == Key::Right;
                match spot {
                    Some(Spot::Mode(m)) => {
                        self.at = Some(At::Main(Spot::Mode(beside(m, right))));
                    }
                    Some(s) if right => {
                        if let Some(sub) = s.opens() {
                            self.enter(sub, listed);
                        }
                    }
                    _ => {
                        self.back();
                    }
                }
                return Pressed::Done;
            }
            (Key::Enter, None) => return Pressed::Done,
            (Key::Enter, Some(_)) => {
                return match spot.as_ref().and_then(Spot::opens) {
                    Some(sub) => {
                        self.enter(sub, listed);
                        Pressed::Done
                    }
                    None => spot.map_or(Pressed::Done, |s| Pressed::Pick(At::Main(s))),
                }
            }
        };
        if line != Some(to) {
            let spot = match to.checked_sub(1) {
                None => Some(Spot::Mode(listed.mode)),
                Some(i) => listed.rows.get(i).cloned(),
            };
            // Moving on shuts a submenu that showed beside the row left behind.
            *self = Self {
                at: spot.map(At::Main),
                ..Self::default()
            };
        }
        Pressed::Done
    }
}

/// The mode to the left or right of `mode`, or itself at the end.
fn beside(mode: Mode, right: bool) -> Mode {
    let all = Mode::ALL;
    let i = all.iter().position(|m| *m == mode).unwrap_or(0);
    let to = if right { i + 1 } else { i.saturating_sub(1) };
    all.get(to).copied().unwrap_or(mode)
}

/// How long the pointer must still rest on a row before its submenu shows, `on_row_ms` after it
/// came onto the row: a moment without moving, but not much longer in all, so that a slow hand
/// gets it too. A quick sweep over the rows opens nothing.
pub fn rest_left_ms(on_row_ms: u64) -> u64 {
    const STILL_MS: u64 = 90;
    const AT_MOST_MS: u64 = 300;
    STILL_MS.min(AT_MOST_MS.saturating_sub(on_row_ms))
}

/// The words on the button, in the order they show. The model may be shortened, the mode never.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    pub model: String,
    pub mode: &'static str,
    /// The effort, unless it's the model's own.
    pub effort: Option<&'static str>,
}

/// What the automatic model is called, so that it can't be taken for a mode.
pub const AUTO_MODEL: &str = "Auto model";

/// A model's own name: "kimi-k3" of "nanogpt/moonshotai/kimi-k3". What comes before it is where
/// it's from, which a short space does without.
pub fn last_part(model: &str) -> &str {
    model
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(model)
}

/// A model's name on its provider's own row, which says the provider already: "opus-5-5" of
/// "claude-opus-5-5".
pub fn on_row<'a>(provider: &str, model: &'a str) -> &'a str {
    let name = last_part(model);
    name.strip_prefix(provider)
        .and_then(|rest| rest.strip_prefix('-'))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(name)
}

/// A model's name in its provider's list, which needn't say whose list it is.
pub fn in_list<'a>(provider: &str, model: &'a str) -> &'a str {
    model
        .strip_prefix(provider)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|name| !name.is_empty())
        .unwrap_or(model)
}

/// The button's words; `provider` gives a provider's name.
pub fn words(mode: Mode, pick: &Pick, effort: Effort, provider: impl Fn(&str) -> String) -> Words {
    Words {
        model: match pick {
            Pick::Auto => AUTO_MODEL.to_owned(),
            Pick::Provider(p) => provider(p),
            Pick::Model { model, .. } => last_part(model).to_owned(),
        },
        mode: mode.label(),
        effort: (effort != Effort::Default).then(|| effort.label()),
    }
}

/// The whole truth behind the button, for its tooltip.
pub fn tip(
    mode: Mode,
    pick: &Pick,
    effort: Effort,
    helpers: bool,
    provider: impl Fn(&str) -> String,
) -> String {
    let model = match pick {
        Pick::Auto => "picked for each turn".to_owned(),
        Pick::Provider(p) => format!("any from {}", provider(p)),
        Pick::Model { provider: p, model } => format!("{model} from {}", provider(p)),
    };
    format!(
        "Model: {model} \u{b7} Mode: {} \u{b7} Effort: {} \u{b7} Helpers: {}",
        mode.label(),
        effort.label(),
        if helpers { "on" } else { "off" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<Spot> {
        vec![
            Spot::AutoModel,
            Spot::Provider("claude".into()),
            Spot::Provider("codex".into()),
            Spot::Effort,
            Spot::Helpers,
            Spot::Attach,
        ]
    }

    /// Three rows in Claude's submenu with the last on, thirty in Codex's, four efforts.
    fn sub(s: &Sub) -> (usize, Option<usize>) {
        match s {
            Sub::Models(id) if id == "claude" => (3, Some(2)),
            Sub::Models(_) => (30, None),
            Sub::Efforts => (4, Some(1)),
        }
    }

    fn press(menu: &mut SteerMenu, keys: &[Key]) -> Pressed {
        let rows = rows();
        let listed = Listed {
            mode: Mode::Edit,
            rows: &rows,
            sub: &sub,
        };
        let mut last = Pressed::Done;
        for k in keys {
            last = menu.press(*k, &listed);
        }
        last
    }

    fn main(spot: Spot) -> Option<At> {
        Some(At::Main(spot))
    }

    #[test]
    fn up_and_down_reach_every_row_and_stop_at_the_ends() {
        let mut m = SteerMenu::default();
        press(&mut m, &[Key::Down]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Edit)), "the mode that is on");
        for row in rows() {
            press(&mut m, &[Key::Down]);
            assert_eq!(m.at, main(row));
        }
        press(&mut m, &[Key::Down]);
        assert_eq!(
            m.at,
            main(Spot::Attach),
            "no wrap: a held key comes to rest"
        );
        press(&mut m, &[Key::Home]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Edit)));
        press(&mut m, &[Key::Up]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Edit)));
        press(&mut m, &[Key::End]);
        assert_eq!(m.at, main(Spot::Attach));
        let mut fresh = SteerMenu::default();
        press(&mut fresh, &[Key::Up]);
        assert_eq!(fresh.at, main(Spot::Attach));
    }

    #[test]
    fn left_and_right_walk_the_modes() {
        let mut m = SteerMenu::on(Spot::Mode(Mode::Edit));
        press(&mut m, &[Key::Right]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Plan)));
        press(&mut m, &[Key::Right, Key::Right]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Auto)));
        assert_eq!(
            press(&mut m, &[Key::Enter]),
            Pressed::Pick(At::Main(Spot::Mode(Mode::Auto)))
        );
        press(&mut m, &[Key::Left, Key::Left, Key::Left, Key::Left]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Ask)));
    }

    #[test]
    fn right_goes_into_a_submenu_and_left_or_esc_comes_back() {
        for into in [Key::Right, Key::Enter] {
            for out in [Key::Left, Key::Esc] {
                let claude = Spot::Provider("claude".into());
                let mut m = SteerMenu::on(claude.clone());
                assert_eq!(press(&mut m, &[into]), Pressed::Done);
                assert_eq!(m.sub, Some(Sub::Models("claude".into())));
                assert_eq!(m.at, Some(At::Sub(2)), "on what is picked there");
                assert!(m.leads_to(&claude) && !m.lit(&claude));
                assert_eq!(press(&mut m, &[out]), Pressed::Done);
                assert_eq!(m, SteerMenu::on(claude));
            }
        }
    }

    #[test]
    fn esc_shuts_the_submenu_then_the_menu() {
        let mut m = SteerMenu::inside(Sub::Efforts, 0);
        assert_eq!(press(&mut m, &[Key::Esc]), Pressed::Done);
        assert_eq!(press(&mut m, &[Key::Esc]), Pressed::Shut);
        // A submenu the pointer opened shuts first too, the highlight still on its row.
        let mut m = SteerMenu::default();
        m.rest(Spot::Effort, 0);
        assert_eq!(press(&mut m, &[Key::Esc]), Pressed::Done);
        assert_eq!(m.sub, None);
        assert_eq!(press(&mut m, &[Key::Esc]), Pressed::Shut);
    }

    #[test]
    fn a_long_submenu_pages_and_stops_at_its_ends() {
        let mut m = SteerMenu::inside(Sub::Models("codex".into()), 0);
        press(&mut m, &[Key::PageDown]);
        assert_eq!(m.at, Some(At::Sub(8)));
        press(&mut m, &[Key::End, Key::Down, Key::PageDown]);
        assert_eq!(m.at, Some(At::Sub(29)));
        press(&mut m, &[Key::Home, Key::Up]);
        assert_eq!(m.at, Some(At::Sub(0)));
        assert_eq!(press(&mut m, &[Key::Enter]), Pressed::Pick(At::Sub(0)));
    }

    #[test]
    fn enter_with_nothing_highlighted_picks_nothing() {
        let mut m = SteerMenu::default();
        assert_eq!(press(&mut m, &[Key::Enter]), Pressed::Done);
        assert_eq!(m, SteerMenu::default());
        // Nor does it on a provider that went away while the menu was open.
        let mut gone = SteerMenu::on(Spot::Provider("grok".into()));
        press(&mut gone, &[Key::Enter]);
        assert_eq!(press(&mut gone, &[Key::Enter]), Pressed::Done);
        press(&mut gone, &[Key::Down]);
        assert_eq!(gone.at, main(Spot::Mode(Mode::Edit)));
    }

    #[test]
    fn moving_past_a_row_shuts_its_submenu() {
        let mut m = SteerMenu::default();
        m.rest(Spot::Provider("claude".into()), 0);
        press(&mut m, &[Key::Down]);
        assert_eq!(m, SteerMenu::on(Spot::Provider("codex".into())));
    }

    #[test]
    fn a_resting_pointer_swaps_submenus_and_a_plain_row_shuts_them() {
        let mut m = SteerMenu::default();
        m.rest(Spot::Provider("claude".into()), 0);
        m.rest(Spot::Provider("codex".into()), 200);
        assert_eq!(m.sub, Some(Sub::Models("codex".into())));
        m.leave();
        assert!(m.lit(&Spot::Provider("codex".into())), "its row stays lit");
        m.rest(Spot::Helpers, 400);
        assert_eq!(m.sub, None);
        m.leave();
        assert_eq!(m.at, None);
    }

    #[test]
    fn a_second_click_on_a_row_shuts_its_submenu() {
        let effort = Spot::Effort;
        let mut m = SteerMenu::default();
        m.click(effort.clone(), 0);
        assert_eq!(m.sub, Some(Sub::Efforts));
        m.click(effort.clone(), 100);
        assert_eq!(m.sub, None);
        // The pointer came to rest and the submenu opened just before the click landed.
        m.rest(effort.clone(), 1000);
        m.click(effort.clone(), 1100);
        assert_eq!(m.sub, Some(Sub::Efforts));
        m.click(effort.clone(), 1200);
        assert_eq!(m.sub, None);
        // It had been showing for a while: the click shuts it.
        m.rest(effort.clone(), 2000);
        m.click(effort, 3000);
        assert_eq!(m.sub, None);
    }

    #[test]
    fn a_submenu_waits_for_the_pointer_to_rest_but_not_for_long() {
        assert_eq!(rest_left_ms(0), 90);
        assert_eq!(rest_left_ms(250), 50);
        assert_eq!(rest_left_ms(400), 0);
    }

    fn name(id: &str) -> String {
        id.to_uppercase()
    }

    #[test]
    fn the_button_names_the_model_and_the_mode() {
        let auto = words(Mode::Ask, &Pick::Auto, Effort::Default, name);
        assert_eq!(auto.model, "Auto model");
        assert_eq!((auto.mode, auto.effort), ("Ask", None));
        let full = words(
            Mode::Auto,
            &Pick::Model {
                provider: "codex".into(),
                model: "gpt-5-codex".into(),
            },
            Effort::High,
            name,
        );
        assert_eq!(full.model, "gpt-5-codex");
        assert_eq!((full.mode, full.effort), ("Full auto", Some("High")));
        let any = words(
            Mode::Plan,
            &Pick::Provider("claude".into()),
            Effort::Low,
            name,
        );
        assert_eq!(any.model, "CLAUDE");
        // No mode can be taken for the automatic model.
        assert!(Mode::ALL.iter().all(|m| m.label() != AUTO_MODEL));
    }

    #[test]
    fn a_model_is_named_as_short_as_its_place_allows() {
        assert_eq!(last_part("nanogpt/moonshotai/kimi-k3"), "kimi-k3");
        assert_eq!(last_part("claude-opus-5"), "claude-opus-5");
        assert_eq!(last_part("odd/"), "odd/");
        assert_eq!(on_row("claude", "claude-opus-5-5"), "opus-5-5");
        assert_eq!(on_row("codex", "gpt-5-codex"), "gpt-5-codex");
        assert_eq!(on_row("nanogpt", "nanogpt/z-ai/glm-5"), "glm-5");
        assert_eq!(in_list("nanogpt", "nanogpt/z-ai/glm-5"), "z-ai/glm-5");
        assert_eq!(in_list("nanogpt", "nanogpt-1"), "nanogpt-1");
        assert_eq!(in_list("codex", "gpt-5-codex"), "gpt-5-codex");
    }

    #[test]
    fn the_tooltip_tells_all_of_it() {
        assert_eq!(
            tip(Mode::Ask, &Pick::Auto, Effort::Default, true, name),
            "Model: picked for each turn \u{b7} Mode: Ask \u{b7} Effort: Default \u{b7} Helpers: on"
        );
        let one = Pick::Model {
            provider: "codex".into(),
            model: "gpt-5-codex".into(),
        };
        assert_eq!(
            tip(Mode::Auto, &one, Effort::High, false, name),
            "Model: gpt-5-codex from CODEX \u{b7} Mode: Full auto \u{b7} Effort: High \u{b7} Helpers: off"
        );
    }
}
