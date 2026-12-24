//! What Settings holds: its pages, what can be set on each, and the words that find it.

use super::palette::find::folded;

/// The pages of Settings, in the order they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Page {
    #[default]
    Models,
    NewChats,
    Permissions,
    Connections,
    Appearance,
    Shortcuts,
    About,
}

impl Page {
    pub const ALL: [Page; 7] = [
        Page::Models,
        Page::NewChats,
        Page::Permissions,
        Page::Connections,
        Page::Appearance,
        Page::Shortcuts,
        Page::About,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Page::Models => "Models",
            Page::NewChats => "New chats",
            Page::Permissions => "Permissions",
            Page::Connections => "Connections",
            Page::Appearance => "Appearance",
            Page::Shortcuts => "Shortcuts",
            Page::About => "About",
        }
    }

    /// What the page is about, where its name leaves that open.
    pub const fn about(self) -> &'static str {
        match self {
            Page::Models => "Which AIs may work for you, here and in the terminal.",
            Page::NewChats => "What a new chat starts with, here and in the terminal. What you pick in a chat counts for the next new one too.",
            Page::Permissions => "What the AI may do without asking.",
            Page::Connections => "What the AIs can use besides their own tools.",
            Page::Shortcuts => "The keys first, then the commands you type.",
            Page::Appearance | Page::About => "",
        }
    }

    /// The page that is called `label`, as a file has it.
    pub fn called(label: &str) -> Option<Page> {
        Self::ALL.into_iter().find(|page| page.label() == label)
    }
}

/// Each thing in Settings that can be looked for: its page, its name, and what else a person may
/// call it.
macro_rules! settings {
    ($($name:ident: $page:ident, $title:literal, $words:literal;)*) => {
        /// Something in Settings: one row, or a list of them.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Setting { $($name,)* }

        impl Setting {
            pub const ALL: &'static [Setting] = &[$(Setting::$name,)*];

            pub const fn page(self) -> Page {
                match self { $(Setting::$name => Page::$page,)* }
            }

            /// Its name on the page.
            pub const fn title(self) -> &'static str {
                match self { $(Setting::$name => $title,)* }
            }

            /// Its name where other things are listed too.
            pub const fn in_full(self) -> &'static str {
                match self { $(Setting::$name => concat!("Settings: ", $title),)* }
            }

            /// What else it may be called, and its choices.
            pub const fn words(self) -> &'static str {
                match self { $(Setting::$name => $words,)* }
            }
        }
    };
}

settings! {
    Ais: Models, "Your AIs", "providers models turn on off disable enable sign in login account api key token claude codex gemini antigravity grok deepseek nanogpt oathbreaker openai gpt chatgpt anthropic google password";
    Paid: Models, "Use paid AIs when your plans run out", "spending money cost costs cheap cheaper free billing budget failover fallback limit pay charge";
    StartIn: NewChats, "Start in", "mode ask plan edit full auto yolo permission autonomous approve without asking stop don't ask default";
    Ai: NewChats, "AI", "model provider automatic routing default pick";
    Effort: NewChats, "Effort", "thinking think hard low medium high reasoning speed";
    Helpers: NewChats, "Helpers", "orchestrate subagents agents workers parallel split";
    Check: NewChats, "Check the work", "verify test tests build lint command after";
    Reasoning: NewChats, "Show its reasoning", "thinking thoughts notes chain";
    Rules: Permissions, "Never asks about these", "always allowed allow rules commands approve remove revoke stop asking don't ask yolo trust";
    Folders: Permissions, "Other folders it may use", "directory directories add outside project access path";
    Limit: Permissions, "Limits", "team project no more than most mode";
    LocalOnly: Permissions, "Local-only mode", "privacy private offline internet online send data shared";
    Servers: Connections, "Servers", "mcp tools connectors plugins integrations";
    Skills: Connections, "Skills", "skill plugins know-how turn on off";
    TextSize: Appearance, "Text size", "font bigger smaller larger zoom small large";
    CodeSize: Appearance, "Code and command text", "font size monospace mono bigger smaller";
    Theme: Appearance, "Theme", "dark light system mode color colour night";
    Spacing: Appearance, "Spacing", "compact comfortable density tight padding";
    Motion: Appearance, "Motion", "animation animations reduced fade reduce";
    Keys: Shortcuts, "Keys", "keyboard shortcuts hotkeys bindings";
    Commands: Shortcuts, "Commands", "slash type message box";
    Versions: About, "Versions", "version update turnout kael copy release number";
    Setup: About, "Check my setup", "doctor diagnose problem wrong help fix broken";
    Files: About, "Settings folder", "config env file json open where kept";
    News: About, "What's new", "changelog changes release notes updates";
}

/// What answers `query`: each setting whose name or words have all of it, in the pages' order.
pub fn found(query: &str) -> Vec<Setting> {
    let query = folded(query);
    let words: Vec<&str> = query.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let answers = |setting: &Setting| {
        let all = folded(&format!("{} {} {}", setting.title(), setting.page().label(), setting.words()));
        words.iter().all(|word| all.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(word)))
    };
    Setting::ALL.iter().copied().filter(answers).collect()
}

/// The word of `setting` that `query` starts, when neither its name nor its page shows it: what to
/// say about why it was found.
pub fn said_as(setting: Setting, query: &str) -> Option<&'static str> {
    let query = folded(query);
    let word = query.split_whitespace().next()?;
    let shown = folded(&format!("{} {}", setting.title(), setting.page().label()));
    if shown.split(' ').any(|w| w.starts_with(word)) {
        return None;
    }
    setting.words().split(' ').find(|w| w.starts_with(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_is_found_by_what_people_call_it() {
        for (query, setting) in [
            ("yolo", Setting::StartIn),
            ("API key", Setting::Ais),
            ("mcp", Setting::Servers),
            ("dark", Setting::Theme),
            ("always all", Setting::Rules),
            ("local-only", Setting::LocalOnly),
            ("don't ask", Setting::Rules),
            ("doctor", Setting::Setup),
        ] {
            assert!(found(query).contains(&setting), "{query}: {:?}", found(query));
        }
        assert_eq!(found("  "), []);
        assert_eq!(found("teleport"), []);
        assert_eq!(found("dark teleport"), []);
    }

    #[test]
    fn every_page_has_something_and_the_settings_stand_in_the_pages_order() {
        let pages: Vec<Page> = Setting::ALL.iter().map(|s| s.page()).collect();
        let mut each = pages.clone();
        each.dedup();
        assert_eq!(each, Page::ALL);
        assert!(Page::ALL.iter().all(|page| Page::called(page.label()) == Some(*page)));
        assert_eq!(Page::called("Shared with Kael"), None);
    }

    #[test]
    fn what_a_setting_is_found_by_is_said_when_it_does_not_show() {
        assert_eq!(said_as(Setting::StartIn, "yolo"), Some("yolo"));
        assert_eq!(said_as(Setting::Theme, "the"), None);
        assert_eq!(said_as(Setting::Theme, "teleport"), None);
    }
}
