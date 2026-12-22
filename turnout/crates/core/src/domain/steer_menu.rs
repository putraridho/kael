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
    /// Pick what is here; a row of a submenu is one of [`SteerMenu::keys_in`].
    Pick(At),
    /// Shut the whole menu.
    Shut,
}

/// How many rows Page Up and Page Down move in a submenu.
const PAGE: usize = 8;

/// What the pointer makes appear or go (a submenu, the line on a mode) changes at most this
/// often, however it moves and clicks: no more than three changes a second, so nothing can
/// flash.
const CHANGES_EVERY_MS: u64 = 350;

/// Submenus open and shut at most this often in any second, whatever is pressed: that is two
/// flashes, and three are allowed. The first presses answer at once; one too many waits.
const CHANGES_A_SECOND: usize = 4;

/// How long the pointer is on a row without a submenu before the one that shows shuts.
const SHUTS_MS: u64 = 300;

/// The open menu.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SteerMenu {
    /// The rows under the modes, top to bottom. They stay as they were when the menu opened, so
    /// none moves under the pointer.
    pub rows: Vec<Spot>,
    /// The one highlight, or none.
    pub at: Option<At>,
    /// The submenu that shows. Its row stays marked while the highlight is elsewhere.
    pub sub: Option<Sub>,
    /// The mode the line under the modes is about; `None`: the one that is on.
    pub told: Option<Mode>,
    /// When `sub` last changed, or the pointer changed `told`: the last few times, latest last.
    changes: Vec<u64>,
    /// The submenu a key asked for too soon (or none), and the row in it to highlight. The keys
    /// after it are in there already.
    next: Option<(Option<Sub>, Option<usize>)>,
}

impl SteerMenu {
    /// The menu, listing `rows`, with nothing highlighted.
    pub fn new(rows: Vec<Spot>) -> Self {
        Self {
            rows,
            ..Self::default()
        }
    }

    /// With `spot` highlighted.
    pub fn on(self, spot: Spot) -> Self {
        Self {
            at: Some(At::Main(spot)),
            ..self
        }
    }

    /// With `sub` open and its row `at` highlighted.
    pub fn inside(self, sub: Sub, at: usize) -> Self {
        Self {
            at: Some(At::Sub(at)),
            sub: Some(sub),
            ..self
        }
    }

    /// Whether `spot` is highlighted.
    pub fn lit(&self, spot: &Spot) -> bool {
        matches!(&self.at, Some(At::Main(s)) if s == spot)
    }

    /// Whether `spot`'s submenu shows.
    pub fn leads_to(&self, spot: &Spot) -> bool {
        self.sub.is_some() && self.sub == spot.opens()
    }

    /// What shows once the pointer has rested on `spot` (outside the menu: `None`, which leaves
    /// a submenu open).
    fn after_rest(&self, spot: Option<&Spot>) -> (Option<Sub>, Option<Mode>) {
        match spot {
            Some(Spot::Mode(mode)) => (None, Some(*mode)),
            Some(spot) => (spot.opens(), None),
            None => (self.sub.clone(), None),
        }
    }

    /// How long until the pointer may change what shows again.
    fn settles_in(&self, now_ms: u64) -> u64 {
        let since = self.changes.last().map(|at| now_ms.saturating_sub(*at));
        let last = since.map_or(0, |since| CHANGES_EVERY_MS.saturating_sub(since));
        last.max(self.key_waits(now_ms))
    }

    /// How long until a key may.
    fn key_waits(&self, now_ms: u64) -> u64 {
        let nth = self.changes.len().checked_sub(CHANGES_A_SECOND);
        nth.and_then(|i| self.changes.get(i))
            .map_or(0, |at| 1000_u64.saturating_sub(now_ms.saturating_sub(*at)))
    }

    /// What shows changed just now.
    fn changed(&mut self, now_ms: u64) {
        self.next = None;
        self.changes.push(now_ms);
        let old = self.changes.len().saturating_sub(CHANGES_A_SECOND);
        self.changes.drain(..old);
    }

    /// The submenu the keys are in: the one that shows, or the one a key asked for too soon.
    pub fn keys_in(&self) -> Option<&Sub> {
        let next = self.next.as_ref().map(|(sub, _)| sub);
        next.unwrap_or(&self.sub).as_ref()
    }

    /// How long until the submenu a key asked for too soon may show, if one waits.
    pub fn due_in(&self, now_ms: u64) -> Option<u64> {
        self.next.as_ref().map(|_| self.key_waits(now_ms))
    }

    /// The wait is over: what the key asked for shows.
    pub fn catch_up(&mut self, now_ms: u64) {
        if let Some((sub, at)) = self.next.take() {
            self.show(sub, at, now_ms);
        }
    }

    /// Shows `sub` with its row `at` highlighted, or shuts the one that shows, for a key.
    fn show(&mut self, sub: Option<Sub>, at: Option<usize>, now_ms: u64) {
        if sub != self.sub {
            if self.key_waits(now_ms) > 0 {
                self.next = Some((sub, at));
                return;
            }
            self.sub = sub;
            self.changed(now_ms);
        }
        if let Some(at) = at {
            self.at = Some(At::Sub(at));
        }
    }

    /// How long the pointer must still rest on `spot`, which it came onto `on_row_ms` ago, for
    /// what shows to follow it; `None` when there is nothing to follow. A submenu opens after a
    /// moment without moving (but not much longer in all, so that a slow hand gets it too) and
    /// shuts clearly later than it opens. A quick sweep over the rows changes nothing.
    pub fn follows_in(&self, spot: Option<&Spot>, on_row_ms: u64, now_ms: u64) -> Option<u64> {
        const STILL_MS: u64 = 90;
        const AT_MOST_MS: u64 = 300;
        let (sub, told) = self.after_rest(spot);
        if sub == self.sub && told == self.told {
            return None;
        }
        let rest = if self.sub.is_some() && sub.is_none() {
            SHUTS_MS.saturating_sub(on_row_ms)
        } else {
            STILL_MS.min(AT_MOST_MS.saturating_sub(on_row_ms))
        };
        Some(rest.max(self.settles_in(now_ms)))
    }

    /// The pointer has rested on `spot`, or outside: what shows follows it, in one step.
    pub fn follow(&mut self, spot: Option<Spot>, now_ms: u64) {
        (self.sub, self.told) = self.after_rest(spot.as_ref());
        self.changed(now_ms);
        match spot {
            Some(spot) => self.at = Some(At::Main(spot)),
            None => self.leave(),
        }
    }

    /// The pointer is on `at`: the highlight goes there, and nothing a key asked for comes later.
    pub fn point(&mut self, at: At) {
        self.at = Some(at);
        self.next = None;
    }

    /// The pointer left the menu: nothing is highlighted, but a submenu that shows keeps its
    /// row lit.
    pub fn leave(&mut self) {
        self.at = self.sub.as_ref().map(|s| At::Main(s.row()));
    }

    /// A click on a row that has a submenu: opens it, or shuts it when it showed already. Right
    /// after a change it waits, for as long as is returned; one on the row whose submenu only
    /// just opened was on its way before that, and meant to open it.
    pub fn click(&mut self, spot: Spot, now_ms: u64) -> Option<u64> {
        let (sub, wait) = (spot.opens(), self.settles_in(now_ms));
        self.point(At::Main(spot));
        if wait > 0 {
            return (sub != self.sub).then_some(wait);
        }
        self.sub = if sub == self.sub { None } else { sub };
        self.told = None;
        self.changed(now_ms);
        None
    }

    /// The list under the modes was turned by the wheel, from under `spot`: it and the submenu
    /// beside it are gone from there.
    pub fn wheeled(&mut self, spot: Spot, now_ms: u64) {
        self.point(At::Main(spot));
        if self.sub.take().is_some() {
            self.changed(now_ms);
        }
    }

    /// A key pressed while the menu is open. `mode` is the one that is on; `sub` says how many
    /// rows a submenu has, and which of them is on.
    pub fn press(
        &mut self,
        key: Key,
        mode: Mode,
        now_ms: u64,
        sub: &dyn Fn(&Sub) -> (usize, Option<usize>),
    ) -> Pressed {
        // One that waits to open counts as open, and one that waits to shut as shut: however fast
        // they are pressed, keys do what they do at an easy pace.
        let shows = self.sub.clone();
        if let Some((sub, at)) = self.next.take() {
            self.sub = sub;
            self.at = at.map(At::Sub).or(self.at.take());
        }
        let pressed = self.press_now(key, mode, sub);
        let (to, at) = (std::mem::replace(&mut self.sub, shows), self.at.clone());
        if let (Some(At::Sub(i)), Some(into)) = (at, &to) {
            // Its row keeps the highlight until it shows.
            self.at = Some(At::Main(into.row()));
            self.show(to, Some(i), now_ms);
        } else {
            self.show(to, None, now_ms);
        }
        pressed
    }

    /// [`Self::press`], as if there were no limit to how often a submenu may come and go.
    fn press_now(
        &mut self,
        key: Key,
        mode: Mode,
        sub: &dyn Fn(&Sub) -> (usize, Option<usize>),
    ) -> Pressed {
        let pressed = match (&self.at, &self.sub) {
            (Some(At::Sub(at)), Some(open)) => {
                let last = sub(open).0.saturating_sub(1);
                let to = match key {
                    Key::Up => at.saturating_sub(1),
                    Key::Down => at.saturating_add(1),
                    Key::PageUp => at.saturating_sub(PAGE),
                    Key::PageDown => at.saturating_add(PAGE),
                    Key::Home => 0,
                    Key::End => last,
                    Key::Right => *at,
                    Key::Enter => return Pressed::Pick(At::Sub(*at)),
                    Key::Left | Key::Esc => {
                        self.leave();
                        self.sub = None;
                        return Pressed::Done;
                    }
                };
                self.at = Some(At::Sub(to.min(last)));
                Pressed::Done
            }
            _ => self.press_main(key, mode, sub),
        };
        // The line on a mode follows the keys at once.
        self.told = match self.at {
            Some(At::Main(Spot::Mode(mode))) => Some(mode),
            _ => None,
        };
        pressed
    }

    /// A key pressed with the highlight in the menu itself, or nowhere.
    fn press_main(
        &mut self,
        key: Key,
        mode: Mode,
        sub: &dyn Fn(&Sub) -> (usize, Option<usize>),
    ) -> Pressed {
        let spot = match &self.at {
            Some(At::Main(s)) => Some(s.clone()),
            _ => None,
        };
        // Line 0 is the modes, then each row.
        let line = match &spot {
            Some(Spot::Mode(_)) => Some(0),
            Some(s) => self.rows.iter().position(|r| r == s).map(|i| i + 1),
            None => None,
        };
        let last = self.rows.len();
        let to = match (key, line, spot) {
            (Key::Esc, ..) if self.sub.take().is_some() => return Pressed::Done,
            (Key::Esc, ..) => return Pressed::Shut,
            (Key::Home | Key::PageUp, ..) | (Key::Down, None, _) => 0,
            (Key::End | Key::PageDown, ..) | (Key::Up, None, _) => last,
            (Key::Up, Some(l), _) => l.saturating_sub(1),
            (Key::Down, Some(l), _) => (l + 1).min(last),
            (Key::Left | Key::Right, Some(_), Some(Spot::Mode(m))) => {
                self.at = Some(At::Main(Spot::Mode(beside(m, key == Key::Right))));
                return Pressed::Done;
            }
            (Key::Enter | Key::Right, Some(_), Some(spot)) => {
                match spot.opens() {
                    // To what is on in it, else to its first row.
                    Some(into) => {
                        self.at = Some(At::Sub(sub(&into).1.unwrap_or(0)));
                        self.sub = Some(into);
                    }
                    None if key == Key::Enter => return Pressed::Pick(At::Main(spot)),
                    None => {}
                }
                return Pressed::Done;
            }
            (Key::Left, Some(_), _) => {
                self.sub = None;
                return Pressed::Done;
            }
            (Key::Left | Key::Right, ..) => 0,
            (Key::Enter, ..) => return Pressed::Done,
        };
        if line != Some(to) {
            let spot = match to.checked_sub(1) {
                None => Some(Spot::Mode(mode)),
                Some(i) => self.rows.get(i).cloned(),
            };
            self.at = spot.map(At::Main);
            // Moving on shuts a submenu that showed beside the row left behind.
            self.sub = None;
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

/// Which rows of a list show, when there are more of them than room. It moves by whole rows, so
/// none is ever cut at its top.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Roll {
    /// The first row that shows, and how many do, of how many.
    pub top: usize,
    pub shown: usize,
    pub count: usize,
    /// What the wheel turned beyond the last whole row.
    part: f32,
    /// The row to start around, until it's fitted.
    start: usize,
}

impl Roll {
    /// From the top, or with `row` in the middle where it wouldn't show from there.
    pub fn around(row: usize) -> Self {
        Self {
            start: row,
            ..Self::default()
        }
    }

    /// Fits the list to `shown` of `count` rows, row `see` among them. A held key turns a whole
    /// `page` when it runs past the edge: moved row by row, every line of text would change at
    /// each step, and flicker.
    pub fn fit(&mut self, shown: usize, count: usize, see: Option<usize>, page: bool) {
        self.shown = shown.clamp(1, count.max(1));
        self.count = count;
        let start = std::mem::take(&mut self.start);
        if start >= self.shown {
            self.top = start - self.shown / 2;
        }
        if let Some(see) = see {
            let first = (see + 1).saturating_sub(self.shown);
            if see < self.top {
                self.top = if page { first } else { see };
            } else if self.top < first {
                self.top = if page { see } else { first };
            }
        }
        self.top = self.top.min(self.last_top());
    }

    /// The wheel turned by `rows`, down when positive. Returns by how many the list moved.
    pub fn turn(&mut self, rows: f32) -> isize {
        self.part += rows;
        let whole = self.part.trunc();
        self.part -= whole;
        let was = self.top;
        self.top = was
            .saturating_add_signed(whole as isize)
            .min(self.last_top());
        self.top as isize - was as isize
    }

    /// Whether there are rows below the ones that show.
    pub fn goes_on(&self) -> bool {
        self.top < self.last_top()
    }

    /// How far the list is turned (0 to 1) and the share of it that shows, for the mark that
    /// tells; `None` when every row shows.
    pub fn mark(&self) -> Option<(f32, f32)> {
        (self.last_top() > 0).then(|| {
            (
                self.top as f32 / self.last_top() as f32,
                self.shown as f32 / self.count as f32,
            )
        })
    }

    fn last_top(&self) -> usize {
        self.count - self.shown.min(self.count)
    }
}

/// The words on the button, in the order they show.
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

/// The whole truth behind the button, for its tooltip. In two lines it breaks between two parts,
/// the dot going with the second.
pub fn tip(
    mode: Mode,
    pick: &Pick,
    effort: Effort,
    helpers: bool,
    provider: impl Fn(&str) -> String,
) -> String {
    let model = match pick {
        Pick::Auto => format!("{AUTO_MODEL}, picked for each turn"),
        Pick::Provider(p) => format!("Any model from {}", provider(p)),
        Pick::Model { provider: p, model } => {
            format!("{} from {}", in_list(p, model), provider(p))
        }
    };
    format!(
        "{model} \u{b7}\u{a0}{} \u{b7}\u{a0}Effort:\u{a0}{} \u{b7}\u{a0}Helpers:\u{a0}{}",
        mode.label(),
        effort.label(),
        if helpers { "on" } else { "off" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu() -> SteerMenu {
        SteerMenu::new(vec![
            Spot::AutoModel,
            claude(),
            codex(),
            Spot::Effort,
            Spot::Helpers,
            Spot::Attach,
        ])
    }

    fn claude() -> Spot {
        Spot::Provider("claude".into())
    }

    fn codex() -> Spot {
        Spot::Provider("codex".into())
    }

    /// Three rows in Claude's submenu with the last on, thirty in Codex's, four efforts.
    fn sub(s: &Sub) -> (usize, Option<usize>) {
        match s {
            Sub::Models(id) if id == "claude" => (3, Some(2)),
            Sub::Models(_) => (30, None),
            Sub::Efforts => (4, Some(1)),
        }
    }

    /// Presses `keys` at an easy pace.
    fn press(menu: &mut SteerMenu, keys: &[Key]) -> Pressed {
        keys.iter().fold(Pressed::Done, |_, k| {
            let now = menu.changes.last().map_or(0, |at| at + 1000);
            menu.press(*k, Mode::Edit, now, &sub)
        })
    }

    fn main(spot: Spot) -> Option<At> {
        Some(At::Main(spot))
    }

    #[test]
    fn up_and_down_reach_every_row_and_stop_at_the_ends() {
        let mut m = menu();
        press(&mut m, &[Key::Down]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Edit)), "the mode that is on");
        for row in m.rows.clone() {
            press(&mut m, &[Key::Down]);
            assert_eq!(m.at, main(row));
        }
        press(&mut m, &[Key::Down]);
        let stop = "no wrap: a held key comes to rest";
        assert_eq!(m.at, main(Spot::Attach), "{stop}");
        press(&mut m, &[Key::Home]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Edit)));
        press(&mut m, &[Key::Up]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Edit)));
        press(&mut m, &[Key::End]);
        assert_eq!(m.at, main(Spot::Attach));
        let mut fresh = menu();
        press(&mut fresh, &[Key::Up]);
        assert_eq!(fresh.at, main(Spot::Attach));
    }

    #[test]
    fn left_and_right_walk_the_modes() {
        let mut m = menu().on(Spot::Mode(Mode::Edit));
        press(&mut m, &[Key::Right]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Plan)));
        assert_eq!(m.told, Some(Mode::Plan), "the line under them follows");
        press(&mut m, &[Key::Right, Key::Right]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Auto)));
        assert_eq!(
            press(&mut m, &[Key::Enter]),
            Pressed::Pick(At::Main(Spot::Mode(Mode::Auto)))
        );
        press(&mut m, &[Key::Left, Key::Left, Key::Left, Key::Left]);
        assert_eq!(m.at, main(Spot::Mode(Mode::Ask)));
        press(&mut m, &[Key::Down]);
        assert_eq!(m.told, None);
    }

    #[test]
    fn right_goes_into_a_submenu_and_left_or_esc_comes_back() {
        for into in [Key::Right, Key::Enter] {
            for out in [Key::Left, Key::Esc] {
                let mut m = menu().on(claude());
                assert_eq!(press(&mut m, &[into]), Pressed::Done);
                assert_eq!(m.sub, Some(Sub::Models("claude".into())));
                assert_eq!(m.at, Some(At::Sub(2)), "on what is picked there");
                assert!(m.leads_to(&claude()) && !m.lit(&claude()));
                assert_eq!(press(&mut m, &[out]), Pressed::Done);
                assert_eq!((m.at, m.sub), (main(claude()), None));
            }
        }
    }

    #[test]
    fn esc_shuts_the_submenu_then_the_menu() {
        let mut m = menu().inside(Sub::Efforts, 0);
        assert_eq!(press(&mut m, &[Key::Esc]), Pressed::Done);
        assert_eq!(press(&mut m, &[Key::Esc]), Pressed::Shut);
        // One that the pointer opened too; the highlight stays where the pointer took it.
        let mut m = menu();
        m.follow(Some(Spot::Effort), 0);
        m.at = main(claude());
        assert_eq!(press(&mut m, &[Key::Esc]), Pressed::Done);
        assert_eq!((m.sub.clone(), m.at.clone()), (None, main(claude())));
        assert_eq!(press(&mut m, &[Key::Esc]), Pressed::Shut);
    }

    #[test]
    fn a_long_submenu_pages_and_stops_at_its_ends() {
        let mut m = menu().inside(Sub::Models("codex".into()), 0);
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
        let mut m = menu();
        assert_eq!(press(&mut m, &[Key::Enter]), Pressed::Done);
        assert_eq!(m, menu());
    }

    #[test]
    fn moving_past_a_row_shuts_its_submenu() {
        let mut m = menu();
        m.follow(Some(claude()), 0);
        press(&mut m, &[Key::Down]);
        assert_eq!((m.at, m.sub), (main(codex()), None));
    }

    #[test]
    fn a_resting_pointer_swaps_submenus_and_a_plain_row_shuts_them() {
        let mut m = menu();
        m.follow(Some(claude()), 0);
        m.follow(Some(codex()), 500);
        assert_eq!(m.sub, Some(Sub::Models("codex".into())));
        m.leave();
        assert!(m.lit(&codex()), "its row stays lit");
        m.follow(Some(Spot::Helpers), 1000);
        assert_eq!(m.sub, None);
        m.leave();
        assert_eq!(m.at, None);
    }

    #[test]
    fn a_second_click_on_a_row_shuts_its_submenu() {
        let mut m = menu();
        assert_eq!(m.click(Spot::Effort, 0), None);
        assert_eq!(m.sub, Some(Sub::Efforts));
        m.click(Spot::Effort, 500);
        assert_eq!(m.sub, None);
        // The pointer came to rest and the submenu opened just before the click landed.
        m.follow(Some(Spot::Effort), 1000);
        assert_eq!(m.click(Spot::Effort, 1100), None);
        assert_eq!(m.sub, Some(Sub::Efforts));
        m.click(Spot::Effort, 1500);
        assert_eq!(m.sub, None);
    }

    #[test]
    fn a_submenu_waits_for_the_pointer_to_rest_and_shuts_later() {
        let mut m = menu();
        let claude = claude();
        assert_eq!(m.follows_in(Some(&claude), 0, 0), Some(90));
        assert_eq!(m.follows_in(Some(&claude), 250, 250), Some(50));
        assert_eq!(m.follows_in(Some(&claude), 400, 400), Some(0));
        assert_eq!(m.follows_in(Some(&Spot::Helpers), 0, 0), None);
        m.follow(Some(claude.clone()), 1000);
        assert_eq!(m.follows_in(Some(&claude), 100, 1100), None);
        assert_eq!(m.follows_in(Some(&codex()), 0, 2000), Some(90));
        assert_eq!(m.follows_in(Some(&Spot::Helpers), 0, 2000), Some(300));
        assert_eq!(m.follows_in(None, 0, 2000), None, "outside, it stays open");
    }

    #[test]
    fn the_line_on_a_mode_follows_a_resting_pointer() {
        let mut m = menu();
        let plan = Spot::Mode(Mode::Plan);
        assert_eq!(m.follows_in(Some(&plan), 0, 0), Some(90));
        m.follow(Some(plan.clone()), 1000);
        assert_eq!(m.told, Some(Mode::Plan));
        assert_eq!(m.follows_in(None, 0, 2000), Some(90));
        m.follow(None, 2000);
        assert_eq!((m.told, m.at), (None, None));
    }

    /// Whatever the pointer does (hop between any two places, stopping any while on each,
    /// clicking or not), what shows never goes away and comes back twice in a second.
    #[test]
    fn no_way_of_moving_the_pointer_makes_anything_flash() {
        let places = [
            Some(claude()),
            Some(codex()),
            Some(Spot::Helpers),
            Some(Spot::Mode(Mode::Plan)),
            Some(Spot::Mode(Mode::Ask)),
            None,
        ];
        for (a, b) in (0..places.len()).flat_map(|a| (0..places.len()).map(move |b| (a, b))) {
            for (stay_a, stay_b) in (10..900).step_by(30).flat_map(|i| [(i, i), (i, 100)]) {
                for clicks in [false, true] {
                    let (mut m, mut now, mut changes) = (menu(), 0_u64, Vec::new());
                    while now < 6000 {
                        for (place, stay) in [(&places[a], stay_a), (&places[b], stay_b)] {
                            let was = (m.sub.clone(), m.told);
                            let clicked = place.as_ref().filter(|p| clicks && p.opens().is_some());
                            let due = match clicked {
                                Some(spot) => m.click(spot.clone(), now),
                                None => m.follows_in(place.as_ref(), 0, now),
                            };
                            if (m.sub.clone(), m.told) != was {
                                changes.push(now);
                            }
                            if let Some(due) = due.filter(|d| *d < stay) {
                                m.follow(place.clone(), now + due);
                                changes.push(now + due);
                            }
                            now += stay;
                        }
                    }
                    let close = changes.windows(3).any(|w| w[2] - w[0] < 700);
                    assert!(!close, "{a} {stay_a}, {b} {stay_b}, {clicks}: {changes:?}");
                }
            }
        }
    }

    #[test]
    fn a_key_too_many_waits_and_the_last_one_counts() {
        let open = Some(Sub::Models("claude".into()));
        let mut m = menu().on(claude());
        for (now, key) in [Key::Right, Key::Left, Key::Right, Key::Left]
            .iter()
            .enumerate()
        {
            let now = now as u64 * 50;
            m.press(*key, Mode::Edit, now, &sub);
            assert_eq!(m.due_in(now), None, "the first ones answer at once");
        }
        m.press(Key::Right, Mode::Edit, 200, &sub);
        assert_eq!((m.at.clone(), m.sub.clone()), (main(claude()), None));
        assert_eq!(m.due_in(200), Some(800));
        m.catch_up(1000);
        assert_eq!(
            (m.at.clone(), m.sub.clone()),
            (Some(At::Sub(2)), open.clone())
        );
        // One that waits to shut: the highlight is out of it already, and goes on from there.
        m.press(Key::Left, Mode::Edit, 1010, &sub);
        assert_eq!(
            (m.at.clone(), m.sub.clone()),
            (main(claude()), open.clone())
        );
        m.press(Key::Down, Mode::Edit, 1020, &sub);
        assert_eq!((m.at.clone(), m.sub.clone()), (main(codex()), open.clone()));
        let shuts = m.clone().press(Key::Esc, Mode::Edit, 1030, &sub);
        assert_eq!(shuts, Pressed::Shut, "it counts as shut");
        m.point(At::Sub(1));
        assert_eq!(m.due_in(1030), None, "the pointer went into it: it stays");
    }

    /// However fast they are pressed, keys pick and leave behind what they do at an easy pace.
    #[test]
    fn fast_keys_do_what_slow_ones_do() {
        const KEYS: [Key; 8] = [
            Key::Right,
            Key::Down,
            Key::Enter,
            Key::Left,
            Key::Up,
            Key::Esc,
            Key::Right,
            Key::Down,
        ];
        let run = |keys: &[Key], every: u64| {
            let (mut m, mut did) = (menu().on(claude()), Vec::new());
            for (now, key) in (0..).step_by(every as usize).zip(keys) {
                if m.due_in(now) == Some(0) {
                    m.catch_up(now);
                }
                let pressed = m.press(*key, Mode::Edit, now, &sub);
                did.push((pressed.clone(), m.keys_in().cloned()));
                if pressed == Pressed::Shut {
                    break;
                }
            }
            m.catch_up(1_000_000);
            (did, m.at, m.sub, m.told)
        };
        // As the test round had it: a model or an effort was meant, and the row behind was hit.
        let reported = [
            Key::Right,
            Key::Left,
            Key::Down,
            Key::Right,
            Key::Left,
            Key::Down,
            Key::Right,
            Key::Down,
            Key::Enter,
        ];
        let (did, ..) = run(&reported, 60);
        let effort = (Pressed::Pick(At::Sub(2)), Some(Sub::Efforts));
        assert_eq!(did.last(), Some(&effort));
        // And a lot of others, each a different walk over the keys.
        for seed in 0_usize..3000 {
            let mut at = seed;
            let keys: Vec<Key> = (0..14)
                .map(|i| {
                    at = at.wrapping_mul(1_103_515_245).wrapping_add(12_345 + i);
                    KEYS[(at >> 16) % KEYS.len()]
                })
                .collect();
            let slow = run(&keys, 2000);
            for every in [10, 60, 120, 240] {
                assert_eq!(run(&keys, every), slow, "{keys:?} every {every} ms");
            }
        }
    }

    /// However fast keys are pressed, alone or with the pointer moving, a submenu comes and goes
    /// no more than twice in a second.
    #[test]
    fn no_way_of_pressing_keys_makes_a_submenu_flash() {
        let keys = [
            Key::Right,
            Key::Left,
            Key::Enter,
            Key::Esc,
            Key::Up,
            Key::Down,
        ];
        for (a, b) in keys.iter().flat_map(|a| keys.iter().map(move |b| (a, b))) {
            for every in [10, 30, 60, 100, 160, 240, 330] {
                for pointer in [false, true] {
                    let (mut m, mut changes) = (menu().on(claude()), Vec::new());
                    for i in 0..(5000 / every) {
                        let (now, was) = (i * every, m.sub.clone());
                        if m.due_in(now) == Some(0) {
                            m.catch_up(now);
                        }
                        m.press(if i % 2 == 0 { *a } else { *b }, Mode::Edit, now, &sub);
                        let codex = codex();
                        if pointer && m.follows_in(Some(&codex), 400, now) == Some(0) {
                            m.follow(Some(codex), now);
                        }
                        if m.sub != was {
                            changes.push(now);
                        }
                    }
                    let close = changes.windows(5).any(|w| w[4] - w[0] < 1000);
                    assert!(!close, "{a:?} {b:?} every {every}: {changes:?}");
                }
            }
        }
    }

    #[test]
    fn a_list_shows_whole_rows_and_the_highlighted_one() {
        let mut r = Roll::default();
        r.fit(8, 30, Some(7), false);
        assert_eq!(r.top, 0);
        r.fit(8, 30, Some(8), false);
        assert_eq!(r.top, 1, "a tap moves it one row");
        r.fit(8, 30, Some(9), true);
        assert_eq!(r.top, 9, "a held key turns the page");
        r.fit(8, 30, Some(8), true);
        assert_eq!(r.top, 1, "and back");
        r.fit(8, 30, Some(29), true);
        assert_eq!(r.top, 22, "no further than its end");
        r.fit(8, 5, Some(4), false);
        assert_eq!((r.top, r.shown, r.mark()), (0, 5, None));
        r.fit(0, 0, None, false);
        assert_eq!(r.top, 0);
        for (on, top) in [(7, 0), (8, 4), (29, 22)] {
            let mut r = Roll::around(on);
            r.fit(8, 30, None, false);
            assert_eq!(r.top, top, "what is on can be seen, and what is around it");
        }
    }

    #[test]
    fn the_wheel_moves_whole_rows_and_stops_at_the_ends() {
        let mut r = Roll::default();
        r.fit(8, 12, None, false);
        assert_eq!(r.turn(-3.0), 0, "at the top already");
        assert_eq!(r.turn(0.6), 0);
        assert_eq!(r.turn(0.6), 1, "a touchpad's small moves add up");
        assert!(r.goes_on());
        assert_eq!(r.turn(5.0), 3);
        assert!(!r.goes_on());
        assert_eq!((r.turn(3.0), r.mark()), (0, Some((1.0, 8.0 / 12.0))));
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
            "Auto model, picked for each turn \u{b7}\u{a0}Ask \u{b7}\u{a0}Effort:\u{a0}Default \u{b7}\u{a0}Helpers:\u{a0}on"
        );
        let one = Pick::Model {
            provider: "codex".into(),
            model: "gpt-5-codex".into(),
        };
        assert_eq!(
            tip(Mode::Auto, &one, Effort::High, false, name),
            "gpt-5-codex from CODEX \u{b7}\u{a0}Full auto \u{b7}\u{a0}Effort:\u{a0}High \u{b7}\u{a0}Helpers:\u{a0}off"
        );
    }
}
