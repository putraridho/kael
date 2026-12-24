//! What the AIs can use besides their own tools: servers they connect to, and skills.

/// Whether the AIs get a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerState {
    On,
    Off,
    /// The project's, and the person hasn't said yes to it.
    Waits,
}

/// Who brought a server or a skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    You,
    Project,
    /// A plugin, by its name.
    Plugin(String),
    /// A connector of claude.ai.
    Claude,
}

/// A server that AIs connect to for more tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    /// Its command or address, with every secret masked.
    pub runs: String,
    /// The AIs that have it, by the names Turnout shows; empty for every AI.
    pub used_by: Vec<String>,
    pub state: ServerState,
    pub source: Source,
}

/// Know-how that the person calls by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    /// What it is for, in its own words.
    pub about: String,
    pub source: Source,
    pub on: bool,
}

/// What there is in one folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Connections {
    pub servers: Vec<Server>,
    pub skills: Vec<Skill>,
    /// What was left out and why, one line each.
    pub problems: Vec<String>,
}
