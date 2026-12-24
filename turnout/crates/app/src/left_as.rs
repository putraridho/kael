//! How the window was left, for the next start: the folder, the window's size, and the details
//! pane. In a small JSON file beside Turnout's settings; the panel of chats has its own.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{px, size, Context, Pixels, Size, Task, Window, WindowBounds};
use serde_json::{Map, Value};

use crate::settings::Page;
use crate::window::{default_panel_width, PanelSide, Workspace, LEAST};

/// How long the window stays as it is before that is written down: a window being pulled larger
/// changes with every frame.
const SETTLED: Duration = Duration::from_millis(500);

/// How long the window waits, as it closes, for what is still to be written.
const AT_THE_END: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LeftAs {
    pub(crate) folder: Option<String>,
    size: Option<(f32, f32)>,
    maximized: bool,
    pub(crate) details: bool,
    pub(crate) details_width: f32,
    /// The page of Settings that was open last.
    pub(crate) settings_page: Page,
    /// The newest change in Turnout that the person has seen; none before a first start with news.
    news: Option<String>,
}

impl Default for LeftAs {
    fn default() -> Self {
        Self {
            folder: None,
            size: None,
            maximized: false,
            details: true,
            details_width: default_panel_width(PanelSide::Right),
            settings_page: Page::default(),
            news: None,
        }
    }
}

impl LeftAs {
    fn parse(all: &Map<String, Value>) -> Self {
        let usual = Self::default();
        let number = |name: &str| {
            let number = all.get(name).and_then(Value::as_f64).map(|n| n as f32);
            number.filter(|n| n.is_finite() && *n > 0.0)
        };
        let word = |name: &str| all.get(name).and_then(Value::as_str);
        let on = |name: &str| all.get(name).and_then(Value::as_bool);
        Self {
            folder: word("folder").map(str::to_owned),
            size: number("width").zip(number("height")),
            maximized: on("maximized").unwrap_or(usual.maximized),
            details: on("details").unwrap_or(usual.details),
            details_width: number("details_width").unwrap_or(usual.details_width),
            settings_page: word("settings_page").and_then(Page::called).unwrap_or_default(),
            // A file from before there was a mark is of somebody who has seen none.
            news: word("news").or(Some("").filter(|_| !all.is_empty())).map(str::to_owned),
        }
    }

    fn words(&self) -> [(&'static str, Value); 8] {
        [
            ("folder", self.folder.clone().into()),
            ("width", self.size.map(|s| s.0).into()),
            ("height", self.size.map(|s| s.1).into()),
            ("maximized", self.maximized.into()),
            ("details", self.details.into()),
            ("details_width", self.details_width.into()),
            ("settings_page", self.settings_page.label().into()),
            ("news", self.news.clone().into()),
        ]
    }

    /// What is different from `was`.
    fn news(&self, was: &Self) -> Vec<(&'static str, Value)> {
        let was = was.words();
        self.words().into_iter().filter(|word| !was.contains(word)).collect()
    }

    /// How large the window opens on a screen as large as `screen`, and whether it fills it.
    pub(crate) fn window(&self, screen: Option<Size<Pixels>>) -> (Size<Pixels>, bool) {
        let (width, height) = self.size.unwrap_or((1280.0, 820.0));
        let most = screen.map_or((f32::MAX, f32::MAX), |s| (f32::from(s.width), f32::from(s.height)));
        let fits = |wanted: f32, most: f32, least: f32| px(wanted.min(most).max(least));
        (size(fits(width, most.0, LEAST.0), fits(height, most.1, LEAST.1)), self.maximized)
    }
}

fn file() -> Option<PathBuf> {
    Some(crate::settings::folder()?.join("window.json"))
}

/// How the window was left.
pub(crate) fn load() -> LeftAs {
    file().map(|f| LeftAs::parse(&crate::settings::file::read(&f))).unwrap_or_default()
}

/// The person's home folder, as the system has it: it may be given by way of a link.
pub(crate) fn home() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)?;
    Some(home.canonicalize().unwrap_or(home))
}

/// The folder to start in, with none named: `here`, where Turnout was started. Started from a menu
/// or a dock that is no project but the `home` folder or the top of the disk, and the person's
/// `last` folder is meant.
pub(crate) fn starts_in(
    here: Option<PathBuf>,
    home: Option<&Path>,
    typed: bool,
    last: Option<PathBuf>,
) -> Option<PathBuf> {
    let nowhere = here.as_deref().is_none_or(|here| Some(here) == home || here.parent().is_none());
    let last = last.filter(|last| nowhere && !typed && last.is_dir());
    last.or(here)
}

/// What the window knows of how it is on file.
#[derive(Default)]
pub(crate) struct Left {
    file: Option<PathBuf>,
    written: LeftAs,
    now: LeftAs,
    /// The newest change the person looked at in this run.
    seen: Option<String>,
    due: Option<Task<()>>,
}

impl Left {
    /// The one beside Turnout's settings.
    pub(crate) fn usual() -> Self {
        let written = load();
        Self { file: file(), now: written.clone(), written, seen: None, due: None }
    }

    pub(crate) fn was(&self) -> &LeftAs {
        &self.written
    }

    /// The person looks at the news, of which `newest` is the newest.
    pub(crate) fn see_news(&mut self, newest: String) {
        self.seen = Some(newest);
    }

    /// Whether there are news the person hasn't seen, `newest` being the newest.
    pub(crate) fn has_news(&self, newest: &str) -> bool {
        let seen = self.seen.as_ref().or(self.now.news.as_ref());
        seen.is_some_and(|seen| seen != newest)
    }

    /// What is to be written, and where. It counts as written: a failure only means that it isn't
    /// remembered.
    fn take(&mut self) -> Option<(PathBuf, Vec<(&'static str, Value)>)> {
        let news = self.now.news(&self.written);
        self.written = self.now.clone();
        self.file.clone().filter(|_| !news.is_empty()).map(|file| (file, news))
    }
}

impl Workspace {
    /// Notes how the window is, and writes it down once it stays so.
    pub(crate) fn note_left(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (WindowBounds::Windowed(at) | WindowBounds::Maximized(at) | WindowBounds::Fullscreen(at)) =
            window.window_bounds();
        // Filling the screen it has the screen's size, which isn't the one to go back to.
        let fills = window.is_maximized() || window.is_fullscreen();
        let size = Some((f32::from(at.size.width), f32::from(at.size.height)));
        let was = &self.left.now;
        let now = LeftAs {
            // The home folder is where a start with no other folder ends up, not one to remember.
            folder: match home().as_deref() == Some(Path::new(&self.session.folder)) {
                true => was.folder.clone(),
                false => Some(self.session.folder.clone()),
            },
            size: if fills { was.size } else { size },
            maximized: window.is_maximized(),
            details: self.right_open,
            details_width: self.right_width,
            settings_page: self.settings_page,
            // What is in a first copy is not news.
            news: self.left.seen.clone().or_else(|| was.news.clone()).or_else(|| Some(crate::settings::newest())),
        };
        if now == self.left.now || self.resizing.is_some() {
            return;
        }
        self.left.now = now;
        self.left.due = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLED).await;
            let news = this.update(cx, |this, _| this.left.take()).ok().flatten();
            if let Some((file, news)) = news {
                let write = async move { crate::settings::file::change(&file, &news) };
                cx.background_executor().spawn(write).detach();
            }
        }));
    }

    /// The window is closing: writes down how it is left.
    pub(crate) fn finish_left(&mut self, cx: &mut Context<Self>) {
        self.left.due = None;
        let Some((file, news)) = self.left.take() else {
            return;
        };
        let write = cx
            .background_executor()
            .spawn(async move { crate::settings::file::change(&file, &news) });
        let _ = cx.foreground_executor().block_with_timeout(AT_THE_END, write);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left() -> LeftAs {
        LeftAs {
            folder: Some("/w/a \"b\"".into()),
            size: Some((900.5, 700.0)),
            maximized: true,
            details: false,
            details_width: 410.0,
            settings_page: Page::Appearance,
            news: Some("Something".into()),
        }
    }

    #[test]
    fn what_is_written_comes_back_and_only_what_changed_is_written() {
        let all = left().words().into_iter().map(|(name, value)| (name.to_owned(), value));
        assert_eq!(LeftAs::parse(&all.collect()), left());
        assert_eq!(left().news(&left()), []);
        let wider = LeftAs { details_width: 420.0, ..left() };
        assert_eq!(wider.news(&left()), [("details_width", 420.0_f32.into())]);
        let junk = r#"{"folder": 3, "width": -4, "height": 700, "maximized": "yes", "details_width": 0, "settings_page": "Shared with Kael", "news": ""}"#;
        let usual = LeftAs { news: Some(String::new()), ..LeftAs::default() };
        assert_eq!(LeftAs::parse(&serde_json::from_str(junk).unwrap_or_default()), usual);
        assert_eq!(LeftAs::parse(&Map::new()), LeftAs::default());
    }

    #[test]
    fn there_are_news_until_they_are_looked_at_and_none_in_a_first_copy() {
        let left = |news: Option<&str>| {
            let now = LeftAs { news: news.map(Into::into), ..LeftAs::default() };
            Left { now, ..Left::default() }
        };
        assert!(!left(None).has_news("Settings"), "a first copy");
        assert!(left(Some("")).has_news("Settings"), "an older one, from before there was a mark");
        assert!(!left(Some("Settings")).has_news("Settings"));
        let mut old = left(Some("Other"));
        assert!(old.has_news("Settings"));
        old.see_news("Settings".into());
        assert!(!old.has_news("Settings"));
    }

    #[test]
    fn the_window_opens_as_it_was_left_where_the_screen_has_room() {
        let screen = |w, h| Some(size(px(w), px(h)));
        assert_eq!(LeftAs::default().window(screen(1920.0, 1080.0)), (size(px(1280.0), px(820.0)), false));
        assert_eq!(left().window(screen(1920.0, 1080.0)), (size(px(900.5), px(700.0)), true));
        assert_eq!(left().window(screen(800.0, 650.0)).0, size(px(800.0), px(650.0)));
        assert_eq!(left().window(screen(1.0, 1.0)).0, size(px(LEAST.0), px(LEAST.1)));
        assert_eq!(left().window(None).0, size(px(900.5), px(700.0)));
    }

    #[test]
    fn started_from_a_menu_it_opens_the_last_folder() {
        let (home, last) = (std::env::temp_dir(), std::env::current_dir().ok());
        let project = Some(PathBuf::from("/w/project"));
        let from = |here: Option<PathBuf>, typed, last: &Option<PathBuf>| starts_in(here, Some(&home), typed, last.clone());
        assert_eq!(from(Some(home.clone()), false, &last), last);
        assert_eq!(from(Some("/".into()), false, &last), last);
        assert_eq!(from(None, false, &last), last);
        assert_eq!(from(project.clone(), false, &last), project, "started in a project");
        assert_eq!(from(Some(home.clone()), true, &last), Some(home.clone()), "typed there in a terminal");
        assert_eq!(from(Some(home.clone()), false, &Some("/not/there".into())), Some(home.clone()));
        assert_eq!(from(Some(home.clone()), false, &None), Some(home.clone()));
    }
}
