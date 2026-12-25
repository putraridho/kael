//! The plugins as `/plugins` shows them and takes a yes to one, apart from the conversation: the
//! screen asks for them while it has the terminal.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

use kael_approval::application::extension_library::Library;
use kael_approval::application::extensions::Places;
use kael_backend::infrastructure::mcp_list::Provider;
use kael_backend::infrastructure::plugin_hold::{self, News};
use kael_backend::infrastructure::plugin_list::{self, Listed};
use kael_approval::domain::visible_text::visible;

use super::mcp_host::installed;
use crate::views::mcp_picker::in_a_row;
use crate::views::plugin_screen::{PluginHost, Said, Shelf};

#[derive(Clone)]
pub(super) struct Plugins {
    pub dir: PathBuf,
    pub home: Option<PathBuf>,
}

impl Plugins {
    /// The plugins of every AI, as their files are now, and a command of the person's own that lost
    /// its name to this screen.
    pub fn shelf(&self) -> Shelf {
        let read = plugin_list::read(&plugin_list::Sources::of_the_person(&self.dir, self.home.as_deref()));
        let lib = Library::discover(&Places::from_env(&self.dir), &crate::render::taken_names());
        let shadowed = ["plugin", "plugins"].into_iter().filter_map(|name| lib.problem_of(name)).map(str::to_string);
        let notes = read.unread.iter().map(|why| format!("{why}, so Kael can't tell all of what is installed and on")).chain(shadowed).collect();
        Shelf::new(read.plugins, notes, installed)
    }

    /// Keep the yes to `plugin`, and say what came of it.
    pub fn keep(&self, plugin: &Listed) -> Result<String, String> {
        let (given, failed) = plugin_hold::say_yes(&self.dir, plugin);
        let names: Vec<String> = given.iter().map(|provider| provider.name().to_string()).collect();
        let kept = format!("✓ You said yes to {}. It counts from your next message: {}.", visible(&plugin.name), in_a_row(&names));
        match (names.is_empty(), failed.is_empty()) {
            (false, true) => Ok(kept),
            (false, false) => Err(format!("{}, but {kept}", failed.join(", "))),
            (true, _) => Err(format!("Your yes was not kept: {}", failed.join(", "))),
        }
    }
}

impl PluginHost for Plugins {
    fn say_yes(&self, plugin: &Listed) -> Receiver<Said> {
        let (tell, answer) = channel();
        let (host, plugin) = (self.clone(), plugin.clone());
        std::thread::spawn(move || {
            let line = host.keep(&plugin);
            let _ = tell.send(Said { shelf: host.shelf(), line });
        });
        answer
    }
}

/// What there is to tell of the plugins of a session by itself.
pub(super) fn news(dir: &Path, added: &[PathBuf]) -> Vec<(News, String)> {
    plugin_hold::news(dir, added).into_iter().filter(|(news, _)| *news != News::Unheld || installed(Provider::Antigravity)).collect()
}

/// A sentence for each kind of news. `at` is where a command is to be typed, when that is not
/// here.
pub(super) fn notices(all: &[(News, String)], at: &str) -> Vec<String> {
    let mut kinds: Vec<News> = all.iter().map(|(news, _)| *news).collect();
    kinds.dedup();
    kinds.into_iter().map(|kind| said(kind, &all.iter().filter(|(news, _)| *news == kind).map(|(_, name)| visible(name)).collect::<Vec<_>>(), at)).collect()
}

fn said(news: News, names: &[String], at: &str) -> String {
    let one = names.len() == 1;
    let (plugins, them) = if one { ("plugin", "it") } else { ("plugins", "them") };
    let more = names.len().saturating_sub(3);
    let shown = if more > 0 { format!("{} and {more} more", names[..3].join(", ")) } else { in_a_row(names) };
    match news {
        News::Project => format!("this project turns on the {plugins} {shown}. {} off until you say yes: {at}/plugins", if one { "It is" } else { "They are" }),
        News::Changed if one => format!("what the plugin {shown} runs changed since your yes, so it is off again: {at}/plugins"),
        News::Changed => format!("what the plugins {shown} run changed since your yes, so they are off again: {at}/plugins"),
        News::Unheld => format!("Antigravity runs this project's {plugins} {shown} without asking, and Kael can't hold {them} back: {at}/plugins"),
        News::Added => format!("a folder you added turns on the {plugins} {shown}. Kael leaves {them} off: if you want {them}, turn {them} on for yourself in Claude Code"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_news_is_a_sentence_that_names_the_plugins() {
        let of = |news: &[(News, &str)]| notices(&news.iter().map(|(news, name)| (*news, name.to_string())).collect::<Vec<_>>(), "");
        assert_eq!(of(&[(News::Project, "a\u{1b}[2J")]), ["this project turns on the plugin a␛[2J. It is off until you say yes: /plugins"]);
        let many = of(&[(News::Project, "a"), (News::Project, "b"), (News::Project, "c"), (News::Project, "d"), (News::Changed, "e"), (News::Changed, "f")]);
        assert_eq!(many, ["this project turns on the plugins a, b, c and 1 more. They are off until you say yes: /plugins", "what the plugins e and f run changed since your yes, so they are off again: /plugins"]);
        assert!(notices(&[(News::Unheld, "x".into())], "run kael here, then ")[0].ends_with("can't hold it back: run kael here, then /plugins"));
        assert!(of(&[(News::Added, "x@m")])[0].contains("leaves it off") && of(&[]).is_empty());
    }
}
