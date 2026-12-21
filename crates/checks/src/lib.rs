//! Project checks: the rules a change must keep, checked without a model. Two today:
//! the comment policy (no non-doc `//` comments in Rust source) and the feature map (every
//! feature in the source of truth has a row in the map, and the map names nothing else).
//!
//! `domain` holds the pure rules over text, `infrastructure` reads and writes the project's
//! files, and `interface` is the command line `kael check` and `cargo xtask` share.

pub mod domain;
pub mod infrastructure;
pub mod interface;
