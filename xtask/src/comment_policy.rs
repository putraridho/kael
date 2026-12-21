//! `cargo xtask comment-policy [--count|--max N|--dry-run|--fix] [root]`: the repository's run of
//! the comment policy Kael ships (`kael_checks`), over the repository root by default.

use kael_checks::interface::comment_policy_cli::{run, Naming};

pub fn main(args: &[String]) -> anyhow::Result<i32> {
    Ok(run(args, &crate::util::root(), Naming { program: "cargo xtask comment-policy" }).print())
}
