//! Turnout's core: a session as the window shows it, and the adapter that runs every turn on
//! jev-code's engine. No GPUI here, so all of it is tested without a window.

pub mod application;
pub mod domain;
pub mod infrastructure;
