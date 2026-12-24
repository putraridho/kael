//! The attached picture that goes to Jev with a turn's routing question, read from disk.
//! When a picture goes, and which pictures Jev takes, is `kael_judgment::domain::routing_image`'s
//! call; this file only reads the candidates.

use std::path::{Path, PathBuf};

use kael_judgment::domain::routing_image::{points_at_picture, prepare, RoutingImage, BYTES_MOST};

/// The first of `images` that can be made to fit Jev, when `prompt` is short and points at it;
/// else none. At most one picture goes, since each costs about 2,400 input tokens. One larger
/// than Jev takes is scaled down first (`routing_image::prepare`). A file that cannot be read,
/// is not a PNG or JPEG, is over [`BYTES_MOST`] or cannot be made to fit is passed over: the
/// model still gets every picture, only the routing question goes without it. Relative paths
/// are read from `dir`. Decoding and scaling take CPU time, so callers on an async runtime run
/// this on a blocking thread.
pub fn for_routing(prompt: &str, images: &[PathBuf], dir: &Path) -> Vec<RoutingImage> {
    if images.is_empty() || !points_at_picture(prompt) {
        return Vec::new();
    }
    images.iter().find_map(|path| read(&if path.is_absolute() { path.clone() } else { dir.join(path) })).into_iter().collect()
}

/// `path` as a picture Jev takes, or `None`.
fn read(path: &Path) -> Option<RoutingImage> {
    if std::fs::metadata(path).ok()?.len() > BYTES_MOST {
        return None;
    }
    prepare(&std::fs::read(path).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_judgment::domain::routing_image::ImageFormat;

    /// A real PNG `width` by `height`, so it can be decoded and scaled.
    fn png(width: u32, height: u32) -> Vec<u8> {
        let picture = image::RgbImage::from_fn(width, height, |x, y| image::Rgb([(x % 251) as u8, (y % 241) as u8, 128]));
        let mut out = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn the_first_picture_that_fits_goes_with_a_vague_prompt_and_a_large_one_is_scaled_down() {
        let dir = kael_testkit::temp_folder::Dir::new();
        std::fs::write(dir.path().join("thin.png"), png(4000, 300)).unwrap();
        std::fs::write(dir.path().join("notes.gif"), b"GIF89a").unwrap();
        std::fs::write(dir.path().join("shot.png"), png(1200, 720)).unwrap();
        std::fs::write(dir.path().join("retina.png"), png(2000, 1250)).unwrap();
        let images: Vec<PathBuf> = ["missing.png", "thin.png", "notes.gif", "shot.png", "retina.png"].into_iter().map(PathBuf::from).collect();
        let sent = for_routing("fix this [image: shot.png]", &images, dir.path());
        assert_eq!(sent, vec![RoutingImage { format: ImageFormat::Png, bytes: png(1200, 720) }], "only the first that fits, sent as is");

        let retina = for_routing("what's wrong here?", &[dir.path().join("retina.png")], Path::new("/nowhere"));
        assert_eq!(retina.len(), 1, "an absolute path is read as is, and a large picture is scaled down");
        assert_eq!(retina[0].format, ImageFormat::Jpeg);
    }

    #[test]
    fn nothing_goes_with_a_prompt_that_says_what_it_wants_or_without_a_picture_that_can_fit() {
        let dir = kael_testkit::temp_folder::Dir::new();
        std::fs::write(dir.path().join("shot.png"), png(1200, 720)).unwrap();
        std::fs::write(dir.path().join("tiny.png"), png(200, 200)).unwrap();
        let shot = vec![PathBuf::from("shot.png")];
        assert!(for_routing("add a retry with backoff to the upload client and log each attempt", &shot, dir.path()).is_empty());
        assert!(for_routing("fix this", &[], dir.path()).is_empty());
        assert!(for_routing("fix this", &[PathBuf::from("tiny.png")], dir.path()).is_empty(), "scaling down cannot make it bigger");
        let mut heavy = png(1200, 720);
        heavy.resize(BYTES_MOST as usize + 1, 0);
        std::fs::write(dir.path().join("heavy.png"), heavy).unwrap();
        assert!(for_routing("fix this", &[PathBuf::from("heavy.png")], dir.path()).is_empty(), "over 16 MiB is not even read");
    }
}
