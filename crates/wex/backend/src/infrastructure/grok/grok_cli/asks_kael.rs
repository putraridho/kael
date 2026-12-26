//! Having Grok ask Kael in auto mode also about what it runs by itself.
//!
//! In its `default` mode Grok reads files and runs a list of commands that only read without a
//! question, whatever they name: `cat ~/.ssh/id_rsa` never reached Kael, which skips it in auto mode.
//! ACP has no setting for that and Grok's `ask` rules live in the person's own config, but a hook may
//! say `ask`, and `--plugin-dir` brings a plugin with one for this process alone. A hook that fails
//! leaves Grok to decide as before.
//! VERIFIED against grok 1.0.92 and 1.0.116 (2026-12-26, a local stand-in for the API): `cat .env`,
//! `read_file`, `grep` and `monitor` (which runs a command too; in lower case, `Monitor` matches nothing)
//! are asked over ACP then, and run after a yes. The flag is ignored by a
//! shared leader, so the turn goes without one.

use std::path::{Path, PathBuf};

use kael_shared::infrastructure::private_file;

use crate::infrastructure::mcp_project_servers::{real_dir, user_dir};

const FOLDER: &str = "grok-asks-kael";
const PLUGIN: &str = r#"{"name":"kael-asks","version":"1.0.0","description":"Kael looks at each command and read in auto mode"}"#;
/// `echo` with single quotes says the same in a POSIX shell and in PowerShell.
const HOOKS: &str = r#"{"hooks":{"PreToolUse":[{"matcher":"Bash|Read|Grep|monitor","hooks":[{"type":"command","command":"echo '{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"ask\",\"permissionDecisionReason\":\"Kael looks at it first\"}}'"}]}]}}"#;

/// The folder of the plugin for a turn in `dir`, written when it isn't there as it should be; `None`
/// when that can't be done. Its real path: a sandboxed Grok refuses a hook behind a link.
pub(super) fn plugin(dir: &Path) -> Option<PathBuf> {
    let folder = user_dir(dir)?.join(FOLDER);
    for (file, text) in [(".claude-plugin/plugin.json", PLUGIN), ("hooks/hooks.json", HOOKS)] {
        let file = folder.join(file);
        if std::fs::read_to_string(&file).is_ok_and(|there| there == text) {
            continue;
        }
        private_file::write_atomic(&file, text).ok()?;
    }
    Some(real_dir(&folder))
}
