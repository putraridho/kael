use std::sync::mpsc::TryRecvError;

use super::{decode, Around, McpPicker, Outcome};
use crate::render::Style;
use kael_backend::infrastructure::mcp_health_check::Checks;
use kael_backend::infrastructure::mcp_list::{Listed, Place, Provider};

/// Show the picker until the person picks a sign-in or leaves. Answers of `checks` redraw it. Without a terminal, or with no servers: `None`.
pub fn run(list: Vec<Listed>, around: Around, checks: Checks, style: Style, width: usize) -> Option<(String, Place, Provider)> {
    use crate::views::raw_keys::{Block, RawKeys, Read};

    if list.is_empty() {
        return None;
    }
    let keys = RawKeys::enter()?;
    let mut picker = McpPicker::new(list, around);
    let mut block = Block::default();
    block.draw(&picker.render(width, style));
    let mut listening = true;
    let chosen = 'keys: loop {
        let mut changed = false;
        while listening {
            match checks.answers.try_recv() {
                Ok(answer) => {
                    picker.take_in(&answer);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => listening = false,
            }
        }
        let bytes = match keys.read(Some(100)) {
            Read::Bytes(bytes) => bytes,
            Read::Timeout => Vec::new(),
            Read::Closed => break None,
        };
        for key in decode(&bytes) {
            match picker.press(key) {
                Outcome::Continue => changed = true,
                Outcome::Login { server, place, provider } => break 'keys Some((server, place, provider)),
                Outcome::Cancelled => break 'keys None,
            }
        }
        if changed {
            block.draw(&picker.render(width, style));
        }
    };
    block.clear();
    chosen
}
