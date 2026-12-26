//! What a run in auto mode does not do by itself.

use crate::domain::auto_skip::Refusal;
use crate::domain::grantable::Places;
use crate::domain::tool_input::ToolInput;

/// Why auto mode skips this call; `None`: it runs.
pub fn refuses(_tool: &str, _input: &ToolInput, _blocked_path: Option<&str>, _places: &Places) -> Option<Refusal> {
    None
}
