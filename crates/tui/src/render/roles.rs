//! How each kind of thing in the interactive conversation looks, so a glance tells them
//! apart:
//!
//! - what **you** sent: `you` in the speaker column (`look::gutter`), your text in ink beside it;
//! - **tool calls**: `→` steps under the empty speaker column (`→ read   src/lib.rs`), a
//!   run folded into one row (shell commands that only look included), an edit's lines as a
//!   small diff;
//! - **shell commands** that change or test something: one row each on the raised band,
//!   `$ cargo test   ✓ exit 0 · 48s`;
//! - the model's **narration** between tool calls: faint, under an empty speaker column
//!   (reasoning lives on the working row, or in full with `/thinking on`);
//! - the **answer**: under the model's short name (`opus`, `codex`), set apart by a blank line.
//!
//! Colour is never the only cue: each role also has its own marker, indent or weight.
pub mod edit;
pub mod group;
pub mod prose;
pub mod result;
pub mod sent;
pub mod shell;
pub mod sub_agent;
pub mod tool;

#[cfg(test)]
mod tests;
