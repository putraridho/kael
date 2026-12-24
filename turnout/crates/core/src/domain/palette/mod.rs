//! What Cmd-K finds and offers: the chats, by their names and by what was said in them, and the
//! commands that can run now, best first. "/" in the message box offers the same commands. It
//! only says what is found and which row is picked; the window draws it and does it.

pub mod commands;
mod entries;
pub mod find;
pub mod finder;
pub mod rank;
pub mod typed;

pub use commands::{
    by_name, by_whole_name, matching, none_yet, offered, unavailable, why_not, with_slash, Action, Entry, Group, State,
};
pub use finder::{Finder, Pressed};
pub use rank::{Index, Row, RowId};
pub use typed::{Arg, Line, Shade};
