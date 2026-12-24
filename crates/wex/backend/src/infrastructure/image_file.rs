//! An attached image read for a CLI that takes it inline: its type from its first bytes and
//! its bytes as base64, or the note that says why it was left out.

use std::path::Path;

use crate::TurnRequest;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) enum MediaType {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/gif")]
    Gif,
    #[serde(rename = "image/webp")]
    Webp,
}

impl MediaType {
    /// The type the file's first bytes say, whatever its name: an API refuses an image
    /// whose declared type is wrong (a JPEG saved as `.png`).
    pub(crate) fn sniff(head: &[u8]) -> Option<Self> {
        if head.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else if head.starts_with(&[0xff, 0xd8, 0xff]) {
            Some(Self::Jpeg)
        } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
            Some(Self::Gif)
        } else if head.len() >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"WEBP" {
            Some(Self::Webp)
        } else {
            None
        }
    }

    /// The MIME type, as an ACP image block names it.
    pub(crate) fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
        }
    }
}

/// One image, ready to send inline.
pub(crate) struct ImageFile {
    pub media_type: MediaType,
    /// The file's bytes as base64.
    pub data: String,
}

/// The largest image sent; bigger ones are left out with a note in the prompt. Claude's 5 MB
/// limit counts the base64 text, which is 4/3 of the file.
const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024 * 3 / 4;

fn read_image(path: &Path) -> Result<ImageFile, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("Could not read image {}: {e}", path.display()))?.len();
    if size > MAX_IMAGE_BYTES {
        return Err(format!("Left out an image over 5 MB: {}", path.display()));
    }
    let data = std::fs::read(path).map_err(|e| format!("Could not read image {}: {e}", path.display()))?;
    let media_type = MediaType::sniff(&data).ok_or_else(|| format!("Left out a file that is not a PNG, JPEG, GIF or WebP image: {}", path.display()))?;
    Ok(ImageFile { media_type, data: kael_shared::domain::base64::encode(&data) })
}

/// A request's images read inline, and its prompt with a note for each image left out.
pub(crate) fn inline_images(req: &TurnRequest) -> (Vec<ImageFile>, String) {
    let mut images = Vec::new();
    let mut prompt = req.prompt.clone();
    for path in &req.images {
        let path = if path.is_absolute() { path.clone() } else { req.dir.join(path) };
        match read_image(&path) {
            Ok(image) => images.push(image),
            Err(note) => prompt.push_str(&format!("\n({note})")),
        }
    }
    (images, prompt)
}
