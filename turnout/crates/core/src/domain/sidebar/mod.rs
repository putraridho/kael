//! The list of chats beside the conversation: which chats are in it, under which headings, in
//! what order, and what the keyboard, the search field and a selection do to it. It only says
//! what is where; the window draws it.

pub mod chat;
pub mod find;
pub mod folder;
pub mod keys;
pub mod lines;
pub mod moves;
pub mod pick;
pub mod recent;
pub mod say;
pub mod shelf;

pub use chat::{gather, ChatLine, Doing};
pub use lines::{arrange, hold, refold, Fold, FolderLine, Line, LineId, Section};
