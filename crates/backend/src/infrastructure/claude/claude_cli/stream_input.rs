//! Stream-json input: the user's message as one JSON line, with images as blocks.

use super::ClaudeBackend;
use crate::infrastructure::image_file::{inline_images, MediaType};
use crate::{Backend, ProviderId, TurnRequest};

/// One line of stream-json input: the user's message.
#[derive(serde::Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum InputLine<'a> {
    User { message: InputMessage<'a> },
}

#[derive(serde::Serialize)]
struct InputMessage<'a> {
    role: Role,
    content: InputContent<'a>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    User,
}

/// A plain prompt is a string; one with images is a list of blocks.
#[derive(serde::Serialize)]
#[serde(untagged)]
enum InputContent<'a> {
    Text(&'a str),
    Blocks(Vec<InputBlock<'a>>),
}

#[derive(serde::Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum InputBlock<'a> {
    Image { source: ImageSource },
    Text { text: &'a str },
}

#[derive(serde::Serialize)]
struct ImageSource {
    #[serde(rename = "type")]
    encoding: Encoding,
    media_type: MediaType,
    data: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Encoding {
    Base64,
}

/// Whether a request's images go as image blocks: Claude takes them; DeepSeek's API does
/// not, so it gets their paths in the prompt instead.
pub(super) fn sends_image_blocks(provider: ProviderId, req: &TurnRequest) -> bool {
    !req.images.is_empty() && provider != ProviderId::DeepSeek
}

/// The image blocks of a request, and the prompt with a note for each image left out.
fn image_content(req: &TurnRequest) -> (Vec<InputBlock<'static>>, String) {
    let (images, prompt) = inline_images(req);
    let blocks = images.into_iter().map(|i| InputBlock::Image { source: ImageSource { encoding: Encoding::Base64, media_type: i.media_type, data: i.data } }).collect();
    (blocks, prompt)
}

impl ClaudeBackend {
    /// Stream-json input is one JSON message per line, not the bare prompt.
    pub(super) fn stdin_message(&self, req: &TurnRequest) -> Option<String> {
        let blocks_wanted = sends_image_blocks(self.provider, req);
        if !self.asks_host(req.mode) && !self.steering && !blocks_wanted {
            return Some(crate::prompt_with_images(req));
        }
        let (mut blocks, prompt) = if blocks_wanted { image_content(req) } else { (Vec::new(), crate::prompt_with_images(req)) };
        let content = if !blocks_wanted {
            InputContent::Text(&prompt)
        } else {
            blocks.push(InputBlock::Text { text: &prompt });
            InputContent::Blocks(blocks)
        };
        let line = InputLine::User { message: InputMessage { role: Role::User, content } };
        serde_json::to_string(&line).ok().map(|s| format!("{s}\n"))
    }

    /// A message typed during the turn, as a stream-json line.
    pub(super) fn steer_message(&self, text: &str) -> Option<String> {
        let line = InputLine::User { message: InputMessage { role: Role::User, content: InputContent::Text(text) } };
        serde_json::to_string(&line).ok()
    }
}
